//! Content-addressed 48 kHz `Float32` WAV subphrase disk caching and deterministic FNV-1a
//! hashing for pure-Rust `TechSinger` + `HifiGAN_NSF` synthesis.

use alloc::{format, vec::Vec};
use std::path::Path;

use super::{
    FNV1A_OFFSET, FNV1A_PRIME, SVS_CACHE_FILE_PREFIX, SVS_CACHE_SCHEMA_SALT,
    acoustic::TechniqueConditioning, phonemizer::SyllablePhonemes, vocoder_nsf::SVS_VOCODER_SR_HZ,
};
use crate::{
    dsp::vocal_synth::SungSyllableNote,
    io::{BitDepth, Cursor, DitherType, WavReader, WavWriter},
};

/// Sub-frame integer tick grid (`1 ms`, `< 0.19` of one `5.333 ms` SVS frame) absorbing 1–2 ULP
/// `f32` `start_sec - t0` subtraction drift (`±4–8 µs` at bars 28–64) across arbitrary BPMs.
const TIME_QUANT_HZ: f64 = 1_000.0;
const MIN_HASH_NOTE_DUR_SEC: f32 = 0.01;
const DEFAULT_HASH_NOTE_DUR_SEC: f32 = 0.25;
const MIN_HASH_NOTE_VEL: f32 = 0.15;
const MAX_HASH_NOTE_VEL: f32 = 1.0;
const DEFAULT_HASH_NOTE_VEL: f32 = 0.88;
/// Quantizes `TechEncoder` effort and cache velocity onto `0.05` (`1 / 20`) steps so repeated
/// chorus/breakdown phrases differing by `±0.02` share cached 48 kHz renders while
/// `normalize_and_apply_note_velocities` applies exact continuous per-note dynamics.
const VEL_QUANT_INV_STEP: f32 = 20.0;
const VEL_QUANT_STEP: f32 = 0.05;
const MIN_ACTIVE_FORMANT_SHIFT_ST: f32 = 0.05;

#[inline]
#[must_use]
pub(super) fn quantize_svs_velocity(raw_vel: f32) -> f32 {
    let clean_vel = if raw_vel.is_finite() {
        raw_vel.clamp(MIN_HASH_NOTE_VEL, MAX_HASH_NOTE_VEL)
    } else {
        DEFAULT_HASH_NOTE_VEL
    };
    (libm::roundf(clean_vel * VEL_QUANT_INV_STEP) * VEL_QUANT_STEP)
        .clamp(MIN_HASH_NOTE_VEL, MAX_HASH_NOTE_VEL)
}

#[inline]
pub(super) fn fnv_mix(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(FNV1A_PRIME);
    }
}

#[inline]
const fn canon_f32_bits(v: f32) -> u32 {
    if !v.is_finite() || v == 0.0 {
        0.0_f32.to_bits()
    } else {
        v.to_bits()
    }
}

#[inline]
fn quantize_time_ticks(seconds: f64) -> i64 {
    if !seconds.is_finite() {
        return 0;
    }
    libm::round(seconds * TIME_QUANT_HZ) as i64
}

pub(super) fn try_read_cached_48k_wav(wav_path: &Path) -> Option<Vec<f32>> {
    if !wav_path.is_file() {
        return None;
    }
    let bytes = match std::fs::read(wav_path) {
        Ok(b) => b,
        Err(err) => {
            crate::logging::debug!("SVS cached WAV {} read failed: {err}", wav_path.display());
            return None;
        }
    };
    match WavReader::from_bytes(&bytes) {
        Ok(reader) if reader.sample_rate == SVS_VOCODER_SR_HZ as u32 && reader.channels == 1 => {
            let samples = reader.read_samples();
            (!samples.is_empty()).then_some(samples)
        }
        Ok(_) => None,
        Err(err) => {
            crate::logging::debug!("SVS cached WAV {} invalid: {err:?}", wav_path.display());
            None
        }
    }
}

