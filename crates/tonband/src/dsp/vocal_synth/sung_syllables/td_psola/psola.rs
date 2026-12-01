//! Sub-sample singing pitch-mark scheduling, Catmull-Rom source interpolation, Klatt syllable
//! fallback, velocity-preserving voiced-RMS phrase normalization, DC blocking, and centered dry mix.

use alloc::{vec, vec::Vec};

use fast_rands::{Rand, StdRand};

use super::{
    super::{
        FormantResonator, SingingF0Params, classify_vowel_formants, compute_singing_f0_and_shimmer,
        rosenberg_glottal_pulse,
    },
    PhraseNoteTarget, TdPsolaSyllableParams,
};
use crate::fast_math::db_to_linear;

const VOCAL_ULTRASONIC_LP_HZ: f32 = 13_800.0;
const MIN_ULTRASONIC_NYQUIST_HZ: f32 = 15_000.0;
const DC_BLOCK_CUTOFF_HZ: f32 = 22.0;

const PSOLA_MICRO_VARIATION_SEED: u64 = 0x5053_4F4C_415F_4D56;
const PSOLA_VARIATION_SMOOTH: f32 = 0.45;
const BIPOLAR_UNIFORM_SCALE: f64 = 2.0;
const BIPOLAR_UNIFORM_OFFSET: f64 = 1.0;
pub(super) const PSOLA_JITTER_MAX_FRAC: f32 = 0.005;
const PSOLA_JITTER_DRIVE_FRAC: f32 = 0.0065;
pub(super) const PSOLA_SHIMMER_MAX_DB: f32 = 0.5;
const PSOLA_SHIMMER_DRIVE_DB: f32 = 0.65;
const CONTIGUOUS_NOTE_GAP_SAMPLES: usize = 2;

const LEVELER_DETECTOR_LP_HZ: f32 = 8.0;
const LEVELER_GAIN_LP_HZ: f32 = 5.0;
const RMS_GATE_ENV_LP_HZ: f32 = 28.0;
const LEVELER_MIN_PEAK: f32 = 1.0e-5;
const LEVELER_TARGET_FRAC: f32 = 0.74;
const LEVELER_FLOOR_FRAC: f32 = 0.25;
const LEVELER_ACTIVE_FRAC: f32 = 0.18;
const LEVELER_ACTIVE_BIAS: f32 = 0.65;
const LEVELER_EXPONENT: f32 = 0.30;
const LEVELER_MIN_GAIN: f32 = 0.88;
const LEVELER_MAX_GAIN: f32 = 1.22;

const MIN_VELOCITY_DIVISOR: f32 = 0.12;
const ACTIVE_RMS_GATE_FRAC: f32 = 0.24;
const TARGET_UNIT_VEL_RMS: f32 = 0.215;
const MIN_PHRASE_GAIN: f32 = 0.25;
const MAX_PHRASE_GAIN: f32 = 12.0;
const PHRASE_FADE_IN_SEC: f32 = 0.014;
const PHRASE_FADE_IN_MAX_DIV: usize = 6;
const PHRASE_FADE_OUT_SEC: f32 = 0.030;
const PHRASE_FADE_OUT_MAX_DIV: usize = 4;
const PHRASE_SOFT_KNEE: f32 = 0.80;
const PHRASE_SOFT_HEADROOM: f32 = 0.16;
const ACCUM_SOFT_KNEE: f32 = 0.82;
const ACCUM_SOFT_HEADROOM: f32 = 0.155;

const KLATT_FADE_IN_SEC: f32 = 0.010;
const KLATT_FADE_OUT_SEC: f32 = 0.014;
const KLATT_FADE_MAX_DIV: usize = 6;
const KLATT_F1_BW_HZ: f32 = 85.0;
const KLATT_F2_BW_HZ: f32 = 115.0;
const KLATT_F3_BW_HZ: f32 = 155.0;
const KLATT_F4_HZ: f32 = 2_850.0;
const KLATT_F4_BW_HZ: f32 = 195.0;
const KLATT_F1_GAIN: f32 = 0.44;
const KLATT_F2_GAIN: f32 = 0.34;
const KLATT_F3_GAIN: f32 = 0.14;
const KLATT_F4_GAIN: f32 = 0.06;
const KLATT_DRIVE: f32 = 0.90;
const KLATT_OUT_GAIN: f32 = 0.90;

/// One scheduled sub-sample glottal pitch mark along the destination singing timeline.
#[derive(Debug, Clone, Copy)]
pub(super) struct PitchMark {
    pub pos: f32,
    pub period_samples: f32,
    pub shimmer_gain: f32,
}

