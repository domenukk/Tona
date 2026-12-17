//! Polyphonic digital-waveguide string voice bank and physical dispersion/body helpers.

use alloc::{vec, vec::Vec};

use super::{
    BODY_BASE_CUTOFF_HZ, BODY_CUTOFF_RATIO, BODY_DAMPING_K, BODY_MIX_BASE, BODY_MIX_SPAN,
    DELAY_BUFFER_LEN, EXCITER_LP_CUTOFF_HZ, EXCITER_LP_REF_VAR_RATIO, EXCITER_MID_WEIGHT,
    EXCITER_SIDE_WEIGHT, EXCITER_WARMTH_MAKEUP, LCG_INCREMENT, LCG_MULTIPLIER,
    MAX_PLUCK_DURATION_S, MAX_PLUCK_FREQ_HZ, MIN_PLUCK_FREQ_HZ, MIN_WAVEGUIDE_F0_HZ,
    PICK_TRANSIENT_BLEND, RING_ENERGY_SILENCE_EPSILON, STEAL_LOOP_DAMP_MULT, SampleLoopParams,
    WaveguideBodyCache, WaveguideDispersionCache,
};
use crate::{fast_math::FastMathExt, graph::parameter::GraphParameterSmoother};

/// Number of supplemental polyphonic stereo string voices (plus primary voice = 8 total).
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
pub(super) const MAX_POLY_WAVEGUIDE_VOICES: usize = 1;
/// Number of supplemental polyphonic stereo string voices (plus primary voice = 8 total).
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
pub(super) const MAX_POLY_WAVEGUIDE_VOICES: usize = 7;

/// Upper loop-damping cutoff frequency in Hz (bright steel string when `damping -> 0`).
const LOOP_DAMP_MAX_HZ: f32 = 16_500.0;
/// Cutoff ratio at `damping = 1.0` (`~1,980 Hz` warm muted string).
const LOOP_DAMP_MIN_RATIO: f32 = 0.12;
/// Minimum `damping` threshold below which the loop low-pass pole is bypassed (`p = 0`).
const LOOP_DAMP_BYPASS_EPS: f32 = 1.0e-4;
/// Maximum loop one-pole coefficient preserving clean high-register tuning.
const MAX_LOOP_LP_POLE: f32 = 0.88;
/// Natural finger-release decay time (seconds to `-60 dB`) applied after MIDI `NoteOff`.
const RELEASE_DAMPER_T60_S: f32 = 0.34;
/// Minimum and maximum per-period release-damper feedback multipliers.
const MIN_RELEASE_FB_MULT: f32 = 0.88;
const MAX_RELEASE_FB_MULT: f32 = 0.996;
/// Smooth crossfade duration in seconds when stealing a ringing string voice (`4 ms`).
pub(super) const VOICE_STEAL_DAMP_SECS: f32 = 0.004;
/// Top-plate wood resonance frequency multiplier relative to Helmholtz air cavity `body_fc`.
const BODY_WOOD_MODE_RATIO: f32 = 2.18;
/// Top-plate wood mode damping (`1 / Q`) and relative blend weight.
const BODY_WOOD_DAMPING_K: f32 = 1.0 / 2.6;
pub(super) const BODY_WOOD_BLEND: f32 = 0.38;
/// Subtle pitch-ordered stereo pan span (`±0.16`) keeping plucked chords wide yet mono-safe.
const POLY_PAN_SPAN: f32 = 0.16;
const MIDI_CENTER_NOTE: f32 = 60.0;
const MIDI_PAN_RANGE_NOTES: f32 = 30.0;
/// Velocity-to-brightness cutoff scaling bounds (`cutoff_hz * (BASE + SPAN * velocity)`),
/// giving warm flesh-thumb `pp` plucks (`~480 Hz`) and crisp nail/plectrum `ff` plucks (`~4.3 kHz`).
pub(super) const VEL_BRIGHTNESS_BASE: f32 = 0.14;
pub(super) const VEL_BRIGHTNESS_SPAN: f32 = 2.86;
/// Velocity-to-loop-damping scale (`1.0` at full velocity, warmer finger damping at `pp`).
pub(super) const VEL_DAMP_BASE: f32 = 1.52;
pub(super) const VEL_DAMP_SLOPE: f32 = 0.52;
/// Exponential decay base for `-60 dB` (`10^-3 = 0.001`).
const T60_ATTEN_LN: f32 = -6.907_755_4;
/// Velocity articulation bounds and harmonic weights for smooth DC-free single-period pluck wave.
const PLUCK_VEL_FLOOR: f32 = 0.18;
const INV_PLUCK_VEL_SPAN: f32 = 1.0 / (1.0 - PLUCK_VEL_FLOOR);
const MIN_EXCITER_DRIVE: f32 = 0.10;
const PLUCK_H1_BASE: f32 = 0.58;
const PLUCK_H1_VEL_DROP: f32 = 0.16;
const PLUCK_H2_BASE: f32 = 0.10;
const PLUCK_H2_VEL_GAIN: f32 = 0.18;
const PLUCK_H3_BASE: f32 = 0.05;
const PLUCK_H3_VEL_GAIN: f32 = 0.22;
const PLUCK_H4_VEL_GAIN: f32 = 0.20;
const PLUCK_H6_VEL_GAIN: f32 = 0.19;
const PLUCK_H8_VEL_GAIN: f32 = 0.16;
const PLUCK_H10_VEL_GAIN: f32 = 0.12;
const PLUCK_NOISE_BASE: f32 = 0.12;
const PLUCK_NOISE_VEL_GAIN: f32 = 0.30;

