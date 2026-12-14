//! Formant & Glottal-Pulse Vocal Synthesizer with Optional `ferrisLM` & Neural TTS Backends.
//!
//! Provides a zero-weight, `no_std`-compatible Klatt/Fant-LF glottal source + 5-formant
//! resonant cascade/parallel + consonant frication synthesizer for `Voice(...)` in Tona,
//! alongside optional `ferrisLM` (`edge0-rs`) RVQ and compact local neural TTS backends
//! with automatic voiced-only TD-PSOLA pitch monotonization.

mod klatt_formant;
pub mod sung_syllables;
pub use klatt_formant::synthesize_klatt_formant_phrase;
pub(in crate::dsp::vocal_synth) use klatt_formant::{
    CascadeResonator, FormantResonator, classify_vowel_formants, rosenberg_glottal_pulse,
};
pub use sung_syllables::{
    SungSyllableNote, VoiceSynthConfig, VoiceSynthOutput, parse_lyric_syllables,
    slice_speech_into_n_syllables, synthesize_sung_phrase,
};

#[cfg(feature = "std")]
mod neural_models;
use alloc::{string::String, vec, vec::Vec};

#[cfg(all(feature = "flm-gpu-wgpu", not(target_arch = "wasm32")))]
pub use neural_models::enable_pocket_tts_default_wgpu;
#[cfg(feature = "flm-gpu-wgpu")]
pub use neural_models::enable_pocket_tts_wgpu_async;
#[cfg(feature = "std")]
pub use neural_models::{
    AudioSpeechHttpTransport, ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL, SyllablePhonemes,
    clear_audio_speech_http_transport, clear_registered_techsinger_svs, configured_model_cache_dir,
    has_audio_speech_http_transport, has_registered_pocket_tts, has_registered_techsinger_svs,
    install_audio_speech_http_transport, is_ferrislm_available, is_ferrislm_pocket_tts_available,
    is_ferrislm_rvq_available, is_pocket_tts_wgpu_feature_enabled, is_techsinger_svs_available,
    phonemize_syllable_sequence, pocket_tts_cache_wav_filename, register_techsinger_svs_bytes,
    resample_cubic_to_length, resolve_local_pocket_tts_model, resolve_local_techsinger_svs_model,
    set_model_cache_dir, svs_worker_spawn_count, warp_svs_formants_48k,
};
#[cfg(feature = "flm")]
pub use neural_models::{
    clear_registered_rvq_vocoder, register_pocket_tts_model_bytes, register_rvq_vocoder_bytes,
};

/// Returns `false` on `no_std` builds where the `flm-gpu-wgpu` compute feature cannot be enabled.
#[cfg(not(feature = "std"))]
#[must_use]
pub const fn is_pocket_tts_wgpu_feature_enabled() -> bool {
    false
}

use crate::fast_math::ext::MissingFloatExt;

/// Default sample rate for synthesized vocal buffers (`44_100.0` Hz).
pub const DEFAULT_VOCAL_SAMPLE_RATE: f32 = 44_100.0;

/// Default reference MIDI note (`C4 = 60`, `261.63 Hz`).
pub const DEFAULT_VOCAL_BASE_MIDI: u8 = 60;

/// Default syllable duration in seconds (`0.28` s) when not tempo-scaled.
pub const DEFAULT_SYLLABLE_DURATION_SECS: f32 = 0.28;

/// Minimum syllable duration in seconds (`0.08` s).
pub const MIN_SYLLABLE_DURATION_SECS: f32 = 0.08;

/// Maximum syllable duration in seconds (`4.0` s).
pub const MAX_SYLLABLE_DURATION_SECS: f32 = 4.0;

/// Voice character preset controlling fundamental register, vocal tract length
/// (formant scaling), glottal breathiness, and natural vibrato.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoicePreset {
    /// Warm alto/soprano lead (`C4`, formant scale `1.10`).
    #[default]
    Nova,
    /// Bright airy soprano (`E4`, formant scale `1.18`).
    Shimmer,
    /// Balanced neutral tenor/lead (`C4`, formant scale `1.00`).
    Echo,
    /// Expressive baritone (`G3`, formant scale `0.94`).
    Fable,
    /// Deep bass-baritone (`C3`, formant scale `0.86`).
    Onyx,
    /// Zero-vibrato cybernetic/vocoder voice (`C4`, formant scale `1.00`).
    Robot,
    /// Lush ensemble choir vowel voice (`C4`, formant scale `1.04`).
    Choir,
}