/// Catmull-Rom cubic interpolation for fractional source sample lookup.
#[inline]
#[must_use]
pub(super) fn sample_linear(buf: &[f32], pos: f32) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let last = buf.len() - 1;
    let clamped = pos.clamp(0.0, last as f32);
    let idx = clamped as usize;
    let t = clamped - idx as f32;
    let p0 = buf[idx.saturating_sub(1)];
    let p1 = buf[idx];
    let p2 = buf[(idx + 1).min(last)];
    let p3 = buf[(idx + 2).min(last)];
    let a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let a2 = -0.5 * p0 + 0.5 * p2;
    ((a0 * t + a1) * t + a2) * t + p1
}

/// Schedules continuous sub-sample glottal pitch marks across `0..dst_len` with bounded,
/// smoothly correlated physiological jitter (`<= 0.5%`), vibrato-locked shimmer, and continuous
/// vibrato phase across contiguous legato/melisma notes.
#[must_use]
pub(super) fn schedule_phrase_pitch_marks(
    note_targets: &[PhraseNoteTarget],
    dst_len: usize,
    sr: f32,
    vibrato_st: f32,
) -> Vec<PitchMark> {
    if dst_len == 0 || note_targets.is_empty() {
        return Vec::new();
    }
    let mut vib_offsets = vec![0.0_f32; note_targets.len()];
    for k in 1..note_targets.len() {
        let prev = &note_targets[k - 1];
        let cur = &note_targets[k];
        if cur.d0.abs_diff(prev.d1) <= CONTIGUOUS_NOTE_GAP_SAMPLES {
            let prev_dur = (prev.d1.saturating_sub(prev.d0).max(1) as f32) / sr;
            vib_offsets[k] = vib_offsets[k - 1] + prev_dur;
        }
    }

    let mut marks = Vec::new();
    let mut note_cursor = 0_usize;
    let mut pos = 0.0_f32;
    let mut rng = StdRand::with_seed(PSOLA_MICRO_VARIATION_SEED);
    let mut jitter_state = 0.0_f32;
    let mut shimmer_state = 0.0_f32;

    while (pos as usize) < dst_len {
        let dst_idx = pos as usize;
        while note_cursor + 1 < note_targets.len() && dst_idx >= note_targets[note_cursor].d1 {
            note_cursor += 1;
        }
        let note = note_targets[note_cursor];
        let local_sec = (pos - (note.d0 as f32)).max(0.0) / sr;
        let note_dur_sec = (note.d1.saturating_sub(note.d0).max(1) as f32) / sr;
        let (inst_f0, vib_shimmer_db) = compute_singing_f0_and_shimmer(&SingingF0Params {
            local_sec,
            note_dur_sec,
            vib_offset_sec: vib_offsets[note_cursor],
            start_hz: note.start_hz,
            target_hz: note.target_hz,
            glide_dur_sec: note.glide_dur_sec,
            vibrato_st,
            sr,
        });
        let nominal_period = sr / inst_f0;

        let u_jit = (rng.next_float() * BIPOLAR_UNIFORM_SCALE - BIPOLAR_UNIFORM_OFFSET) as f32;
        let u_shim = (rng.next_float() * BIPOLAR_UNIFORM_SCALE - BIPOLAR_UNIFORM_OFFSET) as f32;
        jitter_state =
            PSOLA_VARIATION_SMOOTH * jitter_state + (1.0 - PSOLA_VARIATION_SMOOTH) * u_jit;
        shimmer_state =
            PSOLA_VARIATION_SMOOTH * shimmer_state + (1.0 - PSOLA_VARIATION_SMOOTH) * u_shim;
        let jitter_frac = (jitter_state * PSOLA_JITTER_DRIVE_FRAC)
            .clamp(-PSOLA_JITTER_MAX_FRAC, PSOLA_JITTER_MAX_FRAC);
        let shimmer_db = (shimmer_state * PSOLA_SHIMMER_DRIVE_DB)
            .clamp(-PSOLA_SHIMMER_MAX_DB, PSOLA_SHIMMER_MAX_DB);
        let period = (nominal_period * (1.0 + jitter_frac)).max(2.0);
        marks.push(PitchMark {
            pos,
            period_samples: period,
            shimmer_gain: db_to_linear(shimmer_db + vib_shimmer_db),
        });
        pos += period;
    }
    marks
}

#[inline]
#[must_use]
fn soft_limit_sample(x: f32, knee: f32, headroom: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let abs_x = x.abs();
    if abs_x <= knee {
        x
    } else {
        libm::copysignf(knee + headroom * libm::tanhf((abs_x - knee) / headroom), x)
    }
}

