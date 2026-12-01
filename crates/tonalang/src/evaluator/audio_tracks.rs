//! Audio track constructor, clip evaluation, time-stretching, and waveform peaks (`SPEC.md` §14, `ML.15`).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

use super::{
    AudioNodeConfig, Environment, Evaluator, Expression, MODULE_SAMPLER, NODE_OUT, RuntimeValue,
    ScheduledEvent,
    events_scheduling::{self, AutomationCurve},
};

/// Default crisp de-click release time (seconds) on `Audio()` tracks so trimmed clips do not bleed.
pub const AUDIO_TRACK_DECLICK_RELEASE_SECS: f64 = 0.005;

/// `SamplerNode::time_stretch` control value for `#beats` transient-preserving granular mode.
pub const WARP_TIME_STRETCH_BEATS: f32 = 0.67;

/// `SamplerNode::time_stretch` control value for `#complex` STFT phase-vocoder mode.
pub const WARP_TIME_STRETCH_COMPLEX: f32 = 0.90;

/// `SamplerNode::time_stretch` control value for `#complex_pro` formant-preserving phase-vocoder mode.
pub const WARP_TIME_STRETCH_COMPLEX_PRO: f32 = 1.0;

pub use super::audio_clip_warp::{
    ClipWarpMarker, EqualPowerFadeDirection, clamp_overlapping_fades, is_equal_power_fade_curve,
    parse_clip_warp_markers, schedule_equal_power_gain_fade,
};

/// Strongly-typed warp algorithm mode selector across canonical modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WarpMode {
    /// Transient-locked granular time/pitch warping (`#beats`, default).
    #[default]
    Beats,
    /// 2048-point Identity-Phase-Locked STFT phase vocoder (`#complex`).
    Complex,
    /// Formant-preserving cepstral spectral-envelope STFT phase vocoder (`#complex_pro`).
    ComplexPro,
    /// Raw un-stretched playback at native speed (`#off`).
    Off,
}

impl WarpMode {
    /// Parses a warp mode string tag into canonical `WarpMode`.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        let clean = s.trim().trim_start_matches('#').to_ascii_lowercase();
        match clean.as_str() {
            "complex" => Self::Complex,
            "complex_pro" | "complexpro" => Self::ComplexPro,
            "off" | "none" | "false" | "0" => Self::Off,
            _ => Self::Beats,
        }
    }

    /// Returns the canonical `#`-prefixed string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Beats => "#beats",
            Self::Complex => "#complex",
            Self::ComplexPro => "#complex_pro",
            Self::Off => "#off",
        }
    }

    /// Maps this warp mode to `SamplerNode`'s normalized `[0.0, 1.0]` `time_stretch` parameter.
    #[must_use]
    pub const fn sampler_time_stretch_param(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Beats => WARP_TIME_STRETCH_BEATS,
            Self::Complex => WARP_TIME_STRETCH_COMPLEX,
            Self::ComplexPro => WARP_TIME_STRETCH_COMPLEX_PRO,
        }
    }
}

/// Parses a clip `pitch:` value string (e.g. `"+12semitones"`, `"-5st"`, `"+1octave"`, `"-25cents"`,
/// or numeric `"+7"`) into numeric semitones.
#[must_use]
pub fn parse_pitch_semitones(raw: &str) -> Option<f64> {
    const SEMITONES_PER_OCTAVE: f64 = 12.0;
    const SEMITONES_PER_CENT: f64 = 0.01;
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let (num_part, scale) = if let Some(p) = lower
        .strip_suffix("semitones")
        .or_else(|| lower.strip_suffix("semitone"))
        .or_else(|| lower.strip_suffix("st"))
    {
        (p, 1.0)
    } else if let Some(p) = lower
        .strip_suffix("octaves")
        .or_else(|| lower.strip_suffix("octave"))
        .or_else(|| lower.strip_suffix("oct"))
    {
        (p, SEMITONES_PER_OCTAVE)
    } else if let Some(p) = lower
        .strip_suffix("cents")
        .or_else(|| lower.strip_suffix("cent"))
    {
        (p, SEMITONES_PER_CENT)
    } else {
        (lower.as_str(), 1.0)
    };
    let clean = num_part.trim().trim_end_matches('.');
    match clean.parse::<f64>() {
        Ok(n) if n.is_finite() => Some(n * scale),
        Ok(_) => None,
        Err(err) => {
            tracing::debug!(raw = %trimmed, error = %err, "Failed to parse clip pitch semitones");
            None
        }
    }
}

/// Slicing strategy for `Sample(...).slice(...)` (`SPEC.md` §14.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SliceSpec {
    /// Equal-length division into N slices.
    Count(usize),
    /// Transient-detection based slicing with sensitivity threshold `[0.0, 1.0]`.
    Transients { sensitivity: f32 },
    /// Explicit normalized slice marker positions `[0.0 .. 1.0]`.
    Explicit(Vec<f64>),
}