impl VoicePreset {
    /// Parses a voice preset name (with or without leading `#`).
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        let clean = name.trim().trim_start_matches('#').to_ascii_lowercase();
        match clean.as_str() {
            "shimmer" | "soprano" | "high" | "airy" | "aoede" => Self::Shimmer,
            "echo" | "tenor" | "neutral" | "lead" | "puck" => Self::Echo,
            "fable" | "baritone" | "warm" | "leda" => Self::Fable,
            "onyx" | "bass" | "deep" | "male" | "charon" => Self::Onyx,
            "robot" | "droid" | "cyber" | "vocoder" | "daft" | "fenrir" => Self::Robot,
            "choir" | "ensemble" | "angel" | "pad" | "zephyr" => Self::Choir,
            _ => Self::Nova,
        }
    }

    /// Canonical lowercase identifier for this preset.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nova => "nova",
            Self::Shimmer => "shimmer",
            Self::Echo => "echo",
            Self::Fable => "fable",
            Self::Onyx => "onyx",
            Self::Robot => "robot",
            Self::Choir => "choir",
        }
    }

    /// Default reference MIDI note for this voice character.
    #[must_use]
    pub const fn default_base_midi(self) -> u8 {
        match self {
            Self::Nova | Self::Echo | Self::Robot | Self::Choir => 60, // C4
            Self::Shimmer => 64,                                       // E4
            Self::Fable => 55,                                         // G3
            Self::Onyx => 48,                                          // C3
        }
    }

    /// Vocal-tract formant frequency multiplier (`1.0` = neutral reference tract).
    #[must_use]
    pub const fn formant_scale(self) -> f32 {
        match self {
            Self::Nova => 1.10,
            Self::Shimmer => 1.18,
            Self::Echo | Self::Robot => 1.00,
            Self::Fable => 0.94,
            Self::Onyx => 0.86,
            Self::Choir => 1.04,
        }
    }

    /// Glottal aspiration noise level (`0.0..0.15`).
    #[must_use]
    pub const fn breathiness(self) -> f32 {
        match self {
            Self::Nova | Self::Fable => 0.03,
            Self::Shimmer => 0.055,
            Self::Echo => 0.025,
            Self::Onyx => 0.02,
            Self::Robot => 0.005,
            Self::Choir => 0.045,
        }
    }

    /// Natural vibrato depth in cents.
    #[must_use]
    pub const fn vibrato_depth_cents(self) -> f32 {
        match self {
            Self::Nova => 8.0,
            Self::Shimmer => 12.0,
            Self::Echo | Self::Onyx => 6.0,
            Self::Fable => 10.0,
            Self::Robot => 0.0,
            Self::Choir => 5.0,
        }
    }
}

/// Per-syllable pitch, duration, and vowel conditioning parameters for native singing synthesis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyllableVocalConditioning<'a> {
    /// Lyric syllable text (or `"_"` for melisma continuation).
    pub syllable_text: &'a str,
    /// Starting fundamental frequency in Hz (`> 0.0`).
    pub f0_hz: f32,
    /// Target steady-state fundamental frequency in Hz (`> 0.0`).
    pub target_end_f0_hz: f32,
    /// Legato portamento glide duration in seconds (`0.0` when unglided).
    pub glide_dur_sec: f32,
    /// Target syllable duration in seconds (`> 0.0`).
    pub duration_sec: f32,
    /// Optional explicit vowel timbre hint (`"aah"`, `"ooh"`, `"eh"`, `"ee"`, `"oh"`).
    pub vowel_hint: Option<&'a str>,
    /// Note velocity gain in `[0.0, 1.0]`.
    pub velocity: f32,
}