pub(in crate::dsp::vocal_synth) fn remove_dc_in_place(samples: &mut [f32], sr: f32) {
    if samples.is_empty() {
        return;
    }
    let r = libm::expf(-core::f32::consts::TAU * DC_BLOCK_CUTOFF_HZ / sr.max(8_000.0))
        .clamp(0.90, 0.9995);
    let mut prev_x = 0.0_f32;
    let mut prev_y = 0.0_f32;
    for slot in samples.iter_mut() {
        let x = *slot;
        let y = x - prev_x + r * prev_y;
        prev_x = x;
        prev_y = if y.is_finite() { y } else { 0.0 };
        *slot = prev_y;
    }
}

/// Velocity-preserving voiced-RMS phrase normalizer, gentle optical vocal rider, DC blocker, and
/// soft-knee transient protection (immune to single-sample plosive spikes and quiet TTS speakers).
#[must_use]
pub(super) fn polish_rendered_phrase(mut raw_out: Vec<f32>, vel_env: &[f32], sr: f32) -> Vec<f32> {
    let dst_len = raw_out.len();
    if dst_len == 0 {
        return raw_out;
    }
    remove_dc_in_place(&mut raw_out, sr);

    let unit_abs: Vec<f32> = raw_out
        .iter()
        .enumerate()
        .map(|(i, &x)| {
            let v = vel_env
                .get(i)
                .copied()
                .unwrap_or(1.0)
                .max(MIN_VELOCITY_DIVISOR);
            x.abs() / v
        })
        .collect();
    let env_out = super::super::zero_phase_one_pole_lp(&unit_abs, LEVELER_DETECTOR_LP_HZ, sr);
    let max_env = env_out.iter().copied().fold(LEVELER_MIN_PEAK, f32::max);
    let target_env = LEVELER_TARGET_FRAC * max_env;
    let active_ref = (LEVELER_ACTIVE_FRAC * max_env).max(LEVELER_MIN_PEAK);
    let raw_comp: Vec<f32> = env_out
        .iter()
        .map(|&e| {
            let active_w = ((e / active_ref) - LEVELER_ACTIVE_BIAS).clamp(0.0, 1.0);
            let g = libm::powf(
                target_env / e.max(LEVELER_FLOOR_FRAC * max_env),
                LEVELER_EXPONENT,
            )
            .clamp(LEVELER_MIN_GAIN, LEVELER_MAX_GAIN);
            1.0 + active_w * (g - 1.0)
        })
        .collect();
    let smooth_comp = super::super::zero_phase_one_pole_lp(&raw_comp, LEVELER_GAIN_LP_HZ, sr);
    for (slot, &cg) in raw_out.iter_mut().zip(smooth_comp.iter()) {
        *slot *= cg;
    }
    if 0.5 * sr > MIN_ULTRASONIC_NYQUIST_HZ {
        raw_out = super::super::zero_phase_one_pole_lp(&raw_out, VOCAL_ULTRASONIC_LP_HZ, sr);
    }

    let rms_env = super::super::zero_phase_one_pole_lp(&unit_abs, RMS_GATE_ENV_LP_HZ, sr);
    let gate_peak = rms_env.iter().copied().fold(LEVELER_MIN_PEAK, f32::max);
    let gate_thresh = ACTIVE_RMS_GATE_FRAC * gate_peak;
    let mut sq_sum = 0.0_f64;
    let mut count = 0_usize;
    for (i, &x) in raw_out.iter().enumerate() {
        if rms_env[i] >= gate_thresh {
            let v = vel_env
                .get(i)
                .copied()
                .unwrap_or(1.0)
                .max(MIN_VELOCITY_DIVISOR);
            let u = f64::from(x / v);
            sq_sum += u * u;
            count += 1;
        }
    }
    let active_unit_rms = if count > 0 {
        libm::sqrt(sq_sum / (count as f64)) as f32
    } else {
        0.0
    };
    let phrase_gain = if active_unit_rms > LEVELER_MIN_PEAK {
        (TARGET_UNIT_VEL_RMS / active_unit_rms).clamp(MIN_PHRASE_GAIN, MAX_PHRASE_GAIN)
    } else {
        1.0
    };

    let fade_in = (libm::roundf(PHRASE_FADE_IN_SEC * sr) as usize)
        .min(dst_len / PHRASE_FADE_IN_MAX_DIV)
        .max(1);
    let fade_out = (libm::roundf(PHRASE_FADE_OUT_SEC * sr) as usize)
        .min(dst_len / PHRASE_FADE_OUT_MAX_DIV)
        .max(1);
    for (i, slot) in raw_out.iter_mut().enumerate() {
        let env = if i < fade_in {
            0.5 * (1.0 - libm::cosf((i as f32 / fade_in as f32) * core::f32::consts::PI))
        } else if i + fade_out >= dst_len {
            let rem = (dst_len - 1 - i) as f32 / (fade_out as f32);
            0.5 * (1.0 - libm::cosf(rem.clamp(0.0, 1.0) * core::f32::consts::PI))
        } else {
            1.0
        };
        *slot = soft_limit_sample(
            *slot * phrase_gain * env,
            PHRASE_SOFT_KNEE,
            PHRASE_SOFT_HEADROOM,
        );
    }
    raw_out
}