/// A slice marker marking a playback boundary inside an audio sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SliceMarker {
    /// Zero-based slice index.
    pub index: usize,
    /// Normalized start ratio within the audio buffer `[0.0, 1.0]`.
    pub position_ratio: f64,
    /// Offset in seconds from audio buffer start.
    pub time_seconds: f64,
    /// Sample frame offset.
    pub sample_frame: u64,
}

/// Results of time-stretching calculation for a clip row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeStretchCalculation {
    /// Playback speed multiplier (e.g. 1.33x for 90 bpm clip played at 120 bpm).
    pub playback_rate: f64,
    /// Duration stretch factor in time (e.g. 0.75x).
    pub stretch_ratio: f64,
    /// Effective duration in song beats.
    pub effective_beats: f64,
}

/// Single min/max waveform peak bin representing amplitude envelope and RMS energy.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WaveformPeakBin {
    /// Negative amplitude peak in `[-1.0, 0.0]`.
    pub min: f32,
    /// Positive amplitude peak in `[0.0, 1.0]`.
    pub max: f32,
    /// Root-mean-square energy in `[0.0, 1.0]`.
    pub rms: f32,
}

/// Multi-resolution min/max waveform peak pyramids for hardware-accelerated UI rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiResolutionWaveform {
    /// Coarse resolution (64 bins, suitable for miniature arranger clips).
    pub coarse: Vec<WaveformPeakBin>,
    /// Medium resolution (256 bins, suitable for clip editor overviews).
    pub medium: Vec<WaveformPeakBin>,
    /// Fine resolution (1024 bins, suitable for sample chop & transient inspection).
    pub fine: Vec<WaveformPeakBin>,
    /// Total decoded audio frames.
    pub total_frames: usize,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
}

impl MultiResolutionWaveform {
    /// Computes multi-resolution waveform peaks from raw interleaved or mono PCM floats.
    #[must_use]
    pub fn from_pcm(pcm: &[f32], channels: u16, sample_rate: u32) -> Self {
        let ch = channels.max(1) as usize;
        let total_frames = pcm.len() / ch;
        let coarse = compute_waveform_peaks_internal(pcm, ch, 64);
        let medium = compute_waveform_peaks_internal(pcm, ch, 256);
        let fine = compute_waveform_peaks_internal(pcm, ch, 1024);

        Self {
            coarse,
            medium,
            fine,
            total_frames,
            sample_rate,
            channels: channels.max(1),
        }
    }

    /// Decodes a WAV byte buffer and computes multi-resolution waveform peaks.
    ///
    /// # Errors
    ///
    /// Returns an error message if the WAV bytes are invalid, corrupted, or unsupported.
    pub fn from_wav_bytes(bytes: &[u8]) -> Result<Self, String> {
        let reader = audio_engine::io::WavReader::from_bytes(bytes)
            .map_err(|e| format!("WAV decode error: {e}"))?;
        let samples = reader.read_samples();
        Ok(Self::from_pcm(
            &samples,
            reader.channels,
            reader.sample_rate,
        ))
    }
}

/// Computes single-resolution min/max/RMS peak bins from mono or interleaved PCM floats.
#[must_use]
pub fn compute_waveform_peaks(pcm: &[f32], num_bins: usize) -> Vec<WaveformPeakBin> {
    compute_waveform_peaks_internal(pcm, 1, num_bins)
}

fn compute_waveform_peaks_internal(
    pcm: &[f32],
    channels: usize,
    num_bins: usize,
) -> Vec<WaveformPeakBin> {
    let ch = channels.max(1);
    let total_frames = pcm.len() / ch;
    if total_frames == 0 || num_bins == 0 {
        return Vec::new();
    }
    let bins = num_bins.min(total_frames).max(1);
    let frames_per_bin = total_frames as f64 / bins as f64;
    let mut result = Vec::with_capacity(bins);

    for b in 0..bins {
        let start_f = (b as f64 * frames_per_bin).floor() as usize;
        let end_f = (((b + 1) as f64 * frames_per_bin).ceil() as usize)
            .max(start_f + 1)
            .min(total_frames);

        let mut min_val = 0.0_f32;
        let mut max_val = 0.0_f32;
        let mut sum_sq = 0.0_f32;
        let mut count = 0usize;

        for f in start_f..end_f {
            let mut mono_sample = 0.0_f32;
            for c in 0..ch {
                let idx = f * ch + c;
                if idx < pcm.len() {
                    mono_sample += pcm[idx];
                }
            }
            mono_sample /= ch as f32;

            if mono_sample < min_val {
                min_val = mono_sample;
            }
            if mono_sample > max_val {
                max_val = mono_sample;
            }
            sum_sq += mono_sample * mono_sample;
            count += 1;
        }

        let rms = if count > 0 {
            (sum_sq / count as f32).sqrt().clamp(0.0, 1.0)
        } else {
            0.0
        };

        result.push(WaveformPeakBin {
            min: min_val.clamp(-1.0, 1.0),
            max: max_val.clamp(-1.0, 1.0),
            rms,
        });
    }

    result
}