/// Synthesis backend model selection for `Voice(...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceSynthModel {
    /// Built-in zero-weight Klatt/Fant-LF glottal + 5-formant cascade/parallel singing synthesizer.
    #[default]
    Formant,
    /// `ferrisLM` auto-selecting backend (`#flm`), preferring RVQ / `flm-serve` when configured, else `PocketTTS`.
    FerrisLm,
    /// Explicit local `PocketTTS` speech + WSOLA/TD-PSOLA singing backend (`#pocket_tts`).
    PocketTts,
    /// Explicit `ferrisLM` (`edge0-rs`) multimodal RVQ (`AudioSpeechDecoder` / `flm-serve`) pitch-conditioned vocal backend (`#flm_rvq`, `#edge0`).
    FerrisLmRvq,
    /// Legacy small neural TTS model identifier retained for internal backwards compatibility.
    NeuralTts,
}

impl VoiceSynthModel {
    /// Returns `true` when `clean` (lowercase, stripped of `#`) selects the RVQ / `TechSinger` SVS tier.
    #[must_use]
    pub(crate) fn is_rvq_or_svs_selector_tag(clean: &str) -> bool {
        matches!(
            clean,
            "flm_rvq"
                | "rvq"
                | "svs"
                | "techsinger"
                | "tech_singer"
                | "edge0"
                | "edge0_8b"
                | "edge0-8b"
                | "flm_audio"
                | "flm-audio"
        )
    }

    /// Parses a model identifier (`#formant`, `#flm`, `#pocket_tts`, `#flm_rvq`, `#edge0`).
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        let clean = name.trim().trim_start_matches('#').to_ascii_lowercase();
        if Self::is_rvq_or_svs_selector_tag(&clean) {
            return Self::FerrisLmRvq;
        }
        match clean.as_str() {
            "flm" | "ferrislm" | "ferris_lm" => Self::FerrisLm,
            "pocket_tts" | "pocket-tts" | "pockettts" => Self::PocketTts,
            "tts" | "gemini_tts" | "neural" | "neural_tts" | "kokoro" | "kore" | "aoede"
            | "puck" | "charon" | "fenrir" | "leda" | "zephyr" | "oran" => Self::NeuralTts,
            _ => Self::Formant,
        }
    }

    /// Canonical lowercase identifier for this model backend.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Formant => "formant",
            Self::FerrisLm => "flm",
            Self::PocketTts => "pocket_tts",
            Self::FerrisLmRvq => "flm_rvq",
            Self::NeuralTts => "tts",
        }
    }

    /// Returns `true` if this backend uses an external/optional neural checkpoint or server.
    #[must_use]
    pub const fn is_neural(self) -> bool {
        !matches!(self, Self::Formant)
    }
}

/// Configuration parameters for synthesizing a vocal phrase.
#[derive(Debug, Clone)]
pub struct VocalSynthConfig {
    /// Lyrics or phoneme/syllable string (e.g. `"we are the night"` or `"cy-ber punk"`).
    pub text: String,
    /// Voice timbre preset.
    pub voice: VoicePreset,
    /// Synthesis engine backend (`Formant` default, `FerrisLm` / `PocketTts` / `FerrisLmRvq` optional).
    pub model: VoiceSynthModel,
    /// Target sample rate in Hz.
    pub sample_rate: f32,
    /// Reference MIDI note for pitched vowel nuclei (`60 = C4` default).
    pub base_midi: u8,
    /// Duration per syllable in seconds.
    pub syllable_duration_secs: f32,
    /// Extra formant shift in semitones (`-12.0..+12.0`).
    pub formant_shift_semitones: f32,
    /// Override breathiness (`None` uses preset default).
    pub breathiness_override: Option<f32>,
}

impl Default for VocalSynthConfig {
    fn default() -> Self {
        Self {
            text: String::from("la"),
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::Formant,
            sample_rate: DEFAULT_VOCAL_SAMPLE_RATE,
            base_midi: DEFAULT_VOCAL_BASE_MIDI,
            syllable_duration_secs: DEFAULT_SYLLABLE_DURATION_SECS,
            formant_shift_semitones: 0.0,
            breathiness_override: None,
        }
    }
}

