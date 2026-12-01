//! Stereo multi-tap early reflections and 1980s nonlinear gated-reverb envelope.

use super::fdn::{
    DEFAULT_FEEDBACK, MAX_DECAY, RT60_ACTIVE_THRESHOLD_SECONDS, sanitize_reverb_sample_rate_f32,
};
use crate::fast_math::FastMathExt;

/// Number of discrete asymmetric stereo room reflection taps per channel.
pub const NUM_ER_TAPS: usize = 8;
/// Milliseconds-to-seconds scale factor.
const MS_TO_SECONDS: f32 = 0.001;
/// Asymmetric prime-like left-channel early-reflection tap times in ms (`7..48 ms`).
pub const ER_TAP_TIMES_L_MS: [f32; NUM_ER_TAPS] = [7.3, 11.9, 17.3, 23.1, 29.7, 35.9, 41.3, 46.7];
/// Asymmetric prime-like right-channel early-reflection tap times in ms (`7..48 ms`).
pub const ER_TAP_TIMES_R_MS: [f32; NUM_ER_TAPS] = [8.9, 13.7, 19.1, 25.7, 31.3, 37.9, 43.1, 47.9];
/// Inverse-distance alternating-polarity gains for left early reflections (calibrated `~unity` RMS).
const ER_TAP_GAINS_L: [f32; NUM_ER_TAPS] = [0.52, -0.43, 0.37, 0.31, -0.27, 0.23, -0.19, 0.16];
/// Inverse-distance alternating-polarity gains for right early reflections (calibrated `~unity` RMS).
const ER_TAP_GAINS_R: [f32; NUM_ER_TAPS] = [0.50, 0.42, -0.36, -0.30, 0.26, -0.22, 0.19, -0.15];
/// Bitmask selecting opposite-wall cross-reflection taps (`taps 2, 5, 7`) for natural stereo localization.
const ER_CROSS_WALL_MASK: u8 = (1 << 2) | (1 << 5) | (1 << 7);
/// Base factor when scaling early-reflection geometry with room `size`.
const ER_SIZE_BASE: f32 = 0.65;
/// Room `size` sensitivity of early-reflection tap times (`0.65 + 0.35 * size == 1.0` at `size = 1.0`).
const ER_SIZE_SLOPE: f32 = 0.35;
/// Minimum clamped geometry multiplier on early-reflection tap times.
const ER_SIZE_MIN_MULT: f32 = 0.55;
/// Maximum clamped geometry multiplier on early-reflection tap times (preserves `7..48 ms` character).
const ER_SIZE_MAX_MULT: f32 = 1.35;

/// Minimum gated-reverb hold time (seconds) when driven by `rt60 > 0.01` (`80 ms`).
pub const GATED_MIN_RT60_HOLD_SECS: f32 = 0.080;
/// Maximum gated-reverb hold time (seconds) when driven by `rt60 > 0.01` (`600 ms`).
pub const GATED_MAX_RT60_HOLD_SECS: f32 = 0.600;
/// Base gated-reverb hold time (seconds) when driven by `decay` (`120 ms` at `decay == 0.0`).
pub const GATED_BASE_DECAY_HOLD_SECS: f32 = 0.120;
/// Additional gated-reverb hold span (seconds) scaled by `decay` (`+360 ms` at `decay == 1.0`).
pub const GATED_SPAN_DECAY_HOLD_SECS: f32 = 0.360;
/// Click-free raised-cosine gate close duration in seconds (`35 ms`).
pub const GATED_CLOSE_SECS: f32 = 0.035;
/// Extra safety margin (seconds) added to `tail_samples_impl` for gated reverb closeout.
pub const GATED_TAIL_MARGIN_SECS: f32 = 0.025;
/// Fast click-free gate attack time constant in seconds (`1.6 ms`).
const GATED_OPEN_SECS: f32 = 0.001_6;
/// Input transient trigger threshold (`~ -42 dBFS`) arming the gated reverb hold timer.
pub const GATED_TRIGGER_THRESHOLD: f32 = 0.008;
/// Fast detector attack time constant in seconds (`0.4 ms`).
const GATED_DET_ATTACK_SECS: f32 = 0.000_4;
/// Fast detector release time constant in seconds (`2.0 ms`) so short hits time their hold accurately.
const GATED_DET_RELEASE_SECS: f32 = 0.002;
/// Midpoint / raised-cosine half factor.
const HALF: f32 = 0.5;
/// Sustained FDN tank feedback while the nonlinear gate is open, producing a flat, dense bloom.
pub const GATED_OPEN_TANK_FEEDBACK: f32 = 0.955;
/// Attenuated FDN tank feedback while the nonlinear gate is shut so residual energy clears rapidly.
pub const GATED_CLOSED_TANK_FEEDBACK: f32 = 0.35;
/// Base nonlinear early-reflection cluster weight inside [`super::ReverbMode::Gated`].
pub const GATED_BASE_ER_BLEND: f32 = 0.45;
/// Additional `er_level`-controlled early cluster boost in [`super::ReverbMode::Gated`].
pub const GATED_EXTRA_ER_BLEND: f32 = 0.50;
/// Output gain compensation giving [`super::ReverbMode::Gated`] a bold studio drum bloom.
pub const GATED_CLUSTER_GAIN: f32 = 1.25;