/// Calculates time-stretching parameters based on song tempo vs clip tempo and warp mode.
#[must_use]
pub fn calculate_time_stretch(
    song_bpm: f64,
    clip_bpm: f64,
    clip_duration_beats: f64,
    warp_mode: &str,
) -> TimeStretchCalculation {
    let mode = WarpMode::parse(warp_mode);
    if mode == WarpMode::Off {
        return TimeStretchCalculation {
            playback_rate: 1.0,
            stretch_ratio: 1.0,
            effective_beats: clip_duration_beats,
        };
    }

    let safe_song_bpm = if song_bpm > 1.0 { song_bpm } else { 120.0 };
    let safe_clip_bpm = if clip_bpm > 1.0 {
        clip_bpm
    } else {
        safe_song_bpm
    };

    let playback_rate = safe_song_bpm / safe_clip_bpm;
    let stretch_ratio = safe_clip_bpm / safe_song_bpm;
    let effective_beats = clip_duration_beats * stretch_ratio;

    TimeStretchCalculation {
        playback_rate,
        stretch_ratio,
        effective_beats,
    }
}

/// Resamples a floating-point PCM audio slice with band-limited linear interpolation.
#[must_use]
pub fn resample_linear(pcm: &[f32], playback_rate: f64) -> Vec<f32> {
    if pcm.is_empty() {
        return Vec::new();
    }
    let rate = playback_rate.max(1e-4);
    let output_len = ((pcm.len() as f64 / rate).round() as usize).max(1);
    let mut out = Vec::with_capacity(output_len);

    for i in 0..output_len {
        let src_idx = i as f64 * rate;
        let idx0 = src_idx.floor() as usize;
        let frac = (src_idx - idx0 as f64) as f32;

        if idx0 >= pcm.len() {
            break;
        }
        let s0 = pcm[idx0];
        let s1 = if idx0 + 1 < pcm.len() {
            pcm[idx0 + 1]
        } else {
            s0
        };
        out.push(s0 + frac * (s1 - s0));
    }

    out
}

/// Computes slice markers according to the provided slicing specification.
#[must_use]
pub fn compute_slice_markers(pcm: &[f32], sample_rate: f32, spec: &SliceSpec) -> Vec<SliceMarker> {
    let sr = f64::from(sample_rate.max(8_000.0));
    let total_frames = pcm.len() as u64;

    match spec {
        SliceSpec::Count(count) => {
            let n = (*count).clamp(1, 128);
            let mut markers = Vec::with_capacity(n);
            for i in 0..n {
                let ratio = i as f64 / n as f64;
                let frame = (ratio * total_frames as f64).round() as u64;
                markers.push(SliceMarker {
                    index: i,
                    position_ratio: ratio,
                    time_seconds: frame as f64 / sr,
                    sample_frame: frame,
                });
            }
            markers
        }
        SliceSpec::Explicit(ratios) => {
            let mut sorted: Vec<f64> = ratios.iter().map(|&r| r.clamp(0.0, 1.0)).collect();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            sorted.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
            if sorted.first().copied().unwrap_or(1.0) > 1e-5 {
                sorted.insert(0, 0.0);
            }
            sorted
                .into_iter()
                .enumerate()
                .map(|(index, position_ratio)| {
                    let frame = (position_ratio * total_frames as f64).round() as u64;
                    SliceMarker {
                        index,
                        position_ratio,
                        time_seconds: frame as f64 / sr,
                        sample_frame: frame,
                    }
                })
                .collect()
        }
        SliceSpec::Transients { sensitivity } => {
            const MIN_TRANSIENT_START_GAP_SECS: f64 = 0.020;
            let min_first_onset_frame = (MIN_TRANSIENT_START_GAP_SECS * sr).round() as u64;
            let onsets = audio_engine::modules::warp::detect_transients_spectral_flux(
                pcm,
                sample_rate,
                *sensitivity,
            );
            let mut markers = Vec::with_capacity(onsets.len() + 1);
            markers.push(SliceMarker {
                index: 0,
                position_ratio: 0.0,
                time_seconds: 0.0,
                sample_frame: 0,
            });

            for onset in onsets {
                let frame = onset.sample_frame as u64;
                if frame < min_first_onset_frame || frame >= total_frames {
                    continue;
                }
                let ratio = frame as f64 / total_frames.max(1) as f64;
                let next_idx = markers.len();
                markers.push(SliceMarker {
                    index: next_idx,
                    position_ratio: ratio.clamp(0.0, 1.0),
                    time_seconds: onset.time_seconds as f64,
                    sample_frame: frame,
                });
            }
            markers
        }
    }
}

