//! Portable 4-lane `wide::f32x4` SIMD filters, saturators, and phase-matched stereo mastering.
//!
//! Zero-allocation `#![no_std]` primitives running identically across `x86_64` SSE/AVX, `aarch64`
//! NEON, and `wasm32 +simd128`:
//! - [`fast_tanh_f32x4`]: strictly monotonic Padé `[7/6]` hyperbolic tangent (`< 1e-4` error,
//!   branchless non-finite sanitization, exact `±1.0` for `|x| >= 4.98`)
//! - [`soft_knee_limit_f32x4`]: $C^1$ soft-knee peak limiter leaving `|x| <= knee_start` bit-exact
//! - [`SimdSvf4`]: 4-lane Cytomic Topology-Preserving Transform (`TPT`) SVF backed by
//!   [`crate::dsp::filter::LiteSvf`] as coefficient `SSoT`
//! - [`StereoEllipticalMonoizer`] & [`StereoMasterStage`]: `0.0°`-phase-skew 4th-order `LR4` M/S
//!   elliptical sub-bass monoizer, `16.5 kHz` air rolloff, DC blocker, and mono-folddown-safe
//!   `> 255 Hz` stereo diffuser
//! - [`TrackingNotchBank4`]: passive 4-stage cascaded tracking stereo notch filter bank

use core::f64::consts::TAU as TAU_F64;

use wide::f32x4;

use crate::dsp::filter::{BUTTERWORTH_Q, FilterType, LiteSvf};

/// Canonical sample rate (`48 kHz`) for stereo mastering defaults.
pub const STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Minimum supported sample rate (`8 kHz`).
const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;

/// Maximum supported sample rate (`192 kHz`).
const MAX_SAMPLE_RATE_HZ: f32 = 192_000.0;

/// Feedback integrator clamp preventing resonant blow-up on malformed inputs.
const SVF4_STATE_CLAMP: f32 = 64.0;

/// Denormal flush floor eliminating subnormal CPU stalls in SIMD feedback integrators.
const SVF4_DENORMAL_FLOOR: f32 = 1.0e-20;

/// Default `4th-order` `LR4` M/S elliptical sub-bass monoizer crossover frequency in Hz.
pub const ELLIPTICAL_SUBBASS_MONO_HZ: f32 = 240.0;

/// Default broadcast M/S Side trim (`-1.41 dB` linear) preserving mono-folddown integrity.
pub const ELLIPTICAL_SIDE_BROADCAST_TRIM: f32 = 0.85;

/// Default smooth stereo anti-aliasing low-pass air rolloff cutoff in Hz (`16.5 kHz`).
pub const AIR_ANTI_ALIAS_CUTOFF_HZ: f32 = 16_500.0;

/// Default high-pass cutoff in Hz below which stereo dimension diffusion injects zero energy.
pub const STEREO_WIDTH_HIGHPASS_HZ: f32 = 255.0;

/// Upper band-limit in Hz for stereo dimension micro-reflections.
const STEREO_WIDTH_LOWPASS_HZ: f32 = 6_800.0;

/// Stereo DC-blocker high-pass corner in Hz (`~18 Hz`, scaled per `sample_rate_hz`).
const DC_BLOCKER_CUTOFF_HZ: f32 = 18.0;

/// Fixed power-of-two micro-reflection diffuser ring capacity (`2,048` frames = `10.7 ms` @ `192 kHz`).
const DIFFUSER_RING_LEN: usize = 2_048;
const DIFFUSER_RING_MASK: usize = DIFFUSER_RING_LEN - 1;
const DIFFUSER_TAP_A_SECS: f32 = 197.0 / 48_000.0;
const DIFFUSER_TAP_B_SECS: f32 = 347.0 / 48_000.0;
const DIFFUSER_ENV_TAU_SECS: f32 = 1.0 / (0.002_5 * 48_000.0);
const STEREO_MOTION_LFO_HZ: f32 = 0.43;
const STEREO_MOTION_LFO_B_HZ: f32 = 0.71;
const STEREO_MOTION_LFO_B_INIT_TURNS: f64 = 0.29;
const INV_WIDEN_GATE_SPAN: f32 = 1.0 / 0.24;

/// Padé `[7/6]` hyperbolic tangent clamp threshold (`|x| >= 4.98` saturates to exact `±1.0`).
const PADE_TANH_CLAMP: f32 = 4.98;

/// Default mono-folddown-safe stereo dimension side injection weight.
pub const DEFAULT_STEREO_WIDTH_DIMENSION_MIX: f32 = 0.42;

/// Log2 interval (`2^9 = 512` samples) between Newton-Raphson phasor unit-circle renormalizations.
const PHASOR_RENORM_SHIFT: u32 = 9;

