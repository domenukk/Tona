//! Implicit TPT/ZDF 4-pole transistor ladder filter kernel (`scalar f32` and `SIMD f32x8`).
//!
//! Implements Vadim Zavalishin's Topology-Preserving Transform (TPT) 4-pole Moog
//! transistor ladder with instantaneous zero-delay feedback ($\Sigma_S$) and
//! analytical Newton-Raphson non-linear transistor saturation.

use serde::{Deserialize, Serialize};
#[cfg(feature = "simd")]
use wide::f32x8;

use crate::fast_math::FastMathExt;

/// Minimum allowed cutoff frequency in Hz.
pub const MIN_CUTOFF_HZ: f32 = 10.0;
/// Maximum ratio of cutoff to sample rate to prevent `tan()` singularity at Nyquist.
pub const MAX_NYQUIST_RATIO: f32 = 0.49;
/// Minimum valid sample rate in Hz.
pub const MIN_SAMPLE_RATE: f32 = 1.0;
/// Maximum feedback resonance factor $k$ for the 4-pole ladder.
pub const MAX_RESONANCE_K: f32 = 4.5;
/// Feedback gain $k$ corresponding to normalized `resonance = 1.0` (self-oscillation regime).
pub const SELF_OSC_RESONANCE_K: f32 = 4.2;
/// Default passband bass-compensation factor $c_{\text{bass}} \in [0.0, 1.0]$.
pub const DEFAULT_BASS_COMP: f32 = 0.5;
/// Pre-`tanh` input headroom scaling preserving small-signal `sech^2` slope under drive.
pub const LADDER_INPUT_HEADROOM: f32 = 0.5;
/// Post-ladder output gain restoring unity passband level from [`LADDER_INPUT_HEADROOM`].
const LADDER_HEADROOM_RESTORE: f32 = 2.0;
/// Normalized post-ladder gain damping scale for `drive > 1.0`.
const LADDER_DRIVE_NORM_SCALE: f32 = 0.55;
/// Upper bound on normalized post-ladder drive damping so extreme drive stays audible.
const LADDER_DRIVE_NORM_MAX: f32 = 2.5;
/// Feedback threshold below which the 4-pole feedback loop reduces to open-loop `tanh(x_comp)`.
const MIN_FEEDBACK_K: f32 = 1.0e-7;
/// Newton-Raphson convergence residual tolerance for early exit.
const NR_CONVERGENCE_TOL: f32 = 2.0e-4;
/// Padé `[9/8]` input clamp bound matching [`crate::fast_math::fast_tanh_f32x8`].
const PADE_TANH_CLAMP: f32 = 6.30;
const PADE_NUM_C2: f32 = 4_729_725.0 / 34_459_425.0;
const PADE_NUM_C4: f32 = 135_135.0 / 34_459_425.0;
const PADE_NUM_C6: f32 = 990.0 / 34_459_425.0;
const PADE_NUM_C8: f32 = 1.0 / 34_459_425.0;
const PADE_DEN_C2: f32 = 16_216_200.0 / 34_459_425.0;
const PADE_DEN_C4: f32 = 945_945.0 / 34_459_425.0;
const PADE_DEN_C6: f32 = 13_860.0 / 34_459_425.0;
const PADE_DEN_C8: f32 = 45.0 / 34_459_425.0;

/// Flushes subnormal/denormal numbers and non-finite values to `0.0`.
#[inline(always)]
#[must_use]
pub const fn flush_denormal(x: f32) -> f32 {
    const DENORMAL_BOUND: u32 = 0x1600_0000;
    const FINITE_BOUND: u32 = 0x7F80_0000 - DENORMAL_BOUND;
    let bits = x.to_bits() & 0x7FFF_FFFF;
    if bits.wrapping_sub(DENORMAL_BOUND) >= FINITE_BOUND {
        0.0
    } else {
        x
    }
}