fn slice_markers_to_json_value(markers: &[SliceMarker]) -> serde_json::Value {
    serde_json::Value::Array(
        markers
            .iter()
            .map(|m| {
                let mut obj = serde_json::Map::with_capacity(4);
                obj.insert("index".to_string(), serde_json::Value::from(m.index));
                obj.insert(
                    "position_ratio".to_string(),
                    serde_json::Value::from(m.position_ratio),
                );
                obj.insert(
                    "time_seconds".to_string(),
                    serde_json::Value::from(m.time_seconds),
                );
                obj.insert(
                    "sample_frame".to_string(),
                    serde_json::Value::from(m.sample_frame),
                );
                serde_json::Value::Object(obj)
            })
            .collect(),
    )
}

impl Evaluator {
    /// Computes multi-resolution waveform peak pyramids for hardware-accelerated UI rendering.
    #[must_use]
    pub fn compute_audio_waveform(
        &self,
        pcm: &[f32],
        channels: u16,
        sample_rate: u32,
    ) -> MultiResolutionWaveform {
        MultiResolutionWaveform::from_pcm(pcm, channels, sample_rate)
    }

    /// Decodes a WAV byte buffer and computes multi-resolution waveform peak pyramids.
    ///
    /// # Errors
    ///
    /// Returns an error message if the WAV bytes are invalid, corrupted, or unsupported.
    pub fn decode_waveform_from_wav_bytes(
        &self,
        bytes: &[u8],
    ) -> Result<MultiResolutionWaveform, String> {
        MultiResolutionWaveform::from_wav_bytes(bytes)
    }

    /// Computes single-resolution min/max/RMS peak bins from mono or interleaved PCM floats.
    #[must_use]
    pub fn extract_waveform_peaks(&self, pcm: &[f32], num_bins: usize) -> Vec<WaveformPeakBin> {
        compute_waveform_peaks(pcm, num_bins)
    }

    /// Resamples a floating-point PCM audio buffer with band-limited linear interpolation.
    #[must_use]
    pub fn resample_pcm(&self, pcm: &[f32], playback_rate: f64) -> Vec<f32> {
        resample_linear(pcm, playback_rate)
    }

    /// Computes slice markers according to the provided slicing specification.
    #[must_use]
    pub fn generate_slice_markers(
        &self,
        pcm: &[f32],
        sample_rate: f32,
        spec: &SliceSpec,
    ) -> Vec<SliceMarker> {
        compute_slice_markers(pcm, sample_rate, spec)
    }

    /// Calculates time-stretching parameters based on song tempo vs clip tempo and warp mode.
    #[must_use]
    pub fn calculate_clip_time_stretch(
        &self,
        song_bpm: f64,
        clip_bpm: f64,
        clip_duration_beats: f64,
        warp_mode: &str,
    ) -> TimeStretchCalculation {
        calculate_time_stretch(song_bpm, clip_bpm, clip_duration_beats, warp_mode)
    }

