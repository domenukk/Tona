//! Neural speech and `ferrisLM` vocal synthesis backends (in-process `flm-audio` `PocketTTS`
//! speech + `AudioSpeechDecoder` RVQ vocoder across desktop, mobile, and WebAssembly, plus
//! `flm-serve` pitch-conditioned singing via pluggable HTTP transport).

mod cache_dir;
mod nsf_singer;
mod rvq_dsp;
pub mod rvq_sung;
pub mod svs;

use alloc::{string::String, vec, vec::Vec};

pub use cache_dir::{configured_model_cache_dir, set_model_cache_dir};
pub use rvq_dsp::{try_render_notes_with_ferrislm_rvq, try_synthesize_ferrislm_rvq_vocal};
pub use rvq_sung::{
    AudioSpeechHttpTransport, ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL,
    active_neural_backend_cache_fingerprint, clear_audio_speech_http_transport,
    has_audio_speech_http_transport, install_audio_speech_http_transport, is_ferrislm_available,
    is_ferrislm_rvq_available, should_prefer_rvq_for_flm,
};
#[cfg(feature = "flm")]
pub use rvq_sung::{clear_registered_rvq_vocoder, register_rvq_vocoder_bytes};
pub use svs::{
    clear_registered_techsinger_svs, has_registered_techsinger_svs, is_techsinger_svs_available,
    phonemizer::{SyllablePhonemes, phonemize_syllable_sequence},
    register_techsinger_svs_bytes, resolve_local_techsinger_svs_model, svs_worker_spawn_count,
    vocoder_nsf::{resample_cubic_to_length, warp_svs_formants_48k},
};

use super::{SynthesizedVocal, VocalSynthConfig, VoicePreset};

const ENV_FLM_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";
pub(super) const ENV_FLM_MODEL_DIR: &str = "FLM_MODEL_DIR";
const ENV_FLM_DISABLE_EXTERNAL_TTS: &str = "FLM_DISABLE_EXTERNAL_TTS";
const ENV_XDG_CACHE_HOME: &str = "XDG_CACHE_HOME";
const ENV_LOCALAPPDATA: &str = "LOCALAPPDATA";
pub(super) const ENV_HOME: &str = "HOME";
const ENV_USERPROFILE: &str = "USERPROFILE";
pub(super) const TONBAND_CACHE_NAMESPACE: &str = "tona";
/// Canonical model discovery namespace order (`tona` first, with legacy fallback directories).
pub(super) const MODEL_CACHE_NAMESPACES: [&str; 3] = ["tona", "tonarack", "tonband"];
const VOICE_CACHE_SUBDIR: &str = "flm_voice_cache";
pub(super) const DOT_CACHE_DIR: &str = ".cache";
const FALLBACK_VOICE_CACHE_DIR: &str = "target/flm_voice_cache";
const POCKET_TTS_SAFETENSORS_FILE: &str = "tts_b6369a24.safetensors";
const POCKET_TTS_CACHE_FILE_PREFIX: &str = "flm_pocket_";
const POCKET_TTS_CACHE_TMP_INFIX: &str = ".tmp.";
pub(super) const GENERIC_SAFETENSORS_FILE: &str = "model.safetensors";
const VOICE_HASH_FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const VOICE_HASH_FNV_PRIME: u64 = 0x0100_0000_01b3;
const VOICE_HASH_FIELD_SEP: u8 = 0xff;
const VOICE_HASH_NONE_TAG: u8 = 0x00;
const VOICE_HASH_SOME_TAG: u8 = 0x01;

const SPEAKER_SOPRANO_LEAD: &str = "azelma";
const SPEAKER_LYRIC_HIGH: &str = "fantine";
const SPEAKER_LIGHT_BARITONE: &str = "marius";
const SPEAKER_RESONANT_BASS: &str = "javert";
const SPEAKER_VOCODER_CARRIER: &str = "jean";
const SPEAKER_ENSEMBLE_ALTO: &str = "eponine";

/// Maps each [`VoicePreset`] to its empirically benchmarked `PocketTTS` speaker
/// embedding (`azelma` = highest soprano F0 `220.1 Hz` / `p90 = 252.3 Hz`,
/// `fantine` = `193.4 Hz` lyric, `eponine` = `154.4 Hz` airy alto,
/// `marius` = `140.8 Hz` baritone, `javert` = resonant bass-baritone,
/// `jean` = `100.0 Hz` low-variance vocoder carrier).
#[must_use]
pub(super) fn resolve_user_home_os() -> Option<std::ffi::OsString> {
    if let Some(home) = std::env::var_os(ENV_HOME)
        && !home.is_empty()
    {
        return Some(home);
    }
    if let Some(profile) = std::env::var_os(ENV_USERPROFILE)
        && !profile.is_empty()
    {
        return Some(profile);
    }
    None
}

#[must_use]
pub(super) fn resolve_cache_home_os() -> Option<std::ffi::OsString> {
    if let Some(xdg) = std::env::var_os(ENV_XDG_CACHE_HOME)
        && !xdg.is_empty()
    {
        return Some(xdg);
    }
    if let Some(local_app_data) = std::env::var_os(ENV_LOCALAPPDATA)
        && !local_app_data.is_empty()
    {
        return Some(local_app_data);
    }
    None
}

#[must_use]
pub(super) const fn flm_speaker_for_preset(voice: VoicePreset) -> &'static str {
    match voice {
        VoicePreset::Nova | VoicePreset::Shimmer => SPEAKER_SOPRANO_LEAD,
        VoicePreset::Echo => SPEAKER_LYRIC_HIGH,
        VoicePreset::Fable => SPEAKER_LIGHT_BARITONE,
        VoicePreset::Onyx => SPEAKER_RESONANT_BASS,
        VoicePreset::Robot => SPEAKER_VOCODER_CARRIER,
        VoicePreset::Choir => SPEAKER_ENSEMBLE_ALTO,
    }
}

