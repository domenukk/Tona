//! Implicit TPT Korg-35 (MS-20 Rev 1) 2-pole Sallen-Key filter kernel.
//!
//! Models the 2-pole positive-feedback Sallen-Key topology (`LowPass12` and `HighPass12`)
//! where resonance is driven up to self-oscillation ($k \ge 2.0$) and clamped by an
//! anti-parallel silicon diode clipper $\mathcal{D}(k \cdot y_{\text{bp}})$ in the
//! feedback path, solved implicitly via analytical Newton-Raphson iteration.

use serde::{Deserialize, Serialize};

use crate::{
    dsp::zdf_ladder::{MAX_NYQUIST_RATIO, MIN_CUTOFF_HZ, MIN_SAMPLE_RATE, flush_denormal},
    fast_math::FastMathExt,
};

/// Maximum positive feedback gain $k$ for the Korg-35 Sallen-Key loop.
pub const MAX_KORG35_K: f32 = 2.4;
/// Feedback gain $k$ corresponding to normalized `resonance = 1.0` (above $k = 2.0$ self-oscillation).
pub const SELF_OSC_KORG35_K: f32 = 2.06;
/// Silicon diode pair forward-voltage asymmetry bias $\delta_{\text{diode}}$.
pub const DIODE_CLIPPER_ASYM: f32 = 0.14;
/// Precomputed $\tanh(\delta_{\text{diode}})$ for zero-DC offset normalization.
const TANH_ASYM_OFFSET: f32 = 0.139_092_45;
/// Precomputed $1 / (1 - \tanh^2(\delta_{\text{diode}}))$ for exact unity small-signal slope at $v = 0$.
const INV_SECH2_ASYM_OFFSET: f32 = 1.019_729_7;
/// Input clamp bound where the `[7/6]` Padé approximant of `tanh` reaches `±1.0` smoothly.
const PADE_TANH_CLAMP: f32 = 4.971_786;
const PADE_NUM_C2: f32 = 17_325.0 / 135_135.0;
const PADE_NUM_C4: f32 = 378.0 / 135_135.0;
const PADE_NUM_C6: f32 = 1.0 / 135_135.0;
const PADE_DEN_C2: f32 = 62_370.0 / 135_135.0;
const PADE_DEN_C4: f32 = 3_150.0 / 135_135.0;
const PADE_DEN_C6: f32 = 28.0 / 135_135.0;
const INPUT_CLIP_SCALE: f32 = 0.65;
const INV_INPUT_CLIP_SCALE: f32 = 1.0 / INPUT_CLIP_SCALE;

/// Operating mode of the Korg-35 2-pole Sallen-Key filter.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Korg35Mode {
    /// 2-pole (-12 dB/octave) Low-Pass Sallen-Key configuration.
    #[default]
    LowPass12 = 0,
    /// 2-pole (+12 dB/octave) High-Pass Sallen-Key configuration with resonant low-end bump.
    HighPass12 = 1,
}

/// Register-resident `[7/6]` Estrin Padé `tanh(x)` for finite inputs (`< 9.6e-5` max error, `< 1e-6` for `|x| <= 3`).
#[inline(always)]
#[must_use]
fn pade_tanh_finite(x: f32) -> f32 {
    let c = x.clamp(-PADE_TANH_CLAMP, PADE_TANH_CLAMP);
    let x2 = c * c;
    let x4 = x2 * x2;
    let n0 = PADE_NUM_C2.fast_mul_add(x2, 1.0);
    let n1 = PADE_NUM_C6.fast_mul_add(x2, PADE_NUM_C4);
    let d0 = PADE_DEN_C2.fast_mul_add(x2, 1.0);
    let d1 = PADE_DEN_C6.fast_mul_add(x2, PADE_DEN_C4);
    let num = c * x4.fast_mul_add(n1, n0);
    let den = x4.fast_mul_add(d1, d0);
    num / den
}

#[inline(always)]
#[must_use]
fn diode_clip_nr(v: f32) -> (f32, f32) {
    let t = pade_tanh_finite(v + DIODE_CLIPPER_ASYM);
    let y = (t - TANH_ASYM_OFFSET) * INV_SECH2_ASYM_OFFSET;
    let dy = (1.0 - t * t).max(0.0) * INV_SECH2_ASYM_OFFSET;
    (y, dy)
}

/// Evaluates the anti-parallel diode clipper $\mathcal{D}(v)$ and its derivative $\mathcal{D}'(v)$.
///
/// Normalized so $\mathcal{D}(0) = 0$ and $\mathcal{D}'(0) = 1.0$, preserving exact linear cutoff
/// and self-oscillation threshold ($k = 2.0$) while generating authentic even/odd harmonic clipping.
#[inline(always)]
#[must_use]
pub fn diode_clip_with_deriv(v: f32) -> (f32, f32) {
    if v.is_nan() {
        return (
            -TANH_ASYM_OFFSET * INV_SECH2_ASYM_OFFSET,
            INV_SECH2_ASYM_OFFSET,
        );
    }
    diode_clip_nr(v)
}