/// Computes sample-rate-invariant Helmholtz air + top-plate wood body SVF coefficients.
#[must_use]
pub(super) fn compute_body_cache(
    body_amt: f32,
    sample_rate: f32,
    body_bits: u32,
    sr_bits: u32,
) -> WaveguideBodyCache {
    let inv_sr = 1.0 / sample_rate;
    let max_body_fc = sample_rate * 0.42;
    let body_fc = (BODY_BASE_CUTOFF_HZ * libm::powf(BODY_CUTOFF_RATIO, body_amt)).min(max_body_fc);
    let body_g = crate::fast_math::fast_tan_for_filter(body_fc, inv_sr);
    let a1 = 1.0 / (1.0 + body_g * (body_g + BODY_DAMPING_K));
    let a2 = body_g * a1;
    let a3 = body_g * a2;

    let wood_fc = (body_fc * BODY_WOOD_MODE_RATIO).min(max_body_fc);
    let wood_g = crate::fast_math::fast_tan_for_filter(wood_fc, inv_sr);
    let wa1 = 1.0 / (1.0 + wood_g * (wood_g + BODY_WOOD_DAMPING_K));
    let wa2 = wood_g * wa1;
    let wa3 = wood_g * wa2;

    let mix = BODY_MIX_BASE + BODY_MIX_SPAN * body_amt;
    WaveguideBodyCache {
        body_size_bits: body_bits,
        sample_rate_bits: sr_bits,
        a1,
        a2,
        a3,
        wa1,
        wa2,
        wa3,
        mix,
    }
}

/// High-accuracy (`<= 1 ULP` / `< 2e-7` rad max error, exact unit slope at `0`) pure-`f32` `atan2(y, x)`.
#[inline]
#[must_use]
pub(super) fn atan2_exact_f32(y: f32, x: f32) -> f32 {
    const TAN_PI_8: f32 = 0.414_213_57;
    const PIO4_HI: f32 = f32::from_bits(0x3F49_0000);
    const PIO4_LO: f32 = 2.419_134e-4;
    const PIO2_HI: f32 = f32::from_bits(0x3FC9_0000);
    const PIO2_LO: f32 = 4.838_268e-4;
    const PI_HI: f32 = f32::from_bits(0x4049_0000);
    const PI_LO: f32 = 9.676_536e-4;
    const ATAN_C3: f32 = -0.333_333_34;
    const ATAN_C5: f32 = 0.2;
    const ATAN_C7: f32 = -0.142_857_15;
    const ATAN_C9: f32 = 0.097_486_04;

    let abs_y = crate::fast_math::ieee754::fast_absf(y);
    let abs_x = crate::fast_math::ieee754::fast_absf(x);
    let max_v = abs_x.max(abs_y);
    if !(max_v > 0.0 && max_v.is_finite()) {
        return 0.0;
    }
    let min_v = abs_x.min(abs_y);
    let r = min_v / max_v;
    let (shifted, u) = if r > TAN_PI_8 {
        (true, (r - 1.0) / (r + 1.0))
    } else {
        (false, r)
    };
    let u2 = u * u;
    let poly = u + u * (u2 * (ATAN_C3 + u2 * (ATAN_C5 + u2 * (ATAN_C7 + u2 * ATAN_C9))));
    let octant = if shifted {
        PIO4_HI + (poly + PIO4_LO)
    } else {
        poly
    };
    let quad1 = if abs_y > abs_x {
        (PIO2_HI - octant) + PIO2_LO
    } else {
        octant
    };
    let upper = if x < 0.0 {
        (PI_HI - quad1) + PI_LO
    } else {
        quad1
    };
    upper.copysign(y)
}