/// Scalar $C^\infty$ `[9/8]` Padé hyperbolic tangent saturation matching `fast_tanh_f32x8` bit-for-bit.
#[inline(always)]
#[must_use]
pub fn ladder_tanh(x: f32) -> f32 {
    if x.is_nan() {
        return 0.0;
    }
    let u = x.clamp(-PADE_TANH_CLAMP, PADE_TANH_CLAMP);
    let u2 = u * u;
    let num =
        u * (1.0 + u2 * (PADE_NUM_C2 + u2 * (PADE_NUM_C4 + u2 * (PADE_NUM_C6 + u2 * PADE_NUM_C8))));
    let den = 1.0 + u2 * (PADE_DEN_C2 + u2 * (PADE_DEN_C4 + u2 * (PADE_DEN_C6 + u2 * PADE_DEN_C8)));
    (num / den).clamp(-1.0, 1.0)
}

/// 8-lane branchless SIMD hyperbolic tangent saturation delegating to [`crate::fast_math::fast_tanh_f32x8`].
#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
pub fn fast_tanh_f32x8(x: f32x8) -> f32x8 {
    crate::fast_math::fast_tanh_f32x8(x)
}

/// Discrete pole count selector for simplified 2-pole / 3-pole / 4-pole lowpass taps.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LadderPoles {
    /// 2-pole (-12 dB/octave) low-pass tap (`y_2`).
    Two = 2,
    /// 3-pole (-18 dB/octave) low-pass tap (`y_3`).
    Three = 3,
    /// 4-pole (-24 dB/octave) low-pass tap (`y_4`).
    #[default]
    Four = 4,
}

impl LadderPoles {
    /// Converts a pole count into the corresponding [`LadderMode`].
    #[inline(always)]
    #[must_use]
    pub const fn to_mode(self) -> LadderMode {
        match self {
            Self::Two => LadderMode::LowPass12,
            Self::Three => LadderMode::LowPass18,
            Self::Four => LadderMode::LowPass24,
        }
    }
}

/// Multi-pole tap mode for the 4-stage transistor ladder.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LadderMode {
    /// 4-pole (-24 dB/oct) Low-Pass: `(0, 0, 0, 0, 1)`.
    #[default]
    LowPass24 = 0,
    /// 4-pole (-24 dB/oct) High-Pass: `(1, -4, 6, -4, 1)`.
    HighPass24 = 1,
    /// 4-pole Band-Pass: `(0, 0, 4, -8, 4)`.
    BandPass24 = 2,
    /// 4-pole Band-Reject / Notch: `(1, 0, -4, 8, -4)`.
    Notch = 3,
    /// 2-pole (-12 dB/oct) Low-Pass: `(0, 0, 1, 0, 0)`.
    LowPass12 = 4,
    /// 3-pole (-18 dB/oct) Low-Pass: `(0, 0, 0, 1, 0)`.
    LowPass18 = 5,
}

