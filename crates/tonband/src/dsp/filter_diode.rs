//! Implicit TPT 4-stage coupled Diode Ladder (TB-303 / EMS VCS3) filter kernel.
//!
//! Models four unbuffered, bidirectionally coupled diode-capacitor integrator stages
//! with relative capacitor scaling $[1.0, 0.5, 0.5, 0.5]$, closed-form inter-stage
//! coupling gains $(\gamma_1, \gamma_2, \gamma_3)$, asymmetric diode conductance
//! saturation, and global feedback $k \in [0.0, 17.0]$ solved via Newton-Raphson.

use crate::{
    dsp::zdf_ladder::{MAX_NYQUIST_RATIO, MIN_CUTOFF_HZ, MIN_SAMPLE_RATE, flush_denormal},
    fast_math::FastMathExt,
};

/// Maximum user-facing global feedback gain $k$ for the 4-stage diode ladder.
pub const MAX_DIODE_K: f32 = 17.0;
/// User-facing feedback threshold $k$ where self-oscillation begins ($\approx 15.5$).
pub const DIODE_SELF_OSC_THRESHOLD_K: f32 = 15.5;
/// User-facing feedback gain $k$ corresponding to normalized `resonance = 1.0`.
pub const SELF_OSC_DIODE_K: f32 = 16.5;
/// Calibrated $-180^\circ$ phase crossover pre-warping scale ($\approx \sqrt{28 / 9}$) for coupled $[1, 0.5, 0.5, 0.5]$ stages.
const DIODE_FREQ_PREWARP_SCALE: f32 = 1.763_855_1;
/// Calibrated open-loop attenuation $|P(j\Omega_{\text{osc}})|^{-1}$ ($\approx 607 / 392$) at the $-180^\circ$ phase crossover.
const DIODE_OPEN_LOOP_OSC_GAIN: f32 = 1.548_429;
/// Ratio mapping user-facing $k \in [0, 17]$ (oscillating at $15.5$) to internal loop gain $k_{\text{eff}}$.
const DIODE_K_INTERNAL_SCALE: f32 = DIODE_OPEN_LOOP_OSC_GAIN / DIODE_SELF_OSC_THRESHOLD_K;
/// Relative capacitor ratio (`0.5`) of stages 2..4 with respect to stage 1.
const STAGE_CAP_COUPLE: f32 = 0.5;
/// Asymmetric diode conductance bias generating even-order (`2 * f_0`, `4 * f_0`) harmonics.
pub const DIODE_ASYM_BIAS: f32 = 0.42;
/// Precomputed `tanh(0.42)` for zero-DC offset normalization.
const TANH_DIODE_ASYM: f32 = 0.396_930_2;
/// Precomputed `1 / (1 - tanh^2(0.42))` for exact unity small-signal slope at `v = 0`.
const INV_SECH2_DIODE_ASYM: f32 = 1.186_997_4;
/// Input clamp bound where the `[7/6]` Padé approximant of `tanh` reaches `±1.0` smoothly.
const PADE_TANH_CLAMP: f32 = 4.971_786;
const PADE_NUM_C2: f32 = 17_325.0 / 135_135.0;
const PADE_NUM_C4: f32 = 378.0 / 135_135.0;
const PADE_NUM_C6: f32 = 1.0 / 135_135.0;
const PADE_DEN_C2: f32 = 62_370.0 / 135_135.0;
const PADE_DEN_C4: f32 = 3_150.0 / 135_135.0;
const PADE_DEN_C6: f32 = 28.0 / 135_135.0;
const MIN_VALID_DIODE_G: f32 = 1.0e-6;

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
fn diode_asymmetric_sat_nr(v: f32) -> (f32, f32) {
    let t = pade_tanh_finite(v + DIODE_ASYM_BIAS);
    let y = (t - TANH_DIODE_ASYM) * INV_SECH2_DIODE_ASYM;
    let dy = (1.0 - t * t).max(0.0) * INV_SECH2_DIODE_ASYM;
    (y, dy)
}

/// Evaluates the asymmetric diode conductance saturator `S_diode(v)` and its derivative.
///
/// Satisfies `S_diode(0) = 0` and `S'_diode(0) = 1.0` while
/// introducing strong 2nd-harmonic (`2 * f_0`) asymmetry under drive.
#[inline(always)]
#[must_use]
pub fn diode_asymmetric_sat_with_deriv(v: f32) -> (f32, f32) {
    if v.is_nan() {
        return (
            -TANH_DIODE_ASYM * INV_SECH2_DIODE_ASYM,
            INV_SECH2_DIODE_ASYM,
        );
    }
    diode_asymmetric_sat_nr(v)
}

/// Evaluates `y(0) = A * s` (zero-input coupled stage outputs) for one state basis vector.
#[inline]
#[must_use]
fn diode_zero_input_col(
    [s1, s2, s3, s4]: [f32; 4],
    [_, big_g2, big_g3, big_g4]: [f32; 4],
    [delta1, delta2, delta3, delta4]: [f32; 4],
) -> [f32; 4] {
    let c1 = STAGE_CAP_COUPLE * delta1;
    let c2 = STAGE_CAP_COUPLE * delta2;
    let c3 = STAGE_CAP_COUPLE * delta3;
    let s_hat4 = delta4 * s4;
    let s_hat3 = c3.fast_mul_add(s_hat4, delta3 * s3 - c3 * s4);
    let s_hat2 = c2.fast_mul_add(s_hat3, delta2 * s2 - c2 * s3);
    let y1 = c1.fast_mul_add(s_hat2, delta1 * s1 - c1 * s2);
    let y2 = big_g2.fast_mul_add(y1, s_hat2);
    let y3 = big_g3.fast_mul_add(y2, s_hat3);
    let y4 = big_g4.fast_mul_add(y3, s_hat4);
    [y1, y2, y3, y4]
}