    /// Evaluates the `Audio(...)` track constructor (`SPEC.md` §14.2).
    ///
    /// Syntax: `vox = Audio(warp: #complex).compress(ratio: 3).reverb(mix: 0.15)` or `vinyl = Audio()`
    pub(crate) fn eval_builtin_audio(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let node_id = format!("audio_{}", self.inline_counter);
        self.inline_counter += 1;

        let mut params = HashMap::new();
        params.insert(
            "type".to_string(),
            serde_json::Value::String("sample".to_string()),
        );

        let mut warp_mode = WarpMode::Beats;

        // 1. Positional argument: e.g. Audio(#complex), Audio("take.wav"), or Audio(resample(...))
        if let Some(first_arg) = args.first() {
            const RESAMPLE_NODE_PREFIX: &str = "resample_";
            let evaluated = self.eval_expression(first_arg, env);
            if let RuntimeValue::NodeRef(ref src_id) = evaluated {
                if let Some(src_cfg) = self.nodes.get(src_id) {
                    for (k, val_json) in &src_cfg.params {
                        if k != crate::types::constants::PARAM_TYPE {
                            params.insert(k.clone(), val_json.clone());
                        }
                    }
                } else {
                    params.insert(
                        crate::types::constants::PARAM_SAMPLE.to_string(),
                        serde_json::Value::String(src_id.clone()),
                    );
                }
                if src_id.starts_with(RESAMPLE_NODE_PREFIX) {
                    self.nodes.remove(src_id);
                    self.connections
                        .retain(|c| c.source_id != *src_id && c.target_id != *src_id);
                }
            } else {
                let str_val = evaluated.as_str();
                if is_audio_file_path(&str_val) {
                    let resolved = self.resolve_audio_clip_sample_path(&str_val, Some(env));
                    params.insert(
                        crate::types::constants::PARAM_SAMPLE.to_string(),
                        serde_json::Value::String(resolved),
                    );
                } else if !str_val.is_empty() {
                    warp_mode = WarpMode::parse(&str_val);
                }
            }
        }

        // 2. Named arguments: warp:, in:, gain:/vol:/volume:, and any Sampler kwargs (with inline modulation)
        if let Some(named) = named_args {
            let mut sorted_named: Vec<(&String, &Expression)> = named.iter().collect();
            sorted_named.sort_by_key(|(k, _)| k.as_str());
            for (k, v) in sorted_named {
                match k.as_str() {
                    "warp" => {
                        let eval_w = self.eval_expression(v, env);
                        warp_mode = WarpMode::parse(&eval_w.as_str());
                    }
                    "in" => {
                        let eval_in = self.eval_expression(v, env);
                        params.insert("in".to_string(), eval_in.to_json_val());
                    }
                    "warp_markers" | "markers" => {
                        let ev_wm = self.eval_expression(v, env);
                        let mk =
                            super::audio_clip_warp::parse_clip_warp_markers_value(&ev_wm, self.bpm);
                        let enc = super::audio_clip_warp::format_clip_warp_markers(&mk);
                        params.insert("warp_markers".to_string(), serde_json::Value::String(enc));
                    }
                    _ => {
                        let raw_val = self.eval_node_param_with_inline_modulation(
                            MODULE_SAMPLER,
                            &node_id,
                            k,
                            v,
                            env,
                        );
                        super::routing_graph::insert_normalized_node_param(
                            MODULE_SAMPLER,
                            k,
                            raw_val,
                            matches!(v, Expression::NoteLiteral { .. }),
                            &mut params,
                        );
                    }
                }
            }
        }

        params.insert(
            "warp".to_string(),
            serde_json::Value::String(warp_mode.as_str().to_string()),
        );
        params
            .entry("volume".to_string())
            .or_insert_with(|| serde_json::Value::from(1.0_f64));
        if !params.contains_key("release") && !params.contains_key("rel") {
            params.insert(
                "release".to_string(),
                serde_json::Value::from(AUDIO_TRACK_DECLICK_RELEASE_SECS),
            );
        }

        self.nodes.insert(
            node_id.clone(),
            AudioNodeConfig {
                id: node_id.clone(),
                module_type: MODULE_SAMPLER.to_string(),
                params,
            },
        );
        self.connect_audio_nodes(&node_id, NODE_OUT);

        RuntimeValue::NodeRef(node_id)
    }