impl LadderMode {
    /// Converts an integer parameter index (`0..=5`) to a [`LadderMode`].
    #[inline(always)]
    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::HighPass24,
            2 => Self::BandPass24,
            3 => Self::Notch,
            4 => Self::LowPass12,
            5 => Self::LowPass18,
            _ => Self::LowPass24,
        }
    }

    /// Returns the 5-tap weights `(c_0, c_1, c_2, c_3, c_4)` on `(u, y_1, y_2, y_3, y_4)`.
    #[inline(always)]
    #[must_use]
    pub const fn tap_weights(self) -> [f32; 5] {
        match self {
            Self::LowPass24 => [0.0, 0.0, 0.0, 0.0, 1.0],
            Self::LowPass18 => [0.0, 0.0, 0.0, 1.0, 0.0],
            Self::LowPass12 => [0.0, 0.0, 1.0, 0.0, 0.0],
            Self::BandPass24 => [0.0, 0.0, 4.0, -8.0, 4.0],
            Self::HighPass24 => [1.0, -4.0, 6.0, -4.0, 1.0],
            Self::Notch => [1.0, 0.0, -4.0, 8.0, -4.0],
        }
    }

    /// Evaluates the multi-pole tap linear combination on scalar stage outputs.
    #[inline(always)]
    #[must_use]
    pub fn mix_taps(self, u: f32, y1: f32, y2: f32, y3: f32, y4: f32) -> f32 {
        match self {
            Self::LowPass24 => y4,
            Self::LowPass18 => y3,
            Self::LowPass12 => y2,
            Self::BandPass24 => 4.0 * (y2 - 2.0 * y3 + y4),
            Self::HighPass24 => u - 4.0 * y1 + 6.0 * y2 - 4.0 * y3 + y4,
            Self::Notch => u - 4.0 * (y2 - 2.0 * y3 + y4),
        }
    }

    /// Evaluates the multi-pole tap linear combination on 8-lane SIMD stage outputs.
    #[cfg(feature = "simd")]
    #[inline(always)]
    #[must_use]
    pub fn mix_taps_simd(self, u: f32x8, y1: f32x8, y2: f32x8, y3: f32x8, y4: f32x8) -> f32x8 {
        match self {
            Self::LowPass24 => y4,
            Self::LowPass18 => y3,
            Self::LowPass12 => y2,
            Self::BandPass24 => f32x8::splat(4.0) * (y2 - f32x8::splat(2.0) * y3 + y4),
            Self::HighPass24 => {
                u - f32x8::splat(4.0) * y1 + f32x8::splat(6.0) * y2 - f32x8::splat(4.0) * y3 + y4
            }
            Self::Notch => u - f32x8::splat(4.0) * (y2 - f32x8::splat(2.0) * y3 + y4),
        }
    }
}

/// Pre-computed TPT coefficients for the implicit 4-pole ladder solver.
#[derive(Debug, Clone, Copy)]
pub struct ZdfLadderCoeffs {
    /// Pre-warped integrator gain (`g = tan(pi * f_c / f_s)`).
    pub g: f32,
    /// Instantaneous 1-pole gain `G = g / (1 + g)`.
    pub big_g: f32,
    /// State scaling factor `1 / (1 + g)`.
    pub inv_one_plus_g: f32,
    /// `G^2`.
    pub g2: f32,
    /// `G^3`.
    pub g3: f32,
    /// `G^4`.
    pub g4: f32,
    /// Global feedback gain `k` in `[0.0, 4.5]`.
    pub k: f32,
    /// Product `k * G^4` used in the implicit Newton-Raphson feedback Jacobian.
    pub k_g4: f32,
    /// Reciprocal of closed-loop denominator `1 / (1 + k * G^4)`.
    pub inv_one_plus_k_g4: f32,
    /// Linear input drive multiplier.
    pub drive: f32,
    /// Passband bass-compensation factor `c_bass` in `[0.0, 1.0]`.
    pub bass_comp: f32,
    /// Pre-`tanh` input gain `LADDER_INPUT_HEADROOM * drive` preserving small-signal `sech^2` slope.
    pub comp_gain: f32,
    /// Post-ladder output gain `(2.0 * (1 + c_bass * k)) / (1 + drive_norm)` restoring unity passband level.
    pub out_gain: f32,
}

impl Default for ZdfLadderCoeffs {
    fn default() -> Self {
        Self::from_cutoff_k(1000.0, 0.0, 1.0, 0.0, 44100.0)
    }
}