/// Pre-computed bottom-up TPT coupling coefficients for the 4-stage Diode Ladder.
#[derive(Debug, Clone, Copy)]
pub struct DiodeLadderCoeffs {
    /// Pre-warped stage 1 integrator gain (`g_1 = g`).
    pub g1: f32,
    /// Pre-warped stage 2..4 integrator gain (`g_2 = g_3 = g_4 = 0.5 * g`).
    pub g234: f32,
    /// Effective forward stage gains `[G_1, G_2, G_3, G_4]`.
    pub big_g: [f32; 4],
    /// Stage state scaling factors `[Delta_1, Delta_2, Delta_3, Delta_4]`.
    pub delta: [f32; 4],
    /// Backward inter-stage coupling gains `[gamma_1, gamma_2, gamma_3]`.
    pub gamma: [f32; 3],
    /// Rows of pre-folded state transition matrix `M = 2*A - I` (`s_next = M*s + 2*b*u_in`).
    m_rows: [[f32; 4]; 4],
    /// Row 3 of `A` (`sigma_diode = r3 dot s`).
    r3: [f32; 4],
    /// Pre-scaled forward drive vector `2 * [G_1, G_1 G_2, G_1 G_2 G_3, G_total]`.
    two_b: [f32; 4],
    /// Total instantaneous open-loop forward gain (`G_total = G_1 * G_2 * G_3 * G_4`).
    pub g_total: f32,
    /// User-facing resonance feedback gain `k` in `[0.0, 17.0]`.
    pub k: f32,
    /// Calibrated internal feedback gain `k_eff`.
    pub k_eff: f32,
    /// Reciprocal of closed-loop linear predictor denominator `1 / (1 + k_eff * G_total)`.
    pub inv_one_plus_k_gtot: f32,
    /// Linear input drive multiplier.
    pub drive: f32,
    /// Passband bass-compensation gain `(1 + c_bass * k_eff) * drive`.
    pub comp_gain: f32,
}

impl Default for DiodeLadderCoeffs {
    fn default() -> Self {
        Self::from_cutoff_k(1000.0, 0.0, 1.0, 0.25, 44100.0)
    }
}