    /// Evaluates playing an audio file clip directly on an Audio track or sampler voice.
    pub(crate) fn try_eval_audio_clip_play(
        &mut self,
        target_id: &str,
        str_val: &str,
        duration_beats: f64,
        velocity: f64,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> bool {
        const GAIN_RESTORE_TOL: f64 = 1.0e-6;
        if !is_audio_file_path(str_val) {
            return false;
        }

        let mut warp = None;
        let mut bpm = None;
        let mut pitch: Option<f64> = None;
        let mut reverse = false;
        let mut loop_len = None;
        let mut offset = None;
        let mut explicit_clip_gain = self.call_velocity_explicit.then_some(velocity);
        let mut fade_in_beats: Option<f64> = None;
        let mut fade_out_beats: Option<f64> = None;
        let mut fade_curve_tag: Option<String> = None;

        if let Some(named) = named_args {
            if let Some(w) = named.get("warp") {
                let eval_w = self.eval_expression(w, env);
                warp = Some(WarpMode::parse(&eval_w.as_str()).as_str().to_string());
            }
            if let Some(b) = named.get("bpm") {
                bpm = Some(self.eval_expression(b, env).as_f64());
            }
            if let Some(p) = named.get("pitch") {
                let eval_p = self.eval_expression(p, env);
                pitch = match eval_p {
                    RuntimeValue::Number(n) if n.is_finite() => Some(n),
                    other => parse_pitch_semitones(&other.as_str()),
                };
            }
            if let Some(r) = named.get("reverse") {
                reverse = self.eval_expression(r, env).as_bool();
            }
            if let Some(l) = named.get("loop") {
                loop_len = Some(self.eval_timing_expr_to_beats(l, env));
            }
            if let Some(off) = named.get("from").or_else(|| named.get("offset")) {
                offset = Some(self.eval_timing_expr_to_beats(off, env));
            }
            if let Some(g) = named
                .get("gain")
                .or_else(|| named.get("vol"))
                .or_else(|| named.get("volume"))
            {
                explicit_clip_gain = Some(
                    self.eval_param_value(MODULE_SAMPLER, "gain", g, env)
                        .as_f64(),
                );
            }
            if let Some(fi) = named.get("fade_in") {
                fade_in_beats = Some(self.eval_timing_expr_to_beats(fi, env));
            }
            if let Some(fo) = named.get("fade_out") {
                fade_out_beats = Some(self.eval_timing_expr_to_beats(fo, env));
            }
            if let Some(c) = named.get("curve") {
                fade_curve_tag = Some(self.eval_expression(c, env).as_str());
            }
        }
        let warp_markers_enc = named_args
            .and_then(|n| n.get("warp_markers").or_else(|| n.get("markers")))
            .map(|e| {
                let v = self.eval_expression(e, env);
                let mk = super::audio_clip_warp::parse_clip_warp_markers_value(
                    &v,
                    bpm.unwrap_or(self.bpm),
                );
                super::audio_clip_warp::format_clip_warp_markers(&mk)
            })
            .filter(|s| !s.is_empty());

        let resolved_sample = self.resolve_audio_clip_sample_path(str_val, Some(env));
        let root_id =
            super::routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let base_track_gain = self
            .nodes
            .get(&root_id)
            .and_then(|n| n.params.get("volume").or_else(|| n.params.get("gain")))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        if let Some(node) = self.nodes.get_mut(&root_id)
            && node.module_type == MODULE_SAMPLER
        {
            node.params
                .entry("sample".to_string())
                .or_insert_with(|| serde_json::Value::String(resolved_sample.clone()));
        }

        let gain = base_track_gain * explicit_clip_gain.unwrap_or(1.0);
        let mut params = HashMap::new();
        params.insert(
            "sample".to_string(),
            serde_json::Value::String(resolved_sample),
        );
        params.insert(
            "duration".to_string(),
            serde_json::Value::from(duration_beats),
        );
        params.insert(
            crate::types::constants::PARAM_DURATION_BEATS.to_string(),
            serde_json::Value::from(duration_beats),
        );
        params.insert("velocity".to_string(), serde_json::Value::from(1.0_f64));
        if let Some(clip_g) = explicit_clip_gain
            && fade_in_beats.is_none()
            && fade_out_beats.is_none()
        {
            params.insert("gain".to_string(), serde_json::Value::from(clip_g));
        }

        let warp_opt = warp.as_deref().or_else(|| {
            self.nodes
                .get(&root_id)
                .or_else(|| self.nodes.get(target_id))
                .and_then(|n| n.params.get("warp"))
                .and_then(|v| v.as_str())
        });
        let effective_warp = warp_opt.unwrap_or("#beats");
        params.insert(
            "warp".to_string(),
            serde_json::Value::String(effective_warp.to_string()),
        );

        let effective_bpm = bpm.or_else(|| {
            self.nodes
                .get(&root_id)
                .or_else(|| self.nodes.get(target_id))
                .and_then(|n| n.params.get("bpm").or_else(|| n.params.get("source_bpm")))
                .and_then(serde_json::Value::as_f64)
        });
        if let Some(b) = effective_bpm {
            params.insert("bpm".to_string(), serde_json::Value::from(b));
            let stretch = calculate_time_stretch(self.bpm, b, duration_beats, effective_warp);
            params.insert(
                "playback_rate".to_string(),
                serde_json::Value::from(stretch.playback_rate),
            );
            params.insert(
                "stretch_ratio".to_string(),
                serde_json::Value::from(stretch.stretch_ratio),
            );
            params.insert(
                "time_ratio".to_string(),
                serde_json::Value::from(stretch.stretch_ratio),
            );
        }

        if let Some(p) = pitch {
            params.insert("pitch".to_string(), serde_json::Value::from(p));
        }
        if reverse {
            params.insert("reverse".to_string(), serde_json::Value::Bool(true));
        }
        if let Some(l) = loop_len {
            params.insert("loop".to_string(), serde_json::Value::from(l));
        }
        if let Some(off) = offset {
            params.insert("offset".to_string(), serde_json::Value::from(off));
        }
        if let Some(wm) = warp_markers_enc {
            params.insert("warp_markers".to_string(), serde_json::Value::String(wm));
        }
        let (eff_fade_in, eff_fade_out) =
            clamp_overlapping_fades(duration_beats, fade_in_beats, fade_out_beats);
        let use_equal_power = is_equal_power_fade_curve(fade_curve_tag.as_deref(), false);
        let clip_end = self.current_loop_offset + duration_beats;
        let mut sched_fade =
            |dir: Option<EqualPowerFadeDirection>, from: f64, to: f64, dur: f64, at: f64| {
                if use_equal_power && let Some(d) = dir {
                    schedule_equal_power_gain_fade(
                        &root_id,
                        from.max(to),
                        dur,
                        at,
                        d,
                        &mut self.events,
                        &mut self.current_loop_duration,
                    );
                } else {
                    let curve = if dir.is_some() {
                        super::expressions::song_param_query::map_curve_tag(
                            fade_curve_tag.as_deref(),
                        )
                    } else {
                        crate::types::constants::CURVE_STEP
                    };
                    events_scheduling::schedule_automation(
                        &root_id,
                        "gain",
                        AutomationCurve {
                            from,
                            to,
                            duration_beats: dur,
                            curve,
                        },
                        at,
                        &mut self.events,
                        &mut self.current_loop_duration,
                    );
                }
            };
        if let Some(fi) = eff_fade_in {
            params.insert("fade_in".to_string(), serde_json::Value::from(fi));
            sched_fade(
                Some(EqualPowerFadeDirection::FadeIn),
                0.0,
                gain,
                fi,
                self.current_loop_offset,
            );
            if eff_fade_out.is_none() && (gain - base_track_gain).abs() > GAIN_RESTORE_TOL {
                sched_fade(None, base_track_gain, base_track_gain, 0.0, clip_end);
            }
        }
        if let Some(fo) = eff_fade_out {
            params.insert("fade_out".to_string(), serde_json::Value::from(fo));
            sched_fade(
                Some(EqualPowerFadeDirection::FadeOut),
                gain,
                0.0,
                fo,
                clip_end - fo,
            );
            sched_fade(None, base_track_gain, base_track_gain, 0.0, clip_end);
        }

        self.events.push(ScheduledEvent {
            time_in_beats: self.current_loop_offset,
            target_id: root_id,
            event_type: "note_on".to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        });
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);

        true
    }

