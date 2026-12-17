//! Feedback Delay Network (FDN) reverberator implementation.
//!
//! Includes 4 series input Schroeder allpass diffusers, quadrature LFO fractional
//! delay modulation, and multi-band decay crossover.

use alloc::{vec, vec::Vec};

use super::early::GatedReverbEnvelope;
use crate::fast_math::FastMathExt;

/// Minimum supported physical sample rate for reverb tank DSP in Hz.
pub const MIN_REVERB_SAMPLE_RATE_HZ: f32 = 8_000.0;
/// Maximum supported physical sample rate for reverb tank DSP in Hz.
pub const MAX_REVERB_SAMPLE_RATE_HZ: f32 = 384_000.0;
/// Default physical sample rate for reverb tank DSP in Hz.
pub const DEFAULT_REVERB_SAMPLE_RATE_HZ: f32 = 44_100.0;
pub const DEFAULT_SAMPLE_RATE: f32 = DEFAULT_REVERB_SAMPLE_RATE_HZ;
pub const NUM_FDN_LINES: usize = 8;
pub const NUM_INPUT_DIFFUSERS: usize = 4;
pub const MAX_SR_SCALE: usize = 5;
/// Pre-allocated delay buffer multiplier supporting `size <= 2.0` up to `192 kHz` with zero RT allocs.
pub const MAX_BUFFER_SCALE: usize = if cfg!(target_os = "none") {
    MAX_SR_SCALE
} else {
    MAX_SR_SCALE * 2
};

/// Prime delay lengths (at 44.1 kHz) for the 4 series input Schroeder allpass diffusers.
pub const DIFFUSER_BASE_SIZES: [usize; NUM_INPUT_DIFFUSERS] = [142, 107, 379, 277];
/// Schroeder allpass diffusion feedback/feedforward gain ($g = 0.7$).
pub const ALLPASS_DIFFUSION_GAIN: f32 = 0.7;
/// Higher studio plate input allpass diffusion gain ($g = 0.75$).
pub const PLATE_ALLPASS_GAIN: f32 = 0.75;
/// Dense 1980s nonlinear gated-reverb input allpass diffusion gain ($g = 0.76$).
pub const GATED_ALLPASS_GAIN: f32 = 0.76;
/// Tighter FDN modal delay multiplier for [`super::ReverbMode::Plate`] (`0.72 * size`).
pub const PLATE_SIZE_SCALE: f32 = 0.72;
/// Compact high-density cluster delay multiplier for [`super::ReverbMode::Gated`] (`0.65 * size`).
pub const GATED_SIZE_SCALE: f32 = 0.65;
/// Elevated studio plate high-frequency damping shelf multiplier for airy onset sheen.
pub const PLATE_HF_SHEEN_MULT: f32 = 1.85;
/// Base prime delay lengths (at 44.1 kHz) for the 8-line Householder FDN, log-spaced with
/// strictly increasing pairwise differences to avoid arithmetic-progression modal degeneracies.
pub const FDN_BASE_SIZES: [usize; NUM_FDN_LINES] = [1117, 1301, 1543, 1823, 2143, 2503, 2897, 3313];

/// Per-line irrational LFO frequency multipliers for decorrelated modulation.
pub const FDN_LFO_RATE_MULTS: [f32; NUM_FDN_LINES] =
    [0.83, 1.07, 1.31, 1.57, 1.81, 2.11, 2.41, 2.77];
pub const LOW_CROSSOVER_HZ: f32 = 250.0;
pub const DEFAULT_FEEDBACK: f32 = 0.5;
pub const DEFAULT_DAMPING: f32 = 0.5;
pub const DEFAULT_MOD_RATE_HZ: f32 = 0.35;
pub const DEFAULT_MOD_DEPTH_SAMPLES: f32 = 1.8;
pub const DEFAULT_LOW_RT60_MULT: f32 = 1.0;
pub const DEFAULT_HIGH_DAMPING_HZ: f32 = 6800.0;
/// Default physical RT60 override in seconds (`0.0` = disabled, uses legacy `decay`).
pub const DEFAULT_RT60_SECONDS: f32 = 0.0;
/// Minimum `rt60` parameter value in seconds.
pub const MIN_RT60_SECONDS: f32 = 0.0;
/// Maximum `rt60` parameter value in seconds.
pub const MAX_RT60_SECONDS: f32 = 30.0;
/// Threshold above which `rt60` activates exact per-line physical `10^(-3 * d_i / (f_s * rt60))` gains.
pub const RT60_ACTIVE_THRESHOLD_SECONDS: f32 = 0.01;
/// Default room/tank size scale (`1.0` = canonical FDN prime geometry).
pub const DEFAULT_SIZE: f32 = 1.0;
/// Minimum `size` scale factor.
pub const MIN_SIZE: f32 = 0.25;
/// Maximum `size` scale factor.
pub const MAX_SIZE: f32 = 2.0;
/// Default discrete stereo early-reflection blend level (`0.0` = bypassed).
pub const DEFAULT_ER_LEVEL: f32 = 0.0;
/// Minimum `er_level` value.
pub const MIN_ER_LEVEL: f32 = 0.0;
/// Maximum `er_level` value.
pub const MAX_ER_LEVEL: f32 = 1.0;
/// Minimum combined `size * mode_scale` delay multiplier.
const MIN_EFFECTIVE_SIZE: f32 = 0.15;
/// Amplitude decay decades for `-60 dB` ($10^{-60/20} = 10^{-3}$).
const RT60_DECADE_EXPONENT: f32 = -3.0;
/// Smoothing time constant (seconds) for glitch-free continuous `size` automation.
const SIZE_SMOOTH_SECONDS: f32 = 0.018;
/// Tolerance for treating `smoothed_size` as converged to `target_size`.
const SIZE_SETTLED_EPSILON: f32 = 1.0e-4;
/// Damping slope in `Plate` mode preserving brighter top-end air across the knob range.
const PLATE_DAMPING_SLOPE: f32 = 0.80;
/// Minimum residual HF ratio in `Plate` mode.
const PLATE_MIN_HF_RATIO: f32 = 0.05;
pub const MIN_DECAY: f32 = 0.0;
pub const MAX_DECAY: f32 = 0.999;
pub const MIN_DAMPING: f32 = 0.0;
pub const MAX_DAMPING: f32 = 0.999;
pub const MIN_MOD_RATE_HZ: f32 = 0.0;
pub const MAX_MOD_RATE_HZ: f32 = 10.0;
pub const MIN_MOD_DEPTH_SAMPLES: f32 = 0.0;
pub const MAX_MOD_DEPTH_SAMPLES: f32 = 32.0;
pub const MIN_LOW_RT60_MULT: f32 = 0.2;
pub const MAX_LOW_RT60_MULT: f32 = 4.0;
pub const MIN_HIGH_DAMPING_HZ: f32 = 500.0;
pub const MAX_HIGH_DAMPING_HZ: f32 = 20_000.0;
/// Maximum safe linear input magnitude accepted by reverb tank processors before clamping.
pub const MAX_SAFE_REVERB_INPUT: f32 = 8.0;
/// Maximum safe internal delay-line / feedback state magnitude before clamping.
pub const MAX_SAFE_REVERB_TANK: f32 = 16.0;
/// Maximum safe linear output magnitude emitted by reverb tank processors.
pub const MAX_SAFE_REVERB_OUTPUT: f32 = 8.0;