/// Mixes a rendered mono phrase into `(left, right)` as clean, phase-coherent dry center mono
/// (`L == R`) with `C^1` soft-knee headroom protection so downstream sends own stereo space.
pub(super) fn mix_rendered_phrase_stereo(
    rendered: &[f32],
    phrase_start: usize,
    left: &mut [f32],
    right: &mut [f32],
) {
    let total_frames = left.len().min(right.len());
    for (i, &sample) in rendered.iter().enumerate() {
        let idx = phrase_start + i;
        if idx >= total_frames {
            break;
        }
        left[idx] = soft_limit_sample(left[idx] + sample, ACCUM_SOFT_KNEE, ACCUM_SOFT_HEADROOM);
        right[idx] = soft_limit_sample(right[idx] + sample, ACCUM_SOFT_KNEE, ACCUM_SOFT_HEADROOM);
    }
}

#[must_use]
pub(super) fn render_klatt_syllable_fallback(p: &TdPsolaSyllableParams<'_>) -> Vec<f32> {
    let mut out = vec![0.0_f32; p.dst_frames];
    let note_dur_sec = p.dst_frames as f32 / p.sr;
    let (vowel_f, _) = classify_vowel_formants(&p.syllable_text.to_ascii_lowercase());
    let (f1, f2, f3) = (
        vowel_f.f1 * p.tract_scale,
        vowel_f.f2 * p.tract_scale,
        vowel_f.f3 * p.tract_scale,
    );
    let mut res = [FormantResonator::default(); 4];
    let mut phase = 0.0_f32;
    let fade_in = (libm::roundf(KLATT_FADE_IN_SEC * p.sr) as usize)
        .min(p.dst_frames / KLATT_FADE_MAX_DIV)
        .max(1);
    let fade_out = (libm::roundf(KLATT_FADE_OUT_SEC * p.sr) as usize)
        .min(p.dst_frames / KLATT_FADE_MAX_DIV)
        .max(1);

    for (i, slot) in out.iter_mut().enumerate() {
        let (inst_f0, _) = compute_singing_f0_and_shimmer(&SingingF0Params {
            local_sec: i as f32 / p.sr,
            note_dur_sec,
            vib_offset_sec: 0.0,
            start_hz: p.start_hz,
            target_hz: p.target_hz,
            glide_dur_sec: p.glide_dur_sec,
            vibrato_st: p.vibrato_st,
            sr: p.sr,
        });
        let glottal = rosenberg_glottal_pulse(phase);
        phase += inst_f0 / p.sr;
        phase -= libm::floorf(phase);
        let formants = res[0].process(glottal, f1, KLATT_F1_BW_HZ, p.sr) * KLATT_F1_GAIN
            + res[1].process(glottal, f2, KLATT_F2_BW_HZ, p.sr) * KLATT_F2_GAIN
            + res[2].process(glottal, f3, KLATT_F3_BW_HZ, p.sr) * KLATT_F3_GAIN
            + res[3].process(glottal, KLATT_F4_HZ * p.tract_scale, KLATT_F4_BW_HZ, p.sr)
                * KLATT_F4_GAIN;
        let env = if i < fade_in {
            0.5 * (1.0 - libm::cosf((i as f32 / fade_in as f32) * core::f32::consts::PI))
        } else if i + fade_out >= p.dst_frames {
            let rem = (p.dst_frames - 1 - i) as f32 / (fade_out as f32);
            0.5 * (1.0 - libm::cosf(rem.clamp(0.0, 1.0) * core::f32::consts::PI))
        } else {
            1.0
        };
        let sample = libm::tanhf(formants * KLATT_DRIVE * env * p.velocity_gain) * KLATT_OUT_GAIN;
        *slot = if sample.is_finite() { sample } else { 0.0 };
    }
    remove_dc_in_place(&mut out, p.sr);
    out
}