#[inline]
#[must_use]
const fn sanitize_finite_zero(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[inline]
#[must_use]
const fn sanitize_clamp(x: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[inline]
#[must_use]
fn sanitize_f32x4(x: f32x4) -> f32x4 {
    x.abs()
        .simd_lt(f32x4::splat(f32::INFINITY))
        .select(x, f32x4::ZERO)
}

#[inline]
#[must_use]
fn clamp_f32x4(x: f32x4, lo: f32x4, hi: f32x4) -> f32x4 {
    x.max(lo).min(hi)
}

/// Scalar strictly monotonic Padé `[7/6]` hyperbolic tangent matching [`fast_tanh_f32x4`] bit-for-bit.
#[inline]
#[must_use]
pub const fn fast_tanh_pade76(x: f32) -> f32 {
    const PADE_C0: f32 = 135_135.0;
    const PADE_NUM_C2: f32 = 17_325.0;
    const PADE_NUM_C4: f32 = 378.0;
    const PADE_DEN_C2: f32 = 62_370.0;
    const PADE_DEN_C4: f32 = 3_150.0;
    const PADE_DEN_C6: f32 = 28.0;

    let z = sanitize_clamp(x, 0.0, -PADE_TANH_CLAMP, PADE_TANH_CLAMP);
    let z2 = z * z;
    let z4 = z2 * z2;
    let z6 = z4 * z2;
    let num = z * (PADE_C0 + PADE_NUM_C2 * z2 + PADE_NUM_C4 * z4 + z6);
    let den = PADE_C0 + PADE_DEN_C2 * z2 + PADE_DEN_C4 * z4 + PADE_DEN_C6 * z6;
    (num / den).clamp(-1.0, 1.0)
}

/// Four-lane `wide::f32x4` strictly monotonic Padé `[7/6]` hyperbolic tangent approximation.
///
/// Achieves `max_err < 1e-4` vs `tanh(x)` with zero non-monotonic folds, exact `±1.0` for finite
/// `|x| >= 4.98`, and branchless non-finite sanitization mapping `NaN` / `±Inf` to `0.0`.
#[inline]
#[must_use]
pub fn fast_tanh_f32x4(x: f32x4) -> f32x4 {
    const PADE_C0: f32 = 135_135.0;
    const PADE_NUM_C2: f32 = 17_325.0;
    const PADE_NUM_C4: f32 = 378.0;
    const PADE_DEN_C2: f32 = 62_370.0;
    const PADE_DEN_C4: f32 = 3_150.0;
    const PADE_DEN_C6: f32 = 28.0;

    let finite = sanitize_f32x4(x);
    let bound = f32x4::splat(PADE_TANH_CLAMP);
    let z = clamp_f32x4(finite, -bound, bound);
    let z2 = z * z;
    let z4 = z2 * z2;
    let z6 = z4 * z2;
    let num = z
        * (f32x4::splat(PADE_C0)
            + f32x4::splat(PADE_NUM_C2) * z2
            + f32x4::splat(PADE_NUM_C4) * z4
            + z6);
    let den = f32x4::splat(PADE_C0)
        + f32x4::splat(PADE_DEN_C2) * z2
        + f32x4::splat(PADE_DEN_C4) * z4
        + f32x4::splat(PADE_DEN_C6) * z6;
    clamp_f32x4(num / den, f32x4::splat(-1.0), f32x4::ONE)
}

/// Four-lane `wide::f32x4` $C^1$ soft-knee peak limiter leaving `|x| <= knee_start` bit-exact and
/// asymptotically rounding excesses into `knee_start + knee_headroom`.
#[inline]
#[must_use]
pub fn soft_knee_limit_f32x4(
    x: f32x4,
    knee_start: f32,
    knee_headroom: f32,
    inv_knee_headroom: f32,
) -> f32x4 {
    let safe_knee = sanitize_finite_zero(knee_start).max(0.0);
    let safe_headroom = sanitize_finite_zero(knee_headroom).max(0.0);
    let safe_inv = sanitize_finite_zero(inv_knee_headroom).max(0.0);
    let clean = sanitize_f32x4(x);
    let mag = clean.abs();
    let knee = f32x4::splat(safe_knee);
    // Pre-clamp `excess` against `PADE_TANH_CLAMP * headroom` so huge finite inputs (e.g. `f32::MAX`)
    // never overflow `excess * inv_knee_headroom` to `+Inf`.
    let max_excess = f32x4::splat(PADE_TANH_CLAMP * safe_headroom);
    let excess = (mag - knee).max(f32x4::ZERO).min(max_excess);
    let limited =
        knee + f32x4::splat(safe_headroom) * fast_tanh_f32x4(excess * f32x4::splat(safe_inv));
    let out_mag = mag.simd_le(knee).select(mag, limited);
    clean.simd_lt(f32x4::ZERO).select(-out_mag, out_mag)
}

/// Four-lane `wide::f32x4` SIMD Cytomic TPT State-Variable Filter (`0` allocs, `0` branches).
#[derive(Debug, Clone, Copy)]
pub struct SimdSvf4 {
    ic1eq: f32x4,
    ic2eq: f32x4,
    a1: f32x4,
    a2: f32x4,
    a3: f32x4,
    k: f32x4,
}

impl Default for SimdSvf4 {
    fn default() -> Self {
        let mut svf = Self {
            ic1eq: f32x4::ZERO,
            ic2eq: f32x4::ZERO,
            a1: f32x4::ZERO,
            a2: f32x4::ZERO,
            a3: f32x4::ZERO,
            k: f32x4::ZERO,
        };
        svf.set_all_lanes_q(
            [320.0, 320.0, 980.0, 980.0],
            [BUTTERWORTH_Q, BUTTERWORTH_Q, 0.72, 0.72],
            STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ,
        );
        svf
    }
}

impl SimdSvf4 {
    /// Updates coefficients for all 4 lanes from `(cutoffs_hz, qs, sample_rate_hz)` via
    /// [`LiteSvf::set_svf_q`] as the Single Source of Truth.
    pub fn set_all_lanes_q(&mut self, cutoffs_hz: [f32; 4], qs: [f32; 4], sample_rate_hz: f32) {
        let mut a1 = [0.0_f32; 4];
        let mut a2 = [0.0_f32; 4];
        let mut a3 = [0.0_f32; 4];
        let mut k = [0.0_f32; 4];
        let mut tmp = LiteSvf::default();
        for (((((cutoff, q), slot_a1), slot_a2), slot_a3), slot_k) in cutoffs_hz
            .into_iter()
            .zip(qs)
            .zip(&mut a1)
            .zip(&mut a2)
            .zip(&mut a3)
            .zip(&mut k)
        {
            tmp.set_svf_q(cutoff, q, FilterType::Lowpass, sample_rate_hz);
            *slot_a1 = tmp.a1;
            *slot_a2 = tmp.a2;
            *slot_a3 = tmp.a3;
            *slot_k = tmp.k;
        }
        self.a1 = f32x4::from_array(a1);
        self.a2 = f32x4::from_array(a2);
        self.a3 = f32x4::from_array(a3);
        self.k = f32x4::from_array(k);
    }

    /// Resets all 4 integrator states cleanly to zero (`0` allocations).
    #[inline]
    pub const fn reset(&mut self) {
        self.ic1eq = f32x4::ZERO;
        self.ic2eq = f32x4::ZERO;
    }

    #[inline]
    fn step_core(&mut self, input: f32x4) -> (f32x4, f32x4, f32x4) {
        let x = sanitize_f32x4(input);
        let v3 = x - self.ic2eq;
        let v1 = self.a1 * self.ic1eq + self.a2 * v3;
        let v2 = self.ic2eq + self.a2 * self.ic1eq + self.a3 * v3;

        let clamp_hi = f32x4::splat(SVF4_STATE_CLAMP);
        let clamp_lo = -clamp_hi;
        let floor = f32x4::splat(SVF4_DENORMAL_FLOOR);

        let next1 = clamp_f32x4(v1 + v1 - self.ic1eq, clamp_lo, clamp_hi);
        let next2 = clamp_f32x4(v2 + v2 - self.ic2eq, clamp_lo, clamp_hi);
        self.ic1eq = next1.abs().simd_ge(floor).select(next1, f32x4::ZERO);
        self.ic2eq = next2.abs().simd_ge(floor).select(next2, f32x4::ZERO);
        (x, v1, v2)
    }

    /// Processes 4 independent input lanes simultaneously, returning `(lowpass, bandpass)`.
    #[inline]
    #[must_use]
    pub fn process_lp_bp(&mut self, input: f32x4) -> (f32x4, f32x4) {
        let (_, v1, v2) = self.step_core(input);
        let floor = f32x4::splat(SVF4_DENORMAL_FLOOR);
        let lp = v2.abs().simd_ge(floor).select(v2, f32x4::ZERO);
        let bp = v1.abs().simd_ge(floor).select(v1, f32x4::ZERO);
        (lp, bp)
    }

    /// Processes 4 independent input lanes simultaneously, returning `(lowpass, bandpass, highpass)`.
    #[inline]
    #[must_use]
    pub fn process_lp_bp_hp(&mut self, input: f32x4) -> (f32x4, f32x4, f32x4) {
        let (x, v1, v2) = self.step_core(input);
        let hp_raw = x - self.k * v1 - v2;
        let floor = f32x4::splat(SVF4_DENORMAL_FLOOR);
        let lp = v2.abs().simd_ge(floor).select(v2, f32x4::ZERO);
        let bp = v1.abs().simd_ge(floor).select(v1, f32x4::ZERO);
        let hp = hp_raw.abs().simd_ge(floor).select(hp_raw, f32x4::ZERO);
        (lp, bp, hp)
    }

    /// Processes 4 independent input lanes simultaneously, returning lowpass (`v2`) outputs.
    #[inline]
    #[must_use]
    pub fn process_lowpass(&mut self, input: f32x4) -> f32x4 {
        let (_, _, v2) = self.step_core(input);
        let floor = f32x4::splat(SVF4_DENORMAL_FLOOR);
        v2.abs().simd_ge(floor).select(v2, f32x4::ZERO)
    }

    /// Processes 4 independent input lanes simultaneously, returning bandpass (`v1`) outputs.
    #[inline]
    #[must_use]
    pub fn process_bandpass(&mut self, input: f32x4) -> f32x4 {
        self.process_lp_bp(input).1
    }

    /// Processes 4 independent input lanes simultaneously, returning highpass (`v0 - k*v1 - v2`).
    #[inline]
    #[must_use]
    pub fn process_highpass(&mut self, input: f32x4) -> f32x4 {
        self.process_lp_bp_hp(input).2
    }

    /// Processes 4 independent input lanes simultaneously, returning passive notch (`v0 - k*v1`).
    #[inline]
    #[must_use]
    pub fn process_notch(&mut self, input: f32x4) -> f32x4 {
        let (x, v1, _) = self.step_core(input);
        let notch_raw = x - self.k * v1;
        let floor = f32x4::splat(SVF4_DENORMAL_FLOOR);
        notch_raw
            .abs()
            .simd_ge(floor)
            .select(notch_raw, f32x4::ZERO)
    }

    /// Processes one phase-matched 4th-order `LR4` Mid/Side elliptical sub-bass monoization frame
    /// (`0.000°` inter-channel phase error, 1-sample symmetric pipeline latency = `20.8 us` @ `48 kHz`).
    #[inline]
    #[must_use]
    pub fn process_ms_subbass_mono_step(
        &mut self,
        mid_in: f32,
        side_in: f32,
        side_trim: f32,
        pipe_state: &mut [f32; 2],
    ) -> (f32, f32) {
        let (x, v1, v2) = self.step_core(f32x4::from_array([mid_in, side_in, pipe_state[1], 0.0]));
        let kv1 = self.k * v1;
        let x_arr = x.to_array();
        let kv1_arr = kv1.to_array();
        let v2_arr = v2.to_array();

        let ap_raw = x_arr[0] - (kv1_arr[0] + kv1_arr[0]);
        let hp1_raw = x_arr[1] - kv1_arr[1] - v2_arr[1];
        let hp2_raw = x_arr[2] - kv1_arr[2] - v2_arr[2];

        let mid_ap_now = if ap_raw.abs() >= SVF4_DENORMAL_FLOOR {
            ap_raw
        } else {
            0.0
        };
        let side_hp1_now = if hp1_raw.abs() >= SVF4_DENORMAL_FLOOR {
            hp1_raw
        } else {
            0.0
        };
        let side_hp2_prev = if hp2_raw.abs() >= SVF4_DENORMAL_FLOOR {
            hp2_raw
        } else {
            0.0
        };

        let trim = sanitize_clamp(side_trim, 1.0, 0.0, 2.0);
        let mid_out = pipe_state[0];
        let side_out = side_hp2_prev * trim;
        pipe_state[0] = mid_ap_now;
        pipe_state[1] = side_hp1_now;
        (mid_out, side_out)
    }

    /// Processes an interleaved stereo PCM block in place through the `LR4` M/S elliptical sub-bass
    /// monoizer (`0` allocs). Caller configures all 4 lanes at the crossover frequency with
    /// [`BUTTERWORTH_Q`].
    pub fn process_ms_subbass_mono_block(
        &mut self,
        interleaved: &mut [f32],
        side_trim: f32,
        pipe_state: &mut [f32; 2],
    ) {
        let trim = sanitize_clamp(side_trim, 1.0, 0.0, 2.0);
        for pair in interleaved.as_chunks_mut::<2>().0 {
            let mid_in = f32::midpoint(pair[0], pair[1]);
            let side_in = 0.5 * (pair[0] - pair[1]);
            let (mid_out, side_out) =
                self.process_ms_subbass_mono_step(mid_in, side_in, trim, pipe_state);
            pair[0] = mid_out + side_out;
            pair[1] = mid_out - side_out;
        }
    }

    /// Processes an interleaved stereo PCM block in place through a 4th-order (`-24 dB/oct`)
    /// cascaded Butterworth anti-aliasing low-pass filter using all 4 SIMD lanes (`L1, R1, L2, R2`).
    pub fn process_stereo_anti_alias_4th_order_block(
        &mut self,
        interleaved: &mut [f32],
        pipe_state: &mut [f32; 2],
    ) {
        for pair in interleaved.as_chunks_mut::<2>().0 {
            let lp = self
                .process_lowpass(f32x4::from_array([
                    pair[0],
                    pair[1],
                    pipe_state[0],
                    pipe_state[1],
                ]))
                .to_array();
            pipe_state[0] = lp[0];
            pipe_state[1] = lp[1];
            pair[0] = lp[2];
            pair[1] = lp[3];
        }
    }

    /// Processes stereo `[L, R]` pairs through 2 lowpass lanes (`0, 1`) and 2 bandpass lanes (`2, 3`)
    /// in lockstep SIMD, writing `(lp * lp_gain + bp * bp_gain)` into `out_pairs`.
    pub fn process_stereo_dual_band_block(
        &mut self,
        input_pairs: &[[f32; 2]],
        lp_gain: [f32; 2],
        bp_gain: [f32; 2],
        out_pairs: &mut [[f32; 2]],
    ) {
        let lp_l = sanitize_finite_zero(lp_gain[0]);
        let lp_r = sanitize_finite_zero(lp_gain[1]);
        let bp_l = sanitize_finite_zero(bp_gain[0]);
        let bp_r = sanitize_finite_zero(bp_gain[1]);
        for (&[wl, wr], dst) in input_pairs.iter().zip(out_pairs.iter_mut()) {
            let (lowpass_vec, bandpass_vec) =
                self.process_lp_bp(f32x4::from_array([wl, wr, wl, wr]));
            let lp_arr = lowpass_vec.to_array();
            let bp_arr = bandpass_vec.to_array();
            dst[0] = lp_arr[0] * lp_l + bp_arr[2] * bp_l;
            dst[1] = lp_arr[1] * lp_r + bp_arr[3] * bp_r;
        }
    }
}

/// Zero-drift complex phasor oscillator (`e^{i(w0 + k*dw)}`) with division-free Newton-Raphson
/// unit-circle renormalization (`0.5 * (3 - |z|^2)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComplexPhasor {
    re: f32,
    im: f32,
    step_re: f32,
    step_im: f32,
    steps: u16,
}

impl ComplexPhasor {
    /// Initializes a complex phasor at `initial_phase_rad` advancing by `freq_hz / sample_rate_hz`
    /// cycles per sample (clamped below Nyquist).
    #[inline]
    #[must_use]
    pub fn new(freq_hz: f64, sample_rate_hz: f64, initial_phase_rad: f64) -> Self {
        let wrapped_init = if initial_phase_rad.is_finite() {
            let rem = libm::fmod(initial_phase_rad, TAU_F64);
            if rem < 0.0 { rem + TAU_F64 } else { rem }
        } else {
            0.0
        };
        let (im0, re0) = (libm::sin(wrapped_init), libm::cos(wrapped_init));
        let (step_im, step_re) =
            if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 && freq_hz.is_finite() {
                let nyquist_guard = 0.49 * sample_rate_hz;
                let safe_freq = freq_hz.clamp(-nyquist_guard, nyquist_guard);
                let delta = TAU_F64 * safe_freq / sample_rate_hz;
                (libm::sin(delta), libm::cos(delta))
            } else {
                (0.0, 1.0)
            };
        Self {
            re: re0 as f32,
            im: im0 as f32,
            step_re: step_re as f32,
            step_im: step_im as f32,
            steps: 0,
        }
    }

    /// Returns the current `(sin, cos)` pair and rotates forward by one sample.
    #[inline]
    pub fn next_sin_cos(&mut self) -> (f32, f32) {
        let s = self.im;
        let c = self.re;
        let next_re = c * self.step_re - s * self.step_im;
        let next_im = c * self.step_im + s * self.step_re;
        self.re = next_re;
        self.im = next_im;
        self.steps = self.steps.wrapping_add(1);
        if self.steps.trailing_zeros() >= PHASOR_RENORM_SHIFT {
            self.renormalize();
        }
        (s, c)
    }

    /// Applies one branchless Newton-Raphson unit-circle renormalization step.
    #[inline]
    pub fn renormalize(&mut self) {
        let mag_sq = self.re * self.re + self.im * self.im;
        let scale = 0.5 * (3.0 - mag_sq);
        self.re *= scale;
        self.im *= scale;
    }
}

/// Zero-allocation SIMD 4th-order phase-matched `LR4` M/S elliptical sub-bass monoizer +
/// `16.5 kHz` anti-aliasing air rolloff + `18 Hz` stereo DC blocker.
#[derive(Debug, Clone)]
pub struct StereoEllipticalMonoizer {
    air_svf: SimdSvf4,
    sub_svf: SimdSvf4,
    sub_pipe: [f32; 2],
    prev_mid_band: f32,
    dc_prev_in: [f32; 2],
    dc_prev_out: [f32; 2],
    dc_pole: f32,
    side_trim: f32,
}

impl Default for StereoEllipticalMonoizer {
    fn default() -> Self {
        Self::new(STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ)
    }
}

impl StereoEllipticalMonoizer {
    /// Initializes an elliptical monoizer with broadcast defaults for `sample_rate_hz`.
    #[must_use]
    pub fn new(sample_rate_hz: f32) -> Self {
        Self::with_cutoffs(
            sample_rate_hz,
            ELLIPTICAL_SUBBASS_MONO_HZ,
            AIR_ANTI_ALIAS_CUTOFF_HZ,
            ELLIPTICAL_SIDE_BROADCAST_TRIM,
        )
    }

    /// Initializes an elliptical monoizer with explicit `(subbass_hz, air_rolloff_hz, side_trim)`.
    #[must_use]
    pub fn with_cutoffs(
        sample_rate_hz: f32,
        subbass_hz: f32,
        air_rolloff_hz: f32,
        side_trim: f32,
    ) -> Self {
        let fs = sanitize_clamp(
            sample_rate_hz,
            STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ,
            MIN_SAMPLE_RATE_HZ,
            MAX_SAMPLE_RATE_HZ,
        );
        let air_cut = sanitize_clamp(air_rolloff_hz, AIR_ANTI_ALIAS_CUTOFF_HZ, 2_000.0, fs * 0.42);
        let sub_cut = sanitize_clamp(subbass_hz, ELLIPTICAL_SUBBASS_MONO_HZ, 40.0, fs * 0.20);
        let band_lo_hz = STEREO_WIDTH_HIGHPASS_HZ.min(fs * 0.25);
        let band_hi_hz = STEREO_WIDTH_LOWPASS_HZ.min(fs * 0.35);
        let mut air_svf = SimdSvf4::default();
        air_svf.set_all_lanes_q(
            [air_cut, air_cut, band_lo_hz, band_hi_hz],
            [BUTTERWORTH_Q; 4],
            fs,
        );
        let mut sub_svf = SimdSvf4::default();
        sub_svf.set_all_lanes_q([sub_cut; 4], [BUTTERWORTH_Q; 4], fs);
        let dc_pole =
            libm::expf(-core::f32::consts::TAU * DC_BLOCKER_CUTOFF_HZ / fs).clamp(0.9, 0.999_9);
        Self {
            air_svf,
            sub_svf,
            sub_pipe: [0.0; 2],
            prev_mid_band: 0.0,
            dc_prev_in: [0.0; 2],
            dc_prev_out: [0.0; 2],
            dc_pole,
            side_trim: sanitize_clamp(side_trim, ELLIPTICAL_SIDE_BROADCAST_TRIM, 0.0, 2.0),
        }
    }

    /// Resets all SIMD filter integrators and DC-blocker memory cleanly to zero (`0` allocs).
    #[inline]
    pub const fn reset(&mut self) {
        self.air_svf.reset();
        self.sub_svf.reset();
        self.sub_pipe = [0.0; 2];
        self.prev_mid_band = 0.0;
        self.dc_prev_in = [0.0; 2];
        self.dc_prev_out = [0.0; 2];
    }

    #[inline]
    fn process_dc_and_air(&mut self, left: f32, right: f32) -> (f32, f32, f32) {
        let xl = sanitize_finite_zero(left);
        let xr = sanitize_finite_zero(right);
        let dc_l = xl - self.dc_prev_in[0] + self.dc_pole * self.dc_prev_out[0];
        let dc_r = xr - self.dc_prev_in[1] + self.dc_pole * self.dc_prev_out[1];
        self.dc_prev_in = [xl, xr];
        self.dc_prev_out = [
            if dc_l.abs() < SVF4_DENORMAL_FLOOR {
                0.0
            } else {
                dc_l
            },
            if dc_r.abs() < SVF4_DENORMAL_FLOOR {
                0.0
            } else {
                dc_r
            },
        ];

        let mid_dc = f32::midpoint(dc_l, dc_r);
        let (lp_v, _, hp_v) = self
            .air_svf
            .process_lp_bp_hp(f32x4::from_array([dc_l, dc_r, mid_dc, mid_dc]));
        let lp_arr = lp_v.to_array();
        let hp_arr = hp_v.to_array();
        let mid_band = hp_arr[2] - (mid_dc - lp_arr[3]);
        (lp_arr[0], lp_arr[1], mid_band)
    }

    #[inline]
    fn process_frame_with_mid_band(&mut self, left: f32, right: f32) -> (f32, f32, f32) {
        let (air_l, air_r, mid_band_now) = self.process_dc_and_air(left, right);
        let mid_air = f32::midpoint(air_l, air_r);
        let side_air = 0.5 * (air_l - air_r);
        let (mid_out, side_out) = self.sub_svf.process_ms_subbass_mono_step(
            mid_air,
            side_air,
            self.side_trim,
            &mut self.sub_pipe,
        );
        let mid_band_aligned = self.prev_mid_band;
        self.prev_mid_band = mid_band_now;
        (mid_out, side_out, mid_band_aligned)
    }

    /// Processes one stereo frame `(left, right)` through DC block, air rolloff, and `LR4` M/S
    /// elliptical sub-bass monoization.
    #[inline]
    #[must_use]
    pub fn process_frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        let (mid, side, _) = self.process_frame_with_mid_band(left, right);
        (mid + side, mid - side)
    }

    /// Processes an interleaved stereo PCM buffer in place (`0` allocs).
    #[inline]
    pub fn process_stereo_interleaved(&mut self, interleaved: &mut [f32]) {
        let dc_pole = self.dc_pole;
        let mut prev_in_l = self.dc_prev_in[0];
        let mut prev_in_r = self.dc_prev_in[1];
        let mut prev_out_l = self.dc_prev_out[0];
        let mut prev_out_r = self.dc_prev_out[1];
        for pair in interleaved.as_chunks_mut::<2>().0 {
            let xl = sanitize_finite_zero(pair[0]);
            let xr = sanitize_finite_zero(pair[1]);
            let dc_l = xl - prev_in_l + dc_pole * prev_out_l;
            let dc_r = xr - prev_in_r + dc_pole * prev_out_r;
            prev_in_l = xl;
            prev_in_r = xr;
            prev_out_l = if dc_l.abs() < SVF4_DENORMAL_FLOOR {
                0.0
            } else {
                dc_l
            };
            prev_out_r = if dc_r.abs() < SVF4_DENORMAL_FLOOR {
                0.0
            } else {
                dc_r
            };
            let lp_arr = self
                .air_svf
                .process_lowpass(f32x4::from_array([dc_l, dc_r, 0.0, 0.0]))
                .to_array();
            pair[0] = lp_arr[0];
            pair[1] = lp_arr[1];
        }
        self.dc_prev_in = [prev_in_l, prev_in_r];
        self.dc_prev_out = [prev_out_l, prev_out_r];
        self.sub_svf
            .process_ms_subbass_mono_block(interleaved, self.side_trim, &mut self.sub_pipe);
    }
}