/// Precomputed integer sample offsets for the 8-tap stereo early-reflection network.
#[derive(Debug, Clone, Copy)]
pub struct EarlyReflectionOffsets {
    taps_l: [usize; NUM_ER_TAPS],
    taps_r: [usize; NUM_ER_TAPS],
}

impl EarlyReflectionOffsets {
    /// Computes stereo early-reflection sample offsets anchored behind `pre_delay_samples`
    /// and clamped safely to `buf_len - 1` (power-of-two ring buffer).
    #[inline]
    #[must_use]
    pub fn compute(pre_delay_samples: usize, size: f32, sample_rate: f32, buf_len: usize) -> Self {
        let sr = sanitize_reverb_sample_rate_f32(sample_rate);
        let clean_size = if size.is_finite() { size } else { 1.0 };
        let geom =
            (ER_SIZE_BASE + ER_SIZE_SLOPE * clean_size).clamp(ER_SIZE_MIN_MULT, ER_SIZE_MAX_MULT);
        let ms_to_samples = MS_TO_SECONDS * sr * geom;
        let max_offset = buf_len.saturating_sub(1).max(1);
        let taps_l = core::array::from_fn(|k| {
            let extra = ((ER_TAP_TIMES_L_MS[k] * ms_to_samples).fast_round() as usize).max(1);
            pre_delay_samples.saturating_add(extra).min(max_offset)
        });
        let taps_r = core::array::from_fn(|k| {
            let extra = ((ER_TAP_TIMES_R_MS[k] * ms_to_samples).fast_round() as usize).max(1);
            pre_delay_samples.saturating_add(extra).min(max_offset)
        });
        Self { taps_l, taps_r }
    }

    /// Reads the 8-tap stereo early-reflection cluster from `pre_delay_l`/`pre_delay_r`.
    #[inline(always)]
    #[must_use]
    pub fn sample(
        &self,
        pre_delay_l: &[f32],
        pre_delay_r: &[f32],
        last_write_idx: usize,
        mask: usize,
    ) -> (f32, f32) {
        let mut sum_l = 0.0_f32;
        let mut sum_r = 0.0_f32;
        for k in 0..NUM_ER_TAPS {
            let idx_l = last_write_idx.wrapping_sub(self.taps_l[k]) & mask;
            let idx_r = last_write_idx.wrapping_sub(self.taps_r[k]) & mask;
            let cross = (ER_CROSS_WALL_MASK & (1u8 << k)) != 0;
            let src_l = if cross {
                pre_delay_r[idx_l]
            } else {
                pre_delay_l[idx_l]
            };
            let src_r = if cross {
                pre_delay_l[idx_r]
            } else {
                pre_delay_r[idx_r]
            };
            sum_l += ER_TAP_GAINS_L[k] * src_l;
            sum_r += ER_TAP_GAINS_R[k] * src_r;
        }
        (sum_l, sum_r)
    }
}