pub(super) fn write_cached_48k_wav(cache_dir: &Path, wav_path: &Path, samples: &[f32]) {
    static SVS_TMP_FILE_SEQ: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    if samples.is_empty() {
        return;
    }
    if let Err(err) = std::fs::create_dir_all(cache_dir) {
        crate::logging::debug!(
            "Failed creating SVS cache dir {}: {err}",
            cache_dir.display()
        );
        return;
    }
    let cursor = Cursor::new(Vec::with_capacity(64 + samples.len() * 4));
    let mut writer = match WavWriter::new(
        cursor,
        SVS_VOCODER_SR_HZ as u32,
        1,
        DitherType::None,
        BitDepth::Float32,
    ) {
        Ok(w) => w,
        Err(err) => {
            crate::logging::debug!("SVS WavWriter init failed: {err:?}");
            return;
        }
    };
    if let Err(err) = writer.write_samples(samples) {
        crate::logging::debug!("SVS WavWriter write failed: {err:?}");
        return;
    }
    if let Err(err) = writer.finalize() {
        crate::logging::debug!("SVS WavWriter finalize failed: {err:?}");
        return;
    }
    let bytes = writer.into_inner().into_inner();
    #[cfg(not(target_arch = "wasm32"))]
    let pid = std::process::id();
    #[cfg(target_arch = "wasm32")]
    let pid = 0_u32;
    let seq = SVS_TMP_FILE_SEQ.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let stem = wav_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(SVS_CACHE_FILE_PREFIX);
    let tmp_path = cache_dir.join(format!(".{stem}.{pid}.{seq}.tmp"));
    if let Err(err) = std::fs::write(&tmp_path, bytes) {
        crate::logging::debug!(
            "Failed writing temporary SVS WAV {}: {err}",
            tmp_path.display()
        );
        return;
    }
    if let Err(err) = std::fs::rename(&tmp_path, wav_path) {
        crate::logging::debug!(
            "Failed renaming cached SVS WAV {} -> {}: {err}",
            tmp_path.display(),
            wav_path.display()
        );
        if let Err(rm_err) = std::fs::remove_file(&tmp_path) {
            crate::logging::debug!(
                "Failed removing temporary SVS WAV {}: {rm_err}",
                tmp_path.display()
            );
        }
    }
}

#[must_use]
pub(super) fn compute_subphrase_cache_hash(
    weights_fp: u64,
    tech: &TechniqueConditioning,
    total_formant_st: f32,
    vowel_opt: Option<&str>,
    sub_notes: &[SungSyllableNote],
    sub_ph: &[SyllablePhonemes],
    lead_in_frames: usize,
) -> u64 {
    let mut h = FNV1A_OFFSET;
    fnv_mix(&mut h, SVS_CACHE_SCHEMA_SALT);
    fnv_mix(&mut h, &weights_fp.to_le_bytes());
    fnv_mix(&mut h, &(tech.spk_id as u64).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.mix).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.falsetto).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.breathy).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.strong).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.vibrato).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.vibrato_depth_st).to_le_bytes());
    fnv_mix(&mut h, &[u8::from(tech.hard_robotic_step)]);
    let clean_formant =
        if total_formant_st.is_finite() && total_formant_st.abs() > MIN_ACTIVE_FORMANT_SHIFT_ST {
            total_formant_st
        } else {
            0.0
        };
    fnv_mix(&mut h, &canon_f32_bits(clean_formant).to_le_bytes());
    match vowel_opt {
        Some(v) => {
            fnv_mix(&mut h, &[1]);
            fnv_mix(&mut h, &(v.len() as u64).to_le_bytes());
            fnv_mix(&mut h, v.as_bytes());
        }
        None => fnv_mix(&mut h, &[0]),
    }
    let t0 = sub_notes.first().map_or(0.0, |n| {
        if n.start_sec.is_finite() {
            n.start_sec
        } else {
            0.0
        }
    });
    let t0_f64 = f64::from(t0);
    fnv_mix(&mut h, &(lead_in_frames as u64).to_le_bytes());
    fnv_mix(&mut h, &(sub_notes.len() as u64).to_le_bytes());
    for (idx, n) in sub_notes.iter().enumerate() {
        let safe_start = if n.start_sec.is_finite() {
            n.start_sec
        } else {
            t0
        };
        let rel_ticks = quantize_time_ticks((f64::from(safe_start) - t0_f64).max(0.0));
        let clean_dur = if n.duration_sec.is_finite() {
            n.duration_sec.max(MIN_HASH_NOTE_DUR_SEC)
        } else {
            DEFAULT_HASH_NOTE_DUR_SEC
        };
        let dur_ticks = quantize_time_ticks(f64::from(clean_dur));
        let clean_vel = quantize_svs_velocity(n.velocity);
        fnv_mix(&mut h, &(n.text.len() as u64).to_le_bytes());
        fnv_mix(&mut h, n.text.as_bytes());
        fnv_mix(&mut h, &[n.midi_note]);
        fnv_mix(&mut h, &canon_f32_bits(clean_vel).to_le_bytes());
        fnv_mix(&mut h, &rel_ticks.to_le_bytes());
        fnv_mix(&mut h, &dur_ticks.to_le_bytes());
        if let Some(ph) = sub_ph.get(idx) {
            fnv_mix(&mut h, &[ph.note_type as u8, u8::from(ph.tap_onset)]);
            fnv_mix(&mut h, &(ph.phones.len() as u32).to_le_bytes());
            for &p_tok in &ph.phones {
                fnv_mix(&mut h, &[p_tok.len() as u8]);
                fnv_mix(&mut h, p_tok.as_bytes());
            }
        }
    }
    h
}