/// Sanitizes a floating-point audio or tank sample to `[-limit, limit]`, mapping non-finite values to `0.0`.
#[inline(always)]
#[must_use]
pub const fn sanitize_reverb_sample(x: f32, limit: f32) -> f32 {
    if x.is_finite() {
        x.clamp(-limit, limit)
    } else {
        0.0
    }
}

/// Sanitizes a control parameter to `[min, max]`, mapping non-finite values to `fallback` BEFORE clamping.
#[inline(always)]
#[must_use]
pub const fn sanitize_reverb_param(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    let finite = if value.is_finite() { value } else { fallback };
    finite.clamp(min, max)
}

/// Sanitizes an `f32` sample rate to `[8_000.0, 384_000.0]`, falling back to `44_100.0` when non-positive or non-finite.
#[inline(always)]
#[must_use]
pub const fn sanitize_reverb_sample_rate_f32(sr: f32) -> f32 {
    if sr.is_finite() && sr > 0.0 {
        sr.clamp(MIN_REVERB_SAMPLE_RATE_HZ, MAX_REVERB_SAMPLE_RATE_HZ)
    } else {
        DEFAULT_REVERB_SAMPLE_RATE_HZ
    }
}

/// Sanitizes an `f64` sample rate in `f64` BEFORE converting to `f32`, preventing `1.0e40_f64 as f32` overflow to `Infinity`.
///
/// Uses pure IEEE-754 integer bit comparisons and [`crate::fast_math::f64_to_f32_soft_free`]
/// so zero `__aeabi_dcmp*` or `__aeabi_d2f` soft-float routines are emitted on Cortex-M33.
#[inline(always)]
#[must_use]
pub const fn sanitize_reverb_sample_rate_f64(sr: f64) -> f32 {
    const F64_POS_INF_BITS: u64 = 0x7FF0_0000_0000_0000;
    const MIN_SR_F64_BITS: u64 = (MIN_REVERB_SAMPLE_RATE_HZ as f64).to_bits();
    const MAX_SR_F64_BITS: u64 = (MAX_REVERB_SAMPLE_RATE_HZ as f64).to_bits();
    let bits = sr.to_bits();
    if bits == 0 || bits >= F64_POS_INF_BITS {
        return DEFAULT_REVERB_SAMPLE_RATE_HZ;
    }
    if bits <= MIN_SR_F64_BITS {
        return MIN_REVERB_SAMPLE_RATE_HZ;
    }
    if bits >= MAX_SR_F64_BITS {
        return MAX_REVERB_SAMPLE_RATE_HZ;
    }
    crate::fast_math::f64_to_f32_soft_free(sr)
}

/// Computes the exact sample-rate-invariant Jot FDN loop gain `g_i = 10^(-3 * d_i / (f_s * rt60))`,
/// clamped safely to `[0.0, MAX_DECAY]` (`0.999`).
#[inline]
#[must_use]
pub fn compute_rt60_line_gain(delay_samples: f32, sample_rate: f32, rt60_seconds: f32) -> f32 {
    if !rt60_seconds.is_finite() || rt60_seconds <= RT60_ACTIVE_THRESHOLD_SECONDS {
        return 0.0;
    }
    let sr = sanitize_reverb_sample_rate_f32(sample_rate);
    let rt60 = rt60_seconds.clamp(RT60_ACTIVE_THRESHOLD_SECONDS, MAX_RT60_SECONDS);
    let d = if delay_samples.is_finite() {
        delay_samples.max(1.0)
    } else {
        1.0
    };
    let exponent = (RT60_DECADE_EXPONENT * d) / (sr * rt60);
    libm::powf(10.0, exponent).clamp(0.0, MAX_DECAY)
}

/// Single Schroeder allpass diffuser stage ($H(z) = \frac{-g + z^{-M}}{1 - g z^{-M}}$).
#[derive(Debug, Clone)]
pub struct SchroederAllpass {
    pub buffer: Vec<f32>,
    pub active_len: usize,
    pub write_pos: usize,
    pub gain: f32,
    len_f: f32,
    base_delay: f32,
    max_excursion: f32,
}

impl SchroederAllpass {
    /// Creates a new `SchroederAllpass` pre-allocated up to `MAX_BUFFER_SCALE` (`size <= 2.0`).
    #[must_use]
    pub fn new(length: usize, gain: f32) -> Self {
        let active_len = length.max(2);
        let max_len = (active_len * MAX_BUFFER_SCALE).max(active_len);
        let len_f = active_len as f32;
        let base_delay = (active_len - 2) as f32;
        let max_excursion = (len_f * 0.2).min(6.0);
        Self {
            buffer: vec![0.0; max_len],
            active_len,
            write_pos: 0,
            gain,
            len_f,
            base_delay,
            max_excursion,
        }
    }

    /// Updates the active allpass delay length in samples without heap reallocation.
    pub fn resize(&mut self, length: usize) {
        let needed = length.clamp(2, self.buffer.len());
        if self.active_len != needed {
            self.active_len = needed;
            self.len_f = needed as f32;
            self.base_delay = (needed - 2) as f32;
            self.max_excursion = (self.len_f * 0.2).min(6.0);
        }
    }

    /// Reads the unmodulated end-of-diffuser tap at `active_len` behind `write_pos`.
    #[inline(always)]
    #[must_use]
    pub fn tap_end(&self) -> f32 {
        let cap = self.buffer.len();
        let d = self.active_len.min(cap);
        let wp = if self.write_pos < cap {
            self.write_pos
        } else {
            0
        };
        let idx = if wp >= d { wp - d } else { wp + cap - d };
        self.buffer[idx]
    }