/// Computes the 1980s nonlinear gated-reverb hold duration in seconds from `rt60` and `decay`.
///
/// - When `rt60 > 0.01`, maps to `rt60.clamp(0.080, 0.600)` (`80..600 ms`).
/// - Otherwise maps to `0.120 + decay * 0.360` (`120..480 ms`).
#[inline]
#[must_use]
pub const fn compute_gated_hold_seconds(rt60: f32, decay: f32) -> f32 {
    if rt60.is_finite() && rt60 > RT60_ACTIVE_THRESHOLD_SECONDS {
        rt60.clamp(GATED_MIN_RT60_HOLD_SECS, GATED_MAX_RT60_HOLD_SECS)
    } else {
        let d = if decay.is_finite() {
            decay.clamp(0.0, MAX_DECAY)
        } else {
            DEFAULT_FEEDBACK
        };
        GATED_BASE_DECAY_HOLD_SECS + d * GATED_SPAN_DECAY_HOLD_SECS
    }
}

/// Input-triggered hold + raised-cosine `35 ms` close envelope for [`super::ReverbMode::Gated`].
#[derive(Debug, Clone, Copy)]
pub struct GatedReverbEnvelope {
    /// Remaining samples in the open hold phase.
    pub hold_remaining: usize,
    /// Instantaneous linear gate gain (`0.0..=1.0`).
    pub gain: f32,
    /// Gate gain captured when `hold_remaining` expired, scaling the raised-cosine close.
    pub close_start_gain: f32,
    /// Normalized progress `[0.0, 1.0]` through the `35 ms` raised-cosine release ramp.
    pub close_progress: f32,
    /// Fast input transient detector envelope.
    pub det_env: f32,
}

impl Default for GatedReverbEnvelope {
    fn default() -> Self {
        Self::new()
    }
}

impl GatedReverbEnvelope {
    /// Creates a closed, silent gated-reverb envelope.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hold_remaining: 0,
            gain: 0.0,
            close_start_gain: 0.0,
            close_progress: 1.0,
            det_env: 0.0,
        }
    }

    /// Resets the detector, hold counter, and gate envelope to exact silence.
    #[inline]
    pub const fn reset(&mut self) {
        self.hold_remaining = 0;
        self.gain = 0.0;
        self.close_start_gain = 0.0;
        self.close_progress = 1.0;
        self.det_env = 0.0;
    }

    /// Advances the input-triggered hold + `35 ms` raised-cosine close gate by one sample.
    #[inline(always)]
    pub fn step(
        &mut self,
        trig_l: f32,
        trig_r: f32,
        rt60: f32,
        decay: f32,
        sample_rate: f32,
    ) -> f32 {
        let sr = sanitize_reverb_sample_rate_f32(sample_rate);
        let inv_sr = 1.0 / sr;
        let peak = trig_l.abs().max(trig_r.abs());
        let clean_peak = if peak.is_finite() { peak } else { 0.0 };
        let det_alpha = if clean_peak > self.det_env {
            (inv_sr / GATED_DET_ATTACK_SECS).min(1.0)
        } else {
            (inv_sr / GATED_DET_RELEASE_SECS).min(1.0)
        };
        self.det_env += det_alpha * (clean_peak - self.det_env);
        if !self.det_env.is_finite() {
            self.det_env = 0.0;
        }

        if clean_peak > GATED_TRIGGER_THRESHOLD || self.det_env > GATED_TRIGGER_THRESHOLD {
            let hold_secs = compute_gated_hold_seconds(rt60, decay);
            let target_hold = ((hold_secs * sr).fast_round() as usize).max(1);
            if target_hold > self.hold_remaining {
                self.hold_remaining = target_hold;
            }
            self.close_progress = 0.0;
        }

        if self.hold_remaining > 0 {
            self.hold_remaining -= 1;
            let open_step = (inv_sr / GATED_OPEN_SECS).min(1.0);
            self.gain += open_step * (1.0 - self.gain);
            self.close_start_gain = self.gain;
            self.close_progress = 0.0;
        } else if self.close_progress < 1.0 {
            let close_step = inv_sr / (GATED_CLOSE_SECS.max(MS_TO_SECONDS));
            self.close_progress = (self.close_progress + close_step).min(1.0);
            if self.close_progress >= 1.0 {
                self.gain = 0.0;
            } else {
                let raised_cos = HALF
                    * (1.0
                        + crate::fast_math::cos_exact_f32(
                            core::f32::consts::PI * self.close_progress,
                        ));
                self.gain = self.close_start_gain * raised_cos;
            }
        } else {
            self.gain = 0.0;
        }
        if self.gain.is_finite() {
            self.gain.clamp(0.0, 1.0)
        } else {
            self.gain = 0.0;
            0.0
        }
    }
}