    /// Configures sample slicing strategy on a sampler node (`SPEC.md` §14.1).
    pub fn configure_sample_slice(&mut self, target_id: &str, spec: SliceSpec) -> bool {
        let Some(node) = self.nodes.get_mut(target_id) else {
            return false;
        };
        match spec {
            SliceSpec::Count(count) => {
                let markers = compute_slice_markers(&[], 44100.0, &SliceSpec::Count(count));
                node.params.insert(
                    "clip_slice_mode".to_string(),
                    serde_json::Value::String("count".to_string()),
                );
                node.params
                    .insert("slice_count".to_string(), serde_json::Value::from(count));
                node.params
                    .insert("markers".to_string(), slice_markers_to_json_value(&markers));
            }
            SliceSpec::Transients { sensitivity } => {
                let markers =
                    compute_slice_markers(&[], 44100.0, &SliceSpec::Transients { sensitivity });
                node.params.insert(
                    "clip_slice_mode".to_string(),
                    serde_json::Value::String("transients".to_string()),
                );
                node.params.insert(
                    "clip_transient_sensitivity".to_string(),
                    serde_json::Value::from(sensitivity),
                );
                node.params
                    .insert("markers".to_string(), slice_markers_to_json_value(&markers));
            }
            SliceSpec::Explicit(ratios) => {
                let markers =
                    compute_slice_markers(&[], 44100.0, &SliceSpec::Explicit(ratios.clone()));
                node.params.insert(
                    "clip_slice_mode".to_string(),
                    serde_json::Value::String("explicit".to_string()),
                );
                node.params
                    .insert("clip_slice_ratios".to_string(), serde_json::json!(ratios));
                node.params
                    .insert("markers".to_string(), slice_markers_to_json_value(&markers));
                node.params.insert(
                    "slice_count".to_string(),
                    serde_json::Value::from(ratios.len()),
                );
            }
        }
        true
    }

    /// Resolves an `Audio(...)` clip sample path (`SPEC.md` §14.2), expanding `@pack` / `github:`
    /// URIs, preserving already-registered in-memory `sample_buffers` keys, and resolving
    /// workspace-relative paths against `<project_dir>` and `<project_dir>/audio/` when compiling
    /// from disk (`!self.source_dir_stack.is_empty()`), while preserving raw relative strings for
    /// in-memory `compile(src)` calls.
    #[must_use]
    pub(crate) fn resolve_audio_clip_sample_path(
        &self,
        raw_path: &str,
        env: Option<&Environment>,
    ) -> String {
        let trimmed = raw_path.trim();
        let fallback_env;
        let active_env = if let Some(e) = env {
            e
        } else {
            fallback_env = Environment::new();
            &fallback_env
        };
        if trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || trimmed.starts_with("user://")
            || trimmed.starts_with("tona://")
            || trimmed.starts_with("github:")
            || trimmed.starts_with('@')
        {
            return crate::asset_resolver::resolve_sample_uri(trimmed, active_env);
        }
        if self.sample_buffers.contains_key(trimmed) {
            return trimmed.to_string();
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        for dir in self.source_dir_stack.iter().rev() {
            let parent_dir = dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("tracks"))
                .then(|| dir.parent())
                .flatten();
            for base in [Some(dir.as_path()), parent_dir].into_iter().flatten() {
                match crate::asset_resolver::resolve_relative_sample_path(trimmed, Some(base)) {
                    Ok(found) => return found,
                    Err(searched) => tracing::trace!(
                        sample = trimmed,
                        searched_count = searched.len(),
                        "Audio clip sample not found in candidate directory"
                    ),
                }
            }
        }

        trimmed.to_string()
    }