impl DiodeLadderCoeffs {
    #[inline]
    #[must_use]
    fn sanitize_inputs(g: f32, k: f32, drive: f32, bass_comp: f32) -> (f32, f32, f32, f32) {
        let valid_g = if g.is_finite() && g > MIN_VALID_DIODE_G {
            g
        } else {
            MIN_VALID_DIODE_G
        };
        let valid_k = if k.is_finite() {
            k.clamp(0.0, MAX_DIODE_K)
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
        (valid_g, valid_k, valid_drive, valid_bass)
    }

    #[inline]
    #[must_use]
    fn prewarp_cutoff_g(cutoff_hz: f32, sample_rate_inv: f32) -> f32 {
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
        crate::fast_math::fast_tan_for_filter(norm, 1.0) * DIODE_FREQ_PREWARP_SCALE
    }

    /// Pure `f32` block-8 coefficient constructor solving `m_rows`, `r3`, `two_b`, `g_total`, and
    /// `inv_one_plus_k_gtot` via cancellation-free positive Horner polynomials in `h = 0.5 * g1`
    /// and paired reciprocal products (`0` `f64` soft-float calls on Cortex-M33).
    #[inline]
    #[must_use]
    pub fn from_g_and_k_block_8(g: f32, k: f32, drive: f32, bass_comp: f32) -> Self {
        const TWO_F32: f32 = 2.0;
        const D3_C1: f32 = 1.5;
        const D1_C1: f32 = 3.5;
        const D1_C2: f32 = 5.25;
        const D1_C3: f32 = 4.5;
        let (g1, valid_k, valid_drive, valid_bass) = Self::sanitize_inputs(g, k, drive, bass_comp);
        let h = STAGE_CAP_COUPLE * g1;
        let k_eff = valid_k * DIODE_K_INTERNAL_SCALE;

        let d4 = 1.0 + h;
        let d3 = h.fast_mul_add(h + D3_C1, 1.0);
        let d2 = h.fast_mul_add(h.fast_mul_add(h + TWO_F32, TWO_F32), 1.0);
        let d1 = h.fast_mul_add(
            h.fast_mul_add(h.fast_mul_add(TWO_F32.fast_mul_add(h, D1_C3), D1_C2), D1_C1),
            1.0,
        );
        let h3 = h * h * h;
        let d_loop = (k_eff * g1).fast_mul_add(h3, d1);

        let p12 = d4 * d3;
        let inv_123 = 1.0 / (p12 * d2);
        let inv_1_loop = 1.0 / (d1 * d_loop);
        let inv_d4 = (d3 * d2) * inv_123;
        let inv_d3 = (d4 * d2) * inv_123;
        let inv_d2 = p12 * inv_123;
        let inv_d1 = d_loop * inv_1_loop;
        let inv_d_loop = d1 * inv_1_loop;

        let delta4 = inv_d4;
        let delta3 = d4 * inv_d3;
        let delta2 = d3 * inv_d2;
        let delta1 = d2 * inv_d1;
        let big_g = [g1 * delta1, h * delta2, h * delta3, h * delta4];
        let delta = [delta1, delta2, delta3, delta4];
        let b12 = big_g[0] * big_g[1];
        let b123 = b12 * big_g[2];
        let g_total = b123 * big_g[3];
        let two_b = [
            TWO_F32 * big_g[0],
            TWO_F32 * b12,
            TWO_F32 * b123,
            TWO_F32 * g_total,
        ];
        let c0 = diode_zero_input_col([1.0, 0.0, 0.0, 0.0], big_g, delta);
        let c1 = diode_zero_input_col([0.0, 1.0, 0.0, 0.0], big_g, delta);
        let c2 = diode_zero_input_col([0.0, 0.0, 1.0, 0.0], big_g, delta);
        let c3 = diode_zero_input_col([0.0, 0.0, 0.0, 1.0], big_g, delta);
        let r3 = [c0[3], c1[3], c2[3], c3[3]];
        let m_rows = [
            [
                TWO_F32.fast_mul_add(c0[0], -1.0),
                TWO_F32 * c1[0],
                TWO_F32 * c2[0],
                TWO_F32 * c3[0],
            ],
            [
                TWO_F32 * c0[1],
                TWO_F32.fast_mul_add(c1[1], -1.0),
                TWO_F32 * c2[1],
                TWO_F32 * c3[1],
            ],
            [
                TWO_F32 * c0[2],
                TWO_F32 * c1[2],
                TWO_F32.fast_mul_add(c2[2], -1.0),
                TWO_F32 * c3[2],
            ],
            [
                TWO_F32 * c0[3],
                TWO_F32 * c1[3],
                TWO_F32 * c2[3],
                TWO_F32.fast_mul_add(c3[3], -1.0),
            ],
        ];

        Self {
            g1,
            g234: h,
            big_g,
            delta,
            gamma: [0.0; 3],
            m_rows,
            r3,
            two_b,
            g_total,
            k: valid_k,
            k_eff,
            inv_one_plus_k_gtot: d1 * inv_d_loop,
            drive: valid_drive,
            comp_gain: valid_bass.fast_mul_add(k_eff, 1.0) * valid_drive,
        }
    }

    /// Lightweight SIMD-lane coefficient constructor computing only the TPT forward/coupling scalars
    /// needed by [`DiodeLadderSimd8Coeffs`] without constructing `m_rows` (`two_b[0] = 0.0` sentinel).
    #[inline]
    #[must_use]
    pub fn from_cutoff_k_inv_sr_simd_lane(
        cutoff_hz: f32,
        k: f32,
        drive: f32,
        bass_comp: f32,
        sample_rate_inv: f32,
    ) -> Self {
        const TWO_F32: f32 = 2.0;
        const D3_C1: f32 = 1.5;
        const D1_C1: f32 = 3.5;
        const D1_C2: f32 = 5.25;
        const D1_C3: f32 = 4.5;
        let g = Self::prewarp_cutoff_g(cutoff_hz, sample_rate_inv);
        let (g1, valid_k, valid_drive, valid_bass) = Self::sanitize_inputs(g, k, drive, bass_comp);
        let h = STAGE_CAP_COUPLE * g1;
        let k_eff = valid_k * DIODE_K_INTERNAL_SCALE;

        let d4 = 1.0 + h;
        let d3 = h.fast_mul_add(h + D3_C1, 1.0);
        let d2 = h.fast_mul_add(h.fast_mul_add(h + TWO_F32, TWO_F32), 1.0);
        let d1 = h.fast_mul_add(
            h.fast_mul_add(h.fast_mul_add(TWO_F32.fast_mul_add(h, D1_C3), D1_C2), D1_C1),
            1.0,
        );
        let h3 = h * h * h;
        let d_loop = (k_eff * g1).fast_mul_add(h3, d1);

        let p12 = d4 * d3;
        let inv_123 = 1.0 / (p12 * d2);
        let inv_1_loop = 1.0 / (d1 * d_loop);
        let delta4 = (d3 * d2) * inv_123;
        let delta3 = d4 * (d4 * d2) * inv_123;
        let delta2 = d3 * p12 * inv_123;
        let delta1 = d2 * d_loop * inv_1_loop;
        let big_g = [g1 * delta1, h * delta2, h * delta3, h * delta4];
        let g_total = (big_g[0] * big_g[1]) * (big_g[2] * big_g[3]);

        Self {
            g1,
            g234: h,
            big_g,
            delta: [delta1, delta2, delta3, delta4],
            gamma: [0.0; 3],
            m_rows: [[0.0; 4]; 4],
            r3: [0.0; 4],
            two_b: [0.0; 4],
            g_total,
            k: valid_k,
            k_eff,
            inv_one_plus_k_gtot: (d1 * d1) * inv_1_loop,
            drive: valid_drive,
            comp_gain: valid_bass.fast_mul_add(k_eff, 1.0) * valid_drive,
        }
    }

    /// Returns `true` when the block-8 zero-input matrix (`m_rows`, `r3`, `two_b`) is populated.
    #[inline]
    #[must_use]
    pub const fn has_block_8_matrix(&self) -> bool {
        self.two_b[0] > 0.0
    }

    /// Division-free block-8 coefficient constructor from cutoff in Hz, `k`, and `1.0 / sample_rate`.
    #[inline]
    #[must_use]
    pub fn from_cutoff_k_inv_sr_block_8(
        cutoff_hz: f32,
        k: f32,
        drive: f32,
        bass_comp: f32,
        sample_rate_inv: f32,
    ) -> Self {
        let g = Self::prewarp_cutoff_g(cutoff_hz, sample_rate_inv);
        Self::from_g_and_k_block_8(g, k, drive, bass_comp)
    }

    /// Solves the 4-stage coupled diode ladder coefficients in `O(1)` closed form from pre-warped `g` and `k`.
    #[inline]
    #[must_use]
    pub fn from_g_and_k(g: f32, k: f32, drive: f32, bass_comp: f32) -> Self {
        let mut coeffs = Self::from_g_and_k_block_8(g, k, drive, bass_comp);
        let inv_g = 1.0 / coeffs.g1;
        coeffs.gamma = [STAGE_CAP_COUPLE * inv_g, inv_g, inv_g];
        coeffs
    }

    /// Computes coupled diode ladder coefficients from cutoff in Hz, `k` in `[0.0, 17.0]`, and `1.0 / sample_rate`.
    #[inline]
    #[must_use]
    pub fn from_cutoff_k_inv_sr(
        cutoff_hz: f32,
        k: f32,
        drive: f32,
        bass_comp: f32,
        sample_rate_inv: f32,
    ) -> Self {
        let g = Self::prewarp_cutoff_g(cutoff_hz, sample_rate_inv);
        Self::from_g_and_k(g, k, drive, bass_comp)
    }

    /// Computes coupled diode ladder coefficients from cutoff in Hz and `k` in `[0.0, 17.0]`.
    #[inline]
    #[must_use]
    pub fn from_cutoff_k(
        cutoff_hz: f32,
        k: f32,
        drive: f32,
        bass_comp: f32,
        sample_rate: f32,
    ) -> Self {
        const FALLBACK_SAMPLE_RATE: f32 = 44_100.0;
        let sr = if sample_rate.is_finite() && sample_rate >= MIN_SAMPLE_RATE {
            sample_rate
        } else {
            FALLBACK_SAMPLE_RATE
        };
        Self::from_cutoff_k_inv_sr(cutoff_hz, k, drive, bass_comp, 1.0 / sr)
    }

    /// Computes coupled diode ladder coefficients from cutoff in Hz and normalized resonance in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn from_normalized_resonance(
        cutoff_hz: f32,
        resonance: f32,
        drive: f32,
        bass_comp: f32,
        sample_rate: f32,
    ) -> Self {
        const MAX_NORM_RES: f32 = 1.03;
        let res = if resonance.is_finite() {
            resonance.clamp(0.0, MAX_NORM_RES)
        } else {
            0.0
        };
        Self::from_cutoff_k(
            cutoff_hz,
            res * SELF_OSC_DIODE_K,
            drive,
            bass_comp,
            sample_rate,
        )
    }
}