#[must_use]
pub(super) fn is_external_tts_disabled() -> bool {
    match std::env::var(ENV_FLM_DISABLE_EXTERNAL_TTS) {
        Ok(disabled) => {
            let t = disabled.trim();
            !t.is_empty() && t != "0" && !t.eq_ignore_ascii_case("false")
        }
        Err(std::env::VarError::NotPresent) => false,
        Err(err) => {
            crate::logging::debug!("FLM_DISABLE_EXTERNAL_TTS invalid UTF-8: {err}");
            false
        }
    }
}

fn resolve_voice_cache_dir_from(
    explicit_dir: Option<&str>,
    xdg_cache_home: Option<&std::ffi::OsStr>,
    home_dir: Option<&std::ffi::OsStr>,
) -> std::path::PathBuf {
    if let Some(dir) = explicit_dir
        && !dir.trim().is_empty()
    {
        return std::path::PathBuf::from(dir);
    }
    if let Some(xdg) = xdg_cache_home
        && !xdg.is_empty()
    {
        return std::path::PathBuf::from(xdg)
            .join(TONBAND_CACHE_NAMESPACE)
            .join(VOICE_CACHE_SUBDIR);
    }
    if let Some(home) = home_dir
        && !home.is_empty()
    {
        return std::path::PathBuf::from(home)
            .join(DOT_CACHE_DIR)
            .join(TONBAND_CACHE_NAMESPACE)
            .join(VOICE_CACHE_SUBDIR);
    }
    std::path::PathBuf::from(FALLBACK_VOICE_CACHE_DIR)
}

/// Resolves the vocal model cache directory (`FLM_VOICE_CACHE_DIR`,
/// `XDG_CACHE_HOME/tona/flm_voice_cache`, `HOME/.cache/tona/flm_voice_cache`,
/// or `target/flm_voice_cache`).
#[must_use]
pub(super) fn resolve_voice_cache_dir() -> std::path::PathBuf {
    let xdg = resolve_cache_home_os();
    let home = resolve_user_home_os();
    match std::env::var(ENV_FLM_VOICE_CACHE_DIR) {
        Ok(dir) => resolve_voice_cache_dir_from(Some(&dir), xdg.as_deref(), home.as_deref()),
        Err(std::env::VarError::NotPresent) => {
            resolve_voice_cache_dir_from(None, xdg.as_deref(), home.as_deref())
        }
        Err(err) => {
            let fallback = resolve_voice_cache_dir_from(None, xdg.as_deref(), home.as_deref());
            crate::logging::debug!(
                "FLM_VOICE_CACHE_DIR invalid UTF-8 ({err}); using {}",
                fallback.display()
            );
            fallback
        }
    }
}

#[inline]
fn mix_voice_hash_raw(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(VOICE_HASH_FNV_PRIME);
    }
}

#[inline]
fn mix_voice_hash_framed(hash: &mut u64, bytes: &[u8]) {
    mix_voice_hash_raw(hash, &[VOICE_HASH_FIELD_SEP]);
    mix_voice_hash_raw(hash, &(bytes.len() as u64).to_le_bytes());
    mix_voice_hash_raw(hash, bytes);
}

#[must_use]
fn compute_voice_cache_hash_with_checkpoint(
    config: &VocalSynthConfig,
    model_tag: &str,
    checkpoint_path: Option<&std::path::Path>,
) -> u64 {
    let mut hash = VOICE_HASH_FNV_OFFSET;
    mix_voice_hash_framed(&mut hash, model_tag.as_bytes());
    mix_voice_hash_framed(&mut hash, config.text.trim().as_bytes());
    mix_voice_hash_framed(&mut hash, config.voice.as_str().as_bytes());
    mix_voice_hash_raw(&mut hash, &[VOICE_HASH_FIELD_SEP, config.base_midi]);
    mix_voice_hash_raw(&mut hash, &[VOICE_HASH_FIELD_SEP]);
    if let Some(pt_path) = checkpoint_path {
        mix_voice_hash_raw(&mut hash, &[VOICE_HASH_SOME_TAG]);
        mix_voice_hash_framed(&mut hash, pt_path.as_os_str().as_encoded_bytes());
        if let Some((len, mtime)) = rvq_sung::stat_file_stamp_u64(pt_path) {
            mix_voice_hash_raw(&mut hash, &[VOICE_HASH_SOME_TAG]);
            mix_voice_hash_raw(&mut hash, &len.to_le_bytes());
            mix_voice_hash_raw(&mut hash, &mtime.to_le_bytes());
        } else {
            mix_voice_hash_raw(&mut hash, &[VOICE_HASH_NONE_TAG]);
        }
    } else {
        mix_voice_hash_raw(&mut hash, &[VOICE_HASH_NONE_TAG]);
    }
    hash
}

/// Returns the canonical `flm_pocket_<hash>.wav` cache filename for `(voice, text, base_midi)`
/// under the active environment and local `PocketTTS` checkpoint state.
#[must_use]
pub fn pocket_tts_cache_wav_filename(voice: VoicePreset, text: &str, base_midi: u8) -> String {
    let flm_voice = flm_speaker_for_preset(voice);
    let cache_tag = alloc::format!("flm_pocket_v3_{flm_voice}");
    let checkpoint = if is_external_tts_disabled() {
        None
    } else {
        resolve_local_pocket_tts_model()
    };
    let probe = VocalSynthConfig {
        voice,
        text: String::from(text),
        base_midi,
        ..VocalSynthConfig::default()
    };
    let hash = compute_voice_cache_hash_with_checkpoint(&probe, &cache_tag, checkpoint.as_deref());
    alloc::format!("{POCKET_TTS_CACHE_FILE_PREFIX}{hash:016x}.wav")
}