/// Computes pure-`f32` phase-delay-compensated dispersion + SR-invariant 1-pole loop damping.
#[must_use]
pub(super) fn compute_dispersion_cache(
    target_f0: f32,
    damping: f32,
    stiffness: f32,
    sample_rate: f32,
) -> WaveguideDispersionCache {
    const MIN_DISPERSION_HZ: f32 = 1.0;
    const STIFFNESS_LIMIT: f32 = 0.99;
    const HALF: f32 = 0.5;
    const TWO: f32 = 2.0;

    let sr = sample_rate.max(MIN_DISPERSION_HZ);
    let f0 = target_f0.max(MIN_DISPERSION_HZ);
    let period_samples = sr / f0;
    let omega = core::f32::consts::TAU / period_samples;
    let (sin_w, cos_w) = crate::fast_math::sincos_exact_f32(omega);
    let sin_half_w = crate::fast_math::sin_exact_f32(omega * HALF);
    let one_minus_cos_w = TWO * sin_half_w * sin_half_w;

    let g = stiffness.clamp(-STIFFNESS_LIMIT, STIFFNESS_LIMIT);
    let ap_conj_re = TWO * g + (1.0 + g * g) * cos_w;
    let ap_conj_im = (1.0 - g) * (1.0 + g) * sin_w;
    let ap_phase_lag = atan2_exact_f32(ap_conj_im, ap_conj_re);

    let damp_clamped = damping.clamp(0.0, 1.0);
    let lp_pole = if damp_clamped <= LOOP_DAMP_BYPASS_EPS {
        0.0
    } else {
        let cutoff_hz = LOOP_DAMP_MAX_HZ * libm::powf(LOOP_DAMP_MIN_RATIO, damp_clamped);
        libm::expf(-core::f32::consts::TAU * cutoff_hz / sr).clamp(0.0, MAX_LOOP_LP_POLE)
    };
    let lp_phase_lag = if lp_pole <= 0.0 {
        0.0
    } else {
        let lp_den_re = (1.0 - lp_pole) + lp_pole * one_minus_cos_w;
        let lp_den_im = lp_pole * sin_w;
        atan2_exact_f32(lp_den_im, lp_den_re)
    };

    let phase_delay_samples = if omega > 0.0 {
        ((ap_phase_lag + lp_phase_lag) / omega).max(0.0)
    } else {
        0.0
    };

    WaveguideDispersionCache {
        f0_bits: target_f0.to_bits(),
        damping_bits: damping.to_bits(),
        stiffness_bits: stiffness.to_bits(),
        sample_rate_bits: sample_rate.to_bits(),
        period_samples,
        phase_delay_samples,
        g,
        lp_pole,
    }
}

/// Computes gentle per-period finger-release feedback multiplier for a released string voice.
#[inline]
#[must_use]
pub(super) fn release_feedback_multiplier(period_samples: f32, sample_rate: f32) -> f32 {
    let period_sec = (period_samples / sample_rate.max(1.0)).max(1.0e-5);
    libm::expf(T60_ATTEN_LN * period_sec / RELEASE_DAMPER_T60_S)
        .clamp(MIN_RELEASE_FB_MULT, MAX_RELEASE_FB_MULT)
}

/// Computes velocity-adaptive exciter low-pass alpha and variance makeup factor.
#[inline]
#[must_use]
pub(super) fn velocity_exciter_lp_coeffs(
    base_cutoff_hz: f32,
    velocity: f32,
    inv_sr: f32,
    ref_var_ratio: f32,
) -> (f32, f32) {
    let cutoff = base_cutoff_hz * (VEL_BRIGHTNESS_BASE + VEL_BRIGHTNESS_SPAN * velocity);
    let alpha = (1.0 - libm::expf(-core::f32::consts::TAU * cutoff * inv_sr)).clamp(0.01, 0.99);
    let var_comp = libm::sqrtf(ref_var_ratio * (2.0 - alpha) / alpha);
    (alpha, var_comp)
}

/// Evaluates one stereo sample pair of the single-period, zero-DC, C^1-smooth velocity-articulated
/// plucked-string displacement wave plus stereo-decorrelated plectrum release texture.
#[inline]
#[must_use]
pub(super) fn compute_smooth_pluck_pair(
    rand_seed: &mut u32,
    excite_active: bool,
    (excitation_samples, excitation_total): (usize, usize),
    (exciter, velocity, lp_var_comp, makeup): (f32, f32, f32, f32),
) -> [f32; 2] {
    if !excite_active {
        return [0.0; 2];
    }
    *rand_seed = rand_seed
        .wrapping_mul(LCG_MULTIPLIER)
        .wrapping_add(LCG_INCREMENT);
    let n_mid =
        (((*rand_seed >> 16) & 0x7fff) as f32 * crate::constants::NOISE_SCALE_15BIT - 0.5) * 2.0;
    *rand_seed = rand_seed
        .wrapping_mul(LCG_MULTIPLIER)
        .wrapping_add(LCG_INCREMENT);
    let n_side =
        (((*rand_seed >> 16) & 0x7fff) as f32 * crate::constants::NOISE_SCALE_15BIT - 0.5) * 2.0;

    let total = excitation_total.max(excitation_samples).max(1) as f32;
    let progress = (1.0 - ((excitation_samples - 1) as f32 / total)).clamp(0.0, 1.0);
    let pluck_env = crate::fast_math::fast_sin_norm(0.5 * progress);
    let (s1, c1) = crate::fast_math::fast_sin_cos(core::f32::consts::TAU * progress);
    let (s2, c2) = (2.0 * s1 * c1, c1 * c1 - s1 * s1);
    let (s3, c3) = (s2 * c1 + c2 * s1, c2 * c1 - s2 * s1);
    let (s4, c4) = (2.0 * s2 * c2, c2 * c2 - s2 * s2);
    let (s6, c6) = (2.0 * s3 * c3, c3 * c3 - s3 * s3);
    let s8 = 2.0 * s4 * c4;
    let s10 = s6 * c4 + c6 * s4;

    let vel_bright = ((velocity - PLUCK_VEL_FLOOR) * INV_PLUCK_VEL_SPAN).clamp(0.0, 1.0);
    let vb2 = vel_bright * vel_bright;
    let low_harm = (PLUCK_H1_BASE - PLUCK_H1_VEL_DROP * vel_bright) * s1
        + (PLUCK_H2_BASE + PLUCK_H2_VEL_GAIN * vel_bright) * s2
        + (PLUCK_H3_BASE + PLUCK_H3_VEL_GAIN * vel_bright) * s3;
    let high_harm = vb2
        * (PLUCK_H4_VEL_GAIN * s4
            + PLUCK_H6_VEL_GAIN * s6
            + PLUCK_H8_VEL_GAIN * s8
            + PLUCK_H10_VEL_GAIN * s10);
    let pick_wave = (low_harm + high_harm) * pluck_env;

    let base_amp = exciter.max(MIN_EXCITER_DRIVE) * velocity * makeup;
    let noise_blend = PLUCK_NOISE_BASE + PLUCK_NOISE_VEL_GAIN * vb2;
    let noise_scale = base_amp * lp_var_comp * pluck_env * noise_blend;
    let body_pulse = base_amp * pick_wave;
    [
        body_pulse + (n_mid * EXCITER_MID_WEIGHT + n_side * EXCITER_SIDE_WEIGHT) * noise_scale,
        body_pulse + (n_mid * EXCITER_MID_WEIGHT - n_side * EXCITER_SIDE_WEIGHT) * noise_scale,
    ]
}