    /// Clears internal delay state.
    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.write_pos = 0;
    }

    /// Precomputes integer delay offset and fractional interpolation factor for `mod_offset`.
    #[inline(always)]
    #[must_use]
    pub fn compute_mod_params(&self, mod_offset: f32) -> (usize, f32) {
        let len = self.active_len;
        if mod_offset.abs() <= 1e-4 || len <= 8 {
            return (len - 1, 0.0);
        }
        let base_delay = self.base_delay;
        let max_excursion = self.max_excursion;
        let delay_f =
            (base_delay - mod_offset.clamp(-max_excursion, max_excursion)).clamp(1.0, base_delay);
        let d_floor = delay_f as usize;
        let rem = delay_f - d_floor as f32;
        if rem > 1e-6 {
            ((d_floor + 1).min(len - 1), 1.0 - rem)
        } else {
            (d_floor.clamp(1, len - 1), 0.0)
        }
    }

    /// Processes a single sample using precomputed `(d_int, frac)` from [`Self::compute_mod_params`].
    #[inline(always)]
    pub fn process_precomputed(&mut self, input: f32, d_int: usize, frac: f32) -> f32 {
        let cap = self.buffer.len();
        let safe_d = d_int.clamp(1, cap - 1);
        let wp = if self.write_pos < cap {
            self.write_pos
        } else {
            0
        };
        let next_pos = if wp + 1 >= cap { 0 } else { wp + 1 };
        let idx0 = if wp >= safe_d {
            wp - safe_d
        } else {
            wp + cap - safe_d
        };
        let delayed = if frac <= 1e-6 {
            self.buffer[idx0]
        } else if idx0 + 1 < cap {
            let pair = &self.buffer[idx0..idx0 + 2];
            pair[0] + frac * (pair[1] - pair[0])
        } else {
            self.buffer[idx0] + frac * (self.buffer[0] - self.buffer[idx0])
        };

        let clean_in = sanitize_reverb_sample(input, MAX_SAFE_REVERB_TANK);
        let g = self.gain;
        let w = clean_in + g * delayed;
        let w_clean = sanitize_reverb_sample(w, MAX_SAFE_REVERB_TANK);
        self.buffer[wp] = w_clean;
        self.write_pos = next_pos;
        let out = -g * w_clean + delayed;
        sanitize_reverb_sample(out, MAX_SAFE_REVERB_TANK)
    }

    /// Processes a single sample through the Schroeder allpass stage with optional fractional modulation.
    #[inline(always)]
    pub fn process(&mut self, input: f32, mod_offset: f32) -> f32 {
        let (d_int, frac) = self.compute_mod_params(mod_offset);
        self.process_precomputed(input, d_int, frac)
    }
}

/// 8-line Householder Feedback Delay Network (FDN) reverb processor.
///
/// Includes 4 series input Schroeder allpass diffusers, quadrature LFO fractional
/// delay modulation, and multi-band decay crossover.
#[derive(Debug, Clone)]
pub struct FdnReverb {
    pub delays: [Vec<f32>; NUM_FDN_LINES],
    pub delay_lens: [usize; NUM_FDN_LINES],
    delay_lens_f: [f32; NUM_FDN_LINES],
    base_delays: [f32; NUM_FDN_LINES],
    max_depths: [f32; NUM_FDN_LINES],
    pub write_pos: [usize; NUM_FDN_LINES],
    pub feedback: f32,
    pub damping: f32,
    pub lp_state: [f32; NUM_FDN_LINES],
    pub low_state: [f32; NUM_FDN_LINES],
    pub lfo_phases: [f32; NUM_FDN_LINES],
    pub mod_rate: f32,
    pub mod_depth: f32,
    pub low_rt60_mult: f32,
    pub high_damping_hz: f32,
    /// Physical RT60 decay time in seconds (`<= 0.01` leaves legacy `feedback` untouched).
    pub rt60: f32,
    /// Room/tank delay-length multiplier (`0.25..=2.0`, default `1.0`).
    pub size: f32,
    /// Algorithm-specific modal spacing factor (`1.0` FDN, `0.72` Plate, `0.65` Gated).
    pub mode_size_scale: f32,
    /// Algorithm-specific HF damping shelf multiplier (`1.0` FDN/Gated, `> 1.0` Plate).
    pub hf_sheen_mult: f32,
    /// Nonlinear hold/release envelope state for [`super::ReverbMode::Gated`].
    pub gate_env: GatedReverbEnvelope,
    pub diffusers_l: [SchroederAllpass; NUM_INPUT_DIFFUSERS],
    pub diffusers_r: [SchroederAllpass; NUM_INPUT_DIFFUSERS],
    pub sample_rate: f32,
    smoothed_eff_size: f32,
    size_initialized: bool,
    cached_allpass_gain: f32,
    cached_fb: f32,
    cached_rt60: f32,
    cached_eff_size: f32,
    cached_sheen: f32,
    cached_damping: f32,
    cached_low_mult: f32,
    cached_high_hz: f32,
    cached_sr: f32,
    line_fb_gains: [f32; NUM_FDN_LINES],
    line_low_scales: [f32; NUM_FDN_LINES],
    low_alpha: f32,
    one_minus_damping: f32,
    lfo_step: u8,
    cached_mod_rate: f32,
    cached_mod_depth: f32,
    line_d_int: [usize; NUM_FDN_LINES],
    hermite_weights: [[f32; 4]; NUM_FDN_LINES],
    diff_d_int_l: [usize; NUM_INPUT_DIFFUSERS],
    diff_frac_l: [f32; NUM_INPUT_DIFFUSERS],
    diff_d_int_r: [usize; NUM_INPUT_DIFFUSERS],
    diff_frac_r: [f32; NUM_INPUT_DIFFUSERS],
}