/// Computes a length-framed 64-bit FNV-1a hash over `(model_tag, text.trim(), voice, base_midi)`
/// and the active `PocketTTS` checkpoint `(path, len, mtime)` stamp.
#[cfg(test)]
#[must_use]
pub(super) fn compute_voice_cache_hash(config: &VocalSynthConfig, model_tag: &str) -> u64 {
    let checkpoint = if is_external_tts_disabled() {
        None
    } else {
        resolve_local_pocket_tts_model()
    };
    compute_voice_cache_hash_with_checkpoint(config, model_tag, checkpoint.as_deref())
}

/// Detects `count` syllable slice bounds `(start_0_to_1, end_0_to_1)` from local RMS energy minima
/// between spoken words/syllables in `pcm`.
#[must_use]
pub(super) fn detect_syllable_slices_from_energy(
    pcm: &[f32],
    sample_rate: f32,
    count: usize,
) -> Vec<(f32, f32)> {
    let count = count.max(1);
    let n = pcm.len();
    if count == 1 || n < count * 256 {
        return (0..count)
            .map(|i| (i as f32 / count as f32, (i + 1) as f32 / count as f32))
            .collect();
    }
    let win = ((0.012 * sample_rate) as usize).clamp(64, 1024);
    let mut bounds = Vec::with_capacity(count + 1);
    bounds.push(0usize);
    for k in 1..count {
        let nominal = (k * n) / count;
        let search_radius = (n / (count * 3)).max(win);
        let lo = nominal
            .saturating_sub(search_radius)
            .max(bounds[k - 1] + win);
        let hi = (nominal + search_radius).min(n.saturating_sub(win));
        let mut best_pos = nominal.clamp(lo, hi.max(lo));
        let mut min_energy = f32::MAX;
        for pos in (lo..=hi.max(lo)).step_by((win / 4).max(1)) {
            let end = (pos + win).min(n);
            let energy: f32 = pcm[pos..end].iter().map(|&s| s * s).sum();
            if energy < min_energy {
                min_energy = energy;
                best_pos = pos + (end - pos) / 2;
            }
        }
        bounds.push(best_pos);
    }
    bounds.push(n);
    (0..count)
        .map(|i| (bounds[i] as f32 / n as f32, bounds[i + 1] as f32 / n as f32))
        .collect()
}

/// Resamples mono `pcm` from `src_sr` to `dst_sr`, trims leading/trailing silence, and
/// monotonizes its voiced pitch contour onto the speaker's natural reference pitch (or
/// `config.base_midi`) using voiced-gated TD-PSOLA with zero synthetic oscillator pollution.
#[must_use]
pub(super) fn process_and_pitch_lock_neural_pcm(
    raw_pcm: &[f32],
    src_sr: f32,
    config: &VocalSynthConfig,
    syllables: &[String],
    preserve_natural_register: bool,
) -> Option<SynthesizedVocal> {
    if raw_pcm.is_empty() {
        return None;
    }
    let dst_sr = config.sample_rate.max(8_000.0);
    let first_active = raw_pcm.iter().take_while(|&&s| s.abs() <= 0.008).count();
    let last_active = raw_pcm
        .iter()
        .rposition(|&s| s.abs() > 0.008)
        .unwrap_or_else(|| raw_pcm.len().saturating_sub(1));
    let trimmed = if first_active < last_active {
        &raw_pcm[first_active..=last_active]
    } else {
        raw_pcm
    };

    let ratio = f64::from(src_sr) / f64::from(dst_sr);
    let out_len = ((trimmed.len() as f64) / ratio).round() as usize;
    if out_len < 256 {
        return None;
    }
    let mut resampled = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) * ratio;
        let idx = src_pos as usize;
        let frac = (src_pos - idx as f64) as f32;
        let s0 = trimmed.get(idx).copied().unwrap_or(0.0);
        let s1 = trimmed.get(idx + 1).copied().unwrap_or(s0);
        resampled.push(s0 + frac * (s1 - s0));
    }

    let flatten_strength = if preserve_natural_register
        && !matches!(config.voice, VoicePreset::Robot | VoicePreset::Choir)
    {
        0.0_f32
    } else {
        1.0_f32
    };
    let (monotonized, effective_base_midi) = monotonize_speech_to_musical_pitch(
        &resampled,
        dst_sr,
        config.base_midi,
        preserve_natural_register,
        flatten_strength,
    );

    let formant_warped = if config.formant_shift_semitones.abs() > 0.05 {
        warp_neural_formants_psola(
            &monotonized,
            dst_sr,
            effective_base_midi,
            config.formant_shift_semitones,
        )
    } else {
        monotonized
    };

    let de_ess_hz = if config.formant_shift_semitones > 0.5 {
        9500.0
    } else {
        6500.0
    };
    let de_ess_alpha = 1.0 - libm::expf(-core::f32::consts::TAU * de_ess_hz / dst_sr);
    let mut de_ess_state = 0.0f32;
    let mut smoothed_pcm = Vec::with_capacity(formant_warped.len());
    for s in formant_warped {
        de_ess_state += de_ess_alpha * (s - de_ess_state);
        smoothed_pcm.push(de_ess_state);
    }
    let peak = smoothed_pcm.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    let scale = if peak > 1e-4 { 0.78 / peak } else { 1.0 };
    let out_pcm: Vec<f32> = smoothed_pcm
        .into_iter()
        .map(|s| (s * scale).clamp(-0.95, 0.95))
        .collect();

    let slices = detect_syllable_slices_from_energy(&out_pcm, dst_sr, syllables.len().max(1));
    Some(SynthesizedVocal {
        pcm: out_pcm,
        sample_rate: dst_sr,
        channels: 1,
        base_midi: effective_base_midi,
        slices,
        syllables: syllables.to_vec(),
    })
}