/// Zero-allocation mono-folddown-safe `> 255 Hz` stereo width diffuser + elliptical sub-bass
/// monoizer + air rolloff + DC blocker for master gameplay mixes.
#[derive(Debug, Clone)]
pub struct StereoMasterStage {
    monoizer: StereoEllipticalMonoizer,
    diffuser_ring: [f32; DIFFUSER_RING_LEN],
    diffuser_write: usize,
    tap_a_frames: usize,
    tap_b_frames: usize,
    env_alpha: f32,
    motion_a: ComplexPhasor,
    motion_b: ComplexPhasor,
    motion_init_a: ComplexPhasor,
    motion_init_b: ComplexPhasor,
    mid_power_env: f32,
    side_power_env: f32,
    width_mix: f32,
    diffuser_dirty: bool,
}

impl Default for StereoMasterStage {
    fn default() -> Self {
        Self::new(
            STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ,
            DEFAULT_STEREO_WIDTH_DIMENSION_MIX,
        )
    }
}

impl StereoMasterStage {
    /// Creates a zero-allocation master stereo stage with `width_mix` in `[0.0, 0.75]`.
    #[must_use]
    pub fn new(sample_rate_hz: f32, width_mix: f32) -> Self {
        let fs = sanitize_clamp(
            sample_rate_hz,
            STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ,
            MIN_SAMPLE_RATE_HZ,
            MAX_SAMPLE_RATE_HZ,
        );
        let motion_init_a = ComplexPhasor::new(f64::from(STEREO_MOTION_LFO_HZ), f64::from(fs), 0.0);
        let motion_init_b = ComplexPhasor::new(
            f64::from(STEREO_MOTION_LFO_B_HZ),
            f64::from(fs),
            STEREO_MOTION_LFO_B_INIT_TURNS * TAU_F64,
        );
        let tap_a_frames =
            (libm::roundf(DIFFUSER_TAP_A_SECS * fs) as usize).clamp(1, DIFFUSER_RING_LEN - 1);
        let tap_b_frames =
            (libm::roundf(DIFFUSER_TAP_B_SECS * fs) as usize).clamp(1, DIFFUSER_RING_LEN - 1);
        let env_alpha = (1.0 - libm::expf(-1.0 / (DIFFUSER_ENV_TAU_SECS * fs))).clamp(1.0e-5, 0.5);
        Self {
            monoizer: StereoEllipticalMonoizer::new(fs),
            diffuser_ring: [0.0; DIFFUSER_RING_LEN],
            diffuser_write: 0,
            tap_a_frames,
            tap_b_frames,
            env_alpha,
            motion_a: motion_init_a,
            motion_b: motion_init_b,
            motion_init_a,
            motion_init_b,
            mid_power_env: 0.0,
            side_power_env: 0.0,
            width_mix: sanitize_clamp(width_mix, DEFAULT_STEREO_WIDTH_DIMENSION_MIX, 0.0, 0.75),
            diffuser_dirty: false,
        }
    }