impl FdnReverb {
    /// Creates an 8-line FDN reverberator at [`DEFAULT_REVERB_SAMPLE_RATE_HZ`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_sample_rate(DEFAULT_SAMPLE_RATE)
    }

    /// Creates an 8-line FDN reverberator pre-allocated for zero-allocation `size <= 2.0`.
    #[must_use]
    pub fn with_sample_rate(sample_rate: f32) -> Self {
        let sr = sanitize_reverb_sample_rate_f32(sample_rate);
        let scale = sr / DEFAULT_SAMPLE_RATE;
        let delay_lens = core::array::from_fn(|i| {
            (((FDN_BASE_SIZES[i] as f32) * scale).fast_round() as usize).max(4)
        });
        let delay_lens_f = core::array::from_fn(|i| delay_lens[i] as f32);
        let base_delays = core::array::from_fn(|i| (delay_lens[i] - 2) as f32);
        let max_depths =
            core::array::from_fn(|i| (delay_lens_f[i] * 0.2).min(MAX_MOD_DEPTH_SAMPLES));
        let delays = core::array::from_fn(|i| {
            let max_cap = (FDN_BASE_SIZES[i] * MAX_BUFFER_SCALE).max(delay_lens[i] + 4);
            vec![0.0; max_cap]
        });
        let diffusers_l = core::array::from_fn(|i| {
            let size = ((DIFFUSER_BASE_SIZES[i] as f32) * scale).fast_round() as usize;
            SchroederAllpass::new(size.max(2), ALLPASS_DIFFUSION_GAIN)
        });
        let diffusers_r = core::array::from_fn(|i| {
            let size = (((DIFFUSER_BASE_SIZES[i] + 7) as f32) * scale).fast_round() as usize;
            SchroederAllpass::new(size.max(2), ALLPASS_DIFFUSION_GAIN)
        });
        let lfo_phases =
            core::array::from_fn(|i| (i as f32) * core::f32::consts::TAU / (NUM_FDN_LINES as f32));
        let line_d_int = core::array::from_fn(|i| delay_lens[i] - 2);
        let diff_d_int_l = core::array::from_fn(|i| diffusers_l[i].active_len - 1);
        let diff_d_int_r = core::array::from_fn(|i| diffusers_r[i].active_len - 1);

        let mut fdn = Self {
            delays,
            delay_lens,
            delay_lens_f,
            base_delays,
            max_depths,
            write_pos: [0; NUM_FDN_LINES],
            feedback: DEFAULT_FEEDBACK,
            damping: DEFAULT_DAMPING,
            lp_state: [0.0; NUM_FDN_LINES],
            low_state: [0.0; NUM_FDN_LINES],
            lfo_phases,
            mod_rate: DEFAULT_MOD_RATE_HZ,
            mod_depth: DEFAULT_MOD_DEPTH_SAMPLES,
            low_rt60_mult: DEFAULT_LOW_RT60_MULT,
            high_damping_hz: DEFAULT_HIGH_DAMPING_HZ,
            rt60: DEFAULT_RT60_SECONDS,
            size: DEFAULT_SIZE,
            mode_size_scale: DEFAULT_SIZE,
            hf_sheen_mult: 1.0,
            gate_env: GatedReverbEnvelope::new(),
            diffusers_l,
            diffusers_r,
            sample_rate: sr,
            smoothed_eff_size: DEFAULT_SIZE,
            size_initialized: false,
            cached_allpass_gain: ALLPASS_DIFFUSION_GAIN,
            cached_fb: -1.0,
            cached_rt60: -1.0,
            cached_eff_size: -1.0,
            cached_sheen: -1.0,
            cached_damping: -1.0,
            cached_low_mult: -1.0,
            cached_high_hz: -1.0,
            cached_sr: -1.0,
            line_fb_gains: [DEFAULT_FEEDBACK; NUM_FDN_LINES],
            line_low_scales: [1.0; NUM_FDN_LINES],
            low_alpha: 0.035,
            one_minus_damping: 0.25,
            lfo_step: 0,
            cached_mod_rate: -1.0,
            cached_mod_depth: -1.0,
            line_d_int,
            hermite_weights: [[0.0, 1.0, 0.0, 0.0]; NUM_FDN_LINES],
            diff_d_int_l,
            diff_frac_l: [0.0; NUM_INPUT_DIFFUSERS],
            diff_d_int_r,
            diff_frac_r: [0.0; NUM_INPUT_DIFFUSERS],
        };
        fdn.update_derived_coeffs(sr);
        fdn
    }

    #[inline]
    pub const fn set_feedback(&mut self, feedback: f32) {
        self.feedback = sanitize_reverb_param(feedback, DEFAULT_FEEDBACK, MIN_DECAY, MAX_DECAY);
    }

    #[inline]
    pub const fn set_damping(&mut self, damping: f32) {
        self.damping = sanitize_reverb_param(damping, DEFAULT_DAMPING, MIN_DAMPING, MAX_DAMPING);
    }

    #[inline]
    pub const fn set_mod_rate(&mut self, mod_rate: f32) {
        self.mod_rate = sanitize_reverb_param(
            mod_rate,
            DEFAULT_MOD_RATE_HZ,
            MIN_MOD_RATE_HZ,
            MAX_MOD_RATE_HZ,
        );
    }

    #[inline]
    pub const fn set_mod_depth(&mut self, mod_depth: f32) {
        self.mod_depth = sanitize_reverb_param(
            mod_depth,
            DEFAULT_MOD_DEPTH_SAMPLES,
            MIN_MOD_DEPTH_SAMPLES,
            MAX_MOD_DEPTH_SAMPLES,
        );
    }

    #[inline]
    pub const fn set_low_rt60_mult(&mut self, low_rt60_mult: f32) {
        self.low_rt60_mult = sanitize_reverb_param(
            low_rt60_mult,
            DEFAULT_LOW_RT60_MULT,
            MIN_LOW_RT60_MULT,
            MAX_LOW_RT60_MULT,
        );
    }

    #[inline]
    pub const fn set_high_damping_hz(&mut self, high_damping_hz: f32) {
        self.high_damping_hz = sanitize_reverb_param(
            high_damping_hz,
            DEFAULT_HIGH_DAMPING_HZ,
            MIN_HIGH_DAMPING_HZ,
            MAX_HIGH_DAMPING_HZ,
        );
    }

    /// Sets the physical RT60 decay time in seconds (`<= 0.01` reverts to legacy `feedback`).
    #[inline]
    pub const fn set_rt60(&mut self, rt60: f32) {
        self.rt60 = sanitize_reverb_param(
            rt60,
            DEFAULT_RT60_SECONDS,
            MIN_RT60_SECONDS,
            MAX_RT60_SECONDS,
        );
    }

    /// Sets the tank and diffuser delay-length scale (`0.25..=2.0`) with zero heap allocations.
    #[inline]
    pub const fn set_size(&mut self, size: f32) {
        self.size = sanitize_reverb_param(size, DEFAULT_SIZE, MIN_SIZE, MAX_SIZE);
    }

    /// Configures algorithm-specific modal spacing, input allpass diffusion, and HF sheen
    /// (`Fdn`, `Plate`, `Gated`) without reallocating any buffer.
    #[inline]
    pub fn set_mode_voicing(&mut self, size_scale: f32, allpass_gain: f32, hf_sheen_mult: f32) {
        self.mode_size_scale =
            sanitize_reverb_param(size_scale, DEFAULT_SIZE, MIN_EFFECTIVE_SIZE, MAX_SIZE);
        self.hf_sheen_mult = sanitize_reverb_param(hf_sheen_mult, 1.0, 0.5, 4.0);
        let g = sanitize_reverb_param(allpass_gain, ALLPASS_DIFFUSION_GAIN, 0.0, 0.9);
        if (g - self.cached_allpass_gain).abs() > 1.0e-6 {
            self.cached_allpass_gain = g;
            for d in &mut self.diffusers_l {
                d.gain = g;
            }
            for d in &mut self.diffusers_r {
                d.gain = g;
            }
        }
    }

    /// Computes the clamped combined `size * mode_size_scale` factor.
    #[inline]
    #[must_use]
    pub const fn target_effective_size(&self) -> f32 {
        let s = sanitize_reverb_param(self.size, DEFAULT_SIZE, MIN_SIZE, MAX_SIZE);
        let m = sanitize_reverb_param(
            self.mode_size_scale,
            DEFAULT_SIZE,
            MIN_EFFECTIVE_SIZE,
            MAX_SIZE,
        );
        (s * m).clamp(MIN_EFFECTIVE_SIZE, MAX_SIZE)
    }

    /// Immediately updates delay lengths for the current `size * mode_size_scale` (used pre-stream
    /// and by `tail_samples_impl`).
    pub fn sync_geometry_immediate(&mut self) {
        let sr = sanitize_reverb_sample_rate_f32(self.sample_rate);
        let eff = self.target_effective_size();
        self.smoothed_eff_size = eff;
        self.apply_delay_geometry(sr, eff);
    }

    fn apply_delay_geometry(&mut self, sr: f32, eff_size: f32) {
        let sr_scale = sr / DEFAULT_SAMPLE_RATE;
        let combined = sr_scale * eff_size;
        for (i, &base_size) in FDN_BASE_SIZES.iter().enumerate() {
            let cap = self.delays[i].len();
            let raw_f = ((base_size as f32) * combined).clamp(4.0, cap as f32);
            let needed = (raw_f.fast_round() as usize).clamp(4, cap);
            self.delay_lens[i] = needed;
            self.delay_lens_f[i] = raw_f;
            self.base_delays[i] = (raw_f - 2.0).clamp(1.0, (cap - 2) as f32);
            self.max_depths[i] =
                (self.delay_lens_f[i] * 0.2).min(MAX_MOD_DEPTH_SAMPLES * sr_scale.max(1.0));
            self.line_d_int[i] = needed - 2;
        }
        for (i, &base_size) in DIFFUSER_BASE_SIZES.iter().enumerate() {
            let needed_l = (((base_size as f32) * combined).fast_round() as usize).max(2);
            let needed_r = ((((base_size + 7) as f32) * combined).fast_round() as usize).max(2);
            self.diffusers_l[i].resize(needed_l);
            self.diffusers_r[i].resize(needed_r);
            self.diff_d_int_l[i] = self.diffusers_l[i].active_len - 1;
            self.diff_d_int_r[i] = self.diffusers_r[i].active_len - 1;
        }
        self.cached_eff_size = -1.0;
        self.cached_mod_rate = -1.0;
        self.cached_mod_depth = -1.0;
        self.lfo_step = 0;
    }

    #[inline(always)]
    fn step_size_geometry(&mut self, sr: f32) -> bool {
        let target = self.target_effective_size();
        if !self.size_initialized {
            self.size_initialized = true;
            if (target - self.smoothed_eff_size).abs() > 1.0e-6 {
                self.smoothed_eff_size = target;
                self.apply_delay_geometry(sr, target);
            }
            return true;
        }
        let diff = target - self.smoothed_eff_size;
        if diff.abs() <= SIZE_SETTLED_EPSILON {
            if (target - self.smoothed_eff_size).abs() > 1.0e-6 {
                self.smoothed_eff_size = target;
                self.apply_delay_geometry(sr, target);
            }
            return true;
        }
        let alpha = (1.0 / (SIZE_SMOOTH_SECONDS * sr).max(1.0)).clamp(1.0e-5, 1.0);
        self.smoothed_eff_size += alpha * diff;
        self.apply_delay_geometry(sr, self.smoothed_eff_size);
        false
    }

    #[inline(always)]
    fn update_derived_coeffs(&mut self, sr: f32) {
        let fb = sanitize_reverb_param(self.feedback, DEFAULT_FEEDBACK, MIN_DECAY, MAX_DECAY);
        let rt60 = sanitize_reverb_param(
            self.rt60,
            DEFAULT_RT60_SECONDS,
            MIN_RT60_SECONDS,
            MAX_RT60_SECONDS,
        );
        let damping =
            sanitize_reverb_param(self.damping, DEFAULT_DAMPING, MIN_DAMPING, MAX_DAMPING);
        let low_mult = sanitize_reverb_param(
            self.low_rt60_mult,
            DEFAULT_LOW_RT60_MULT,
            MIN_LOW_RT60_MULT,
            MAX_LOW_RT60_MULT,
        );
        let hf_cutoff = sanitize_reverb_param(
            self.high_damping_hz,
            DEFAULT_HIGH_DAMPING_HZ,
            MIN_HIGH_DAMPING_HZ,
            MAX_HIGH_DAMPING_HZ,
        );
        let sheen = sanitize_reverb_param(self.hf_sheen_mult, 1.0, 0.5, 4.0);
        let eff_size = self.smoothed_eff_size;
        if (fb - self.cached_fb).abs() <= 1e-6
            && (rt60 - self.cached_rt60).abs() <= 1e-5
            && (eff_size - self.cached_eff_size).abs() <= 1e-5
            && (sheen - self.cached_sheen).abs() <= 1e-5
            && (damping - self.cached_damping).abs() <= 1e-6
            && (low_mult - self.cached_low_mult).abs() <= 1e-6
            && (hf_cutoff - self.cached_high_hz).abs() <= 1e-3
            && (sr - self.cached_sr).abs() <= 0.5
        {
            return;
        }
        self.cached_fb = fb;
        self.cached_rt60 = rt60;
        self.cached_eff_size = eff_size;
        self.cached_sheen = sheen;
        self.cached_damping = damping;
        self.cached_low_mult = low_mult;
        self.cached_high_hz = hf_cutoff;
        self.cached_sr = sr;

        self.low_alpha = (core::f32::consts::TAU * LOW_CROSSOVER_HZ / sr).clamp(0.005, 0.25);
        let low_active = (low_mult - 1.0).abs() > 1e-3;
        if rt60 > RT60_ACTIVE_THRESHOLD_SECONDS {
            for i in 0..NUM_FDN_LINES {
                let d_i = (self.delay_lens_f[i] - 1.0).max(1.0);
                let g_i = compute_rt60_line_gain(d_i, sr, rt60);
                self.line_fb_gains[i] = g_i;
                self.line_low_scales[i] = if low_active && g_i > 1e-3 {
                    libm::powf(g_i, (1.0 / low_mult) - 1.0).clamp(0.25, MAX_DECAY / g_i.max(0.1))
                } else {
                    1.0
                };
            }
        } else {
            let uniform_low = if low_active && fb > 1e-3 {
                libm::powf(fb, (1.0 / low_mult) - 1.0).clamp(0.25, 1.05 / fb.max(0.1))
            } else {
                1.0
            };
            self.line_fb_gains = [fb; NUM_FDN_LINES];
            self.line_low_scales = [uniform_low; NUM_FDN_LINES];
        }
        let eff_hf_hz = if sheen > 1.01 {
            let damp_factor = (1.0 - PLATE_DAMPING_SLOPE * damping).max(PLATE_MIN_HF_RATIO);
            (hf_cutoff * sheen * damp_factor).clamp(250.0, MAX_HIGH_DAMPING_HZ)
        } else {
            (hf_cutoff * (1.0 - damping).max(0.02)).clamp(150.0, MAX_HIGH_DAMPING_HZ)
        };
        self.one_minus_damping = (1.0
            - crate::fast_math::fast_exp(-core::f32::consts::TAU * eff_hf_hz / sr))
        .clamp(0.005, 1.0);
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sanitize_reverb_sample_rate_f32(sample_rate);
        if self.sample_rate.is_finite()
            && (MIN_REVERB_SAMPLE_RATE_HZ..=MAX_REVERB_SAMPLE_RATE_HZ).contains(&self.sample_rate)
            && (self.sample_rate - sr).abs() <= 0.5
        {
            return;
        }
        self.sample_rate = sr;
        let eff_size = self.target_effective_size();
        self.smoothed_eff_size = eff_size;
        self.apply_delay_geometry(sr, eff_size);
        self.update_derived_coeffs(sr);
    }

    pub fn reset(&mut self) {
        for delay in &mut self.delays {
            delay.fill(0.0);
        }
        self.write_pos = [0; NUM_FDN_LINES];
        self.lp_state = [0.0; NUM_FDN_LINES];
        self.low_state = [0.0; NUM_FDN_LINES];
        self.lfo_phases =
            core::array::from_fn(|i| (i as f32) * core::f32::consts::TAU / (NUM_FDN_LINES as f32));
        self.lfo_step = 0;
        self.size_initialized = false;
        self.smoothed_eff_size = self.target_effective_size();
        self.cached_eff_size = -1.0;
        self.cached_mod_rate = -1.0;
        self.cached_mod_depth = -1.0;
        self.gate_env.reset();
        for d in &mut self.diffusers_l {
            d.reset();
        }
        for d in &mut self.diffusers_r {
            d.reset();
        }
    }

    #[must_use]
    pub fn max_delay_len(&self) -> usize {
        self.delay_lens
            .iter()
            .fold(0usize, |acc, &len| acc.max(len))
    }

    /// Total length in samples of the longer (left or right) input diffuser chain.
    #[must_use]
    pub fn diffuser_len_sum(&self) -> usize {
        let sum = |chain: &[SchroederAllpass]| chain.iter().map(|d| d.active_len).sum::<usize>();
        sum(&self.diffusers_l).max(sum(&self.diffusers_r))
    }

    #[inline(always)]
    fn refresh_lfo_modulation(&mut self, sr: f32, mod_rate: f32, mod_depth: f32) {
        let base_phase_inc = (4.0 * core::f32::consts::TAU * mod_rate) / sr;
        let sr_scale = sr / DEFAULT_SAMPLE_RATE;
        let scaled_mod_depth = mod_depth * sr_scale;
        #[cfg(feature = "simd")]
        {
            use wide::f32x8;
            let lfo_vec = crate::fast_math::fast_sin_f32x8(f32x8::from_array(self.lfo_phases));
            let lfo_sins = lfo_vec.to_array();
            let tau_vec = f32x8::splat(core::f32::consts::TAU);
            let next_phases = f32x8::from_array(self.lfo_phases)
                + f32x8::splat(base_phase_inc) * f32x8::from_array(FDN_LFO_RATE_MULTS);
            let wrap_mask = next_phases.simd_ge(tau_vec) | next_phases.simd_eq(tau_vec);
            self.lfo_phases = wrap_mask
                .select(next_phases - tau_vec, next_phases)
                .to_array();

            for (stage, &sin_val) in lfo_sins.iter().enumerate().take(NUM_INPUT_DIFFUSERS) {
                let diff_mod = 0.8 * sr_scale * sin_val;
                let (dl_int, dl_frac) = self.diffusers_l[stage].compute_mod_params(diff_mod);
                let (dr_int, dr_frac) = self.diffusers_r[stage].compute_mod_params(-diff_mod);
                self.diff_d_int_l[stage] = dl_int;
                self.diff_frac_l[stage] = dl_frac;
                self.diff_d_int_r[stage] = dr_int;
                self.diff_frac_r[stage] = dr_frac;
            }

            let base_delay_vec = f32x8::from_array(self.base_delays);
            let depth_vec = f32x8::splat(scaled_mod_depth)
                .max(f32x8::ZERO)
                .min(f32x8::from_array(self.max_depths));
            let delay_samples_vec = (base_delay_vec - depth_vec * (f32x8::ONE + lfo_vec))
                .max(f32x8::ONE)
                .min(base_delay_vec);
            let d_floor_vec = crate::fast_math::fast_floor_f32x8(delay_samples_vec);
            let rem_vec = delay_samples_vec - d_floor_vec;
            let has_rem = rem_vec.simd_gt(f32x8::splat(1e-6));
            let d_int_vec = has_rem.select(d_floor_vec + f32x8::ONE, d_floor_vec);
            let frac_vec = has_rem.select(f32x8::ONE - rem_vec, f32x8::ZERO);
            let d_int_arr: [i32; NUM_FDN_LINES] = d_int_vec.round_int().into();

            let half = f32x8::splat(0.5);
            let one_p5 = f32x8::splat(1.5);
            let two = f32x8::splat(2.0);
            let two_p5 = f32x8::splat(2.5);
            let f2 = frac_vec * frac_vec;
            let hm1_arr =
                (frac_vec * (frac_vec * (f32x8::ONE - half * frac_vec) - half)).to_array();
            let h0_arr = (f2 * (one_p5 * frac_vec - two_p5) + f32x8::ONE).to_array();
            let h1_arr = (frac_vec * (frac_vec * (two - one_p5 * frac_vec) + half)).to_array();
            let h2_arr = (f2 * (half * frac_vec - half)).to_array();

            for i in 0..NUM_FDN_LINES {
                let cap = self.delays[i].len();
                self.line_d_int[i] = (d_int_arr[i].max(1) as usize).min(cap - 1);
                self.hermite_weights[i] = [hm1_arr[i], h0_arr[i], h1_arr[i], h2_arr[i]];
            }
        }
        #[cfg(not(feature = "simd"))]
        {
            for stage in 0..NUM_INPUT_DIFFUSERS {
                let sin_val = crate::fast_math::fast_sin(self.lfo_phases[stage]);
                let diff_mod = 0.8 * sr_scale * sin_val;
                let (dl_int, dl_frac) = self.diffusers_l[stage].compute_mod_params(diff_mod);
                let (dr_int, dr_frac) = self.diffusers_r[stage].compute_mod_params(-diff_mod);
                self.diff_d_int_l[stage] = dl_int;
                self.diff_frac_l[stage] = dl_frac;
                self.diff_d_int_r[stage] = dr_int;
                self.diff_frac_r[stage] = dr_frac;
            }
            for (i, &rate_mult) in FDN_LFO_RATE_MULTS.iter().enumerate().take(NUM_FDN_LINES) {
                let lfo_val = crate::fast_math::fast_sin(self.lfo_phases[i]);
                let mut next_phase = self.lfo_phases[i] + base_phase_inc * rate_mult;
                if next_phase >= core::f32::consts::TAU {
                    next_phase -= core::f32::consts::TAU;
                }
                self.lfo_phases[i] = next_phase;
                let cap = self.delays[i].len();
                let base_delay = self.base_delays[i];
                let depth = scaled_mod_depth.clamp(0.0, self.max_depths[i]);
                let delay_samples = (base_delay - depth * (1.0 + lfo_val)).clamp(1.0, base_delay);
                let d_floor = delay_samples as usize;
                let rem = delay_samples - d_floor as f32;
                let (d_int, f) = if rem > 1e-6 {
                    ((d_floor + 1).min(cap - 1), 1.0 - rem)
                } else {
                    (d_floor.clamp(1, cap - 1), 0.0)
                };
                self.line_d_int[i] = d_int;
                let f2 = f * f;
                self.hermite_weights[i] = [
                    f * (f * (1.0 - 0.5 * f) - 0.5),
                    f2 * (1.5 * f - 2.5) + 1.0,
                    f * (f * (2.0 - 1.5 * f) + 0.5),
                    f2 * (0.5 * f - 0.5),
                ];
            }
        }
    }

    #[inline(always)]
    fn refresh_unmod_fractional_size(&mut self) {
        for i in 0..NUM_FDN_LINES {
            let cap = self.delays[i].len();
            let delay_samples = (self.delay_lens_f[i] - 1.0).clamp(1.0, (cap - 2) as f32);
            let d_floor = delay_samples as usize;
            let rem = delay_samples - d_floor as f32;
            let (d_int, f) = if rem > 1e-6 {
                ((d_floor + 1).min(cap - 1), 1.0 - rem)
            } else {
                (d_floor.clamp(1, cap - 1), 0.0)
            };
            self.line_d_int[i] = d_int;
            let f2 = f * f;
            self.hermite_weights[i] = [
                f * (f * (1.0 - 0.5 * f) - 0.5),
                f2 * (1.5 * f - 2.5) + 1.0,
                f * (f * (2.0 - 1.5 * f) + 0.5),
                f2 * (0.5 * f - 0.5),
            ];
        }
    }

    #[inline(always)]
    fn read_tank_delays(
        &self,
        interp_active: bool,
        cur_wps: &[usize; NUM_FDN_LINES],
    ) -> [f32; NUM_FDN_LINES] {
        let mut outputs = [0.0f32; NUM_FDN_LINES];
        if interp_active {
            for i in 0..NUM_FDN_LINES {
                let delay = self.delays[i].as_slice();
                let cap = delay.len();
                let wp = cur_wps[i];
                let d_int = self.line_d_int[i].min(cap - 1);
                let idx0 = if wp >= d_int {
                    wp - d_int
                } else {
                    wp + cap - d_int
                };
                let hw = &self.hermite_weights[i];
                let interp = if idx0 > 0 && idx0 + 2 < cap {
                    let w = &delay[idx0 - 1..idx0 + 3];
                    hw[0] * w[0] + hw[1] * w[1] + hw[2] * w[2] + hw[3] * w[3]
                } else {
                    let idx1 = if idx0 + 1 >= cap { 0 } else { idx0 + 1 };
                    let idx_m1 = if idx0 == 0 { cap - 1 } else { idx0 - 1 };
                    let idx2 = if idx1 + 1 >= cap { 0 } else { idx1 + 1 };
                    hw[0] * delay[idx_m1]
                        + hw[1] * delay[idx0]
                        + hw[2] * delay[idx1]
                        + hw[3] * delay[idx2]
                };
                outputs[i] = sanitize_reverb_sample(interp, MAX_SAFE_REVERB_TANK);
            }
        } else {
            for i in 0..NUM_FDN_LINES {
                let delay = self.delays[i].as_slice();
                let cap = delay.len();
                let d = self.delay_lens[i].saturating_sub(1).clamp(1, cap - 1);
                let wp = cur_wps[i];
                let idx = if wp >= d { wp - d } else { wp + cap - d };
                outputs[i] = sanitize_reverb_sample(delay[idx], MAX_SAFE_REVERB_TANK);
            }
        }
        outputs
    }

    /// Processes a stereo sample pair through the 4 series Schroeder allpass diffusers
    /// and the 8-line modulated Householder FDN.
    #[inline(never)]
    pub fn process(&mut self, input_l: f32, input_r: f32) -> (f32, f32) {
        const FDN_TANK_OUT_GAIN: f32 = 0.63;
        const FDN_EARLY_TAP_GAIN: f32 = 0.18;
        let sr = sanitize_reverb_sample_rate_f32(self.sample_rate);
        if !self.sample_rate.is_finite()
            || !(MIN_REVERB_SAMPLE_RATE_HZ..=MAX_REVERB_SAMPLE_RATE_HZ).contains(&self.sample_rate)
        {
            self.set_sample_rate(sr);
        }
        let size_settled = self.step_size_geometry(sr);
        self.update_derived_coeffs(sr);
        let mod_rate = sanitize_reverb_param(
            self.mod_rate,
            DEFAULT_MOD_RATE_HZ,
            MIN_MOD_RATE_HZ,
            MAX_MOD_RATE_HZ,
        );
        let mod_depth = sanitize_reverb_param(
            self.mod_depth,
            DEFAULT_MOD_DEPTH_SAMPLES,
            MIN_MOD_DEPTH_SAMPLES,
            MAX_MOD_DEPTH_SAMPLES,
        );
        let mod_active = mod_depth > 1e-4 && mod_rate > 1e-4;

        let early_tap_l = self.diffusers_l[NUM_INPUT_DIFFUSERS - 1].tap_end();
        let early_tap_r = self.diffusers_r[NUM_INPUT_DIFFUSERS - 1].tap_end();

        let mut diff_l = sanitize_reverb_sample(input_l, MAX_SAFE_REVERB_INPUT);
        let mut diff_r = sanitize_reverb_sample(input_r, MAX_SAFE_REVERB_INPUT);
        if mod_active {
            if self.lfo_step.trailing_zeros() >= 2
                || (mod_rate - self.cached_mod_rate).abs() > 1e-5
                || (mod_depth - self.cached_mod_depth).abs() > 1e-5
            {
                self.cached_mod_rate = mod_rate;
                self.cached_mod_depth = mod_depth;
                self.lfo_step = 0;
                self.refresh_lfo_modulation(sr, mod_rate, mod_depth);
            }
            self.lfo_step = self.lfo_step.wrapping_add(1);
            for stage in 0..NUM_INPUT_DIFFUSERS {
                diff_l = self.diffusers_l[stage].process_precomputed(
                    diff_l,
                    self.diff_d_int_l[stage],
                    self.diff_frac_l[stage],
                );
                diff_r = self.diffusers_r[stage].process_precomputed(
                    diff_r,
                    self.diff_d_int_r[stage],
                    self.diff_frac_r[stage],
                );
            }
        } else {
            if !size_settled {
                self.refresh_unmod_fractional_size();
            }
            for stage in 0..NUM_INPUT_DIFFUSERS {
                diff_l = self.diffusers_l[stage].process_precomputed(
                    diff_l,
                    self.diffusers_l[stage].active_len - 1,
                    0.0,
                );
                diff_r = self.diffusers_r[stage].process_precomputed(
                    diff_r,
                    self.diffusers_r[stage].active_len - 1,
                    0.0,
                );
            }
        }

        let mut cur_wps = [0usize; NUM_FDN_LINES];
        let mut next_positions = [0usize; NUM_FDN_LINES];
        for i in 0..NUM_FDN_LINES {
            let cap = self.delays[i].len();
            let wp = wp_index(self.write_pos[i], cap);
            cur_wps[i] = wp;
            next_positions[i] = if wp + 1 >= cap { 0 } else { wp + 1 };
        }

        let outputs = self.read_tank_delays(mod_active || !size_settled, &cur_wps);
        self.write_tank_feedback(&outputs, &cur_wps, &next_positions, diff_l, diff_r);

        let tank_l = (outputs[0] + outputs[2] + outputs[4] + outputs[6]) * FDN_TANK_OUT_GAIN;
        let tank_r = (outputs[1] + outputs[3] + outputs[5] + outputs[7]) * FDN_TANK_OUT_GAIN;
        let out_l = tank_l + early_tap_l * FDN_EARLY_TAP_GAIN;
        let out_r = tank_r + early_tap_r * FDN_EARLY_TAP_GAIN;
        (
            sanitize_reverb_sample(out_l, MAX_SAFE_REVERB_OUTPUT),
            sanitize_reverb_sample(out_r, MAX_SAFE_REVERB_OUTPUT),
        )
    }

    #[inline(always)]
    fn write_tank_feedback(
        &mut self,
        outputs: &[f32; NUM_FDN_LINES],
        cur_wps: &[usize; NUM_FDN_LINES],
        next_positions: &[usize; NUM_FDN_LINES],
        diff_l: f32,
        diff_r: f32,
    ) {
        let sum = (outputs[0] + outputs[1])
            + (outputs[2] + outputs[3])
            + (outputs[4] + outputs[5])
            + (outputs[6] + outputs[7]);
        let sum_quarter = sum * 0.25;
        let low_alpha = self.low_alpha;
        let one_minus_damping = self.one_minus_damping;
        let in_l_scaled = diff_l * 0.36;
        let in_r_scaled = diff_r * 0.36;

        #[cfg(feature = "simd")]
        {
            use wide::f32x8;
            let out_vec = f32x8::from_array(*outputs);
            let fb_vec = f32x8::from_array(self.line_fb_gains);
            let raw_fb = (f32x8::splat(sum_quarter) - out_vec) * fb_vec;
            let prev_low = f32x8::from_array(self.low_state);
            let low = prev_low + f32x8::splat(low_alpha) * (raw_fb - prev_low);
            let high_mid = raw_fb - low;
            let low_scale_vec = f32x8::from_array(self.line_low_scales);
            let shaped_fb = (low * low_scale_vec + high_mid)
                .max(f32x8::splat(-4.0))
                .min(f32x8::splat(4.0));
            let in_vec = f32x8::from_array([
                in_l_scaled,
                in_r_scaled,
                in_l_scaled,
                in_r_scaled,
                in_l_scaled,
                in_r_scaled,
                in_l_scaled,
                in_r_scaled,
            ]);
            let final_in = in_vec + shaped_fb;
            let prev_lp = f32x8::from_array(self.lp_state);
            let lp_vec = prev_lp + (final_in - prev_lp) * f32x8::splat(one_minus_damping);
            let low_arr = low.to_array();
            let lp_arr = lp_vec.to_array();
            for i in 0..NUM_FDN_LINES {
                let l_val = sanitize_reverb_sample(low_arr[i], MAX_SAFE_REVERB_TANK);
                let lp_val = sanitize_reverb_sample(lp_arr[i], MAX_SAFE_REVERB_TANK);
                self.low_state[i] = l_val;
                self.lp_state[i] = lp_val;
                self.delays[i][cur_wps[i]] = lp_val;
                self.write_pos[i] = next_positions[i];
            }
        }
        #[cfg(not(feature = "simd"))]
        for i in 0..NUM_FDN_LINES {
            let raw_fb = (sum_quarter - outputs[i]) * self.line_fb_gains[i];
            let low = sanitize_reverb_sample(
                self.low_state[i] + low_alpha * (raw_fb - self.low_state[i]),
                MAX_SAFE_REVERB_TANK,
            );
            self.low_state[i] = low;
            let high_mid = raw_fb - low;
            let shaped_fb = (low * self.line_low_scales[i] + high_mid).clamp(-4.0, 4.0);
            let input_val = if i & 1 == 0 { in_l_scaled } else { in_r_scaled };
            let final_in = input_val + shaped_fb;
            let lp = sanitize_reverb_sample(
                self.lp_state[i] + (final_in - self.lp_state[i]) * one_minus_damping,
                MAX_SAFE_REVERB_TANK,
            );
            self.lp_state[i] = lp;
            self.delays[i][cur_wps[i]] = lp;
            self.write_pos[i] = next_positions[i];
        }
    }
}

#[inline(always)]
#[must_use]
pub const fn wp_index(pos: usize, len: usize) -> usize {
    if pos < len { pos } else { 0 }
}

impl Default for FdnReverb {
    fn default() -> Self {
        Self::new()
    }
}