    /// Derives natural duration in song beats for an `Audio()` clip when `dur:` is omitted.
    #[must_use]
    pub fn resolve_audio_clip_natural_beats(&self, query: &AudioClipDurationQuery<'_>) -> f64 {
        const SECONDS_PER_MINUTE: f64 = 60.0;
        const MIN_CLIP_BEATS: f64 = 0.0625;
        let resolved = self.resolve_audio_clip_sample_path(query.file_path, query.env);
        let Some(secs) = self
            .probe_sample_duration_secs(&resolved, query.file_path)
            .filter(|&d| d.is_finite() && d > 1.0e-5)
        else {
            tracing::debug!(
                track = query.track,
                sample = query.file_path,
                "Audio clip sample duration unavailable at compile time; falling back to 4 bars"
            );
            return 4.0 * query.bpb;
        };
        let song_bpm = if self.bpm > 1.0 { self.bpm } else { 120.0 };
        let root_id =
            super::routing_graph::find_root_generator(query.track, &self.nodes, &self.connections);
        let node_cfg = self
            .nodes
            .get(&root_id)
            .or_else(|| self.nodes.get(query.track));
        let warp_str = query
            .clip_warp
            .or_else(|| {
                node_cfg
                    .and_then(|n| n.params.get("warp"))
                    .and_then(serde_json::Value::as_str)
            })
            .unwrap_or("#beats");
        let eff_bpm = query.clip_bpm.or_else(|| {
            node_cfg
                .and_then(|n| n.params.get("bpm").or_else(|| n.params.get("source_bpm")))
                .and_then(serde_json::Value::as_f64)
        });
        let raw_beats = secs * (song_bpm / SECONDS_PER_MINUTE);
        let total_beats = match eff_bpm.filter(|&b| b > 1.0) {
            Some(cb) => calculate_time_stretch(song_bpm, cb, raw_beats, warp_str).effective_beats,
            None => raw_beats,
        };
        (total_beats - query.from_offset_beats.max(0.0)).max(MIN_CLIP_BEATS)
    }

    #[must_use]
    fn probe_sample_duration_secs(&self, resolved: &str, raw_path: &str) -> Option<f64> {
        let lookup_mem = |key: &str| {
            let trimmed = key.trim();
            self.sample_buffers.get(trimmed).or_else(|| {
                let lower = trimmed.to_ascii_lowercase();
                let base = lower.rsplit(['/', '\\']).next().unwrap_or(lower.as_str());
                self.sample_buffers.iter().find_map(|(k, v)| {
                    let kl = k.to_ascii_lowercase();
                    let kb = kl.rsplit(['/', '\\']).next().unwrap_or(kl.as_str());
                    (kl == lower || kb == base).then_some(v)
                })
            })
        };
        if let Some(buf) = lookup_mem(resolved).or_else(|| lookup_mem(raw_path)) {
            let frames = buf.data.len() / buf.channels.max(1);
            return Some((frames as f64) / f64::from(buf.sample_rate.max(1.0)));
        }
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        if let Some(candidate) = [resolved, raw_path].into_iter().find_map(|p| {
            let path = std::path::Path::new(p);
            if path.is_file() {
                Some(path.to_path_buf())
            } else {
                crate::runtime::resolve_sample_file_path(p)
            }
        }) && let Some(p_str) = candidate.to_str()
        {
            match crate::runtime::sampler_loader::open_audio_file_pcm(p_str) {
                Ok((sr, ch, data)) => {
                    let frames = data.len() / usize::from(ch.max(1));
                    return Some((frames as f64) / f64::from(sr.max(1)));
                }
                Err(err) => {
                    tracing::debug!(path = %p_str, error = %err, "Failed probing clip duration");
                }
            }
        }
        None
    }
}

/// Parameters for resolving natural beat duration of an `Audio()` clip when `dur:` is omitted.
#[derive(Debug, Clone, Copy)]
pub struct AudioClipDurationQuery<'a> {
    pub track: &'a str,
    pub file_path: &'a str,
    pub from_offset_beats: f64,
    pub clip_warp: Option<&'a str>,
    pub clip_bpm: Option<f64>,
    pub bpb: f64,
    pub env: Option<&'a Environment>,
}

/// Returns true if `s` is an audio file path or sample URI.
#[must_use]
pub fn is_audio_file_path(s: &str) -> bool {
    let base = s.rsplit(['/', '\\']).next().unwrap_or(s);
    if let Some((_, ext)) = base.rsplit_once('.')
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "wav" | "aiff" | "aif" | "mp3" | "ogg" | "flac"
        )
    {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    lower.starts_with('@')
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("user://")
        || lower.starts_with("tona://")
}