/// Pre-computed TPT coefficients for the Korg-35 2-pole Sallen-Key filter.
#[derive(Debug, Clone, Copy)]
pub struct Korg35Coeffs {
    /// Pre-warped cutoff coefficient (`g = tan(pi * f_c / f_s)`).
    pub g: f32,
    /// Instantaneous 1-pole gain `G = g / (1 + g)`.
    pub big_g: f32,
    /// State scaling factor `1 / (1 + g)`.
    pub inv_one_plus_g: f32,
    /// Bandpass feedback loop gain `G_bp = G * (1 - G)`.
    pub g_bp: f32,
    /// Positive feedback resonance gain `k` in `[0.0, 2.4]` (self-oscillation at `k = 2.0`).
    pub k: f32,
    /// Linear input drive multiplier.
    pub drive: f32,
}

impl Default for Korg35Coeffs {
    fn default() -> Self {
        Self::from_cutoff_k(1000.0, 0.0, 1.0, 44100.0)
    }
}

impl Korg35Coeffs {
    /// Computes Korg-35 coefficients from pre-warped `g` and positive feedback gain `k`.
    #[inline]
    #[must_use]
    pub fn from_g_and_k(g: f32, k: f32, drive: f32) -> Self {
        let valid_g = if g.is_finite() && g >= 0.0 { g } else { 0.0 };
        let valid_k = if k.is_finite() {
            k.clamp(0.0, MAX_KORG35_K)
        } else {
            0.0
        };
        let valid_drive = if drive.is_finite() && drive > 0.0 {
            drive
        } else {
            1.0
        };

        let inv_one_plus_g = 1.0 / (1.0 + valid_g);
        let big_g = valid_g * inv_one_plus_g;
        let g_bp = big_g * (1.0 - big_g);

        Self {
            g: valid_g,
            big_g,
            inv_one_plus_g,
            g_bp,
            k: valid_k,
            drive: valid_drive,
        }
    }

    /// Computes Korg-35 coefficients from cutoff in Hz, positive feedback `k` in `[0.0, 2.4]`, and `1.0 / sample_rate`.
    #[inline]
    #[must_use]
    pub fn from_cutoff_k_inv_sr(cutoff_hz: f32, k: f32, drive: f32, sample_rate_inv: f32) -> Self {
        const FALLBACK_INV_SR: f32 = 1.0 / 44_100.0;
        const MAX_VALID_INV_SR: f32 = 1.0 / MIN_SAMPLE_RATE;
        const MIN_NORM_CUTOFF: f32 = 1.0e-5;
        const FALLBACK_NORM_CUTOFF: f32 = 1_000.0 / 44_100.0;

        let inv_sr = if sample_rate_inv.is_finite()
            && sample_rate_inv > 0.0
            && sample_rate_inv <= MAX_VALID_INV_SR
        {
            sample_rate_inv
        } else {
            FALLBACK_INV_SR
        };
        let min_norm = (MIN_CUTOFF_HZ * inv_sr).clamp(MIN_NORM_CUTOFF, MAX_NYQUIST_RATIO);
        let norm = if cutoff_hz.is_finite() {
            (cutoff_hz * inv_sr).clamp(min_norm, MAX_NYQUIST_RATIO)
        } else {
            FALLBACK_NORM_CUTOFF.clamp(min_norm, MAX_NYQUIST_RATIO)
        };
        let g = crate::fast_math::fast_tan_for_filter(norm, 1.0);
        Self::from_g_and_k(g, k, drive)
    }

    /// Computes Korg-35 coefficients from cutoff in Hz and positive feedback `k` in `[0.0, 2.4]`.
    #[inline]
    #[must_use]
    pub fn from_cutoff_k(cutoff_hz: f32, k: f32, drive: f32, sample_rate: f32) -> Self {
        const FALLBACK_SAMPLE_RATE: f32 = 44_100.0;
        let sr = if sample_rate.is_finite() && sample_rate >= MIN_SAMPLE_RATE {
            sample_rate
        } else {
            FALLBACK_SAMPLE_RATE
        };
        Self::from_cutoff_k_inv_sr(cutoff_hz, k, drive, 1.0 / sr)
    }

    /// Computes Korg-35 coefficients from cutoff in Hz and normalized resonance in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn from_normalized_resonance(
        cutoff_hz: f32,
        resonance: f32,
        drive: f32,
        sample_rate: f32,
    ) -> Self {
        const MAX_NORM_RES: f32 = 1.15;
        let res = if resonance.is_finite() {
            resonance.clamp(0.0, MAX_NORM_RES)
        } else {
            0.0
        };
        Self::from_cutoff_k(cutoff_hz, res * SELF_OSC_KORG35_K, drive, sample_rate)
    }
}

/// Implicit TPT 2-pole Korg-35 Sallen-Key filter kernel.
#[derive(Debug, Clone, Copy, Default)]
pub struct Korg35Kernel {
    /// Stage 1 trapezoidal integrator state.
    pub s1: f32,
    /// Stage 2 trapezoidal integrator state.
    pub s2: f32,
}

/// Branchless 16th-order Neumann reciprocal `1.0 / (1.0 - x)` for `0 <= x <= 0.62`
/// (`(1+x)(1+x^2)(1+x^4)(1+x^8)`, max relative error `< 4.0e-4`).
/// Guaranteed in-range for all `Korg35` loops since `G_bp <= 0.25`, `k <= 2.4`, `D'(v) <= 1.02` (`x <= 0.612`).
#[inline(always)]
#[must_use]
fn inv_one_minus_nr_fast(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    (1.0 + x) * (1.0 + x2) * (1.0 + x4) * (1.0 + x4 * x4)
}