/// Pitch-synchronous Hann-windowed grain formant shifter (`2^(shift_semitones / 12)`),
/// preserving exact phrase sample length and fundamental frequency `base_midi`.
fn warp_neural_formants_psola(
    pcm: &[f32],
    sample_rate: f32,
    base_midi: u8,
    shift_semitones: f32,
) -> Vec<f32> {
    let n = pcm.len();
    if n < 256 || shift_semitones.abs() <= 0.05 {
        return pcm.to_vec();
    }
    let ratio = crate::fast_math::semitone_ratio(shift_semitones.clamp(-12.0, 12.0));
    let f0 = (crate::theory::midi_to_freq(f64::from(base_midi)) as f32).clamp(80.0, 400.0);
    let period = (sample_rate / f0).clamp(64.0, 1024.0);
    let win_samples = ((2.0 * period) as usize).clamp(128, 2048);
    let half_win = 0.5 * (win_samples as f32);
    let last_idx = n - 1;

    let mut out = vec![0.0_f32; n];
    let mut norm = vec![0.0_f32; n];
    let frame_count = libm::ceilf((n as f32) / period) as usize;
    for frame_idx in 0..frame_count {
        let center = (frame_idx as f32) * period;
        let dst_start_signed = (center - half_win) as isize;
        for k in 0..win_samples {
            let dst_signed = dst_start_signed + k as isize;
            if dst_signed < 0 || dst_signed >= n as isize {
                continue;
            }
            let offset = (k as f32) - half_win;
            let src_pos = center + offset * ratio;
            if src_pos < 0.0 || src_pos > last_idx as f32 {
                continue;
            }
            let idx = (src_pos as usize).min(last_idx);
            let frac = src_pos - idx as f32;
            let s0 = pcm[idx];
            let s1 = pcm[(idx + 1).min(last_idx)];
            let val = s0 + frac * (s1 - s0);
            let w = 0.5
                * (1.0 - libm::cosf(core::f32::consts::TAU * (k as f32) / (win_samples as f32)));
            let dst_idx = dst_signed as usize;
            out[dst_idx] += val * w;
            norm[dst_idx] += w;
        }
    }
    for i in 0..n {
        if norm[i] > 1e-4 {
            out[i] /= norm[i];
        } else {
            out[i] = pcm[i];
        }
    }
    out
}

/// Flattens the natural spoken pitch contour $`f_0(t)`$ of a neural recording onto a steady
/// musical reference note using voiced-confidence-gated TD-PSOLA.
fn monotonize_speech_to_musical_pitch(
    pcm: &[f32],
    sample_rate: f32,
    requested_base_midi: u8,
    preserve_natural_register: bool,
    flatten_strength: f32,
) -> (Vec<f32>, u8) {
    let n = pcm.len();
    if n < 1024 {
        return (pcm.to_vec(), requested_base_midi);
    }
    let win = ((0.032 * sample_rate) as usize).clamp(512, 2048);
    let hop = ((0.004 * sample_rate) as usize).clamp(64, 512);
    let min_tau = ((sample_rate / 400.0) as usize).max(2);
    let max_tau = ((sample_rate / 80.0) as usize).min(win / 2);

    let mut voiced_f0s = Vec::new();
    let mut d = vec![0.0f32; max_tau + 2];
    let mut cmnd = vec![1.0f32; max_tau + 2];
    for start in (0..n.saturating_sub(win)).step_by(hop * 2) {
        let seg = &pcm[start..start + win];
        let rms = (seg.iter().map(|&s| s * s).sum::<f32>() / win as f32).sqrt();
        if rms < 0.016 {
            continue;
        }
        if let Some(f0) =
            estimate_frame_yin_f0(seg, sample_rate, min_tau, max_tau, &mut d, &mut cmnd)
        {
            voiced_f0s.push(f0);
        }
    }

    let requested_f0 = crate::theory::midi_to_freq(f64::from(requested_base_midi)) as f32;
    let speaker_median_f0 = if voiced_f0s.is_empty() {
        requested_f0
    } else {
        voiced_f0s.sort_by(f32::total_cmp);
        voiced_f0s[voiced_f0s.len() / 2]
    };

    let effective_base_midi = if preserve_natural_register && speaker_median_f0 > 65.0 {
        let speaker_midi = 69.0 + 12.0 * libm::log2f(speaker_median_f0 / 440.0);
        let req_pc = i32::from(requested_base_midi % 12);
        let base_oct = libm::floorf(speaker_midi / 12.0) as i32;
        let mut best_m = requested_base_midi;
        let mut best_dist = f32::MAX;
        for oct_off in -1..=1 {
            let cand = ((base_oct + oct_off) * 12 + req_pc).clamp(36, 84);
            let dist = (cand as f32 - speaker_midi).abs();
            if dist < best_dist {
                best_dist = dist;
                best_m = cand as u8;
            }
        }
        best_m
    } else {
        requested_base_midi
    };
    let target_f0 = crate::theory::midi_to_freq(f64::from(effective_base_midi)) as f32;
    if flatten_strength <= 1e-4 {
        return (pcm.to_vec(), effective_base_midi);
    }

    let mut current_f0 = speaker_median_f0;
    let mut f0_hist = [speaker_median_f0; 3];
    let mut f0_hist_idx = 0usize;
    let mut voiced_flag = 0.0f32;
    let mut smooth_voiced = 0.0f32;
    let mut smooth_ratio = 1.0f32;
    let mut phase = 0.0f32;
    let base_period = (sample_rate / speaker_median_f0.clamp(80.0, 400.0)).clamp(64.0, 600.0);
    let window_samples = 2.0 * base_period;
    let mut out = vec![0.0f32; n];

    for i in 0..n {
        if i % hop == 0 && i + win <= n {
            let seg = &pcm[i..i + win];
            let rms = (seg.iter().map(|&s| s * s).sum::<f32>() / win as f32).sqrt();
            voiced_flag = 0.0;
            if rms > 0.016
                && let Some(f0) =
                    estimate_frame_yin_f0(seg, sample_rate, min_tau, max_tau, &mut d, &mut cmnd)
            {
                let st_from_med = 12.0 * libm::log2f(f0 / speaker_median_f0).abs();
                if st_from_med < 6.0 {
                    f0_hist[f0_hist_idx % 3] = f0;
                    f0_hist_idx += 1;
                    let mut sorted = f0_hist;
                    sorted.sort_by(f32::total_cmp);
                    let med_f0 = sorted[1];
                    current_f0 = 0.93 * current_f0 + 0.07 * med_f0;
                    voiced_flag = 1.0;
                }
            }
        }
        smooth_voiced = 0.996 * smooth_voiced + 0.004 * voiced_flag;
        let raw_ratio = (target_f0 / current_f0).clamp(0.84, 1.19);
        let eff_ratio = 1.0 + smooth_voiced * flatten_strength * (raw_ratio - 1.0);
        smooth_ratio = 0.998 * smooth_ratio + 0.002 * eff_ratio;

        let phase_inc = (1.0 - smooth_ratio) / window_samples;
        phase = (phase + phase_inc).rem_euclid(1.0);
        let phase_2 = (phase + 0.5).rem_euclid(1.0);

        let d1 = phase * window_samples;
        let d2 = phase_2 * window_samples;
        let w1 = 0.5 * (1.0 - libm::cosf(phase * core::f32::consts::TAU));
        let w2 = f32::midpoint(1.0, libm::cosf(phase * core::f32::consts::TAU));

        let sample_at = |delay: f32| -> f32 {
            let pos = (i as f32 - delay).clamp(0.0, (n - 1) as f32);
            let idx = pos as usize;
            let frac = pos - idx as f32;
            let s0 = pcm[idx];
            let s1 = pcm[(idx + 1).min(n - 1)];
            s0 + frac * (s1 - s0)
        };
        out[i] = sample_at(d1) * w1 + sample_at(d2) * w2;
    }
    (out, effective_base_midi)
}