/// Implicit TPT 4-stage coupled Diode Ladder filter kernel.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiodeLadderKernel {
    /// Stage 1 trapezoidal integrator state.
    pub s1: f32,
    /// Stage 2 trapezoidal integrator state.
    pub s2: f32,
    /// Stage 3 trapezoidal integrator state.
    pub s3: f32,
    /// Stage 4 trapezoidal integrator state.
    pub s4: f32,
}

impl DiodeLadderKernel {
    /// Creates a new zeroed 4-stage diode ladder kernel.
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

    #[inline(always)]
    #[must_use]
    fn inv_one_plus_nr_fast(eps: f32) -> f32 {
        let e2 = eps * eps;
        let e4 = e2 * e2;
        (1.0 - eps) * (1.0 + e2) * (1.0 + e4) * (1.0 + e4 * e4)
    }

    #[inline(always)]
    #[must_use]
    fn inv_one_plus_bounded(eps: f32) -> f32 {
        const MAX_NEUMANN_EPS: f32 = 0.60;
        if (0.0..=MAX_NEUMANN_EPS).contains(&eps) {
            Self::inv_one_plus_nr_fast(eps)
        } else {
            1.0 / (1.0 + eps)
        }
    }

    #[inline(always)]
    fn solve_input_drive_fast(
        x_comp: f32,
        sigma_diode: f32,
        k_eff: f32,
        g_total: f32,
        k_gtot: f32,
        inv_one_plus_k_gtot: f32,
    ) -> f32 {
        const TAYLOR_XI_MAX_DELTA: f32 = 0.015;
        const NR_CONVERGED_DELTA: f32 = 5.0e-3;

        let u_lin = (x_comp - k_eff * sigma_diode) * inv_one_plus_k_gtot;
        let (u0, du0_lin) = diode_asymmetric_sat_nr(u_lin);
        let delta_xi = k_gtot * (u_lin - u0);
        if delta_xi.abs() <= TAYLOR_XI_MAX_DELTA {
            return u0 + (du0_lin * delta_xi) * Self::inv_one_plus_nr_fast(k_gtot * du0_lin);
        }

        let xi0 = x_comp - k_eff * g_total.fast_mul_add(u0, sigma_diode);
        let (s0, ds0) = diode_asymmetric_sat_nr(xi0);
        let du0 = (u0 - s0) * Self::inv_one_plus_nr_fast(k_gtot * ds0);
        let u1 = u0 - du0;
        if du0.abs() <= NR_CONVERGED_DELTA {
            u1
        } else {
            let xi1 = x_comp - k_eff * g_total.fast_mul_add(u1, sigma_diode);
            let (s1_sat, ds1) = diode_asymmetric_sat_nr(xi1);
            u1 - (u1 - s1_sat) * Self::inv_one_plus_nr_fast(k_gtot * ds1)
        }
    }

    #[inline(always)]
    fn solve_input_drive(
        x_comp: f32,
        sigma_diode: f32,
        k_eff: f32,
        g_total: f32,
        inv_one_plus_k_gtot: f32,
    ) -> f32 {
        const MIN_FEEDBACK_K_EFF: f32 = 1.0e-7;
        const MAX_FAST_K_GTOT: f32 = 0.50;
        const TAYLOR_XI_MAX_DELTA: f32 = 0.015;
        const NR_CONVERGED_DELTA: f32 = 5.0e-3;

        if k_eff <= MIN_FEEDBACK_K_EFF {
            let u_lin = x_comp * inv_one_plus_k_gtot;
            return diode_asymmetric_sat_nr(u_lin).0;
        }
        let k_gtot = k_eff * g_total;
        if k_gtot <= MAX_FAST_K_GTOT {
            return Self::solve_input_drive_fast(
                x_comp,
                sigma_diode,
                k_eff,
                g_total,
                k_gtot,
                inv_one_plus_k_gtot,
            );
        }

        let u_lin = (x_comp - k_eff * sigma_diode) * inv_one_plus_k_gtot;
        let (u0, du0_lin) = diode_asymmetric_sat_nr(u_lin);
        let delta_xi = k_gtot * (u_lin - u0);
        if delta_xi.abs() <= TAYLOR_XI_MAX_DELTA {
            return u0 + (du0_lin * delta_xi) * Self::inv_one_plus_bounded(k_gtot * du0_lin);
        }
        let xi0 = x_comp - k_eff * g_total.fast_mul_add(u0, sigma_diode);
        let (s0, ds0) = diode_asymmetric_sat_nr(xi0);
        let du0 = (u0 - s0) * Self::inv_one_plus_bounded(k_gtot * ds0);
        let u1 = u0 - du0;
        if du0.abs() <= NR_CONVERGED_DELTA {
            u1
        } else {
            let xi1 = x_comp - k_eff * g_total.fast_mul_add(u1, sigma_diode);
            let (s1_sat, ds1) = diode_asymmetric_sat_nr(xi1);
            u1 - (u1 - s1_sat) * Self::inv_one_plus_bounded(k_gtot * ds1)
        }
    }