/// Processes one waveguide string sample without final saturation (used by both primary & poly).
#[inline]
pub(super) fn process_string_core(
    ch: &mut WaveguideChannel,
    raw_in: f32,
    p: &SampleLoopParams,
) -> f32 {
    let buf_len = ch.buffer.len();
    let buf_mask = buf_len - 1;
    let comb_len = ch.comb_state.len();
    let comb_mask = comb_len - 1;

    let mut x = if raw_in.is_finite() { raw_in } else { 0.0 };
    if p.excite_active {
        ch.exciter_lp_state += p.exciter_lp_alpha * (p.excite_sample - ch.exciter_lp_state);
        ch.exciter_lp2_state += p.exciter_lp_alpha * (ch.exciter_lp_state - ch.exciter_lp2_state);
        x += ch.exciter_lp2_state;
    } else {
        ch.exciter_lp_state *= 1.0 - p.exciter_lp_alpha;
        ch.exciter_lp2_state *= 1.0 - p.exciter_lp_alpha;
    }

    let comb_delay = (p.period_samples * p.pick_pos).clamp(1.0, (comb_len - 2) as f32);
    let comb_read_pos = (ch.comb_pos as f32) - comb_delay;
    let comb_idx_floor = comb_read_pos.fast_floor();
    let comb_idx_a = (comb_idx_floor as isize as usize) & comb_mask;
    let comb_idx_b = (comb_idx_a + 1) & comb_mask;
    let comb_frac = comb_read_pos - comb_idx_floor;
    let c_a = ch.comb_state[comb_idx_a];
    let delayed_comb = c_a + (ch.comb_state[comb_idx_b] - c_a) * comb_frac;

    ch.comb_state[ch.comb_pos] = x;
    ch.comb_pos = (ch.comb_pos + 1) & comb_mask;
    let excited_raw = x - delayed_comb;

    let exc_hp = excited_raw - ch.exc_dc_x + p.exciter_dc_pole * ch.exc_dc_y;
    ch.exc_dc_x = excited_raw;
    let excited_x = if exc_hp.is_finite() { exc_hp } else { 0.0 };
    ch.exc_dc_y = excited_x;

    let energy = ch.lp_state * ch.lp_state;
    let delay_mod = p.tension * energy;
    let delay_samples =
        (p.period_samples - p.phase_delay_samples - delay_mod).clamp(1.0, (buf_len - 4) as f32);

    let read_pos = (ch.write_pos as f32) - delay_samples;
    let read_idx_floor = read_pos.fast_floor();
    let idx_a = (read_idx_floor as isize as usize) & buf_mask;
    let frac = read_pos - read_idx_floor;
    let delayed = crate::dsp::hermite_interp(
        ch.buffer[idx_a.wrapping_sub(1) & buf_mask],
        ch.buffer[idx_a],
        ch.buffer[(idx_a + 1) & buf_mask],
        ch.buffer[(idx_a + 2) & buf_mask],
        frac,
    );

    let ap_out = p.g * delayed + ch.ap_state_x - p.g * ch.ap_state_y;
    ch.ap_state_x = delayed;
    ch.ap_state_y = ap_out;

    let lp = (1.0 - p.lp_pole) * ap_out + p.lp_pole * ch.lp_state;
    ch.lp_state = if lp.is_finite() { lp } else { 0.0 };

    let lp_clean = if p.tension > 1e-5 {
        ch.loop_dc_mean += p.tension_dc_leak * (ch.lp_state - ch.loop_dc_mean);
        ch.lp_state - ch.loop_dc_mean
    } else {
        ch.loop_dc_mean = 0.0;
        ch.lp_state
    };

    ch.buffer[ch.write_pos] = excited_x + lp_clean * p.feedback;
    ch.write_pos = (ch.write_pos + 1) & buf_mask;

    let string_out =
        p.dry_sample * (1.0 - p.mix) + (lp_clean + excited_x * PICK_TRANSIENT_BLEND) * p.mix;

    // Coupled Helmholtz cavity (`v1`) + top-plate wood resonance (`wv1`).
    let v3 = string_out - ch.body_ic2eq;
    let v1 = p.body.a1 * ch.body_ic1eq + p.body.a2 * v3;
    let v2 = ch.body_ic2eq + p.body.a2 * ch.body_ic1eq + p.body.a3 * v3;
    ch.body_ic1eq = 2.0 * v1 - ch.body_ic1eq;
    ch.body_ic2eq = 2.0 * v2 - ch.body_ic2eq;

    let wv3 = string_out - ch.wood_ic2eq;
    let wv1 = p.body.wa1 * ch.wood_ic1eq + p.body.wa2 * wv3;
    let wv2 = ch.wood_ic2eq + p.body.wa2 * ch.wood_ic1eq + p.body.wa3 * wv3;
    ch.wood_ic1eq = 2.0 * wv1 - ch.wood_ic1eq;
    ch.wood_ic2eq = 2.0 * wv2 - ch.wood_ic2eq;

    let wet = string_out + (v1 + wv1 * BODY_WOOD_BLEND) * p.body.mix;
    ch.tone_state = wet * p.tone_coeff + ch.tone_state * (1.0 - p.tone_coeff);
    ch.tone_state
}