impl Korg35Kernel {
    /// Creates a new zeroed Korg-35 filter kernel.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self { s1: 0.0, s2: 0.0 }
    }

    /// Resets both integrator states to silence.
    #[inline]
    pub const fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }

    /// Flushes non-finite state values to zero.
    #[inline(always)]
    pub const fn sanitize(&mut self) {
        if !self.s1.is_finite() || !self.s2.is_finite() {
            self.reset();
        }
    }

    #[inline(always)]
    fn solve_feedback_with_inv_lin(
        u1: f32,
        s_bp: f32,
        g_bp: f32,
        k: f32,
        k_gbp: f32,
        inv_lin: f32,
    ) -> f32 {
        const NR_CONVERGED_DELTA: f32 = 5.0e-3;
        const LINEAR_FB_MAX_DELTA: f32 = 2.0e-3;

        let y_open = g_bp.fast_mul_add(u1, s_bp);
        let y0 = y_open * inv_lin;
        let v0 = k * y0;
        let (d0, dp0) = diode_clip_nr(v0);
        let dy0 = (g_bp * (v0 - d0)) * inv_one_minus_nr_fast(k_gbp * dp0);
        let y1 = y0 - dy0;
        if dy0.abs() <= NR_CONVERGED_DELTA {
            return (-dp0 * k).fast_mul_add(dy0, d0);
        }

        let (d1, dp1) = diode_clip_nr(k * y1);
        let f1 = y1 - g_bp.fast_mul_add(d1, y_open);
        let dy1 = f1 * inv_one_minus_nr_fast(k_gbp * dp1);
        let y2 = y1 - dy1;
        if dy1.abs() <= LINEAR_FB_MAX_DELTA {
            return (-dp1 * k).fast_mul_add(dy1, d1);
        }

        let (d2, dp2) = diode_clip_nr(k * y2);
        let f2 = y2 - g_bp.fast_mul_add(d2, y_open);
        let dy2 = f2 * inv_one_minus_nr_fast(k_gbp * dp2);
        (-dp2 * k).fast_mul_add(dy2, d2)
    }

    #[inline(always)]
    fn clip_input_drive(raw_u: f32, clip_active: bool) -> f32 {
        if clip_active {
            let t = pade_tanh_finite(raw_u.fast_mul_add(INPUT_CLIP_SCALE, DIODE_CLIPPER_ASYM));
            (t - TANH_ASYM_OFFSET) * (INV_SECH2_ASYM_OFFSET * INV_INPUT_CLIP_SCALE)
        } else {
            raw_u
        }
    }

    /// Processes one sample of the Korg-35 2-pole Sallen-Key topology.
    #[inline(always)]
    pub fn process_sample(&mut self, input: f32, coeffs: &Korg35Coeffs, mode: Korg35Mode) -> f32 {
        const INPUT_CLIP_THRESHOLD_DRIVE: f32 = 1.05;
        const MIN_FEEDBACK_K: f32 = 1.0e-7;
        const MAX_SAFE_KGBP: f32 = 0.62;
        self.sanitize();
        let x = if input.is_finite() { input } else { 0.0 };
        let u1 =
            Self::clip_input_drive(x * coeffs.drive, coeffs.drive > INPUT_CLIP_THRESHOLD_DRIVE);

        let big_g = coeffs.big_g;
        let inv_1pg = coeffs.inv_one_plus_g;
        let cap_s1 = self.s1 * inv_1pg;
        let cap_s2 = self.s2 * inv_1pg;
        let k = coeffs.k;
        let g_bp = coeffs.g_bp;
        let k_gbp = k * g_bp;
        let inv_lin = inv_one_minus_nr_fast(k_gbp.clamp(0.0, MAX_SAFE_KGBP));

        match mode {
            Korg35Mode::LowPass12 => {
                let s_bp = (1.0 - big_g).fast_mul_add(cap_s1, -cap_s2);
                let fb = if k > MIN_FEEDBACK_K {
                    Self::solve_feedback_with_inv_lin(u1, s_bp, g_bp, k, k_gbp, inv_lin)
                } else {
                    0.0
                };
                let w1 = u1 + fb;
                let v1 = big_g * (w1 - self.s1);
                let y1 = v1 + self.s1;
                self.s1 = flush_denormal(y1 + v1);
                let v2 = big_g * (y1 - self.s2);
                let y2 = v2 + self.s2;
                self.s2 = flush_denormal(y2 + v2);
                flush_denormal(y2)
            }
            Korg35Mode::HighPass12 => {
                let s_bp = (-big_g).fast_mul_add(cap_s1, cap_s2);
                let fb = if k > MIN_FEEDBACK_K {
                    Self::solve_feedback_with_inv_lin(u1, s_bp, g_bp, k, k_gbp, inv_lin)
                } else {
                    0.0
                };
                let w1 = u1 + fb;
                let v1 = big_g * (w1 - self.s1);
                let y1 = v1 + self.s1;
                self.s1 = flush_denormal(y1 + v1);
                let w2 = w1 - y1;
                let v2 = big_g * (w2 - self.s2);
                let y2 = v2 + self.s2;
                self.s2 = flush_denormal(y2 + v2);
                flush_denormal(w2 - y2)
            }
        }
    }

    /// Processes an 8-sample block in-place while keeping integrator states in scalar registers.
    #[inline]
    pub fn process_block_8(
        &mut self,
        samples: &mut [f32; 8],
        in_scale: f32,
        out_scale: f32,
        coeffs: &Korg35Coeffs,
        mode: Korg35Mode,
    ) {
        const INPUT_CLIP_THRESHOLD_DRIVE: f32 = 1.05;
        const MIN_FEEDBACK_K: f32 = 1.0e-7;
        const MAX_SAFE_KGBP: f32 = 0.62;

        self.sanitize();
        let (mut s1, mut s2) = (self.s1, self.s2);
        let clip_in = coeffs.drive > INPUT_CLIP_THRESHOLD_DRIVE;
        let in_drv = in_scale * coeffs.drive;
        let big_g = coeffs.big_g;
        let c_s1_lp = (1.0 - big_g) * coeffs.inv_one_plus_g;
        let c_s1_hp = -big_g * coeffs.inv_one_plus_g;
        let c_s2 = coeffs.inv_one_plus_g;
        let g_bp = coeffs.g_bp;
        let k = coeffs.k;
        let k_gbp = k * g_bp;
        let has_fb = k > MIN_FEEDBACK_K;
        let inv_lin = inv_one_minus_nr_fast(k_gbp.clamp(0.0, MAX_SAFE_KGBP));

        let u1_arr = samples.map(|raw| {
            let raw_u = if raw.is_finite() { raw * in_drv } else { 0.0 };
            Self::clip_input_drive(raw_u, clip_in)
        });

        match mode {
            Korg35Mode::LowPass12 => {
                for (slot, &u1) in samples.iter_mut().zip(&u1_arr) {
                    let s_bp = c_s1_lp.fast_mul_add(s1, -(c_s2 * s2));
                    let fb = if has_fb {
                        Self::solve_feedback_with_inv_lin(u1, s_bp, g_bp, k, k_gbp, inv_lin)
                    } else {
                        0.0
                    };
                    let w1 = u1 + fb;
                    let v1 = big_g * (w1 - s1);
                    let y1 = v1 + s1;
                    s1 = y1 + v1;
                    let v2 = big_g * (y1 - s2);
                    let y2 = v2 + s2;
                    s2 = y2 + v2;
                    *slot = y2 * out_scale;
                }
            }
            Korg35Mode::HighPass12 => {
                for (slot, &u1) in samples.iter_mut().zip(&u1_arr) {
                    let s_bp = c_s1_hp.fast_mul_add(s1, c_s2 * s2);
                    let fb = if has_fb {
                        Self::solve_feedback_with_inv_lin(u1, s_bp, g_bp, k, k_gbp, inv_lin)
                    } else {
                        0.0
                    };
                    let w1 = u1 + fb;
                    let v1 = big_g * (w1 - s1);
                    let y1 = v1 + s1;
                    s1 = y1 + v1;
                    let w2 = w1 - y1;
                    let v2 = big_g * (w2 - s2);
                    let y2 = v2 + s2;
                    s2 = y2 + v2;
                    *slot = (w2 - y2) * out_scale;
                }
            }
        }
        self.s1 = flush_denormal(s1);
        self.s2 = flush_denormal(s2);
    }
}