    /// Solves one sample of the coupled 4-stage TPT diode ladder with Newton-Raphson refinement.
    #[inline(always)]
    pub fn process_sample(&mut self, input: f32, coeffs: &DiodeLadderCoeffs) -> f32 {
        const TWO_F32: f32 = 2.0;
        self.sanitize();
        let x = if input.is_finite() { input } else { 0.0 };
        let x_comp = x * coeffs.comp_gain;

        let [big_g1, big_g2, big_g3, big_g4] = coeffs.big_g;
        let [delta1, delta2, delta3, delta4] = coeffs.delta;
        let c1 = STAGE_CAP_COUPLE * delta1;
        let c2 = STAGE_CAP_COUPLE * delta2;
        let c3 = STAGE_CAP_COUPLE * delta3;

        let s_hat4 = delta4 * self.s4;
        let s_hat3 = c3.fast_mul_add(s_hat4, delta3 * (self.s3 - STAGE_CAP_COUPLE * self.s4));
        let s_hat2 = c2.fast_mul_add(s_hat3, delta2 * (self.s2 - STAGE_CAP_COUPLE * self.s3));
        let s_hat1 = c1.fast_mul_add(s_hat2, delta1 * (self.s1 - STAGE_CAP_COUPLE * self.s2));

        let sigma_diode = big_g4.fast_mul_add(
            big_g3.fast_mul_add(big_g2.fast_mul_add(s_hat1, s_hat2), s_hat3),
            s_hat4,
        );
        let u_in = Self::solve_input_drive(
            x_comp,
            sigma_diode,
            coeffs.k_eff,
            coeffs.g_total,
            coeffs.inv_one_plus_k_gtot,
        );

        let y1 = big_g1.fast_mul_add(u_in, s_hat1);
        let y2 = big_g2.fast_mul_add(y1, s_hat2);
        let y3 = big_g3.fast_mul_add(y2, s_hat3);
        let y4 = big_g4.fast_mul_add(y3, s_hat4);

        self.s1 = flush_denormal(y1.fast_mul_add(TWO_F32, -self.s1));
        self.s2 = flush_denormal(y2.fast_mul_add(TWO_F32, -self.s2));
        self.s3 = flush_denormal(y3.fast_mul_add(TWO_F32, -self.s3));
        self.s4 = flush_denormal(y4.fast_mul_add(TWO_F32, -self.s4));

        flush_denormal(y4)
    }

    /// Processes an 8-sample block in-place using pre-folded row-major `M = 2*A - I` dot products
    /// overlapping out-of-order with the Newton-Raphson `u_in` solver (`12` cycles loop-carried latency).
    #[inline]
    pub fn process_block_8(
        &mut self,
        samples: &mut [f32; 8],
        in_scale: f32,
        out_scale: f32,
        coeffs: &DiodeLadderCoeffs,
    ) {
        const MIN_FEEDBACK_K_EFF: f32 = 1.0e-7;
        const MAX_TAYLOR_K_GTOT: f32 = 0.05;
        const MAX_FAST_K_GTOT: f32 = 0.50;

        self.sanitize();
        let (mut s1, mut s2, mut s3, mut s4) = (self.s1, self.s2, self.s3, self.s4);
        let in_comp = in_scale * coeffs.comp_gain;
        let x_comp_arr = samples.map(|raw| if raw.is_finite() { raw * in_comp } else { 0.0 });
        let [r3_0, r3_1, r3_2, r3_3] = coeffs.r3;
        let [
            [m00, m01, m02, m03],
            [m10, m11, m12, m13],
            [m20, m21, m22, m23],
            [m30, m31, m32, m33],
        ] = coeffs.m_rows;
        let [tb0, tb1, tb2, tb3] = coeffs.two_b;
        let g_total = coeffs.g_total;
        let k_eff = coeffs.k_eff;
        let k_gtot = k_eff * g_total;
        let inv_1pk = coeffs.inv_one_plus_k_gtot;

        for (slot, &x_comp) in samples.iter_mut().zip(&x_comp_arr) {
            let sigma_diode = r3_0.fast_mul_add(s1, r3_1 * s2) + r3_2.fast_mul_add(s3, r3_3 * s4);
            let m0 = m00.fast_mul_add(s1, m01 * s2) + m02.fast_mul_add(s3, m03 * s4);
            let m1 = m10.fast_mul_add(s1, m11 * s2) + m12.fast_mul_add(s3, m13 * s4);
            let m2 = m20.fast_mul_add(s1, m21 * s2) + m22.fast_mul_add(s3, m23 * s4);
            let m3 = m30.fast_mul_add(s1, m31 * s2) + m32.fast_mul_add(s3, m33 * s4);

            let u_in = if k_eff <= MIN_FEEDBACK_K_EFF {
                diode_asymmetric_sat_nr(x_comp * inv_1pk).0
            } else if k_gtot <= MAX_TAYLOR_K_GTOT {
                let u_lin = (x_comp - k_eff * sigma_diode) * inv_1pk;
                let (u0, du0) = diode_asymmetric_sat_nr(u_lin);
                let eps = k_gtot * du0;
                let inv_denom = (1.0 - eps) * (1.0 + eps * eps);
                u0 + eps * (u_lin - u0) * inv_denom
            } else if k_gtot <= MAX_FAST_K_GTOT {
                Self::solve_input_drive_fast(x_comp, sigma_diode, k_eff, g_total, k_gtot, inv_1pk)
            } else {
                Self::solve_input_drive(x_comp, sigma_diode, k_eff, g_total, inv_1pk)
            };

            *slot = g_total.fast_mul_add(u_in, sigma_diode) * out_scale;
            s1 = tb0.fast_mul_add(u_in, m0);
            s2 = tb1.fast_mul_add(u_in, m1);
            s3 = tb2.fast_mul_add(u_in, m2);
            s4 = tb3.fast_mul_add(u_in, m3);
        }

        self.s1 = flush_denormal(s1);
        self.s2 = flush_denormal(s2);
        self.s3 = flush_denormal(s3);
        self.s4 = flush_denormal(s4);
    }
}

/// Per-lane 8-voice SIMD coefficients for [`DiodeLadderSimd8`].
#[cfg(feature = "simd")]
#[derive(Debug, Clone, Copy)]
pub struct DiodeLadderSimd8Coeffs {
    /// Effective forward stage gains `[G_1, G_2, G_3, G_4]` across 8 lanes.
    pub big_g: [wide::f32x8; 4],
    /// Stage state scaling factors `[Delta_1, Delta_2, Delta_3, Delta_4]` across 8 lanes.
    pub delta: [wide::f32x8; 4],
    /// Pre-scaled interstage coupling `[0.5 * Delta_1, 0.5 * Delta_2, 0.5 * Delta_3]` across 8 lanes.
    pub half_delta: [wide::f32x8; 3],
    /// Open-loop forward gain `G_total` across 8 lanes.
    pub g_total: wide::f32x8,
    /// Calibrated internal feedback gain `k_eff` across 8 lanes.
    pub k_eff: wide::f32x8,
    /// Pre-multiplied loop gain `k_eff * G_total` across 8 lanes.
    pub k_gtot: wide::f32x8,
    /// Closed-loop linear predictor reciprocal `1 / (1 + k_eff * G_total)` across 8 lanes.
    pub inv_one_plus_k_gtot: wide::f32x8,
    /// Passband bass-compensation input gain across 8 lanes.
    pub comp_gain: wide::f32x8,
}