/// Independent stereo polyphonic plucked-string voice allocated on heap at node setup.
#[derive(Debug, Clone)]
pub(super) struct WaveguidePolyVoice {
    pub active: bool,
    pub released: bool,
    pub note: u8,
    pub midi_channel: u8,
    pub base_freq: f32,
    pub velocity: f32,
    pub age: u64,
    pub excitation_samples: usize,
    pub excitation_total: usize,
    pub onset_delay: usize,
    pub ring_hold_samples: usize,
    pub steal_damp_rem: usize,
    pub last_peak: f32,
    pub pan_gains: [f32; 2],
    pub rand_seed: u32,
    pub disp_cache: WaveguideDispersionCache,
    pub stereo: [WaveguideChannel; 2],
}

impl WaveguidePolyVoice {
    #[must_use]
    pub(super) fn new(seed_offset: u32) -> Self {
        Self {
            active: false,
            released: false,
            note: 60,
            midi_channel: 0,
            base_freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            velocity: 1.0,
            age: 0,
            excitation_samples: 0,
            excitation_total: 0,
            onset_delay: 0,
            ring_hold_samples: 0,
            steal_damp_rem: 0,
            last_peak: 0.0,
            pan_gains: [1.0, 1.0],
            rand_seed: 0x517C_C1B7_u32.wrapping_add(seed_offset.wrapping_mul(0x9E37_79B9)),
            disp_cache: WaveguideDispersionCache::default(),
            stereo: [WaveguideChannel::default(), WaveguideChannel::default()],
        }
    }

    pub(super) fn clear(&mut self, seed_offset: u32) {
        self.active = false;
        self.released = false;
        self.excitation_samples = 0;
        self.excitation_total = 0;
        self.onset_delay = 0;
        self.ring_hold_samples = 0;
        self.steal_damp_rem = 0;
        self.last_peak = 0.0;
        self.rand_seed = 0x517C_C1B7_u32.wrapping_add(seed_offset.wrapping_mul(0x9E37_79B9));
        self.disp_cache = WaveguideDispersionCache::default();
        self.stereo[0].clear_state();
        self.stereo[1].clear_state();
    }

    pub(super) fn trigger(
        &mut self,
        (note, midi_channel, base_freq, velocity): (u8, u8, f32, f32),
        (onset_delay, age, sample_rate, was_ringing): (usize, u64, f32, bool),
    ) {
        let max_pluck = ((sample_rate * MAX_PLUCK_DURATION_S).fast_round() as usize).max(16);
        let period = (sample_rate / base_freq.clamp(MIN_PLUCK_FREQ_HZ, MAX_PLUCK_FREQ_HZ)) as usize;
        let burst = ((period * 9) / 10).clamp(16, max_pluck);
        if was_ringing {
            let damp_len = ((sample_rate * VOICE_STEAL_DAMP_SECS).fast_round() as usize).max(16);
            self.steal_damp_rem = damp_len;
        } else {
            self.stereo[0].clear_state();
            self.stereo[1].clear_state();
            self.steal_damp_rem = 0;
        }
        self.stereo[0].exciter_lp_state = 0.0;
        self.stereo[0].exciter_lp2_state = 0.0;
        self.stereo[1].exciter_lp_state = 0.0;
        self.stereo[1].exciter_lp2_state = 0.0;
        let pan = ((f32::from(note) - MIDI_CENTER_NOTE) / MIDI_PAN_RANGE_NOTES).clamp(-1.0, 1.0)
            * POLY_PAN_SPAN;
        let angle = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
        let norm = core::f32::consts::SQRT_2;
        let (sin_a, cos_a) = crate::fast_math::fast_sin_cos(angle);
        self.pan_gains = [cos_a * norm, sin_a * norm];
        self.active = true;
        self.released = false;
        self.note = note;
        self.midi_channel = midi_channel;
        self.base_freq = base_freq;
        self.velocity = velocity;
        self.age = age;
        self.excitation_samples = burst;
        self.excitation_total = burst.max(1);
        self.onset_delay = onset_delay;
        self.ring_hold_samples = (period + 128).min(DELAY_BUFFER_LEN);
        self.last_peak = velocity;
    }