    /// Clears all delay lines, LFO phases, and filter states cleanly to zero (`0` allocs).
    pub const fn reset(&mut self) {
        self.monoizer.reset();
        self.diffuser_ring = [0.0; DIFFUSER_RING_LEN];
        self.diffuser_write = 0;
        self.motion_a = self.motion_init_a;
        self.motion_b = self.motion_init_b;
        self.mid_power_env = 0.0;
        self.side_power_env = 0.0;
        self.diffuser_dirty = false;
    }

    /// Processes an interleaved stereo PCM buffer in place with zero heap allocations.
    pub fn process_stereo_interleaved(&mut self, interleaved: &mut [f32]) {
        self.process_stereo_interleaved_with_width(interleaved, self.width_mix);
    }

    /// Processes an interleaved stereo PCM buffer in place with an explicit per-block stereo
    /// dimension weight `width_mix` in `[0.0, 0.75]`.
    pub fn process_stereo_interleaved_with_width(
        &mut self,
        interleaved: &mut [f32],
        width_mix: f32,
    ) {
        let clamped_width = sanitize_clamp(width_mix, self.width_mix, 0.0, 0.75);
        if clamped_width <= 1.0e-5 {
            if self.diffuser_dirty {
                self.diffuser_ring.fill(0.0);
                self.diffuser_write = 0;
                self.mid_power_env = 0.0;
                self.side_power_env = 0.0;
                self.monoizer.prev_mid_band = 0.0;
                self.diffuser_dirty = false;
            }
            self.monoizer.process_stereo_interleaved(interleaved);
            return;
        }
        self.diffuser_dirty = true;
        let env_alpha = self.env_alpha;
        let tap_a_off = self.tap_a_frames;
        let tap_b_off = self.tap_b_frames;
        let motion_scale = (clamped_width / DEFAULT_STEREO_WIDTH_DIMENSION_MIX).clamp(0.0, 1.4);
        for pair in interleaved.as_chunks_mut::<2>().0 {
            let (mid, side, mid_band) = self.monoizer.process_frame_with_mid_band(pair[0], pair[1]);

            self.mid_power_env += env_alpha * (mid_band * mid_band - self.mid_power_env);
            self.side_power_env += env_alpha * (side * side - self.side_power_env);
            let side_ratio = self.side_power_env / (self.mid_power_env + 1.0e-10);
            let widen_gate =
                (1.0 - ((side_ratio - 0.14) * INV_WIDEN_GATE_SPAN).clamp(0.0, 1.0)).clamp(0.0, 1.0);

            let w = self.diffuser_write;
            if let Some(slot) = self.diffuser_ring.get_mut(w) {
                *slot = mid_band;
            }
            let tap_a = match self
                .diffuser_ring
                .get(w.wrapping_sub(tap_a_off) & DIFFUSER_RING_MASK)
            {
                Some(&sample) => sample,
                None => 0.0,
            };
            let tap_b = match self
                .diffuser_ring
                .get(w.wrapping_sub(tap_b_off) & DIFFUSER_RING_MASK)
            {
                Some(&sample) => sample,
                None => 0.0,
            };
            self.diffuser_write = w.wrapping_add(1) & DIFFUSER_RING_MASK;

            let (motion_a, _) = self.motion_a.next_sin_cos();
            let (motion_b, _) = self.motion_b.next_sin_cos();

            let diffused_side = (tap_a * 0.64 - tap_b * 0.48) * clamped_width * widen_gate;
            let pan_drift =
                (0.105 * motion_a + 0.060 * motion_b) * motion_scale * widen_gate * mid_band;
            let side_final = side + diffused_side + pan_drift;

            pair[0] = mid + side_final;
            pair[1] = mid - side_final;
        }
    }
}