pub(super) fn estimate_frame_yin_f0(
    seg: &[f32],
    sample_rate: f32,
    min_tau: usize,
    max_tau: usize,
    d: &mut [f32],
    cmnd: &mut [f32],
) -> Option<f32> {
    let n = seg.len() / 2;
    crate::pitch_detection::compute_yin_difference_into(seg, n, max_tau, d);
    let mut running = 0.0f32;
    cmnd[0] = 1.0;
    for tau in 1..=max_tau {
        running += d[tau];
        cmnd[tau] = if running > 1e-9 {
            d[tau] * (tau as f32) / running
        } else {
            1.0
        };
    }
    for tau in min_tau..max_tau {
        if cmnd[tau] < 0.22 && cmnd[tau] <= cmnd[tau - 1] && cmnd[tau] <= cmnd[tau + 1] {
            let s0 = cmnd[tau - 1];
            let s1 = cmnd[tau];
            let s2 = cmnd[tau + 1];
            let denom = s0 + s2 - 2.0 * s1;
            let better = if denom.abs() > 1e-9 {
                tau as f32 + (s0 - s2) / (2.0 * denom)
            } else {
                tau as f32
            };
            return Some(sample_rate / better.max(1.0));
        }
    }
    None
}

#[cfg(all(feature = "flm-gpu-wgpu", not(target_arch = "wasm32")))]
fn try_attach_default_wgpu(model: &flm_audio::pocket_tts::PocketTtsModel) {
    if let Err(err) = model.attach_default_wgpu_device() {
        crate::logging::warn!(
            "PocketTTS default wgpu GPU attach failed; using CPU SIMD fallback: {err}"
        );
    }
}

/// Initializes the default cross-platform `wgpu` compute device (Vulkan, Metal, or DX12) and
/// attaches persistent GPU-resident `SEANet` weights to any registered or cached `PocketTTS`
/// model.
///
/// # Errors
/// Returns an error string if no compatible `wgpu` adapter is available or weight upload fails.
#[cfg(all(feature = "flm-gpu-wgpu", not(target_arch = "wasm32")))]
pub fn enable_pocket_tts_default_wgpu() -> Result<(), String> {
    let device = flm_audio::create_default_wgpu_device().map_err(|err| {
        alloc::format!("Failed creating default wgpu device for PocketTTS: {err}")
    })?;
    if let Some(global) = flm_audio::pocket_tts::PocketTtsModel::global_registered() {
        global
            .attach_gpu_device(alloc::sync::Arc::clone(&device))
            .map_err(|err| {
                alloc::format!("Failed attaching wgpu device to global PocketTTS: {err}")
            })?;
    }
    if let Some(cache) = CACHED_POCKET_TTS.get() {
        match cache.lock() {
            Ok(guard) => {
                if let Some((_, ref cached_model)) = *guard {
                    cached_model.attach_gpu_device(device).map_err(|err| {
                        alloc::format!("Failed attaching wgpu device to cached PocketTTS: {err}")
                    })?;
                }
            }
            Err(err) => {
                crate::logging::warn!("PocketTTS cache mutex poisoned during GPU attach: {err}");
            }
        }
    }
    Ok(())
}

/// Registers an in-memory `PocketTTS` model from raw bytes (desktop, mobile, and WebAssembly/OPFS)
/// as the process-wide default offline speech synthesizer with zero subprocess or filesystem I/O.
///
/// # Errors
/// Returns an error string if the safetensors weights, tokenizer JSON, or voice embeddings are
/// malformed or empty.
#[cfg(feature = "flm")]
pub fn register_pocket_tts_model_bytes(
    weights_safetensors: &[u8],
    tokenizer_json: &[u8],
    voice_embeddings: &[(&str, &[u8])],
) -> Result<(), String> {
    let model = flm_audio::pocket_tts::PocketTtsModel::load_from_bytes(
        weights_safetensors,
        tokenizer_json,
        voice_embeddings,
    )
    .map_err(|err| alloc::format!("Failed loading in-memory PocketTTS model: {err}"))?;
    #[cfg(all(feature = "flm-gpu-wgpu", not(target_arch = "wasm32")))]
    try_attach_default_wgpu(&model);
    flm_audio::pocket_tts::PocketTtsModel::register_global(alloc::sync::Arc::new(model));
    Ok(())
}