    #[inline]
    pub(super) fn sample_excite_pair(
        &mut self,
        excite_active: bool,
        exciter: f32,
        lp_var_comp: f32,
        makeup: f32,
    ) -> [f32; 2] {
        compute_smooth_pluck_pair(
            &mut self.rand_seed,
            excite_active,
            (self.excitation_samples, self.excitation_total),
            (exciter, self.velocity, lp_var_comp, makeup),
        )
    }

    pub(super) fn update_ring_hold(&mut self, block_peak: f32, frames: usize) {
        self.last_peak = block_peak;
        self.onset_delay = 0;
        if self.excitation_samples > 0 || block_peak > RING_ENERGY_SILENCE_EPSILON {
            let hold = ((self.disp_cache.period_samples as usize) + 64).clamp(64, DELAY_BUFFER_LEN);
            self.ring_hold_samples = hold;
        } else {
            self.ring_hold_samples = self.ring_hold_samples.saturating_sub(frames);
            if self.ring_hold_samples == 0 {
                self.active = false;
                self.released = false;
                self.stereo[0].clear_state();
                self.stereo[1].clear_state();
            }
        }
    }
}

/// Pre-allocates the supplemental polyphonic string bank.
#[must_use]
pub(super) fn alloc_poly_voices() -> Vec<WaveguidePolyVoice> {
    let mut v = vec![];
    v.reserve_exact(MAX_POLY_WAVEGUIDE_VOICES);
    for idx in 0..MAX_POLY_WAVEGUIDE_VOICES {
        v.push(WaveguidePolyVoice::new(idx as u32));
    }
    v
}

/// Selects the optimal polyphonic voice slot for a new `NoteOn` without heap allocation.
#[must_use]
pub(super) fn select_poly_slot(voices: &[WaveguidePolyVoice], note: u8, channel: u8) -> usize {
    if let Some(idx) = voices
        .iter()
        .position(|v| v.active && v.note == note && v.midi_channel == channel)
    {
        return idx;
    }
    if let Some(idx) = voices.iter().position(|v| !v.active) {
        return idx;
    }
    voices
        .iter()
        .enumerate()
        .filter(|(_, v)| v.released)
        .min_by(|(_, a), (_, b)| {
            a.last_peak
                .total_cmp(&b.last_peak)
                .then_with(|| a.age.cmp(&b.age))
        })
        .or_else(|| voices.iter().enumerate().min_by_key(|(_, v)| v.age))
        .map_or(0, |(idx, _)| idx)
}

/// Pre-block snapshot of `WaveguideNode` parameter smoothers shared across supplemental poly voices.
#[derive(Debug, Clone)]
pub(super) struct PolyWaveguideSmoothers {
    pub damping: GraphParameterSmoother,
    pub feedback: GraphParameterSmoother,
    pub stiffness: GraphParameterSmoother,
    pub pick_pos: GraphParameterSmoother,
    pub tension: GraphParameterSmoother,
    pub mix: GraphParameterSmoother,
}

impl PolyWaveguideSmoothers {
    #[inline]
    #[must_use]
    const fn all_settled(&self) -> bool {
        self.damping.is_settled()
            && self.feedback.is_settled()
            && self.stiffness.is_settled()
            && self.pick_pos.is_settled()
            && self.tension.is_settled()
            && self.mix.is_settled()
    }
}