/// Synthesized vocal buffer with syllable slice markers for `Sampler` and `PitchLock`.
#[derive(Debug, Clone)]
pub struct SynthesizedVocal {
    /// Mono PCM audio samples in `[-1.0, 1.0]`.
    pub pcm: Vec<f32>,
    /// Sample rate in Hz.
    pub sample_rate: f32,
    /// Number of channels (`1` for mono vocal stem).
    pub channels: usize,
    /// Reference MIDI note at which vowel nuclei were synthesized.
    pub base_midi: u8,
    /// Normalized `(start_0_to_1, end_0_to_1)` slice bounds for each synthesized syllable.
    pub slices: Vec<(f32, f32)>,
    /// Parsed syllable strings corresponding 1:1 with `slices`.
    pub syllables: Vec<String>,
}

/// Formant target `(F1_hz, F2_hz, F3_hz, nasal_mix)`.
#[derive(Debug, Clone, Copy)]
pub(super) struct VowelFormants {
    pub f1: f32,
    pub f2: f32,
    pub f3: f32,
    pub nasal: f32,
}

/// Consonant excitation descriptor at syllable onset or coda.
#[derive(Debug, Clone, Copy)]
pub(super) struct ConsonantProfile {
    /// High-pass / bandpass center frequency for frication/plosive burst.
    pub burst_freq_hz: f32,
    /// Noise amplitude relative to vowel nucleus.
    pub noise_gain: f32,
    /// Duration fraction of the syllable (`0.0..0.28`).
    pub duration_frac: f32,
    /// Whether voiced glottal excitation continues during the consonant.
    pub voiced: bool,
}

/// Splits a multi-line lyric block into individual non-empty lines.
///
/// Preserves explicit line boundaries from triple-quoted `"""..."""` strings, `\n` escapes,
/// or `["line 1", "line 2"]` lyric arrays so each line can be synthesized, cached, and
/// bar-aligned independently.
#[must_use]
pub fn split_lyrics_into_lines(text: &str) -> Vec<String> {
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    if lines.is_empty() {
        vec![String::from("la")]
    } else {
        lines
    }
}

/// Splits a lyric phrase into pronounceable syllable tokens.
///
/// Users can separate syllables explicitly with spaces, hyphens (`-`), slashes (`/`),
/// or underscores (`_`), e.g. `"cy-ber punk to-night"` -> `["cy", "ber", "punk", "to", "night"]`.
#[must_use]
pub fn split_lyrics_into_syllables(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_token in text.split(|c: char| c.is_whitespace() || c == '-' || c == '/' || c == '_') {
        let cleaned: String = raw_token
            .chars()
            .filter(char::is_ascii_alphabetic)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if !cleaned.is_empty() {
            out.push(cleaned);
        }
    }
    if out.is_empty() {
        out.push(String::from("la"));
    }
    out
}

/// Synthesizes a single-line or multi-line vocal phrase into a mono PCM buffer + exact slice markers.
#[must_use]
pub fn synthesize_vocal_phrase(config: &VocalSynthConfig) -> SynthesizedVocal {
    synthesize_vocal_phrase_with_options(config, None, false)
}