#[cfg(feature = "flm")]
#[must_use]
pub fn has_registered_pocket_tts() -> bool {
    flm_audio::pocket_tts::PocketTtsModel::global_registered().is_some()
}

#[cfg(not(feature = "flm"))]
#[must_use]
pub const fn has_registered_pocket_tts() -> bool {
    false
}

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
type CachedPocketTtsEntry = (
    std::path::PathBuf,
    alloc::sync::Arc<flm_audio::pocket_tts::PocketTtsModel>,
);

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
static CACHED_POCKET_TTS: std::sync::OnceLock<std::sync::Mutex<Option<CachedPocketTtsEntry>>> =
    std::sync::OnceLock::new();

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
fn load_or_get_cached_pocket_tts(
    checkpoint_path: &std::path::Path,
) -> Option<alloc::sync::Arc<flm_audio::pocket_tts::PocketTtsModel>> {
    let model_dir = if checkpoint_path.is_dir() {
        checkpoint_path
    } else {
        checkpoint_path.parent()?
    };
    let cache = CACHED_POCKET_TTS.get_or_init(|| std::sync::Mutex::new(None));
    match cache.lock() {
        Ok(guard) => {
            if let Some((ref cached_dir, ref model)) = *guard
                && cached_dir == model_dir
            {
                return Some(alloc::sync::Arc::clone(model));
            }
        }
        Err(err) => {
            crate::logging::debug!("PocketTTS cache mutex poisoned on read: {err}");
        }
    }
    let loaded = match flm_audio::pocket_tts::PocketTtsModel::load_from_dir(model_dir) {
        Ok(model) => {
            #[cfg(feature = "flm-gpu-wgpu")]
            try_attach_default_wgpu(&model);
            alloc::sync::Arc::new(model)
        }
        Err(err) => {
            crate::logging::debug!(
                "In-process PocketTtsModel::load_from_dir failed for {}: {err}",
                model_dir.display()
            );
            return None;
        }
    };
    match cache.lock() {
        Ok(mut guard) => {
            *guard = Some((model_dir.to_path_buf(), alloc::sync::Arc::clone(&loaded)));
        }
        Err(err) => {
            crate::logging::debug!("PocketTTS cache mutex poisoned on write: {err}");
        }
    }
    Some(loaded)
}

fn find_pocket_tts_in_base(base: &std::path::Path) -> Option<std::path::PathBuf> {
    if base.is_file() {
        return rvq_sung::is_pocket_tts_safetensors(base).then(|| base.to_path_buf());
    }
    for sub in [
        POCKET_TTS_SAFETENSORS_FILE,
        GENERIC_SAFETENSORS_FILE,
        "pocket-tts/tts_b6369a24.safetensors",
        "pocket-tts/model.safetensors",
        "models/pocket-tts/tts_b6369a24.safetensors",
        "models/pocket-tts/model.safetensors",
    ] {
        let p = base.join(sub);
        if p.is_file() && rvq_sung::is_pocket_tts_safetensors(&p) {
            return Some(p);
        }
    }
    None
}