impl ZdfLadderCoeffs {
    /// Computes TPT ladder coefficients from pre-warped `g` and feedback `k`.
    #[inline]
    #[must_use]
    pub fn from_g_and_k(g: f32, k: f32, drive: f32, bass_comp: f32) -> Self {
        let valid_g = if g.is_finite() && g >= 0.0 { g } else { 0.0 };
        let valid_k = if k.is_finite() {
            k.clamp(0.0, MAX_RESONANCE_K)
        } else {
            0.0
        };
        let valid_drive = if drive.is_finite() && drive > 0.0 {
            drive
        } else {
            1.0
        };
        let valid_bass = if bass_comp.is_finite() {
            bass_comp.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let inv_one_plus_g = 1.0 / (1.0 + valid_g);
        let big_g = valid_g * inv_one_plus_g;
        let g2 = big_g * big_g;
        let g3 = g2 * big_g;
        let g4 = g2 * g2;
        let k_g4 = valid_k * g4;
        let inv_one_plus_k_g4 = 1.0 / (1.0 + k_g4);
        let comp_gain = LADDER_INPUT_HEADROOM * valid_drive;
        let drive_norm =
            ((valid_drive - 1.0).max(0.0) * LADDER_DRIVE_NORM_SCALE).min(LADDER_DRIVE_NORM_MAX);
        let out_gain =
            (LADDER_HEADROOM_RESTORE * valid_bass.fast_mul_add(valid_k, 1.0)) / (1.0 + drive_norm);

        Self {
            g: valid_g,
            big_g,
            inv_one_plus_g,
            g2,
            g3,
            g4,
            k: valid_k,
            k_g4,
            inv_one_plus_k_g4,
            drive: valid_drive,
            bass_comp: valid_bass,
            comp_gain,
            out_gain,
        }
    }

    /// Computes TPT ladder coefficients from cutoff frequency in Hz and feedback `k` in `[0.0, 4.5]`.
    #[inline]
    #[must_use]
    pub fn from_cutoff_k(
        cutoff_hz: f32,
        k: f32,
        drive: f32,
        bass_comp: f32,
        sample_rate: f32,
    ) -> Self {
        let sr = if sample_rate.is_finite() && sample_rate >= MIN_SAMPLE_RATE {
            sample_rate
        } else {
            44100.0
        };
        let max_fc = (sr * MAX_NYQUIST_RATIO).max(MIN_CUTOFF_HZ);
        let fc = if cutoff_hz.is_finite() {
            cutoff_hz.clamp(MIN_CUTOFF_HZ, max_fc)
        } else {
            1000.0f32.min(max_fc)
        };
        let norm = (fc / sr).clamp(1e-5, MAX_NYQUIST_RATIO);
        let g = crate::fast_math::tan_svf_f32(core::f32::consts::PI * norm);
        Self::from_g_and_k(g, k, drive, bass_comp)
    }

    /// Computes TPT ladder coefficients from cutoff in Hz and normalized resonance in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn from_normalized_resonance(
        cutoff_hz: f32,
        resonance: f32,
        drive: f32,
        bass_comp: f32,
        sample_rate: f32,
    ) -> Self {
        let res = if resonance.is_finite() {
            resonance.clamp(0.0, 1.07)
        } else {
            0.0
        };
        Self::from_cutoff_k(
            cutoff_hz,
            res * SELF_OSC_RESONANCE_K,
            drive,
            bass_comp,
            sample_rate,
        )
    }
}

/// Scalar 4-pole implicit TPT/ZDF transistor ladder filter kernel.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZdfLadderKernel {
    /// Stage 1 trapezoidal integrator state.
    pub s1: f32,
    /// Stage 2 trapezoidal integrator state.
    pub s2: f32,
    /// Stage 3 trapezoidal integrator state.
    pub s3: f32,
    /// Stage 4 trapezoidal integrator state.
    pub s4: f32,
}