/// Per-lane 8-voice SIMD coefficients for [`Korg35Simd8`].
#[cfg(feature = "simd")]
#[derive(Debug, Clone, Copy)]
pub struct Korg35Simd8Coeffs {
    /// Instantaneous 1-pole gain `G` across 8 lanes.
    pub big_g: wide::f32x8,
    /// State scaling factor `1 / (1 + g)` across 8 lanes.
    pub inv_one_plus_g: wide::f32x8,
    /// Bandpass feedback gain `G_bp = G * (1 - G)` across 8 lanes.
    pub g_bp: wide::f32x8,
    /// Positive feedback resonance gain `k` across 8 lanes.
    pub k: wide::f32x8,
    /// Pre-multiplied loop gain `k * G_bp` across 8 lanes.
    pub k_gbp: wide::f32x8,
    /// Linear loop gain `1 / (1 - clamp(k * G_bp, 0, 0.62))` across 8 lanes.
    pub inv_lin: wide::f32x8,
    /// Linear input drive multiplier across 8 lanes.
    pub drive: wide::f32x8,
    /// Active positive-feedback SIMD mask (`k > 1e-7`).
    pub active_fb: wide::f32x8,
    /// Input waveshaper SIMD mask (`drive > 1.05`).
    pub clip_mask: wide::f32x8,
    /// Whether any lane has `k > 1e-7`.
    pub any_active_fb: bool,
    /// Whether any lane has `drive > 1.05`.
    pub any_clip: bool,
}

#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
fn inv_one_minus_nr_fast_simd8(x: wide::f32x8) -> wide::f32x8 {
    let one = wide::f32x8::ONE;
    let x2 = x * x;
    let x4 = x2 * x2;
    (one + x) * (one + x2) * (one + x4) * (one + x4 * x4)
}