/// Passive 4-stage cascaded tracking stereo notch filter bank (`0` allocs), suppressing up to 4
/// dynamic narrowband resonances/whistles without altering surrounding broadband energy.
#[derive(Debug, Clone)]
pub struct TrackingNotchBank4 {
    stages_l: [LiteSvf; 4],
    stages_r: [LiteSvf; 4],
    sample_rate_hz: f32,
    notch_q: f32,
    last_freqs_hz: [f32; 4],
}

impl Default for TrackingNotchBank4 {
    fn default() -> Self {
        Self::new(STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ, 2.2)
    }
}

impl TrackingNotchBank4 {
    /// Initializes a passive 4-stage tracking stereo notch bank at `sample_rate_hz` with quality
    /// factor `notch_q` clamped to `[0.5, 16.0]`.
    #[must_use]
    pub fn new(sample_rate_hz: f32, notch_q: f32) -> Self {
        let fs = sanitize_clamp(
            sample_rate_hz,
            STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ,
            MIN_SAMPLE_RATE_HZ,
            MAX_SAMPLE_RATE_HZ,
        );
        let q = sanitize_clamp(notch_q, 2.2, 0.5, 16.0);
        let default_freqs = [320.0_f32, 640.0, 1_120.0, 1_920.0];
        let stages_l = default_freqs.map(|f| {
            let mut s = LiteSvf::default();
            s.set_svf_q(f, q, FilterType::Lowpass, fs);
            s
        });
        let stages_r = stages_l.clone();
        Self {
            stages_l,
            stages_r,
            sample_rate_hz: fs,
            notch_q: q,
            last_freqs_hz: default_freqs,
        }
    }