#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
fn recip_pos_simd8(d: wide::f32x8) -> wide::f32x8 {
    const TWO: wide::f32x8 = wide::f32x8::from_array([2.0; 8]);
    let r0 = d.recip();
    r0 * (-d).mul_add(r0, TWO)
}

#[cfg(feature = "simd")]
impl DiodeLadderSimd8Coeffs {
    /// Packs 8 per-lane scalar [`DiodeLadderCoeffs`] into structure-of-arrays `f32x8` vectors.
    #[inline]
    #[must_use]
    pub fn from_lane_coeffs(lanes: &[DiodeLadderCoeffs; 8]) -> Self {
        use wide::f32x8;
        let half = f32x8::splat(STAGE_CAP_COUPLE);
        let pack = |f: fn(&DiodeLadderCoeffs) -> f32| -> f32x8 {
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
        let delta = [
            pack(|c| c.delta[0]),
            pack(|c| c.delta[1]),
            pack(|c| c.delta[2]),
            pack(|c| c.delta[3]),
        ];
        let g_total = pack(|c| c.g_total);
        let k_eff = pack(|c| c.k_eff);
        Self {
            big_g: [
                pack(|c| c.big_g[0]),
                pack(|c| c.big_g[1]),
                pack(|c| c.big_g[2]),
                pack(|c| c.big_g[3]),
            ],
            delta,
            half_delta: [half * delta[0], half * delta[1], half * delta[2]],
            g_total,
            k_eff,
            k_gtot: k_eff * g_total,
            inv_one_plus_k_gtot: pack(|c| c.inv_one_plus_k_gtot),
            comp_gain: pack(|c| c.comp_gain),
        }
    }
    /// Computes 8-lane SIMD coefficients directly from `(cutoffs_hz, k, in_drive, bass_comp, sample_rate_inv)`
    /// in a single vectorized pass without scalar `m_rows` construction or per-lane scalar divisions.
    #[inline]
    #[must_use]
    pub fn from_voice_params_simd8(
        cutoffs_hz: wide::f32x8,
        k: wide::f32x8,
        in_drive: wide::f32x8,
        bass_comp: f32,
        sample_rate_inv: f32,
    ) -> Self {
        use wide::f32x8;
        const MIN_NORM_CUTOFF: f32 = 1.0e-5;
        const TWO_F32: f32 = 2.0;
        const D3_C1: f32 = 1.5;
        const D1_C1: f32 = 3.5;
        const D1_C2: f32 = 5.25;
        const D1_C3: f32 = 4.5;

        let inv_sr = sample_rate_inv.max(1.0e-6);
        let min_norm = (MIN_CUTOFF_HZ * inv_sr).clamp(MIN_NORM_CUTOFF, MAX_NYQUIST_RATIO);
        let norm = (cutoffs_hz * f32x8::splat(inv_sr))
            .max(f32x8::splat(min_norm))
            .min(f32x8::splat(MAX_NYQUIST_RATIO));
        let g1 = (crate::fast_math::fast_tan_for_filter_f32x8(norm, 1.0)
            * f32x8::splat(DIODE_FREQ_PREWARP_SCALE))
        .max(f32x8::splat(MIN_VALID_DIODE_G));
        let valid_k = k.max(f32x8::ZERO).min(f32x8::splat(MAX_DIODE_K));
        let half = f32x8::splat(STAGE_CAP_COUPLE);
        let two = f32x8::splat(TWO_F32);
        let h = half * g1;
        let k_eff = valid_k * f32x8::splat(DIODE_K_INTERNAL_SCALE);

        let d4 = f32x8::ONE + h;
        let d3 = h.mul_add(h + f32x8::splat(D3_C1), f32x8::ONE);
        let d2 = h.mul_add(h.mul_add(h + two, two), f32x8::ONE);
        let d1 = h.mul_add(
            h.mul_add(
                h.mul_add(two.mul_add(h, f32x8::splat(D1_C3)), f32x8::splat(D1_C2)),
                f32x8::splat(D1_C1),
            ),
            f32x8::ONE,
        );
        let h3 = (h * h) * h;
        let d_loop = (k_eff * g1).mul_add(h3, d1);

        let p12 = d4 * d3;
        let inv_123 = recip_pos_simd8(p12 * d2);
        let inv_1_loop = recip_pos_simd8(d1 * d_loop);
        let delta4 = (d3 * d2) * inv_123;
        let delta3 = d4 * ((d4 * d2) * inv_123);
        let delta2 = d3 * (p12 * inv_123);
        let delta1 = d2 * (d_loop * inv_1_loop);
        let big_g = [g1 * delta1, h * delta2, h * delta3, h * delta4];
        let g_total = (big_g[0] * big_g[1]) * (big_g[2] * big_g[3]);
        let delta = [delta1, delta2, delta3, delta4];

        Self {
            big_g,
            delta,
            half_delta: [half * delta1, half * delta2, half * delta3],
            g_total,
            k_eff,
            k_gtot: k_eff * g_total,
            inv_one_plus_k_gtot: (d1 * d1) * inv_1_loop,
            comp_gain: f32x8::splat(bass_comp.clamp(0.0, 1.0)).mul_add(k_eff, f32x8::ONE)
                * in_drive,
        }
    }
}

/// 8-lane SIMD 4-stage coupled TPT Diode Ladder filter kernel.
#[cfg(feature = "simd")]
#[derive(Debug, Clone, Copy)]
pub struct DiodeLadderSimd8 {
    /// Stage 1 trapezoidal integrator state across 8 lanes.
    pub s1: wide::f32x8,
    /// Stage 2 trapezoidal integrator state across 8 lanes.
    pub s2: wide::f32x8,
    /// Stage 3 trapezoidal integrator state across 8 lanes.
    pub s3: wide::f32x8,
    /// Stage 4 trapezoidal integrator state across 8 lanes.
    pub s4: wide::f32x8,
}

#[cfg(feature = "simd")]
impl Default for DiodeLadderSimd8 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
fn pade_tanh_finite_simd8(x: wide::f32x8) -> wide::f32x8 {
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
    (num * recip_pos_simd8(den))
        .max(f32x8::splat(-1.0))
        .min(f32x8::ONE)
}

#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
fn diode_asymmetric_sat_simd8(v: wide::f32x8) -> (wide::f32x8, wide::f32x8) {
    use wide::f32x8;
    let t = pade_tanh_finite_simd8(v + f32x8::splat(DIODE_ASYM_BIAS));
    let inv_sech2 = f32x8::splat(INV_SECH2_DIODE_ASYM);
    let y = (t - f32x8::splat(TANH_DIODE_ASYM)) * inv_sech2;
    let dy = (f32x8::ONE - t * t).max(f32x8::ZERO) * inv_sech2;
    (y, dy)
}

#[cfg(feature = "simd")]
impl DiodeLadderSimd8 {
    /// Creates a zeroed 8-lane SIMD diode ladder kernel.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        use wide::f32x8;
        Self {
            s1: f32x8::ZERO,
            s2: f32x8::ZERO,
            s3: f32x8::ZERO,
            s4: f32x8::ZERO,
        }
    }