/// Discovers the local offline `PocketTTS` safetensors checkpoint (`tts_b6369a24.safetensors`).
#[must_use]
pub fn resolve_local_pocket_tts_model() -> Option<std::path::PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    match std::env::var(ENV_FLM_VOICE_MODEL) {
        Ok(voice_model) => {
            let trimmed = voice_model.trim();
            if rvq_sung::looks_like_filesystem_path(trimmed) {
                return find_pocket_tts_in_base(std::path::Path::new(trimmed));
            }
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(err) => {
            crate::logging::debug!("FLM_VOICE_MODEL invalid UTF-8: {err}");
            return None;
        }
    }
    match std::env::var(ENV_FLM_MODEL_DIR) {
        Ok(model_dir) => {
            let trimmed = model_dir.trim();
            if trimmed.is_empty() {
                return None;
            }
            return find_pocket_tts_in_base(std::path::Path::new(trimmed));
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(err) => {
            crate::logging::debug!("FLM_MODEL_DIR invalid UTF-8: {err}");
            return None;
        }
    }
    if let Some(dir) = configured_model_cache_dir()
        && let Some(found) = find_pocket_tts_in_base(&dir)
    {
        return Some(found);
    }
    if let Some(cache_root) = resolve_cache_home_os() {
        for ns in MODEL_CACHE_NAMESPACES {
            let p = std::path::PathBuf::from(&cache_root)
                .join(ns)
                .join("models")
                .join("pocket-tts")
                .join(POCKET_TTS_SAFETENSORS_FILE);
            if p.is_file() && rvq_sung::is_pocket_tts_safetensors(&p) {
                return Some(p);
            }
        }
    }
    if let Some(home) = resolve_user_home_os() {
        for ns in MODEL_CACHE_NAMESPACES {
            let p = std::path::PathBuf::from(&home)
                .join(DOT_CACHE_DIR)
                .join(ns)
                .join("models")
                .join("pocket-tts")
                .join(POCKET_TTS_SAFETENSORS_FILE);
            if p.is_file() && rvq_sung::is_pocket_tts_safetensors(&p) {
                return Some(p);
            }
        }
    }
    None
}

#[must_use]
fn is_cached_pocket_tts_wav_path(path: &std::path::Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    file_name.starts_with(POCKET_TTS_CACHE_FILE_PREFIX)
        && !file_name.contains(POCKET_TTS_CACHE_TMP_INFIX)
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
}

/// Returns `true` when offline `ferrisLM` `PocketTTS` speech synthesis is available.
///
/// Checks registered in-memory bytes (all platforms including `wasm32`), local
/// `tts_b6369a24.safetensors` weights on native builds with the `flm` feature, and pre-rendered
/// WAV cache entries in `$FLM_VOICE_CACHE_DIR`.
#[must_use]
pub fn is_ferrislm_pocket_tts_available() -> bool {
    if is_external_tts_disabled() {
        return false;
    }
    if has_registered_pocket_tts() {
        return true;
    }
    if cfg!(target_arch = "wasm32") {
        return false;
    }
    let has_custom_path = match std::env::var(ENV_FLM_VOICE_MODEL) {
        Ok(v) => rvq_sung::looks_like_filesystem_path(v.trim()),
        Err(std::env::VarError::NotPresent) => false,
        Err(err) => {
            crate::logging::debug!("FLM_VOICE_MODEL invalid UTF-8: {err}");
            true
        }
    };
    let has_custom_model_dir = match std::env::var(ENV_FLM_MODEL_DIR) {
        Ok(_) => true,
        Err(std::env::VarError::NotPresent) => false,
        Err(err) => {
            crate::logging::debug!("FLM_MODEL_DIR invalid UTF-8: {err}");
            true
        }
    };
    if (has_custom_path || has_custom_model_dir) && resolve_local_pocket_tts_model().is_none() {
        return false;
    }
    #[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
    if resolve_local_pocket_tts_model().is_some() {
        return true;
    }
    let cache_dir = resolve_voice_cache_dir();
    match std::fs::read_dir(&cache_dir) {
        Ok(entries) => {
            for entry_res in entries {
                match entry_res {
                    Ok(entry) => {
                        let path = entry.path();
                        if path.is_file() && is_cached_pocket_tts_wav_path(&path) {
                            return true;
                        }
                    }
                    Err(err) => {
                        crate::logging::debug!("Failed to read cache dir entry: {err}");
                    }
                }
            }
        }
        Err(err) => {
            crate::logging::debug!(
                "Voice cache dir {} not readable: {err}",
                cache_dir.display()
            );
        }
    }
    false
}

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
fn cleanup_temp_pocket_wav(tmp_path: &std::path::Path) {
    if tmp_path.exists()
        && let Err(rm_err) = std::fs::remove_file(tmp_path)
    {
        crate::logging::debug!(
            "Failed removing temporary PocketTTS WAV {}: {rm_err}",
            tmp_path.display()
        );
    }
}

/// Offline `ferrisLM` in-process `PocketTTS` (`flm-audio`) raw mono speech synthesizer & WAV cache
/// loader (zero external `flm` subprocess; works across desktop, mobile, and WebAssembly).
#[must_use]
pub(super) fn synthesize_ferrislm_cached(
    config: &VocalSynthConfig,
    dst_sr: f32,
) -> Option<Vec<f32>> {
    let flm_voice = flm_speaker_for_preset(config.voice);
    let external_tts_enabled = !is_external_tts_disabled();

    // Cross-platform in-memory fast path (WebAssembly/OPFS, iOS, Android, and desktop embedders).
    #[cfg(feature = "flm")]
    if external_tts_enabled
        && let Some(model) = flm_audio::pocket_tts::PocketTtsModel::global_registered()
    {
        let pcm = model.synthesize(config.text.trim(), flm_voice);
        if !pcm.is_empty() {
            let sr = model.sample_rate_hz().max(8_000) as f32;
            return resample_trimmed_mono_speech(&pcm, sr, dst_sr);
        }
    }

    let cache_dir = resolve_voice_cache_dir();
    let cache_tag = alloc::format!("flm_pocket_v3_{flm_voice}");
    let pocket_model = if external_tts_enabled {
        resolve_local_pocket_tts_model()
    } else {
        None
    };
    let hash =
        compute_voice_cache_hash_with_checkpoint(config, &cache_tag, pocket_model.as_deref());
    let wav_path = cache_dir.join(alloc::format!(
        "{POCKET_TTS_CACHE_FILE_PREFIX}{hash:016x}.wav"
    ));

    #[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
    if !wav_path.exists()
        && external_tts_enabled
        && let Some(ref model_path) = pocket_model
        && let Some(model) = load_or_get_cached_pocket_tts(model_path)
    {
        static POCKET_TTS_TMP_SEQ: core::sync::atomic::AtomicU64 =
            core::sync::atomic::AtomicU64::new(0);

        let pcm = model.synthesize(config.text.trim(), flm_voice);
        if !pcm.is_empty() {
            let sr_hz = model.sample_rate_hz().max(8_000);
            if let Err(err) = std::fs::create_dir_all(&cache_dir) {
                crate::logging::debug!("Failed to create FLM voice cache dir: {err}");
            }
            let pid = std::process::id();
            let seq = POCKET_TTS_TMP_SEQ.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            let tmp_path = cache_dir.join(alloc::format!(
                "{POCKET_TTS_CACHE_FILE_PREFIX}{hash:016x}{POCKET_TTS_CACHE_TMP_INFIX}{pid}.{seq}.wav"
            ));
            match flm_audio::pocket_tts::encode_wav_pcm16_mono(&pcm, sr_hz) {
                Ok(wav_bytes) => {
                    if let Err(err) = std::fs::write(&tmp_path, &wav_bytes) {
                        crate::logging::debug!("Failed writing cached PocketTTS WAV: {err}");
                        cleanup_temp_pocket_wav(&tmp_path);
                    } else if let Err(err) = std::fs::rename(&tmp_path, &wav_path) {
                        crate::logging::debug!(
                            "Failed renaming PocketTTS WAV {} -> {}: {err}",
                            tmp_path.display(),
                            wav_path.display()
                        );
                        cleanup_temp_pocket_wav(&tmp_path);
                    }
                }
                Err(err) => {
                    crate::logging::debug!("Failed encoding cached PocketTTS WAV: {err}");
                }
            }
            return resample_trimmed_mono_speech(&pcm, sr_hz as f32, dst_sr);
        }
    }

    if let Some(path_str) = wav_path.to_str() {
        match crate::io::WavReader::open(path_str) {
            Ok(reader) => {
                let sr = reader.sample_rate.max(8_000) as f32;
                let ch = reader.channels.max(1) as usize;
                let pcm = reader.into_samples();
                if !pcm.is_empty() {
                    let mono_pcm: Vec<f32> = if ch > 1 {
                        pcm.chunks(ch)
                            .map(|frame| frame.iter().copied().sum::<f32>() / ch as f32)
                            .collect()
                    } else {
                        pcm
                    };
                    return resample_trimmed_mono_speech(&mono_pcm, sr, dst_sr);
                }
            }
            Err(err) => {
                crate::logging::debug!("Cached PocketTTS WAV {} not opened: {err}", path_str);
            }
        }
    }

    crate::logging::debug!(
        "ferrisLM offline PocketTTS cache miss at {}; falling back to Klatt formant engine",
        wav_path.display()
    );
    None
}

fn resample_trimmed_mono_speech(mono_pcm: &[f32], sr: f32, dst_sr: f32) -> Option<Vec<f32>> {
    let first_active = mono_pcm.iter().take_while(|&&s| s.abs() <= 0.008).count();
    let last_active = mono_pcm
        .iter()
        .rposition(|&s| s.abs() > 0.008)
        .unwrap_or_else(|| mono_pcm.len().saturating_sub(1));
    let trimmed = if first_active < last_active {
        &mono_pcm[first_active..=last_active]
    } else {
        mono_pcm
    };
    let target_sr = dst_sr.max(8_000.0);
    let ratio = f64::from(sr) / f64::from(target_sr);
    let out_len = ((trimmed.len() as f64) / ratio).round() as usize;
    if out_len < 128 {
        return None;
    }
    let last_idx = trimmed.len().saturating_sub(1);
    let mut resampled = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) * ratio;
        let idx = (src_pos as usize).min(last_idx);
        let t = (src_pos - idx as f64) as f32;
        let p0 = trimmed[idx.saturating_sub(1)];
        let p1 = trimmed[idx];
        let p2 = trimmed[(idx + 1).min(last_idx)];
        let p3 = trimmed[(idx + 2).min(last_idx)];
        let a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
        let a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let a2 = -0.5 * p0 + 0.5 * p2;
        resampled.push(((a0 * t + a1) * t + a2) * t + p1);
    }
    if target_sr > sr + 100.0 {
        let nyq_cut = (0.45 * sr).clamp(3_500.0, 11_000.0);
        let alpha = 1.0 - libm::expf(-core::f32::consts::TAU * nyq_cut / target_sr);
        for _ in 0..2 {
            let mut st = resampled[0];
            for x in &mut resampled {
                st += alpha * (*x - st);
                *x = st;
            }
            let mut st_b = resampled[resampled.len() - 1];
            for x in resampled.iter_mut().rev() {
                st_b += alpha * (*x - st_b);
                *x = st_b;
            }
        }
    }
    Some(resampled)
}