impl super::WaveguideNode {
    pub(super) fn mix_poly_voices(
        &mut self,
        raw_out: &mut [f32],
        frames: usize,
        chan_count: usize,
        smoothers: PolyWaveguideSmoothers,
        (sample_rate, pitch_ratio, max_f0): (f32, f32, f32),
        (tone_coeff, exciter_dc_pole, tension_dc_leak, body): (f32, f32, f32, WaveguideBodyCache),
    ) {
        let inv_sr = 1.0 / sample_rate;
        let exciter = self.exciter;
        let settled = smoothers.all_settled();
        let active_ch = chan_count.min(2);

        for pv in &mut self.poly_voices {
            if !pv.active {
                continue;
            }
            let raw_f0 = pv.base_freq * pitch_ratio;
            let target_f0 = if raw_f0.is_finite() {
                raw_f0.clamp(MIN_WAVEGUIDE_F0_HZ, max_f0)
            } else {
                MIN_WAVEGUIDE_F0_HZ
            };
            let vel_damp_scale = VEL_DAMP_BASE - VEL_DAMP_SLOPE * pv.velocity;
            let (exc_lp_alpha, lp_var_comp) = velocity_exciter_lp_coeffs(
                EXCITER_LP_CUTOFF_HZ,
                pv.velocity,
                inv_sr,
                EXCITER_LP_REF_VAR_RATIO,
            );
            let mut voice_sm = smoothers.clone();
            let mut voice_peak = 0.0_f32;
            for i in 0..frames {
                let (cur_damp, cur_fb, cur_stiff, s_pick, s_tension, s_mix) = if settled {
                    (
                        voice_sm.damping.current_value,
                        voice_sm.feedback.current_value,
                        voice_sm.stiffness.current_value,
                        voice_sm.pick_pos.current_value,
                        voice_sm.tension.current_value,
                        voice_sm.mix.current_value,
                    )
                } else {
                    (
                        voice_sm.damping.next_value(),
                        voice_sm.feedback.next_value(),
                        voice_sm.stiffness.next_value(),
                        voice_sm.pick_pos.next_value(),
                        voice_sm.tension.next_value(),
                        voice_sm.mix.next_value(),
                    )
                };
                let pv_damp = (cur_damp * vel_damp_scale).clamp(0.0, 0.995);
                if pv.disp_cache.f0_bits != target_f0.to_bits()
                    || pv.disp_cache.damping_bits != pv_damp.to_bits()
                    || pv.disp_cache.stiffness_bits != cur_stiff.to_bits()
                    || pv.disp_cache.sample_rate_bits != sample_rate.to_bits()
                {
                    pv.disp_cache =
                        compute_dispersion_cache(target_f0, pv_damp, cur_stiff, sample_rate);
                }
                let disp = pv.disp_cache;
                let s_fb = cur_fb.clamp(0.0, 0.999);
                let base_fb = if pv.released {
                    s_fb * release_feedback_multiplier(disp.period_samples, sample_rate)
                } else {
                    s_fb
                };
                let excite_active = pv.excitation_samples > 0 && i >= pv.onset_delay;
                let pair = pv.sample_excite_pair(
                    excite_active,
                    exciter,
                    lp_var_comp,
                    EXCITER_WARMTH_MAKEUP,
                );
                let eff_fb = if pv.steal_damp_rem > 0 {
                    pv.steal_damp_rem -= 1;
                    base_fb * STEAL_LOOP_DAMP_MULT
                } else {
                    base_fb
                };
                for ch in 0..active_ch {
                    let p = SampleLoopParams {
                        period_samples: disp.period_samples,
                        phase_delay_samples: disp.phase_delay_samples,
                        g: disp.g,
                        lp_pole: disp.lp_pole,
                        feedback: eff_fb,
                        pick_pos: s_pick,
                        tension: s_tension,
                        mix: s_mix,
                        dry_sample: 0.0,
                        tone_coeff,
                        excite_active,
                        excite_sample: pair[ch],
                        exciter_lp_alpha: exc_lp_alpha,
                        exciter_dc_pole,
                        tension_dc_leak,
                        body,
                    };
                    let y = process_string_core(&mut pv.stereo[ch], 0.0, &p) * pv.pan_gains[ch];
                    raw_out[i * chan_count + ch] += y;
                    voice_peak = voice_peak.max(y.abs()).max(pv.stereo[ch].lp_state.abs());
                }
                if excite_active {
                    pv.excitation_samples = pv.excitation_samples.saturating_sub(1);
                }
            }
            pv.update_ring_hold(voice_peak, frames);
        }
    }
}

/// Per-channel delay line, loop damping/dispersion, and dual-mode wooden soundboard state.
#[derive(Debug, Clone)]
pub struct WaveguideChannel {
    pub(super) buffer: Vec<f32>,
    pub(super) write_pos: usize,
    pub(super) lp_state: f32,
    pub(super) ap_state_x: f32,
    pub(super) ap_state_y: f32,
    pub(super) comb_state: Vec<f32>,
    pub(super) comb_pos: usize,
    pub(super) tone_state: f32,
    pub(super) body_ic1eq: f32,
    pub(super) body_ic2eq: f32,
    pub(super) wood_ic1eq: f32,
    pub(super) wood_ic2eq: f32,
    pub(super) exciter_lp_state: f32,
    pub(super) exciter_lp2_state: f32,
    pub(super) exc_dc_x: f32,
    pub(super) exc_dc_y: f32,
    pub(super) loop_dc_mean: f32,
    out_dc_x: f32,
    out_dc_y: f32,
    out_dc2_x: f32,
    out_dc2_y: f32,
    sb_ap_x: [f32; SOUNDBOARD_AP_STAGES],
    sb_ap_y: [f32; SOUNDBOARD_AP_STAGES],
}

const SOUNDBOARD_AP_STAGES: usize = 3;