fn append_aligned_line_pcm(
    combined_pcm: &mut Vec<f32>,
    line_vocal: &SynthesizedVocal,
    line_duration_secs: Option<f32>,
    sample_rate: f32,
    breath_gap_frames: usize,
) -> usize {
    const MIN_LINE_SECS: f32 = 0.25;
    const MAX_LINE_SECS: f32 = 60.0;
    const MIN_TARGET_FRAMES: usize = 256;
    const STRETCH_TRIGGER_RATIO: f32 = 0.86;
    const MAX_STRETCH_FACTOR: f32 = 1.32;
    const ACTIVE_SLOT_RATIO: f32 = 0.90;

    let line_start_frame = combined_pcm.len();
    let src_frames = line_vocal.pcm.len();
    let Some(target_secs) = line_duration_secs else {
        combined_pcm.extend_from_slice(&line_vocal.pcm);
        if breath_gap_frames > 0 {
            combined_pcm.resize(combined_pcm.len() + breath_gap_frames, 0.0);
        }
        return src_frames.max(1);
    };

    let target_frames = ((target_secs.clamp(MIN_LINE_SECS, MAX_LINE_SECS) * sample_rate).round()
        as usize)
        .max(MIN_TARGET_FRAMES);
    if src_frames > target_frames && src_frames > 1 {
        let stretched = ola_time_stretch_preserving_pitch(
            &line_vocal.pcm,
            target_frames,
            sample_rate,
            line_vocal.base_midi,
        );
        combined_pcm.extend_from_slice(&stretched);
        target_frames
    } else if src_frames > MIN_TARGET_FRAMES
        && src_frames < ((target_frames as f32 * STRETCH_TRIGGER_RATIO) as usize)
    {
        let desired_active = ((src_frames as f32 * MAX_STRETCH_FACTOR).round() as usize)
            .min((target_frames as f32 * ACTIVE_SLOT_RATIO).round() as usize)
            .max(src_frames);
        let stretched = ola_time_stretch_preserving_pitch(
            &line_vocal.pcm,
            desired_active,
            sample_rate,
            line_vocal.base_midi,
        );
        combined_pcm.extend_from_slice(&stretched);
        if target_frames > desired_active {
            combined_pcm.resize(line_start_frame + target_frames, 0.0);
        }
        desired_active.max(1)
    } else {
        combined_pcm.extend_from_slice(&line_vocal.pcm);
        if target_frames > src_frames {
            combined_pcm.resize(line_start_frame + target_frames, 0.0);
        }
        src_frames.max(1)
    }
}

/// Synthesizes a vocal phrase with optional per-line bar duration (`line_duration_secs`)
/// and optional line-level slicing (`slice_by_line`).
///
/// When `config.text` contains multiple lines (via `"""..."""`, `"\n"`, or an array of lines),
/// each line is synthesized and cached independently so editing a single line in a verse
/// reuses cached neural TTS / `ferrisLM` audio for all unchanged lines.
#[must_use]
pub fn synthesize_vocal_phrase_with_options(
    config: &VocalSynthConfig,
    line_duration_secs: Option<f32>,
    slice_by_line: bool,
) -> SynthesizedVocal {
    const MIN_SR_HZ: f32 = 8_000.0;
    const INTER_LINE_BREATH_SEC: f32 = 0.08;
    const LINE_FILL_FRAC: f32 = 0.90;

    let lines = split_lyrics_into_lines(&config.text);
    if lines.len() <= 1 && line_duration_secs.is_none() && !slice_by_line {
        return synthesize_single_line_vocal(config);
    }

    let sample_rate = config.sample_rate.max(MIN_SR_HZ);
    let breath_gap_frames = if line_duration_secs.is_none() {
        (INTER_LINE_BREATH_SEC * sample_rate).round() as usize
    } else {
        0
    };

    let mut combined_pcm: Vec<f32> = Vec::new();
    let mut raw_frame_slices: Vec<(usize, usize)> = Vec::new();
    let mut all_syllables: Vec<String> = Vec::new();
    let mut locked_base_midi: Option<u8> = None;

    for (line_idx, line_text) in lines.iter().enumerate() {
        let syl_count = split_lyrics_into_syllables(line_text).len().max(1) as f32;
        let mut line_cfg = config.clone();
        line_cfg.text.clone_from(line_text);
        if let Some(bm) = locked_base_midi {
            line_cfg.base_midi = bm;
        }
        if let Some(target_line_secs) = line_duration_secs
            && matches!(
                line_cfg.model,
                VoiceSynthModel::Formant | VoiceSynthModel::FerrisLmRvq
            )
        {
            line_cfg.syllable_duration_secs = ((target_line_secs * LINE_FILL_FRAC) / syl_count)
                .clamp(MIN_SYLLABLE_DURATION_SECS, MAX_SYLLABLE_DURATION_SECS);
        }

        let line_vocal = synthesize_single_line_vocal(&line_cfg);
        if locked_base_midi.is_none() {
            locked_base_midi = Some(line_vocal.base_midi);
        }
        let line_start_frame = combined_pcm.len();
        let trailing_gap = if line_idx + 1 < lines.len() {
            breath_gap_frames
        } else {
            0
        };
        let active_frames = append_aligned_line_pcm(
            &mut combined_pcm,
            &line_vocal,
            line_duration_secs,
            sample_rate,
            trailing_gap,
        );
        let line_end_frame = combined_pcm.len();
        if slice_by_line {
            raw_frame_slices.push((line_start_frame, line_end_frame));
            all_syllables.push(line_text.clone());
        } else {
            for &(s_norm, e_norm) in &line_vocal.slices {
                let s_f = line_start_frame
                    + ((s_norm.clamp(0.0, 1.0) * (active_frames as f32)).round() as usize);
                let e_f = line_start_frame
                    + ((e_norm.clamp(0.0, 1.0) * (active_frames as f32)).round() as usize).max(1);
                raw_frame_slices.push((s_f.min(line_end_frame), e_f.min(line_end_frame)));
            }
            all_syllables.extend(line_vocal.syllables);
        }
    }

    let total_frames = combined_pcm.len().max(1) as f32;
    let slices = raw_frame_slices
        .into_iter()
        .map(|(s, e)| (s as f32 / total_frames, e as f32 / total_frames))
        .collect();
    SynthesizedVocal {
        pcm: combined_pcm,
        sample_rate,
        channels: 1,
        base_midi: locked_base_midi.unwrap_or(config.base_midi),
        slices,
        syllables: all_syllables,
    }
}