#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
fn recip_pos_korg_simd8(d: wide::f32x8) -> wide::f32x8 {
    const TWO: wide::f32x8 = wide::f32x8::from_array([2.0; 8]);
    let r0 = d.recip();
    r0 * (-d).mul_add(r0, TWO)
}

#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
fn pade_tanh_finite_korg_simd8(x: wide::f32x8) -> wide::f32x8 {
    use wide::f32x8;
    let c = x
        .max(f32x8::splat(-PADE_TANH_CLAMP))
        .min(f32x8::splat(PADE_TANH_CLAMP));
    let x2 = c * c;
    let x4 = x2 * x2;
    let n0 = f32x8::splat(PADE_NUM_C2).mul_add(x2, f32x8::ONE);
    let n1 = f32x8::splat(PADE_NUM_C6).mul_add(x2, f32x8::splat(PADE_NUM_C4));
    let d0 = f32x8::splat(PADE_DEN_C2).mul_add(x2, f32x8::ONE);
    let d1 = f32x8::splat(PADE_DEN_C6).mul_add(x2, f32x8::splat(PADE_DEN_C4));
    let num = c * x4.mul_add(n1, n0);
    let den = x4.mul_add(d1, d0);
    (num * recip_pos_korg_simd8(den))
        .max(f32x8::splat(-1.0))
        .min(f32x8::ONE)
}

#[cfg(feature = "simd")]
impl Korg35Simd8Coeffs {
    /// Computes 8-lane SIMD Korg-35 coefficients directly from `(cutoffs_hz, k, drive, sample_rate_inv)`
    /// in a single vectorized pass without per-lane scalar divisions.
    #[inline]
    #[must_use]
    pub fn from_voice_params_simd8(
        cutoffs_hz: wide::f32x8,
        k: wide::f32x8,
        drive: wide::f32x8,
        sample_rate_inv: f32,
    ) -> Self {
        use wide::f32x8;
        const MIN_NORM_CUTOFF: f32 = 1.0e-5;
        const MAX_SAFE_KGBP: f32 = 0.62;
        const MIN_FEEDBACK_K: f32 = 1.0e-7;
        const INPUT_CLIP_THRESHOLD_DRIVE: f32 = 1.05;

        let inv_sr = sample_rate_inv.max(1.0e-6);
        let min_norm = (MIN_CUTOFF_HZ * inv_sr).clamp(MIN_NORM_CUTOFF, MAX_NYQUIST_RATIO);
        let norm = (cutoffs_hz * f32x8::splat(inv_sr))
            .max(f32x8::splat(min_norm))
            .min(f32x8::splat(MAX_NYQUIST_RATIO));
        let g = crate::fast_math::fast_tan_for_filter_f32x8(norm, 1.0).max(f32x8::ZERO);
        let valid_k = k.max(f32x8::ZERO).min(f32x8::splat(MAX_KORG35_K));
        let inv_one_plus_g = recip_pos_korg_simd8(f32x8::ONE + g);
        let big_g = g * inv_one_plus_g;
        let g_bp = big_g * (f32x8::ONE - big_g);
        let raw_k_gbp = valid_k * g_bp;
        let clamped_k_gbp = raw_k_gbp.max(f32x8::ZERO).min(f32x8::splat(MAX_SAFE_KGBP));
        let active_fb = valid_k.simd_gt(f32x8::splat(MIN_FEEDBACK_K));
        let clip_mask = drive.simd_gt(f32x8::splat(INPUT_CLIP_THRESHOLD_DRIVE));
        Self {
            big_g,
            inv_one_plus_g,
            g_bp,
            k: valid_k,
            k_gbp: raw_k_gbp,
            inv_lin: inv_one_minus_nr_fast_simd8(clamped_k_gbp),
            drive,
            active_fb,
            clip_mask,
            any_active_fb: active_fb.any(),
            any_clip: clip_mask.any(),
        }
    }

    /// Packs 8 per-lane scalar [`Korg35Coeffs`] into structure-of-arrays `f32x8` vectors.
    #[inline]
    #[must_use]
    pub fn from_lane_coeffs(lanes: &[Korg35Coeffs; 8]) -> Self {
        use wide::f32x8;
        const MAX_SAFE_KGBP: f32 = 0.62;
        const MIN_FEEDBACK_K: f32 = 1.0e-7;
        const INPUT_CLIP_THRESHOLD_DRIVE: f32 = 1.05;
        let pack = |f: fn(&Korg35Coeffs) -> f32| -> f32x8 {
            f32x8::from_array([
                f(&lanes[0]),
                f(&lanes[1]),
                f(&lanes[2]),
                f(&lanes[3]),
                f(&lanes[4]),
                f(&lanes[5]),
                f(&lanes[6]),
                f(&lanes[7]),
            ])
        };
        let g_bp = pack(|c| c.g_bp);
        let k = pack(|c| c.k);
        let drive = pack(|c| c.drive);
        let raw_k_gbp = k * g_bp;
        let clamped_k_gbp = raw_k_gbp.max(f32x8::ZERO).min(f32x8::splat(MAX_SAFE_KGBP));
        let active_fb = k.simd_gt(f32x8::splat(MIN_FEEDBACK_K));
        let clip_mask = drive.simd_gt(f32x8::splat(INPUT_CLIP_THRESHOLD_DRIVE));
        Self {
            big_g: pack(|c| c.big_g),
            inv_one_plus_g: pack(|c| c.inv_one_plus_g),
            g_bp,
            k,
            k_gbp: raw_k_gbp,
            inv_lin: inv_one_minus_nr_fast_simd8(clamped_k_gbp),
            drive,
            active_fb,
            clip_mask,
            any_active_fb: active_fb.any(),
            any_clip: clip_mask.any(),
        }
    }
}