impl Default for WaveguideChannel {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; DELAY_BUFFER_LEN],
            write_pos: 0,
            lp_state: 0.0,
            ap_state_x: 0.0,
            ap_state_y: 0.0,
            comb_state: vec![0.0; DELAY_BUFFER_LEN],
            comb_pos: 0,
            tone_state: 0.0,
            body_ic1eq: 0.0,
            body_ic2eq: 0.0,
            wood_ic1eq: 0.0,
            wood_ic2eq: 0.0,
            exciter_lp_state: 0.0,
            exciter_lp2_state: 0.0,
            exc_dc_x: 0.0,
            exc_dc_y: 0.0,
            loop_dc_mean: 0.0,
            out_dc_x: 0.0,
            out_dc_y: 0.0,
            out_dc2_x: 0.0,
            out_dc2_y: 0.0,
            sb_ap_x: [0.0; SOUNDBOARD_AP_STAGES],
            sb_ap_y: [0.0; SOUNDBOARD_AP_STAGES],
        }
    }
}

impl WaveguideChannel {
    pub(super) fn clear_loop_state(&mut self) {
        self.buffer.fill(0.0);
        self.write_pos = 0;
        self.lp_state = 0.0;
        self.ap_state_x = 0.0;
        self.ap_state_y = 0.0;
        self.comb_state.fill(0.0);
        self.comb_pos = 0;
        self.tone_state = 0.0;
        self.body_ic1eq = 0.0;
        self.body_ic2eq = 0.0;
        self.wood_ic1eq = 0.0;
        self.wood_ic2eq = 0.0;
        self.exciter_lp_state = 0.0;
        self.exciter_lp2_state = 0.0;
        self.exc_dc_x = 0.0;
        self.exc_dc_y = 0.0;
        self.loop_dc_mean = 0.0;
    }

    pub(super) fn clear_state(&mut self) {
        self.clear_loop_state();
        self.out_dc_x = 0.0;
        self.out_dc_y = 0.0;
        self.out_dc2_x = 0.0;
        self.out_dc2_y = 0.0;
        self.sb_ap_x = [0.0; SOUNDBOARD_AP_STAGES];
        self.sb_ap_y = [0.0; SOUNDBOARD_AP_STAGES];
    }

    #[inline]
    pub(super) fn apply_output_dc_block(&mut self, pre_dc: f32, pole: f32) -> f32 {
        let dc1 = pre_dc - self.out_dc_x + pole * self.out_dc_y;
        self.out_dc_x = pre_dc;
        let dc1_clean = if dc1.is_finite() { dc1 } else { 0.0 };
        self.out_dc_y = dc1_clean;
        let dc2 = dc1_clean - self.out_dc2_x + pole * self.out_dc2_y;
        self.out_dc2_x = dc1_clean;
        let dc2_clean = if dc2.is_finite() { dc2 } else { 0.0 };
        self.out_dc2_y = dc2_clean;
        dc2_clean
    }
}

/// Applies mono-compatible exact-quadrature 3-stage allpass acoustic soundboard stereo
/// decorrelation (`|L| == |R|` and `|Mid'(w)| == 1.0000` at every frequency).
///
/// Uses a 3-stage identical first-order allpass cascade (`Mid' = P^2(Mid)`,
/// `Side' = Side + 0.5*g*(P(Mid) - P^3(Mid))`) so Mid and Side are in exact `-90°` quadrature
/// at every frequency (`0.00 dB` L/R energy balance and mono-sum identity).
#[inline]
pub(super) fn apply_soundboard_stereo_frame(
    channels: &mut [WaveguideChannel],
    in_l: f32,
    in_r: f32,
    inv_sr: f32,
) -> (f32, f32) {
    const SOUNDBOARD_QUADRATURE_HZ: f32 = 620.0;
    const SOUNDBOARD_HALF_SIDE_GAIN: f32 = 0.21;

    let in_m = f32::midpoint(in_l, in_r);
    let in_s = (in_l - in_r) * 0.5;
    let x0 = if in_m.is_finite() { in_m } else { 0.0 };
    let g_ap = crate::fast_math::fast_tan_for_filter(SOUNDBOARD_QUADRATURE_HZ, inv_sr);
    let a = (g_ap - 1.0) / (g_ap + 1.0);

    let ch0 = &mut channels[0];
    let p1 = a * (x0 - ch0.sb_ap_y[0]) + ch0.sb_ap_x[0];
    ch0.sb_ap_x[0] = x0;
    ch0.sb_ap_y[0] = p1;

    let p2 = a * (p1 - ch0.sb_ap_y[1]) + ch0.sb_ap_x[1];
    ch0.sb_ap_x[1] = p1;
    ch0.sb_ap_y[1] = p2;

    let p3 = a * (p2 - ch0.sb_ap_y[2]) + ch0.sb_ap_x[2];
    ch0.sb_ap_x[2] = p2;
    ch0.sb_ap_y[2] = p3;

    let side = in_s + (p1 - p3) * SOUNDBOARD_HALF_SIDE_GAIN;
    let out_l = p2 + side;
    let out_r = p2 - side;
    if out_l.is_finite() && out_r.is_finite() {
        (out_l, out_r)
    } else {
        ch0.sb_ap_x = [0.0; SOUNDBOARD_AP_STAGES];
        ch0.sb_ap_y = [0.0; SOUNDBOARD_AP_STAGES];
        (x0, x0)
    }
}