/// Computes a stable, cache-schema- and formant-shift-independent musical score seed for `StdRand`
/// so cache-schema updates and post-vocoder `formant:` adjustments never perturb stochastic
/// `ReflowF0`/`RFPostnet` vocal takes on the same musical phrase.
#[must_use]
pub(super) fn compute_subphrase_musical_seed(
    weights_fp: u64,
    tech: &TechniqueConditioning,
    vowel_opt: Option<&str>,
    sub_notes: &[SungSyllableNote],
    lead_in_frames: usize,
) -> u64 {
    let mut h = FNV1A_OFFSET;
    fnv_mix(&mut h, &weights_fp.to_le_bytes());
    fnv_mix(&mut h, &(tech.spk_id as u64).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.mix).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.falsetto).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.breathy).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.strong).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.vibrato).to_le_bytes());
    fnv_mix(&mut h, &canon_f32_bits(tech.vibrato_depth_st).to_le_bytes());
    fnv_mix(&mut h, &[u8::from(tech.hard_robotic_step)]);
    fnv_mix(&mut h, &0.0_f32.to_bits().to_le_bytes());
    match vowel_opt {
        Some(v) => {
            fnv_mix(&mut h, &[1]);
            fnv_mix(&mut h, &(v.len() as u64).to_le_bytes());
            fnv_mix(&mut h, v.as_bytes());
        }
        None => fnv_mix(&mut h, &[0]),
    }
    let t0 = sub_notes.first().map_or(0.0, |n| {
        if n.start_sec.is_finite() {
            n.start_sec
        } else {
            0.0
        }
    });
    let t0_f64 = f64::from(t0);
    fnv_mix(&mut h, &(lead_in_frames as u64).to_le_bytes());
    fnv_mix(&mut h, &(sub_notes.len() as u64).to_le_bytes());
    for n in sub_notes {
        let safe_start = if n.start_sec.is_finite() {
            n.start_sec
        } else {
            t0
        };
        let rel_ticks = quantize_time_ticks((f64::from(safe_start) - t0_f64).max(0.0));
        let clean_dur = if n.duration_sec.is_finite() {
            n.duration_sec.max(MIN_HASH_NOTE_DUR_SEC)
        } else {
            DEFAULT_HASH_NOTE_DUR_SEC
        };
        let dur_ticks = quantize_time_ticks(f64::from(clean_dur));
        fnv_mix(&mut h, &(n.text.len() as u64).to_le_bytes());
        fnv_mix(&mut h, n.text.as_bytes());
        fnv_mix(&mut h, &[n.midi_note]);
        fnv_mix(&mut h, &rel_ticks.to_le_bytes());
        fnv_mix(&mut h, &dur_ticks.to_le_bytes());
    }
    h
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec};

    use super::{
        super::{
            SPK_EN_ALTO_2, VoicePreset, VoiceSynthConfig, build_score_specs,
            build_technique_for_config,
            phonemizer::{NOTE_TYPE_LYRIC, NOTE_TYPE_SLUR, phonemize_syllable_sequence},
        },
        SungSyllableNote, compute_subphrase_cache_hash,
    };

    fn mk_note(
        text: &str,
        midi_note: u8,
        start_sec: f32,
        duration_sec: f32,
        vel: f32,
    ) -> SungSyllableNote {
        SungSyllableNote {
            text: String::from(text),
            midi_note,
            start_sec,
            duration_sec,
            velocity: vel,
        }
    }

    #[test]
    fn score_specs_preserve_native_slur_coda_deferral_and_quantize_velocity_cache_keys() {
        let tie_notes = [
            mk_note("ten", 62, 0.0, 0.36, 0.89),
            mk_note("_", 62, 0.36, 0.09, 0.89),
        ];
        let tie_ph = phonemize_syllable_sequence(&["ten", "_"], None);
        let tie_score = build_score_specs(&tie_notes, &tie_ph, false);
        assert_eq!(tie_score.len(), 2);
        assert_eq!(tie_score[0].phonemes.phones, vec!["T", "EH1"]);
        assert_eq!(tie_score[0].phonemes.note_type, NOTE_TYPE_LYRIC);
        assert_eq!(tie_score[1].phonemes.phones, vec!["EH1", "N"]);
        assert_eq!(tie_score[1].phonemes.note_type, NOTE_TYPE_SLUR);
        assert!((tie_score[0].velocity - 0.90).abs() < 1.0e-6);

        let slur_notes = [
            mk_note("Hold", 60, 0.0, 0.36, 0.91),
            mk_note("_", 63, 0.36, 0.36, 0.91),
        ];
        let slur_ph = phonemize_syllable_sequence(&["Hold", "_"], None);
        let slur_score = build_score_specs(&slur_notes, &slur_ph, false);
        assert_eq!(slur_score.len(), 2);
        assert_eq!(slur_score[0].phonemes.phones, vec!["HH", "OW1"]);
        assert_eq!(slur_score[0].phonemes.note_type, NOTE_TYPE_LYRIC);
        assert_eq!(slur_score[1].phonemes.phones, vec!["OW1", "L", "D"]);
        assert_eq!(slur_score[1].phonemes.note_type, NOTE_TYPE_SLUR);
        assert!(slur_score[1].is_legato_from_prev && slur_score[1].is_contiguous_from_prev);
        let dur_sum: f32 = slur_score.iter().map(|s| s.duration_sec).sum();
        assert!((dur_sum - 0.72).abs() < 1.0e-6);

        // Velocity quantization (`0.05` step) shares cache across `0.89` vs `0.91`, splits `0.55`.
        let tech = build_technique_for_config(
            &VoiceSynthConfig {
                voice: VoicePreset::Nova,
                ..VoiceSynthConfig::default()
            },
            SPK_EN_ALTO_2,
            0.04,
            0.10,
        );
        let n_89 = [mk_note("Hold", 60, 0.0, 0.36, 0.89)];
        let n_91 = [mk_note("Hold", 60, 0.0, 0.36, 0.91)];
        let n_55 = [mk_note("Hold", 60, 0.0, 0.36, 0.55)];
        let ph_hold = phonemize_syllable_sequence(&["Hold"], None);
        let h_89 = compute_subphrase_cache_hash(42, &tech, 0.0, None, &n_89, &ph_hold, 8);
        let h_91 = compute_subphrase_cache_hash(42, &tech, 0.0, None, &n_91, &ph_hold, 8);
        let h_55 = compute_subphrase_cache_hash(42, &tech, 0.0, None, &n_55, &ph_hold, 8);
        assert_eq!(h_89, h_91);
        assert_ne!(h_89, h_55);
    }
}