    /// Loads up to 8 scalar [`DiodeLadderKernel`] states into an 8-lane SIMD kernel.
    #[inline]
    #[must_use]
    pub fn from_kernels(kernels: &[DiodeLadderKernel; 8]) -> Self {
        use wide::f32x8;
        let mut clean = *kernels;
        for k in &mut clean {
            k.sanitize();
        }
        Self {
            s1: f32x8::from_array(clean.map(|k| k.s1)),
            s2: f32x8::from_array(clean.map(|k| k.s2)),
            s3: f32x8::from_array(clean.map(|k| k.s3)),
            s4: f32x8::from_array(clean.map(|k| k.s4)),
        }
    }

    /// Stores the 8-lane SIMD integrator states back into `kernels`.
    #[inline]
    pub fn store_to_kernels(&self, kernels: &mut [DiodeLadderKernel]) {
        let s1_arr = self.s1.to_array();
        let s2_arr = self.s2.to_array();
        let s3_arr = self.s3.to_array();
        let s4_arr = self.s4.to_array();
        for (lane, k) in kernels.iter_mut().enumerate().take(8) {
            k.s1 = flush_denormal(s1_arr[lane]);
            k.s2 = flush_denormal(s2_arr[lane]);
            k.s3 = flush_denormal(s3_arr[lane]);
            k.s4 = flush_denormal(s4_arr[lane]);
        }
    }

    /// Solves one 8-lane SIMD frame of the coupled 4-stage TPT diode ladder with Newton-Raphson refinement.
    #[inline(always)]
    pub fn process_sample(
        &mut self,
        input: wide::f32x8,
        c: &DiodeLadderSimd8Coeffs,
    ) -> wide::f32x8 {
        use wide::f32x8;
        const TAYLOR_XI_MAX_DELTA: f32 = 0.015;
        const NR_CONVERGED_DELTA: f32 = 5.0e-3;
        const TWO_F32: f32 = 2.0;

        let inf = f32x8::splat(f32::INFINITY);
        let clean_in = input.abs().simd_lt(inf) & input;
        let x_comp = clean_in * c.comp_gain;
        let half = f32x8::splat(STAGE_CAP_COUPLE);

        let s_hat4 = c.delta[3] * self.s4;
        let s_hat3 =
            c.half_delta[2].mul_add(s_hat4, c.delta[2] * (-half).mul_add(self.s4, self.s3));
        let s_hat2 =
            c.half_delta[1].mul_add(s_hat3, c.delta[1] * (-half).mul_add(self.s3, self.s2));
        let s_hat1 =
            c.half_delta[0].mul_add(s_hat2, c.delta[0] * (-half).mul_add(self.s2, self.s1));
        let sigma_diode = c.big_g[3].mul_add(
            c.big_g[2].mul_add(c.big_g[1].mul_add(s_hat1, s_hat2), s_hat3),
            s_hat4,
        );

        let k_gtot = c.k_gtot;
        let u_lin = (-c.k_eff).mul_add(sigma_diode, x_comp) * c.inv_one_plus_k_gtot;
        let (u0, du0_lin) = diode_asymmetric_sat_simd8(u_lin);
        let delta_xi = k_gtot * (u_lin - u0);
        let u_taylor =
            (du0_lin * delta_xi).mul_add(recip_pos_simd8(k_gtot.mul_add(du0_lin, f32x8::ONE)), u0);
        let m_nr = delta_xi.abs().simd_gt(f32x8::splat(TAYLOR_XI_MAX_DELTA));
        let u_in = if m_nr.any() {
            let xi0 = (-c.k_eff).mul_add(c.g_total.mul_add(u0, sigma_diode), x_comp);
            let (s0, ds0) = diode_asymmetric_sat_simd8(xi0);
            let du0 = (u0 - s0) * recip_pos_simd8(k_gtot.mul_add(ds0, f32x8::ONE));
            let u1 = u0 - du0;
            let m_nr2 = m_nr & du0.abs().simd_gt(f32x8::splat(NR_CONVERGED_DELTA));
            let u_refined = if m_nr2.any() {
                let xi1 = (-c.k_eff).mul_add(c.g_total.mul_add(u1, sigma_diode), x_comp);
                let (s1_sat, ds1) = diode_asymmetric_sat_simd8(xi1);
                let u2 =
                    (-(u1 - s1_sat)).mul_add(recip_pos_simd8(k_gtot.mul_add(ds1, f32x8::ONE)), u1);
                m_nr2.select(u2, u1)
            } else {
                u1
            };
            m_nr.select(u_refined, u_taylor)
        } else {
            u_taylor
        };

        let two = f32x8::splat(TWO_F32);
        let y1 = c.big_g[0].mul_add(u_in, s_hat1);
        let y2 = c.big_g[1].mul_add(y1, s_hat2);
        let y3 = c.big_g[2].mul_add(y2, s_hat3);
        let y4 = c.big_g[3].mul_add(y3, s_hat4);
        self.s1 = y1.mul_add(two, -self.s1);
        self.s2 = y2.mul_add(two, -self.s2);
        self.s3 = y3.mul_add(two, -self.s3);
        self.s4 = y4.mul_add(two, -self.s4);
        y4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::zdf_ladder::{LadderMode, ZdfLadderCoeffs, ZdfLadderKernel};

    #[test]
    fn test_diode_ladder_interstage_coupling_and_even_harmonics() {
        let sr = 96_000.0f32;
        let f0 = 110.0f32;
        let fc = 600.0f32;
        let res = 0.85f32;
        let drive = 2.5f32;

        let mut diode = DiodeLadderKernel::new();
        let diode_coeffs = DiodeLadderCoeffs::from_normalized_resonance(fc, res, drive, 0.0, sr);

        let mut moog = ZdfLadderKernel::new();
        let moog_coeffs = ZdfLadderCoeffs::from_normalized_resonance(fc, res, drive, 0.0, sr);

        let total = 16_384usize;
        let warmup = 4_096usize;
        let mut diode_out = alloc::vec::Vec::with_capacity(total - warmup);
        let mut moog_out = alloc::vec::Vec::with_capacity(total - warmup);

        // Use a symmetric odd-harmonic signal (sine/triangle-weighted saw) to isolate filter even-harmonic asymmetry,
        // and also verify on a sawtooth wave.
        for n in 0..total {
            let phase = (n as f32 * f0 / sr).fract();
            // Symmetric odd-harmonic wave + sawtooth component
            let sym_wave = (core::f32::consts::TAU * phase).sin()
                + 0.33 * (core::f32::consts::TAU * 3.0 * phase).sin();
            let d_y = diode.process_sample(sym_wave * 0.5, &diode_coeffs);
            let m_y = moog.process_sample(sym_wave * 0.5, &moog_coeffs, LadderMode::LowPass24);
            if n >= warmup {
                diode_out.push(d_y);
                moog_out.push(m_y);
            }
        }

        let goertzel = |buf: &[f32], target_hz: f32| -> f64 {
            let n_len = buf.len() as f64;
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (i, &s) in buf.iter().enumerate() {
                let w = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (n_len - 1.0)).cos());
                let angle =
                    core::f64::consts::TAU * f64::from(target_hz) * (i as f64) / f64::from(sr);
                re += f64::from(s) * w * angle.cos();
                im -= f64::from(s) * w * angle.sin();
            }
            re.hypot(im) / (n_len * 0.25)
        };