impl ZdfLadderKernel {
    /// Creates a zeroed ladder filter kernel.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            s1: 0.0,
            s2: 0.0,
            s3: 0.0,
            s4: 0.0,
        }
    }

    /// Resets all 4 integrator states to silence.
    #[inline]
    pub const fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
        self.s3 = 0.0;
        self.s4 = 0.0;
    }

    /// Flushes non-finite state values to zero.
    #[inline(always)]
    pub const fn sanitize(&mut self) {
        if !self.s1.is_finite()
            || !self.s2.is_finite()
            || !self.s3.is_finite()
            || !self.s4.is_finite()
        {
            self.reset();
        }
    }

    /// Flushes subnormal integrator states at block boundaries.
    #[inline(always)]
    pub const fn flush_states(&mut self) {
        self.s1 = flush_denormal(self.s1);
        self.s2 = flush_denormal(self.s2);
        self.s3 = flush_denormal(self.s3);
        self.s4 = flush_denormal(self.s4);
    }

    /// Block-inner-loop solver assuming `sanitize()` was called at block entry and hardware
    /// FTZ/DAZ (`ScopedFlushDenormal`) is active.
    #[inline(always)]
    pub fn process_sample_fast(
        &mut self,
        input: f32,
        coeffs: &ZdfLadderCoeffs,
        mode: LadderMode,
    ) -> f32 {
        let x = if input.is_finite() { input } else { 0.0 };
        let x_comp = x * coeffs.comp_gain;

        let big_g = coeffs.big_g;
        let inv_1pg = coeffs.inv_one_plus_g;
        let k = coeffs.k;
        let g4 = coeffs.g4;
        let k_g4 = coeffs.k_g4;

        let u = if k <= MIN_FEEDBACK_K {
            ladder_tanh(x_comp)
        } else {
            // Instantaneous state sum \Sigma_S = (G(G(G s_1 + s_2) + s_3) + s_4) / (1 + g)
            let sigma_s = big_g.fast_mul_add(
                big_g.fast_mul_add(big_g.fast_mul_add(self.s1, self.s2), self.s3),
                self.s4,
            ) * inv_1pg;

            // Initial linear TPT predictor u^(0) = tanh((x_comp - k \Sigma_S) / (1 + k G^4))
            let u_lin = k.fast_mul_add(-sigma_s, x_comp) * coeffs.inv_one_plus_k_g4;
            let u0 = ladder_tanh(u_lin);

            // Exact algebraic residual at u^(0): \xi_0 - u_lin = k G^4 (u_lin - u_0).
            // Since |tanh'(\xi)| <= 1, |u_1 - u_0| <= |t_0 - u_0| <= |err0|.
            let err0 = k_g4 * (u_lin - u0);
            if err0.abs() <= NR_CONVERGENCE_TOL {
                u0
            } else {
                let xi0 = u_lin + err0;
                let t0 = ladder_tanh(xi0);
                let sech2_0 = (1.0 - t0 * t0).max(0.0);
                let u1 = u0 - (u0 - t0) / k_g4.fast_mul_add(sech2_0, 1.0);
                if (u1 - u0).abs() <= NR_CONVERGENCE_TOL {
                    u1
                } else {
                    let xi1 = k.fast_mul_add(-g4.fast_mul_add(u1, sigma_s), x_comp);
                    let t1 = ladder_tanh(xi1);
                    let sech2_1 = (1.0 - t1 * t1).max(0.0);
                    u1 - (u1 - t1) / k_g4.fast_mul_add(sech2_1, 1.0)
                }
            }
        };

        // 4 cascaded TPT trapezoidal integrators
        let v1 = big_g * (u - self.s1);
        let y1 = v1 + self.s1;
        self.s1 = y1 + v1;

        let v2 = big_g * (y1 - self.s2);
        let y2 = v2 + self.s2;
        self.s2 = y2 + v2;

        let v3 = big_g * (y2 - self.s3);
        let y3 = v3 + self.s3;
        self.s3 = y3 + v3;

        let v4 = big_g * (y3 - self.s4);
        let y4 = v4 + self.s4;
        self.s4 = y4 + v4;

        mode.mix_taps(u, y1, y2, y3, y4) * coeffs.out_gain
    }

    /// Solves one sample of the implicit 4-pole TPT transistor ladder with Newton-Raphson refinement.
    #[inline(always)]
    pub fn process_sample(
        &mut self,
        input: f32,
        coeffs: &ZdfLadderCoeffs,
        mode: LadderMode,
    ) -> f32 {
        self.sanitize();
        let out = self.process_sample_fast(input, coeffs, mode);
        self.flush_states();
        flush_denormal(out)
    }

    /// Convenience helper for processing with a discrete [`LadderPoles`] low-pass tap.
    #[inline(always)]
    pub fn process_poles(
        &mut self,
        input: f32,
        coeffs: &ZdfLadderCoeffs,
        poles: LadderPoles,
    ) -> f32 {
        self.process_sample(input, coeffs, poles.to_mode())
    }
}