/// 8-lane SIMD 2-pole Korg-35 Sallen-Key filter kernel.
#[cfg(feature = "simd")]
#[derive(Debug, Clone, Copy)]
pub struct Korg35Simd8 {
    /// Stage 1 trapezoidal integrator state across 8 lanes.
    pub s1: wide::f32x8,
    /// Stage 2 trapezoidal integrator state across 8 lanes.
    pub s2: wide::f32x8,
}

#[cfg(feature = "simd")]
impl Default for Korg35Simd8 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
fn diode_clip_simd8(v: wide::f32x8) -> (wide::f32x8, wide::f32x8) {
    use wide::f32x8;
    let t = pade_tanh_finite_korg_simd8(v + f32x8::splat(DIODE_CLIPPER_ASYM));
    let inv_sech2 = f32x8::splat(INV_SECH2_ASYM_OFFSET);
    let y = (t - f32x8::splat(TANH_ASYM_OFFSET)) * inv_sech2;
    let dy = (f32x8::ONE - t * t).max(f32x8::ZERO) * inv_sech2;
    (y, dy)
}

#[cfg(feature = "simd")]
impl Korg35Simd8 {
    /// Creates a zeroed 8-lane SIMD Korg-35 kernel.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        use wide::f32x8;
        Self {
            s1: f32x8::ZERO,
            s2: f32x8::ZERO,
        }
    }

    /// Loads 8 scalar [`Korg35Kernel`] states into an 8-lane SIMD kernel.
    #[inline]
    #[must_use]
    pub fn from_kernels(kernels: &[Korg35Kernel; 8]) -> Self {
        use wide::f32x8;
        let mut clean = *kernels;
        for k in &mut clean {
            k.sanitize();
        }
        Self {
            s1: f32x8::from_array(clean.map(|k| k.s1)),
            s2: f32x8::from_array(clean.map(|k| k.s2)),
        }
    }

    /// Stores the 8-lane SIMD integrator states back into `kernels`.
    #[inline]
    pub fn store_to_kernels(&self, kernels: &mut [Korg35Kernel]) {
        let s1_arr = self.s1.to_array();
        let s2_arr = self.s2.to_array();
        for (lane, k) in kernels.iter_mut().enumerate().take(8) {
            k.s1 = flush_denormal(s1_arr[lane]);
            k.s2 = flush_denormal(s2_arr[lane]);
        }
    }

    #[inline(always)]
    fn solve_feedback_simd8(
        u1: wide::f32x8,
        s_bp: wide::f32x8,
        c: &Korg35Simd8Coeffs,
    ) -> wide::f32x8 {
        use wide::f32x8;
        const NR_CONVERGED_DELTA: f32 = 5.0e-3;
        const LINEAR_FB_MAX_DELTA: f32 = 2.0e-3;

        if !c.any_active_fb {
            return f32x8::ZERO;
        }
        let k_gbp = c.k_gbp;
        let y_open = c.g_bp.mul_add(u1, s_bp);
        let y0 = y_open * c.inv_lin;
        let v0 = c.k * y0;
        let (d0, dp0) = diode_clip_simd8(v0);
        let dy0 = (c.g_bp * (v0 - d0)) * inv_one_minus_nr_fast_simd8(k_gbp * dp0);
        let y1 = y0 - dy0;
        let fb0 = (-dp0 * c.k).mul_add(dy0, d0);

        let m1 = c.active_fb & dy0.abs().simd_gt(f32x8::splat(NR_CONVERGED_DELTA));
        let fb = if m1.any() {
            let (d1, dp1) = diode_clip_simd8(c.k * y1);
            let f1 = y1 - c.g_bp.mul_add(d1, y_open);
            let dy1 = f1 * inv_one_minus_nr_fast_simd8(k_gbp * dp1);
            let y2 = y1 - dy1;
            let fb1 = (-dp1 * c.k).mul_add(dy1, d1);
            let m2 = m1 & dy1.abs().simd_gt(f32x8::splat(LINEAR_FB_MAX_DELTA));
            let fb_refined = if m2.any() {
                let (d2, dp2) = diode_clip_simd8(c.k * y2);
                let f2 = y2 - c.g_bp.mul_add(d2, y_open);
                let dy2 = f2 * inv_one_minus_nr_fast_simd8(k_gbp * dp2);
                let fb2 = (-dp2 * c.k).mul_add(dy2, d2);
                m2.select(fb2, fb1)
            } else {
                fb1
            };
            m1.select(fb_refined, fb0)
        } else {
            fb0
        };
        c.active_fb & fb
    }

    /// Processes one 8-lane SIMD sample of the Korg-35 2-pole Sallen-Key topology.
    #[inline(always)]
    pub fn process_sample(
        &mut self,
        input: wide::f32x8,
        c: &Korg35Simd8Coeffs,
        mode: Korg35Mode,
    ) -> wide::f32x8 {
        use wide::f32x8;

        let inf = f32x8::splat(f32::INFINITY);
        let clean_in = input.abs().simd_lt(inf) & input;
        let raw_u = clean_in * c.drive;
        let u1 = if c.any_clip {
            let t = pade_tanh_finite_korg_simd8(raw_u.mul_add(
                f32x8::splat(INPUT_CLIP_SCALE),
                f32x8::splat(DIODE_CLIPPER_ASYM),
            ));
            let clipped = (t - f32x8::splat(TANH_ASYM_OFFSET))
                * f32x8::splat(INV_SECH2_ASYM_OFFSET * INV_INPUT_CLIP_SCALE);
            c.clip_mask.select(clipped, raw_u)
        } else {
            raw_u
        };

        let cap_s1 = self.s1 * c.inv_one_plus_g;
        let cap_s2 = self.s2 * c.inv_one_plus_g;
        match mode {
            Korg35Mode::LowPass12 => {
                let s_bp = (f32x8::ONE - c.big_g).mul_add(cap_s1, -cap_s2);
                let fb = Self::solve_feedback_simd8(u1, s_bp, c);
                let w1 = u1 + fb;
                let v1 = c.big_g * (w1 - self.s1);
                let y1 = v1 + self.s1;
                self.s1 = y1 + v1;
                let v2 = c.big_g * (y1 - self.s2);
                let y2 = v2 + self.s2;
                self.s2 = y2 + v2;
                y2
            }
            Korg35Mode::HighPass12 => {
                let s_bp = (-c.big_g).mul_add(cap_s1, cap_s2);
                let fb = Self::solve_feedback_simd8(u1, s_bp, c);
                let w1 = u1 + fb;
                let v1 = c.big_g * (w1 - self.s1);
                let y1 = v1 + self.s1;
                self.s1 = y1 + v1;
                let w2 = w1 - y1;
                let v2 = c.big_g * (w2 - self.s2);
                let y2 = v2 + self.s2;
                self.s2 = y2 + v2;
                w2 - y2
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure_steady_rms(
        fc: f32,
        k: f32,
        drive: f32,
        mode: Korg35Mode,
        test_freq: f32,
        amp: f32,
        sr: f32,
    ) -> f32 {
        let mut kernel = Korg35Kernel::new();
        let coeffs = Korg35Coeffs::from_cutoff_k(fc, k, drive, sr);
        let total = 8_192usize;
        let warmup = 2_048usize;
        let mut sum_sq = 0.0f64;
        let mut count = 0usize;
        for n in 0..total {
            let t = n as f32 / sr;
            let x = amp * (core::f32::consts::TAU * test_freq * t).sin();
            let y = kernel.process_sample(x, &coeffs, mode);
            if n >= warmup {
                sum_sq += f64::from(y) * f64::from(y);
                count += 1;
            }
        }
        ((sum_sq / count as f64).sqrt()) as f32
    }

    #[test]
    fn test_korg35_12db_per_octave_slope_and_screaming_resonance() {
        let sr = 96_000.0f32;
        let fc = 1_000.0f32;
        let amp = 0.05f32;
        // At k = 0.5858 (Q = 1 / (2 - k) = 0.7071 Butterworth), measure slope between 4 kHz and 8 kHz
        let k_butterworth = 2.0 - core::f32::consts::SQRT_2;
        let rms_4k = measure_steady_rms(
            fc,
            k_butterworth,
            1.0,
            Korg35Mode::LowPass12,
            4_000.0,
            amp,
            sr,
        );
        let rms_8k = measure_steady_rms(
            fc,
            k_butterworth,
            1.0,
            Korg35Mode::LowPass12,
            8_000.0,
            amp,
            sr,
        );
        let slope_db_per_oct = 20.0 * (rms_8k / rms_4k).log10();
        assert!(
            (slope_db_per_oct - (-12.0)).abs() < 1.0,
            "Expected -12.0 +/- 1.0 dB/octave slope above fc, got {slope_db_per_oct:.2} dB/oct"
        );

        // Verify self-oscillation onset at k >= 2.0 after a single impulse
        let mut osc_kernel = Korg35Kernel::new();
        let osc_coeffs = Korg35Coeffs::from_cutoff_k(fc, 2.05, 1.0, sr);
        let mut steady_energy = 0.0f64;
        for n in 0..8_192 {
            let x = if n == 0 { 0.5 } else { 0.0 };
            let y = osc_kernel.process_sample(x, &osc_coeffs, Korg35Mode::LowPass12);
            if n >= 4_096 {
                steady_energy += f64::from(y) * f64::from(y);
            }
        }
        let osc_rms = (steady_energy / 4096.0).sqrt();
        assert!(
            osc_rms > 0.05,
            "Expected Korg35 self-oscillation at k >= 2.0, got RMS {osc_rms:.5}"
        );
    }

    #[test]
    fn test_korg35_hp_mode_resonant_low_bump() {
        let sr = 96_000.0f32;
        let fc = 1_000.0f32;
        let amp = 0.05f32;
        let input_rms = amp * core::f32::consts::FRAC_1_SQRT_2;

        // 1. Sub-fc slope (+12 dB/octave attenuation below fc: compare 125 Hz vs 250 Hz)
        let k_butterworth = 2.0 - core::f32::consts::SQRT_2;
        let rms_125 = measure_steady_rms(
            fc,
            k_butterworth,
            1.0,
            Korg35Mode::HighPass12,
            125.0,
            amp,
            sr,
        );
        let rms_250 = measure_steady_rms(
            fc,
            k_butterworth,
            1.0,
            Korg35Mode::HighPass12,
            250.0,
            amp,
            sr,
        );
        let sub_slope_db = 20.0 * (rms_250 / rms_125).log10();
        assert!(
            (sub_slope_db - 12.0).abs() < 1.0,
            "Expected +12.0 +/- 1.0 dB/oct sub-fc attenuation in HighPass12, got {sub_slope_db:.2} dB/oct"
        );

        // 2. Resonant low-end bump at fc with resonance = 0.85 (~ +12 dB boost)
        let mut kernel = Korg35Kernel::new();
        let coeffs_res = Korg35Coeffs::from_normalized_resonance(fc, 0.85, 1.0, sr);
        let mut sum_sq = 0.0f64;
        for n in 0..8_192 {
            let t = n as f32 / sr;
            let x = amp * (core::f32::consts::TAU * fc * t).sin();
            let y = kernel.process_sample(x, &coeffs_res, Korg35Mode::HighPass12);
            if n >= 2_048 {
                sum_sq += f64::from(y) * f64::from(y);
            }
        }
        let res_rms = ((sum_sq / 6144.0).sqrt()) as f32;
        let boost_db = 20.0 * (res_rms / input_rms).log10();
        assert!(
            boost_db > 10.5 && boost_db < 14.0,
            "Expected ~+12 dB resonant peak at fc in HighPass12 (res=0.85), got {boost_db:.2} dB"
        );

        // 3. Odd and even harmonic clipping under drive = 3.0
        let mut driven_kernel = Korg35Kernel::new();
        let coeffs_drv = Korg35Coeffs::from_normalized_resonance(fc, 0.85, 3.0, sr);
        let n_fft = 4_096usize;
        let f0 = (fc / sr * n_fft as f32).round() * sr / n_fft as f32; // bin-centered fundamental
        let mut buf = alloc::vec::Vec::with_capacity(n_fft);
        for n in 0..(n_fft + 2048) {
            let t = n as f32 / sr;
            let x = 0.35 * (core::f32::consts::TAU * f0 * t).sin();
            let y = driven_kernel.process_sample(x, &coeffs_drv, Korg35Mode::HighPass12);
            if n >= 2048 {
                buf.push(y);
            }
        }
        let goertzel_mag = |target_hz: f32| -> f32 {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (i, &s) in buf.iter().enumerate() {
                let angle =
                    core::f64::consts::TAU * f64::from(target_hz) * (i as f64) / f64::from(sr);
                re += f64::from(s) * angle.cos();
                im -= f64::from(s) * angle.sin();
            }
            (re.hypot(im) / (buf.len() as f64 * 0.5)) as f32
        };
        let h2 = goertzel_mag(f0 * 2.0);
        let h3 = goertzel_mag(f0 * 3.0);
        assert!(
            h2 > 0.005 && h3 > 0.005,
            "Expected both 2nd ({h2:.5}) and 3rd ({h3:.5}) harmonic clipping under drive=3.0"
        );
    }

    #[cfg(feature = "simd")]
    #[test]
    fn test_korg35_simd8_matches_scalar_lanes() {
        use wide::f32x8;
        let sr = 48_000.0_f32;
        let cutoffs = [
            180.0, 360.0, 720.0, 1_400.0, 2_400.0, 4_200.0, 7_000.0, 11_000.0,
        ];
        let lane_coeffs = core::array::from_fn(|i| {
            Korg35Coeffs::from_normalized_resonance(cutoffs[i], 0.72, 1.65, sr)
        });
        let simd_coeffs = Korg35Simd8Coeffs::from_lane_coeffs(&lane_coeffs);

        for mode in [Korg35Mode::LowPass12, Korg35Mode::HighPass12] {
            let mut scalar_kernels = [Korg35Kernel::new(); 8];
            let mut simd_kernel = Korg35Simd8::from_kernels(&scalar_kernels);
            let mut max_diff = 0.0_f32;
            for n in 0..1_024 {
                let inputs: [f32; 8] = core::array::from_fn(|i| {
                    let f0 = 110.0 * (1.0 + 0.19 * (i as f32));
                    0.30 * (core::f32::consts::TAU * f0 * (n as f32) / sr).sin()
                });
                let y_simd = simd_kernel
                    .process_sample(f32x8::from_array(inputs), &simd_coeffs, mode)
                    .to_array();
                for lane in 0..8 {
                    let y_ref =
                        scalar_kernels[lane].process_sample(inputs[lane], &lane_coeffs[lane], mode);
                    max_diff = max_diff.max((y_simd[lane] - y_ref).abs());
                }
            }
            assert!(
                max_diff < 5.0e-4,
                "Korg35Simd8 ({mode:?}) diverged from scalar Korg35Kernel: max_diff={max_diff:e}"
            );
        }
    }
}