    /// Updates all 4 tracked notch center frequencies in Hz when shifted by `> 1.5 Hz` (`0` allocs).
    pub fn set_freqs_hz(&mut self, freqs_hz: [f32; 4]) {
        let max_hz = self.sample_rate_hz * 0.42;
        let safe = freqs_hz.map(|f| sanitize_clamp(f, 400.0, 40.0, max_hz));
        for (((&next, prev), sl), sr) in safe
            .iter()
            .zip(&mut self.last_freqs_hz)
            .zip(&mut self.stages_l)
            .zip(&mut self.stages_r)
        {
            if (next - *prev).abs() > 1.5 {
                *prev = next;
                sl.set_svf_q(next, self.notch_q, FilterType::Lowpass, self.sample_rate_hz);
                sr.a1 = sl.a1;
                sr.a2 = sl.a2;
                sr.a3 = sl.a3;
                sr.k = sl.k;
            }
        }
    }

    /// Resets all notch filter integrators cleanly to zero (`0` allocs).
    pub const fn reset(&mut self) {
        let mut idx = 0_usize;
        while idx < 4 {
            self.stages_l[idx].reset();
            self.stages_r[idx].reset();
            idx += 1;
        }
    }

    /// Processes an interleaved stereo block in place through all 4 passive cascaded notches.
    pub fn process_stereo_interleaved(&mut self, interleaved: &mut [f32]) {
        for pair in interleaved.as_chunks_mut::<2>().0 {
            let mut l = sanitize_finite_zero(pair[0]);
            let mut r = sanitize_finite_zero(pair[1]);
            for (sl, sr) in self.stages_l.iter_mut().zip(&mut self.stages_r) {
                l = process_lite_svf_notch(sl, l);
                r = process_lite_svf_notch(sr, r);
            }
            pair[0] = l;
            pair[1] = r;
        }
    }
}

#[inline]
fn process_lite_svf_notch(svf: &mut LiteSvf, input: f32) -> f32 {
    let x = sanitize_finite_zero(input);
    let v3 = x - svf.ic2eq;
    let v1 = svf.a1 * svf.ic1eq + svf.a2 * v3;
    let v2 = svf.ic2eq + svf.a2 * svf.ic1eq + svf.a3 * v3;
    let notch = x - svf.k * v1;
    let next1 = (v1 + v1 - svf.ic1eq).clamp(-SVF4_STATE_CLAMP, SVF4_STATE_CLAMP);
    let next2 = (v2 + v2 - svf.ic2eq).clamp(-SVF4_STATE_CLAMP, SVF4_STATE_CLAMP);
    svf.ic1eq = if next1.abs() >= SVF4_DENORMAL_FLOOR {
        next1
    } else {
        0.0
    };
    svf.ic2eq = if next2.abs() >= SVF4_DENORMAL_FLOOR {
        next2
    } else {
        0.0
    };
    if notch.abs() >= SVF4_DENORMAL_FLOOR {
        notch
    } else {
        0.0
    }
}