/// 8-lane SIMD 4-pole implicit TPT/ZDF transistor ladder filter kernel.
#[cfg(feature = "simd")]
#[derive(Debug, Clone, Copy)]
pub struct ZdfLadderSimd8 {
    /// Stage 1 trapezoidal integrator state across 8 lanes.
    pub s1: f32x8,
    /// Stage 2 trapezoidal integrator state across 8 lanes.
    pub s2: f32x8,
    /// Stage 3 trapezoidal integrator state across 8 lanes.
    pub s3: f32x8,
    /// Stage 4 trapezoidal integrator state across 8 lanes.
    pub s4: f32x8,
}

#[cfg(feature = "simd")]
impl Default for ZdfLadderSimd8 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "simd")]
impl ZdfLadderSimd8 {
    /// Creates a zeroed 8-lane SIMD ladder kernel.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            s1: f32x8::ZERO,
            s2: f32x8::ZERO,
            s3: f32x8::ZERO,
            s4: f32x8::ZERO,
        }
    }

    /// Loads 8 scalar [`ZdfLadderKernel`] channel states into an 8-lane SIMD state.
    #[inline]
    #[must_use]
    pub const fn from_kernels(kernels: &[ZdfLadderKernel; 8]) -> Self {
        Self {
            s1: f32x8::from_array([
                kernels[0].s1,
                kernels[1].s1,
                kernels[2].s1,
                kernels[3].s1,
                kernels[4].s1,
                kernels[5].s1,
                kernels[6].s1,
                kernels[7].s1,
            ]),
            s2: f32x8::from_array([
                kernels[0].s2,
                kernels[1].s2,
                kernels[2].s2,
                kernels[3].s2,
                kernels[4].s2,
                kernels[5].s2,
                kernels[6].s2,
                kernels[7].s2,
            ]),
            s3: f32x8::from_array([
                kernels[0].s3,
                kernels[1].s3,
                kernels[2].s3,
                kernels[3].s3,
                kernels[4].s3,
                kernels[5].s3,
                kernels[6].s3,
                kernels[7].s3,
            ]),
            s4: f32x8::from_array([
                kernels[0].s4,
                kernels[1].s4,
                kernels[2].s4,
                kernels[3].s4,
                kernels[4].s4,
                kernels[5].s4,
                kernels[6].s4,
                kernels[7].s4,
            ]),
        }
    }

    /// Writes the 8-lane SIMD state back into 8 scalar [`ZdfLadderKernel`] channel states.
    #[inline]
    pub fn store_to_kernels(&self, kernels: &mut [ZdfLadderKernel]) {
        let s1_arr: [f32; 8] = self.s1.into();
        let s2_arr: [f32; 8] = self.s2.into();
        let s3_arr: [f32; 8] = self.s3.into();
        let s4_arr: [f32; 8] = self.s4.into();
        for ch in 0..kernels.len().min(8) {
            kernels[ch].s1 = flush_denormal(s1_arr[ch]);
            kernels[ch].s2 = flush_denormal(s2_arr[ch]);
            kernels[ch].s3 = flush_denormal(s3_arr[ch]);
            kernels[ch].s4 = flush_denormal(s4_arr[ch]);
        }
    }

    /// Solves one 8-lane SIMD frame of the implicit 4-pole TPT ladder with Newton-Raphson refinement.
    #[inline(always)]
    pub fn process_sample(
        &mut self,
        input: f32x8,
        coeffs: &ZdfLadderCoeffs,
        mode: LadderMode,
    ) -> f32x8 {
        let inf = f32x8::INFINITY;
        let input = input.abs().simd_lt(inf) & input;
        self.s1 = self.s1.abs().simd_lt(inf) & self.s1;
        self.s2 = self.s2.abs().simd_lt(inf) & self.s2;
        self.s3 = self.s3.abs().simd_lt(inf) & self.s3;
        self.s4 = self.s4.abs().simd_lt(inf) & self.s4;

        let one = f32x8::ONE;
        let zero = f32x8::ZERO;
        let x_comp = input * f32x8::splat(coeffs.comp_gain);
        let big_g = f32x8::splat(coeffs.big_g);

        let u = if coeffs.k <= MIN_FEEDBACK_K {
            fast_tanh_f32x8(x_comp)
        } else {
            let inv_1pg = f32x8::splat(coeffs.inv_one_plus_g);
            let k = f32x8::splat(coeffs.k);
            let g4 = f32x8::splat(coeffs.g4);
            let k_g4 = f32x8::splat(coeffs.k_g4);
            let inv_1p_kg4 = f32x8::splat(coeffs.inv_one_plus_k_g4);
            let nr_tol = f32x8::splat(NR_CONVERGENCE_TOL);

            let sigma_s = big_g.mul_add(
                big_g.mul_add(big_g.mul_add(self.s1, self.s2), self.s3),
                self.s4,
            ) * inv_1pg;

            let u_lin = (x_comp - k * sigma_s) * inv_1p_kg4;
            let u0 = fast_tanh_f32x8(u_lin);
            let err0 = k_g4 * (u_lin - u0);
            let m0 = err0.abs().simd_gt(nr_tol);
            if m0.any() {
                let xi0 = u_lin + err0;
                let t0 = fast_tanh_f32x8(xi0);
                let sech2_0 = (one - t0 * t0).max(zero);
                let u1_raw = u0 - (u0 - t0) / k_g4.mul_add(sech2_0, one);
                let u1 = m0.select(u1_raw, u0);
                let m1 = m0 & (u1 - u0).abs().simd_gt(nr_tol);
                if m1.any() {
                    let xi1 = x_comp - k * g4.mul_add(u1, sigma_s);
                    let t1 = fast_tanh_f32x8(xi1);
                    let sech2_1 = (one - t1 * t1).max(zero);
                    let u2_raw = u1 - (u1 - t1) / k_g4.mul_add(sech2_1, one);
                    m1.select(u2_raw, u1)
                } else {
                    u1
                }
            } else {
                u0
            }
        };

        let v1 = big_g * (u - self.s1);
        let y1 = v1 + self.s1;
        self.s1 = y1 + v1;

        let v2 = big_g * (y1 - self.s2);
        let y2 = v2 + self.s2;
        self.s2 = y2 + v2;

        let v3 = big_g * (y2 - self.s3);
        let y3 = v3 + self.s3;
        self.s3 = y3 + v3;

        let v4 = big_g * (y3 - self.s4);
        let y4 = v4 + self.s4;
        self.s4 = y4 + v4;

        mode.mix_taps_simd(u, y1, y2, y3, y4) * f32x8::splat(coeffs.out_gain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Measures fundamental oscillation frequency via sub-sample linear zero-crossing interpolation
    /// over the steady-state portion of the buffer.
    pub fn measure_zero_crossing_freq(samples: &[f32], sample_rate: f32) -> f32 {
        let mut crossings = alloc::vec::Vec::new();
        for i in 1..samples.len() {
            let y0 = samples[i - 1];
            let y1 = samples[i];
            if y0 <= 0.0 && y1 > 0.0 {
                let frac = -y0 / (y1 - y0).max(1e-12);
                crossings.push((i - 1) as f64 + f64::from(frac));
            }
        }
        if crossings.len() < 3 {
            return 0.0;
        }
        let first = crossings[0];
        let last = crossings[crossings.len() - 1];
        let periods = (crossings.len() - 1) as f64;
        let avg_period_samples = (last - first) / periods;
        (f64::from(sample_rate) / avg_period_samples) as f32
    }

    #[test]
    fn test_zdf_ladder_1v_per_octave_self_oscillation_accuracy() {
        let base_sr = 48_000.0f32;
        let oversample_sr = base_sr * 2.0; // 2x oversampled at fs = 48 kHz -> 96 kHz
        let target_freqs = [
            110.0f32, 220.0, 440.0, 880.0, 1760.0, 3520.0, 7040.0, 10000.0,
        ];

        for &fc in &target_freqs {
            let mut kernel = ZdfLadderKernel::new();
            kernel.s1 = 0.5;
            let coeffs =
                ZdfLadderCoeffs::from_normalized_resonance(fc, 1.0, 1.0, 0.0, oversample_sr);
            let total_samples = 16_384usize;
            let warmup = 4_096usize;
            let mut steady = alloc::vec::Vec::with_capacity(total_samples - warmup);

            for n in 0..total_samples {
                let y = kernel.process_sample(0.0, &coeffs, LadderMode::LowPass24);
                if n >= warmup {
                    steady.push(y);
                }
            }

            let measured_hz = measure_zero_crossing_freq(&steady, oversample_sr);
            assert!(
                measured_hz > 0.0,
                "Expected sustained self-oscillation at fc={fc} Hz"
            );
            let cents_error = 1200.0 * (measured_hz / fc).log2().abs();
            assert!(
                cents_error < 5.0,
                "Self-oscillation pitch error at fc={fc} Hz is {cents_error:.3} cents (measured {measured_hz:.2} Hz), expected < 5.0 cents"
            );
        }
    }

    #[test]
    fn test_zdf_ladder_bass_compensation_preserves_passband_unity() {
        let sr = 48_000.0f32;
        let fc = 2_000.0f32;
        let test_freq = 80.0f32;
        let amp = 0.15f32;
        let num_samples = 8_192usize;
        let warmup = 2_048usize;

        let measure_rms = |res: f32, bass_comp: f32| -> f32 {
            let mut kernel = ZdfLadderKernel::new();
            let coeffs = ZdfLadderCoeffs::from_normalized_resonance(fc, res, 1.0, bass_comp, sr);
            let mut sum_sq = 0.0f64;
            let mut count = 0usize;
            for n in 0..num_samples {
                let t = n as f32 / sr;
                let x = amp * (core::f32::consts::TAU * test_freq * t).sin();
                let y = kernel.process_sample(x, &coeffs, LadderMode::LowPass24);
                if n >= warmup {
                    sum_sq += f64::from(y) * f64::from(y);
                    count += 1;
                }
            }
            ((sum_sq / count as f64).sqrt()) as f32
        };

        let rms_res0 = measure_rms(0.0, 1.0);
        let rms_res09_comp = measure_rms(0.9, 1.0);
        let rms_res09_uncomp = measure_rms(0.9, 0.0);

        let drop_comp_db = 20.0 * (rms_res09_comp / rms_res0).log10().abs();
        let drop_uncomp_db = 20.0 * (rms_res09_uncomp / rms_res0).log10();

        assert!(
            drop_comp_db < 1.0,
            "With bass_comp=1.0, passband gain drop at 80 Hz should be < 1.0 dB, got {drop_comp_db:.2} dB"
        );
        assert!(
            drop_uncomp_db < -10.0,
            "Uncompensated passband gain at res=0.9 should drop by > 10 dB, got {drop_uncomp_db:.2} dB"
        );
    }
}