/// Offline `PocketTTS` neural speech synthesizer with disk cache (`model: #pocket_tts` or `#flm` fallback).
#[must_use]
pub(super) fn try_synthesize_pocket_tts_cached(
    config: &VocalSynthConfig,
    syllables: &[String],
) -> Option<SynthesizedVocal> {
    let dst_sr = config.sample_rate.max(8_000.0);
    let syl_refs: Vec<&str> = syllables.iter().map(String::as_str).collect();
    let resampled = if super::sung_syllables::japanese_mora::is_japanese_romaji_phrase(&syl_refs) {
        let mut jp_cfg = config.clone();
        let mut respelled = String::new();
        for line in config.text.lines() {
            let norm = super::sung_syllables::japanese_mora::normalize_lyric_line_for_tts(line);
            if !norm.is_empty() {
                if !respelled.is_empty() {
                    respelled.push_str(". ");
                }
                respelled.push_str(&norm);
                if line.trim_end().ends_with('?') {
                    respelled.push('?');
                } else if line.trim_end().ends_with('!') {
                    respelled.push('!');
                }
            }
        }
        if !respelled.is_empty() {
            jp_cfg.text = respelled;
        }
        synthesize_ferrislm_cached(&jp_cfg, dst_sr)?
    } else {
        synthesize_ferrislm_cached(config, dst_sr)?
    };
    process_and_pitch_lock_neural_pcm(&resampled, dst_sr, config, syllables, true)
}

fn has_explicit_svs_or_rvq_env_override() -> bool {
    if rvq_sung::read_trimmed_env(ENV_FLM_SERVE_URL).is_some() {
        return true;
    }
    let Some(raw) = rvq_sung::read_trimmed_env(ENV_FLM_VOICE_MODEL) else {
        return false;
    };
    if rvq_sung::looks_like_filesystem_path(&raw) {
        return true;
    }
    matches!(
        raw.trim_start_matches('#').to_ascii_lowercase().as_str(),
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

/// Offline `ferrisLM` (`model: #flm`) spoken-phrase synthesizer:
/// prefers `PocketTTS` natural speech prosody when spoken without an explicit RVQ/SVS override,
/// while lyric-paired singing (`synthesize_sung_phrase`) uses `TechSinger` + `HifiGAN_NSF` SVS.
#[must_use]
pub(super) fn try_synthesize_ferrislm_cached(
    config: &VocalSynthConfig,
    syllables: &[String],
) -> Option<SynthesizedVocal> {
    if config.model == super::VoiceSynthModel::FerrisLm
        && !has_explicit_svs_or_rvq_env_override()
        && is_ferrislm_pocket_tts_available()
        && let Some(spoken) = try_synthesize_pocket_tts_cached(config, syllables)
    {
        return Some(spoken);
    }
    if should_prefer_rvq_for_flm()
        && let Some(rvq_vocal) = try_synthesize_ferrislm_rvq_vocal(config, syllables)
    {
        return Some(rvq_vocal);
    }
    try_synthesize_pocket_tts_cached(config, syllables)
}

/// Legacy offline neural TTS entry point (`model: #tts`), backed by local `ferrisLM`.
#[must_use]
pub(super) fn try_synthesize_neural_tts_cached(
    config: &VocalSynthConfig,
    syllables: &[String],
) -> Option<SynthesizedVocal> {
    try_synthesize_pocket_tts_cached(config, syllables)
}

#[cfg(test)]
mod tests;