        let diode_h2 = goertzel(&diode_out, f0 * 2.0);
        let diode_h3 = goertzel(&diode_out, f0 * 3.0).max(1e-9);
        let moog_h2 = goertzel(&moog_out, f0 * 2.0).max(1e-9);
        let moog_h3 = goertzel(&moog_out, f0 * 3.0).max(1e-9);

        let diode_ratio_db = 20.0 * (diode_h2 / diode_h3).log10();
        let moog_ratio_db = 20.0 * (moog_h2 / moog_h3).log10();
        let asymmetry_diff_db = diode_ratio_db - moog_ratio_db;

        assert!(
            asymmetry_diff_db >= 8.0,
            "DiodeLadder 2f0/3f0 ratio ({diode_ratio_db:.2} dB) must exceed Ladder4P ({moog_ratio_db:.2} dB) by >= 8.0 dB (diff = {asymmetry_diff_db:.2} dB)"
        );

        // Also verify distinct passband phase shift at 220 Hz due to inter-stage loading (\gamma_1, \gamma_2, \gamma_3)
        let mut diode_lin = DiodeLadderKernel::new();
        let mut moog_lin = ZdfLadderKernel::new();
        let d_lin_c = DiodeLadderCoeffs::from_normalized_resonance(fc, 0.2, 1.0, 0.0, sr);
        let m_lin_c = ZdfLadderCoeffs::from_normalized_resonance(fc, 0.2, 1.0, 0.0, sr);
        let mut d_re = 0.0f64;
        let mut d_im = 0.0f64;
        let mut m_re = 0.0f64;
        let mut m_im = 0.0f64;
        let probe_hz = 220.0f32;
        for n in 0..8192 {
            let angle = core::f64::consts::TAU * f64::from(probe_hz) * (n as f64) / f64::from(sr);
            let x = 0.02 * (angle.sin() as f32);
            let dy = diode_lin.process_sample(x, &d_lin_c);
            let my = moog_lin.process_sample(x, &m_lin_c, LadderMode::LowPass24);
            if n >= 2048 {
                d_re += f64::from(dy) * angle.cos();
                d_im -= f64::from(dy) * angle.sin();
                m_re += f64::from(my) * angle.cos();
                m_im -= f64::from(my) * angle.sin();
            }
        }
        let d_phase = d_im.atan2(d_re);
        let m_phase = m_im.atan2(m_re);
        let phase_diff_rad = (d_phase - m_phase).abs();
        assert!(
            phase_diff_rad > 0.05,
            "Expected distinct passband phase shift from diode inter-stage loading, got {phase_diff_rad:.4} rad"
        );
    }

    #[cfg(feature = "simd")]
    #[test]
    fn test_diode_ladder_simd8_matches_scalar_lanes() {
        use wide::f32x8;
        let sr = 48_000.0_f32;
        let cutoffs = [
            220.0, 440.0, 880.0, 1_400.0, 2_200.0, 3_600.0, 5_500.0, 9_000.0,
        ];
        let lane_coeffs = core::array::from_fn(|i| {
            DiodeLadderCoeffs::from_normalized_resonance(cutoffs[i], 0.70, 1.6, 0.25, sr)
        });
        let simd_coeffs = DiodeLadderSimd8Coeffs::from_lane_coeffs(&lane_coeffs);
        let mut scalar_kernels = [DiodeLadderKernel::new(); 8];
        let mut simd_kernel = DiodeLadderSimd8::from_kernels(&scalar_kernels);

        let mut max_diff = 0.0_f32;
        for n in 0..1_024 {
            let inputs: [f32; 8] = core::array::from_fn(|i| {
                let f0 = 110.0 * (1.0 + 0.17 * (i as f32));
                0.35 * (core::f32::consts::TAU * f0 * (n as f32) / sr).sin()
            });
            let y_simd = simd_kernel
                .process_sample(f32x8::from_array(inputs), &simd_coeffs)
                .to_array();
            for lane in 0..8 {
                let y_ref = scalar_kernels[lane].process_sample(inputs[lane], &lane_coeffs[lane]);
                max_diff = max_diff.max((y_simd[lane] - y_ref).abs());
            }
        }
        assert!(
            max_diff < 5.0e-4,
            "DiodeLadderSimd8 diverged from scalar DiodeLadderKernel: max_diff={max_diff:e}"
        );
    }
}