fn synthesize_single_line_vocal(config: &VocalSynthConfig) -> SynthesizedVocal {
    let syllables = split_lyrics_into_syllables(&config.text);

    #[cfg(feature = "std")]
    match config.model {
        VoiceSynthModel::FerrisLmRvq => {
            if let Some(rvq_vocal) =
                neural_models::try_synthesize_ferrislm_rvq_vocal(config, &syllables)
            {
                return rvq_vocal;
            }
        }
        VoiceSynthModel::PocketTts => {
            if let Some(pocket_vocal) =
                neural_models::try_synthesize_pocket_tts_cached(config, &syllables)
            {
                return pocket_vocal;
            }
        }
        VoiceSynthModel::FerrisLm => {
            if let Some(neural_vocal) =
                neural_models::try_synthesize_ferrislm_cached(config, &syllables)
            {
                return neural_vocal;
            }
        }
        VoiceSynthModel::NeuralTts => {
            if let Some(tts_vocal) =
                neural_models::try_synthesize_neural_tts_cached(config, &syllables)
            {
                return tts_vocal;
            }
        }
        VoiceSynthModel::Formant => {}
    }

    synthesize_klatt_formant_phrase(config, syllables)
}

/// Pitch-preserving 2*T0 Hann-windowed Overlap-Add (OLA) time-stretcher/compressor.
///
/// Stretches or compresses `src` to `target_frames` without altering fundamental frequency `base_midi`
/// or vowel formants.
fn ola_time_stretch_preserving_pitch(
    src: &[f32],
    target_frames: usize,
    sample_rate: f32,
    base_midi: u8,
) -> Vec<f32> {
    let src_len = src.len();
    if src_len == 0 || target_frames == 0 {
        return Vec::new();
    }
    if src_len == target_frames {
        return src.to_vec();
    }
    let f0 = (crate::theory::midi_to_freq(f64::from(base_midi)) as f32).clamp(80.0, 400.0);
    let win_len = ((2.0 * sample_rate / f0).round() as usize).clamp(128, 1024);
    let syn_hop = (win_len / 2).max(32);

    let mut out = vec![0.0f32; target_frames];
    let mut norm = vec![0.0f32; target_frames];
    let max_src_start = src_len.saturating_sub(win_len);
    let max_dst_start = target_frames.saturating_sub(win_len);

    let mut dst_pos = 0usize;
    while dst_pos < target_frames {
        let progress = if max_dst_start > 0 {
            (dst_pos as f32 / max_dst_start as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let src_start = (progress * max_src_start as f32).round() as usize;
        for k in 0..win_len {
            let dst_idx = dst_pos + k;
            if dst_idx >= target_frames {
                break;
            }
            let src_idx = (src_start + k).min(src_len - 1);
            let w =
                0.5 * (1.0 - libm::cosf(core::f32::consts::TAU * (k as f32) / (win_len as f32)));
            out[dst_idx] += src[src_idx] * w;
            norm[dst_idx] += w;
        }
        dst_pos += syn_hop;
    }

    let fade_len = (MissingFloatExt::round(0.012 * sample_rate) as usize).min(target_frames / 4);
    for i in 0..target_frames {
        if norm[i] > 1e-4 {
            out[i] /= norm[i];
        }
        if fade_len > 0 && i + fade_len >= target_frames {
            let rem = (target_frames - 1 - i) as f32 / (fade_len as f32);
            out[i] *= rem.clamp(0.0, 1.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_lyrics_into_syllables_handles_hyphens_and_spaces() {
        let syls = split_lyrics_into_syllables("cy-ber punk to-night!");
        assert_eq!(syls, vec!["cy", "ber", "punk", "to", "night"]);
    }

    #[test]
    fn test_synthesize_vocal_phrase_produces_slices_and_pitched_signal() {
        let cfg = VocalSynthConfig {
            text: String::from("we are the night"),
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::Formant,
            sample_rate: 44_100.0,
            base_midi: 60,
            syllable_duration_secs: 0.20,
            formant_shift_semitones: 0.0,
            breathiness_override: None,
        };
        let vocal = synthesize_vocal_phrase(&cfg);
        assert_eq!(vocal.syllables.len(), 4);
        assert_eq!(vocal.slices.len(), 4);
        assert_ne!(vocal.pcm.len(), 0);
        let peak = vocal.pcm.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(
            peak > 0.15 && peak <= 1.0,
            "expected healthy vocal peak, got {peak}"
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_ferrislm_cache_miss_returns_none_without_writing_fake_cache() {
        let cfg = VocalSynthConfig {
            text: String::from("uncached ferrislm phrase for regression check"),
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::FerrisLm,
            sample_rate: 44_100.0,
            base_midi: 60,
            syllable_duration_secs: 0.20,
            formant_shift_semitones: 0.0,
            breathiness_override: None,
        };
        let cache_dir = neural_models::resolve_voice_cache_dir();
        let hash = neural_models::compute_voice_cache_hash(&cfg, "flm");
        let wav_path = cache_dir.join(alloc::format!("voice_{hash:016x}.wav"));
        if wav_path.exists() {
            std::fs::remove_file(&wav_path).expect("failed to remove test cache file");
        }

        let pocket_wav_path = cache_dir.join(pocket_tts_cache_wav_filename(
            cfg.voice,
            &cfg.text,
            cfg.base_midi,
        ));
        if pocket_wav_path.exists() {
            std::fs::remove_file(&pocket_wav_path).expect("failed to remove pocket cache file");
        }

        let syllables = split_lyrics_into_syllables(&cfg.text);
        if !is_ferrislm_pocket_tts_available() {
            let pocket_direct = neural_models::try_synthesize_pocket_tts_cached(&cfg, &syllables);
            assert!(
                pocket_direct.is_none(),
                "Expected None on PocketTTS cache miss when PocketTTS CLI/cache is unavailable"
            );
            assert!(
                !pocket_wav_path.exists(),
                "PocketTTS cache miss must not pollute {} with fake formant audio",
                pocket_wav_path.display()
            );
        }
        let speech_url_unset = matches!(
            std::env::var("FLM_SPEECH_URL"),
            Err(std::env::VarError::NotPresent)
        );
        if speech_url_unset && !is_ferrislm_available() {
            let direct = neural_models::try_synthesize_ferrislm_cached(&cfg, &syllables);
            assert!(
                direct.is_none(),
                "Expected None on ferrisLM cache miss when no neural vocal backend is installed"
            );
            assert!(
                !wav_path.exists(),
                "Cache miss must not pollute {} with fake formant audio",
                wav_path.display()
            );
        }

        let fallback = synthesize_vocal_phrase(&cfg);
        assert_ne!(fallback.pcm.len(), 0);
        assert_eq!(fallback.syllables.len(), syllables.len());
    }
}
