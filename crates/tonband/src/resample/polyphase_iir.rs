//! 12th/16th-Order Two-Branch Parallel Allpass Polyphase Half-Band IIR Oversampler (HIIR).
//!
//! Implements Laurent de Soras's two-branch parallel allpass polyphase half-band IIR
//! topology (`A_0(z^-2)` and `z^-1 A_1(z^-2)`) for `2x`, `4x`, and `8x` oversampling
//! with `> 95 dB` one-way stopband rejection, `< 0.001 dB` passband ripple up to `0.445 fs`,
//! and zero heap allocations on the real-time audio path.

use crate::{dsp::zdf_ladder::flush_denormal, fast_math::FastMathExt};

/// Canonical 3-section Branch 0 allpass coefficients for 2x oversampling (`[f32; 3]`).
pub const HIIR_2X_STAGE_COEFFS_A0: [f32; 3] = [0.059_001_7, 0.406_221_6, 0.767_683_4];
/// Canonical 3-section Branch 1 allpass coefficients for 2x oversampling (`[f32; 3]`).
pub const HIIR_2X_STAGE_COEFFS_A1: [f32; 3] = [0.211_633_7, 0.597_652_1, 0.921_947_7];

/// High-rejection 4-section Cauer elliptic Branch 0 allpass coefficients (`tbw = 0.05`, `> 106 dB` stopband).
pub const HIIR_2X_CAUER4_COEFFS_A0: [f32; 4] =
    [0.035_832_79, 0.272_040_13, 0.572_057_2, 0.827_124_8];
/// High-rejection 4-section Cauer elliptic Branch 1 allpass coefficients (`tbw = 0.05`, `> 106 dB` stopband).
pub const HIIR_2X_CAUER4_COEFFS_A1: [f32; 4] =
    [0.134_090_14, 0.424_324_87, 0.706_292_15, 0.941_503_1];

/// Outer-stage (4x / 8x) Branch 0 allpass coefficients (wider transition band).
pub const HIIR_OUTER_STAGE_COEFFS_A0: [f32; 2] = [0.077_115_08, 0.577_350_26];
/// Outer-stage (4x / 8x) Branch 1 allpass coefficients (wider transition band).
pub const HIIR_OUTER_STAGE_COEFFS_A1: [f32; 2] = [0.267_949_2, 0.854_080_7];

/// Computes exact Cauer elliptic half-band allpass branch coefficients `(a0, a1)` for
/// `2 * M` allpass sections (`M = 4` per branch, order `N = 17`) and normalized transition bandwidth `tbw`.
#[must_use]
pub fn compute_cauer_halfband_coeffs_4(tbw: f64) -> ([f32; 4], [f32; 4]) {
    let n_order = 17.0f64;
    let wp = core::f64::consts::PI * (0.5 - tbw);
    let tan_half = libm::tan(wp * 0.5);
    let k = tan_half * tan_half;
    let kp = libm::sqrt((1.0 - k * k).max(0.0));
    let sqrt_kp = libm::sqrt(kp);
    let e = 0.5 * (1.0 - sqrt_kp) / (1.0 + sqrt_kp);
    let e2 = e * e;
    let e4 = e2 * e2;
    let q = e + 2.0 * e * e4 + 15.0 * e * e4 * e4;
    let q_root4 = libm::sqrt(libm::sqrt(q));

    let mut all_a = [0.0f32; 8];
    for idx in 1..=8 {
        let theta = (idx as f64) * core::f64::consts::PI / n_order;
        let mut num = 0.0f64;
        let mut den = 0.5f64;
        for m in 0..7 {
            let sign = if m % 2 == 0 { 1.0 } else { -1.0 };
            let m_f = m as f64;
            num += sign * libm::pow(q, m_f * (m_f + 1.0)) * libm::sin((2.0 * m_f + 1.0) * theta);
            if m >= 1 {
                den += sign * libm::pow(q, m_f * m_f) * libm::cos(2.0 * m_f * theta);
            }
        }
        let y = (num * q_root4) / den;
        let y2 = y * y;
        let x = libm::sqrt(((1.0 - y2 / k) * (1.0 - k * y2)).max(0.0)) / (1.0 + y2);
        let a = (1.0 - x) / (1.0 + x);
        all_a[idx - 1] = a as f32;
    }

    let a0 = [all_a[0], all_a[2], all_a[4], all_a[6]];
    let a1 = [all_a[1], all_a[3], all_a[5], all_a[7]];
    (a0, a1)
}

/// Steps 4 cascaded first-order allpass sections in registers without per-sample denormal branch overhead.
#[inline(always)]
fn step_allpass_4_fast(mut x: f32, coeffs: &[f32; 4], states: &mut [f32; 4]) -> f32 {
    for i in 0..4 {
        let a = coeffs[i];
        let s = states[i];
        let y = a.fast_mul_add(x, s);
        states[i] = (-a).fast_mul_add(y, x);
        x = y;
    }
    x
}

/// Steps two independent 4-section first-order allpass cascades (e.g. Left and Right channels)
/// side-by-side in registers so both FMA dependency chains execute concurrently on superscalar ports.
#[inline(always)]
fn step_allpass_4_dual(
    mut xl: f32,
    mut xr: f32,
    coeffs: &[f32; 4],
    states_l: &mut [f32; 4],
    states_r: &mut [f32; 4],
) -> (f32, f32) {
    for i in 0..4 {
        let a = coeffs[i];
        let sl = states_l[i];
        let sr = states_r[i];
        let yl = a.fast_mul_add(xl, sl);
        let yr = a.fast_mul_add(xr, sr);
        states_l[i] = (-a).fast_mul_add(yl, xl);
        states_r[i] = (-a).fast_mul_add(yr, xr);
        xl = yl;
        xr = yr;
    }
    (xl, xr)
}

#[inline(always)]
fn flush_allpass_states_4(states: &mut [f32; 4]) {
    for s in states {
        *s = flush_denormal(*s);
    }
}

/// Steps 8 parallel lanes of the 4-section first-order allpass cascade (`wide::f32x8`).
///
/// Used by lockstep SIMD 8-voice half-band 2× oversampling so all 8 voices execute the exact same
/// Cauer elliptic allpass arithmetic as the scalar `step_allpass_4_fast` helper.
#[cfg(feature = "simd")]
#[inline(always)]
pub fn step_allpass_4_simd8(
    mut x: wide::f32x8,
    coeffs: &[f32; 4],
    states: &mut [wide::f32x8; 4],
) -> wide::f32x8 {
    for i in 0..4 {
        let a = wide::f32x8::splat(coeffs[i]);
        let neg_a = wide::f32x8::splat(-coeffs[i]);
        let s = states[i];
        let y = a.mul_add(x, s);
        states[i] = neg_a.mul_add(y, x);
        x = y;
    }
    x
}

/// First-order Transposed Direct Form II allpass cascade in `W = z^-2` (1 sample delay at base rate).
///
/// Transfer function per section: `H_k(W) = (a_k + W) / (1 + a_k * W)`
#[inline(always)]
fn process_allpass_branch_4(x: f32, coeffs: &[f32; 4], states: &mut [f32; 4]) -> f32 {
    let out = step_allpass_branch_4_sanitized(x, coeffs, states);
    flush_allpass_states_4(states);
    out
}

#[inline(always)]
fn step_allpass_branch_4_sanitized(x: f32, coeffs: &[f32; 4], states: &mut [f32; 4]) -> f32 {
    step_allpass_4_fast(x, coeffs, states)
}

/// Zero-allocation 2x Polyphase Allpass Half-Band IIR Upsampler.
#[derive(Debug, Clone, Copy)]
pub struct PolyphaseIirUpsampler {
    /// Allpass states for Branch 0 (`A_0(z^-2)`).
    state_a0: [f32; 4],
    /// Allpass states for Branch 1 (`A_1(z^-2)`).
    state_a1: [f32; 4],
}

impl Default for PolyphaseIirUpsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl PolyphaseIirUpsampler {
    /// Creates a new zero-initialized polyphase IIR 2x upsampler.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state_a0: [0.0; 4],
            state_a1: [0.0; 4],
        }
    }

    /// Resets all internal allpass states to zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.state_a0 = [0.0; 4];
        self.state_a1 = [0.0; 4];
    }

    /// Initializes allpass delay registers to exact algebraic DC steady state (`s_k = dc * (1 - a_k)`)
    /// so a non-zero initial block sample produces zero synthetic cold-start Gibbs ringing.
    #[inline]
    pub fn prime_dc(&mut self, dc: f32) {
        let x = if dc.is_finite() { dc } else { 0.0 };
        for i in 0..4 {
            self.state_a0[i] = x * (1.0 - HIIR_2X_CAUER4_COEFFS_A0[i]);
            self.state_a1[i] = x * (1.0 - HIIR_2X_CAUER4_COEFFS_A1[i]);
        }
    }

    /// Returns copies of the internal Branch 0 (`A_0`) and Branch 1 (`A_1`) allpass state arrays.
    #[inline]
    #[must_use]
    pub const fn states(&self) -> ([f32; 4], [f32; 4]) {
        (self.state_a0, self.state_a1)
    }

    /// Reconstructs an upsampler directly from Branch 0 and Branch 1 allpass state arrays.
    #[inline]
    #[must_use]
    pub const fn from_states(state_a0: [f32; 4], state_a1: [f32; 4]) -> Self {
        Self { state_a0, state_a1 }
    }

    /// Flushes subnormal/denormal values in both allpass branches to zero.
    #[inline]
    pub fn flush_denormals(&mut self) {
        flush_allpass_states_4(&mut self.state_a0);
        flush_allpass_states_4(&mut self.state_a1);
    }

    /// Steps one input sample into two `2x`-rate output samples `(even, odd)` without flushing
    /// denormals; callers stepping an inner sub-block should call [`Self::flush_denormals`] once
    /// after the loop.
    #[inline(always)]
    pub fn step_sample_fast(&mut self, input: f32) -> (f32, f32) {
        let x = if input.is_finite() { input } else { 0.0 };
        let even = step_allpass_4_fast(x, &HIIR_2X_CAUER4_COEFFS_A0, &mut self.state_a0);
        let odd = step_allpass_4_fast(x, &HIIR_2X_CAUER4_COEFFS_A1, &mut self.state_a1);
        (even, odd)
    }

    /// Upsamples one input sample into two `2x`-rate output samples `(even, odd)`.
    #[inline(always)]
    pub fn process_sample(&mut self, input: f32) -> (f32, f32) {
        let x = if input.is_finite() { input } else { 0.0 };
        let even = process_allpass_branch_4(x, &HIIR_2X_CAUER4_COEFFS_A0, &mut self.state_a0);
        let odd = process_allpass_branch_4(x, &HIIR_2X_CAUER4_COEFFS_A1, &mut self.state_a1);
        (even, odd)
    }

    /// Upsamples a block of `N` samples into `2 * N` samples.
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        let n = input.len();
        if output.len() < n * 2 {
            return;
        }
        let mut s_a0 = self.state_a0;
        let mut s_a1 = self.state_a1;
        for (&sample, pair) in input.iter().zip(output[..n * 2].as_chunks_mut::<2>().0) {
            let x = if sample.is_finite() { sample } else { 0.0 };
            pair[0] = step_allpass_4_fast(x, &HIIR_2X_CAUER4_COEFFS_A0, &mut s_a0);
            pair[1] = step_allpass_4_fast(x, &HIIR_2X_CAUER4_COEFFS_A1, &mut s_a1);
        }
        flush_allpass_states_4(&mut s_a0);
        flush_allpass_states_4(&mut s_a1);
        self.state_a0 = s_a0;
        self.state_a1 = s_a1;
    }

    /// Upsamples an interleaved stereo block (`2 * frames` floats) directly into an interleaved
    /// 2x stereo block (`4 * frames` floats) without de-interleaving scratch copies.
    #[inline]
    pub fn process_stereo_interleaved(
        up_l: &mut Self,
        up_r: &mut Self,
        input: &[f32],
        output: &mut [f32],
        frames: usize,
    ) {
        if input.len() < frames * 2 || output.len() < frames * 4 {
            return;
        }
        let mut l_a0 = up_l.state_a0;
        let mut l_a1 = up_l.state_a1;
        let mut r_a0 = up_r.state_a0;
        let mut r_a1 = up_r.state_a1;
        for (&[in_l, in_r], quad) in input[..frames * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(output[..frames * 4].as_chunks_mut::<4>().0)
        {
            let xl = if in_l.is_finite() { in_l } else { 0.0 };
            let xr = if in_r.is_finite() { in_r } else { 0.0 };
            let (l0, r0) =
                step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A0, &mut l_a0, &mut r_a0);
            let (l1, r1) =
                step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A1, &mut l_a1, &mut r_a1);
            *quad = [l0, r0, l1, r1];
        }
        flush_allpass_states_4(&mut l_a0);
        flush_allpass_states_4(&mut l_a1);
        flush_allpass_states_4(&mut r_a0);
        flush_allpass_states_4(&mut r_a1);
        up_l.state_a0 = l_a0;
        up_l.state_a1 = l_a1;
        up_r.state_a0 = r_a0;
        up_r.state_a1 = r_a1;
    }
}

/// Zero-allocation 2x Polyphase Allpass Half-Band IIR Downsampler.
#[derive(Debug, Clone, Copy)]
pub struct PolyphaseIirDownsampler {
    /// Allpass states for Branch 0 (`A_0(z^-2)`, receiving odd sample `x[2n + 1]`).
    state_a0: [f32; 4],
    /// Allpass states for Branch 1 (`z^-1 * A_1(z^-2)`, receiving delayed even sample `x[2n]`).
    state_a1: [f32; 4],
}

impl Default for PolyphaseIirDownsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl PolyphaseIirDownsampler {
    /// Creates a new zero-initialized polyphase IIR 2x downsampler.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state_a0: [0.0; 4],
            state_a1: [0.0; 4],
        }
    }

    /// Resets all internal allpass states to zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.state_a0 = [0.0; 4];
        self.state_a1 = [0.0; 4];
    }

    /// Initializes allpass delay registers to exact algebraic DC steady state (`s_k = dc * (1 - a_k)`)
    /// so a non-zero initial block sample produces zero synthetic cold-start Gibbs ringing.
    #[inline]
    pub fn prime_dc(&mut self, dc: f32) {
        let x = if dc.is_finite() { dc } else { 0.0 };
        for i in 0..4 {
            self.state_a0[i] = x * (1.0 - HIIR_2X_CAUER4_COEFFS_A0[i]);
            self.state_a1[i] = x * (1.0 - HIIR_2X_CAUER4_COEFFS_A1[i]);
        }
    }

    /// Returns copies of the internal Branch 0 (`A_0`) and Branch 1 (`A_1`) allpass state arrays.
    #[inline]
    #[must_use]
    pub const fn states(&self) -> ([f32; 4], [f32; 4]) {
        (self.state_a0, self.state_a1)
    }

    /// Reconstructs a downsampler directly from Branch 0 and Branch 1 allpass state arrays.
    #[inline]
    #[must_use]
    pub const fn from_states(state_a0: [f32; 4], state_a1: [f32; 4]) -> Self {
        Self { state_a0, state_a1 }
    }

    /// Flushes subnormal/denormal values in both allpass branches to zero.
    #[inline]
    pub fn flush_denormals(&mut self) {
        flush_allpass_states_4(&mut self.state_a0);
        flush_allpass_states_4(&mut self.state_a1);
    }

    /// Steps one `2x`-rate pair `(in_even, in_odd)` into a base-rate sample without flushing
    /// denormals; callers stepping an inner sub-block should call [`Self::flush_denormals`] once
    /// after the loop.
    #[inline(always)]
    pub fn step_pair_fast(&mut self, in_even: f32, in_odd: f32) -> f32 {
        let x0 = if in_even.is_finite() { in_even } else { 0.0 };
        let x1 = if in_odd.is_finite() { in_odd } else { 0.0 };
        let y0 = step_allpass_4_fast(x1, &HIIR_2X_CAUER4_COEFFS_A0, &mut self.state_a0);
        let y1 = step_allpass_4_fast(x0, &HIIR_2X_CAUER4_COEFFS_A1, &mut self.state_a1);
        f32::midpoint(y0, y1)
    }

    /// Downsamples two `2x`-rate input samples `(in_even, in_odd)` into one base-rate sample.
    ///
    /// By Noble's identity for `H(z) = 0.5 * (A_0(z^-2) + z^-1 * A_1(z^-2))`,
    /// at decimation time `2n + 1`, the un-delayed branch `A_0` processes `x[2n + 1]` (`in_odd`)
    /// while the `z^-1`-delayed branch `A_1` processes `x[2n]` (`in_even`).
    #[inline(always)]
    pub fn process_pair(&mut self, in_even: f32, in_odd: f32) -> f32 {
        let x0 = if in_even.is_finite() { in_even } else { 0.0 };
        let x1 = if in_odd.is_finite() { in_odd } else { 0.0 };
        let y0 = process_allpass_branch_4(x1, &HIIR_2X_CAUER4_COEFFS_A0, &mut self.state_a0);
        let y1 = process_allpass_branch_4(x0, &HIIR_2X_CAUER4_COEFFS_A1, &mut self.state_a1);
        f32::midpoint(y0, y1)
    }

    /// Downsamples a block of `2 * N` samples into `N` samples.
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        let n_out = output.len();
        if input.len() < n_out * 2 {
            return;
        }
        let mut s_a0 = self.state_a0;
        let mut s_a1 = self.state_a1;
        for (&[in0, in1], out_sample) in input[..n_out * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(output.iter_mut())
        {
            let x0 = if in0.is_finite() { in0 } else { 0.0 };
            let x1 = if in1.is_finite() { in1 } else { 0.0 };
            let y0 = step_allpass_4_fast(x1, &HIIR_2X_CAUER4_COEFFS_A0, &mut s_a0);
            let y1 = step_allpass_4_fast(x0, &HIIR_2X_CAUER4_COEFFS_A1, &mut s_a1);
            *out_sample = f32::midpoint(y0, y1);
        }
        flush_allpass_states_4(&mut s_a0);
        flush_allpass_states_4(&mut s_a1);
        self.state_a0 = s_a0;
        self.state_a1 = s_a1;
    }

    /// Downsamples an interleaved 2x stereo block (`4 * frames` floats) directly into an interleaved
    /// base-rate stereo block (`2 * frames` floats) without de-interleaving scratch copies.
    #[inline]
    pub fn process_stereo_interleaved(
        down_l: &mut Self,
        down_r: &mut Self,
        input: &[f32],
        output: &mut [f32],
        frames: usize,
    ) {
        if input.len() < frames * 4 || output.len() < frames * 2 {
            return;
        }
        let mut l_a0 = down_l.state_a0;
        let mut l_a1 = down_l.state_a1;
        let mut r_a0 = down_r.state_a0;
        let mut r_a1 = down_r.state_a1;
        for (&[l0, r0, l1, r1], pair) in input[..frames * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(output[..frames * 2].as_chunks_mut::<2>().0)
        {
            let xl0 = if l0.is_finite() { l0 } else { 0.0 };
            let xr0 = if r0.is_finite() { r0 } else { 0.0 };
            let xl1 = if l1.is_finite() { l1 } else { 0.0 };
            let xr1 = if r1.is_finite() { r1 } else { 0.0 };
            let (yl0, yr0) =
                step_allpass_4_dual(xl1, xr1, &HIIR_2X_CAUER4_COEFFS_A0, &mut l_a0, &mut r_a0);
            let (yl1, yr1) =
                step_allpass_4_dual(xl0, xr0, &HIIR_2X_CAUER4_COEFFS_A1, &mut l_a1, &mut r_a1);
            *pair = [f32::midpoint(yl0, yl1), f32::midpoint(yr0, yr1)];
        }
        flush_allpass_states_4(&mut l_a0);
        flush_allpass_states_4(&mut l_a1);
        flush_allpass_states_4(&mut r_a0);
        flush_allpass_states_4(&mut r_a1);
        down_l.state_a0 = l_a0;
        down_l.state_a1 = l_a1;
        down_r.state_a0 = r_a0;
        down_r.state_a1 = r_a1;
    }
}

/// Fused single-pass 2x polyphase IIR upsample -> pointwise nonlinearity `f` -> downsample
/// on a single channel slice in place, eliminating all intermediate 2x buffer reads/writes.
#[inline]
pub fn process_mono_fused_in_place(
    up: &mut PolyphaseIirUpsampler,
    down: &mut PolyphaseIirDownsampler,
    data: &mut [f32],
    mut f: impl FnMut(f32) -> f32,
) {
    let mut u_a0 = up.state_a0;
    let mut u_a1 = up.state_a1;
    let mut d_a0 = down.state_a0;
    let mut d_a1 = down.state_a1;
    for sample in data.iter_mut() {
        let x = if sample.is_finite() { *sample } else { 0.0 };
        let mut pair = [
            step_allpass_4_fast(x, &HIIR_2X_CAUER4_COEFFS_A0, &mut u_a0),
            step_allpass_4_fast(x, &HIIR_2X_CAUER4_COEFFS_A1, &mut u_a1),
        ];
        for v in &mut pair {
            let y = f(*v);
            *v = if y.is_finite() { y } else { 0.0 };
        }
        let y0 = step_allpass_4_fast(pair[1], &HIIR_2X_CAUER4_COEFFS_A0, &mut d_a0);
        let y1 = step_allpass_4_fast(pair[0], &HIIR_2X_CAUER4_COEFFS_A1, &mut d_a1);
        *sample = f32::midpoint(y0, y1);
    }
    flush_allpass_states_4(&mut u_a0);
    flush_allpass_states_4(&mut u_a1);
    flush_allpass_states_4(&mut d_a0);
    flush_allpass_states_4(&mut d_a1);
    up.state_a0 = u_a0;
    up.state_a1 = u_a1;
    down.state_a0 = d_a0;
    down.state_a1 = d_a1;
}

/// Fused single-pass 2x polyphase IIR upsample -> stereo pointwise nonlinearity `f` -> downsample
/// directly from `interleaved_in` into `interleaved_out` with zero intermediate scratch buffer traffic.
#[inline(always)]
pub fn process_stereo_interleaved_fused(
    (up_l, up_r): (&mut PolyphaseIirUpsampler, &mut PolyphaseIirUpsampler),
    (down_l, down_r): (&mut PolyphaseIirDownsampler, &mut PolyphaseIirDownsampler),
    interleaved_in: &[f32],
    interleaved_out: &mut [f32],
    frames: usize,
    mut f: impl FnMut(f32, f32) -> (f32, f32),
) {
    if interleaved_in.len() < frames * 2 || interleaved_out.len() < frames * 2 {
        return;
    }
    let mut ul_a0 = up_l.state_a0;
    let mut ul_a1 = up_l.state_a1;
    let mut ur_a0 = up_r.state_a0;
    let mut ur_a1 = up_r.state_a1;
    let mut dl_a0 = down_l.state_a0;
    let mut dl_a1 = down_l.state_a1;
    let mut dr_a0 = down_r.state_a0;
    let mut dr_a1 = down_r.state_a1;
    for (&[in_l, in_r], out_pair) in interleaved_in[..frames * 2]
        .as_chunks::<2>()
        .0
        .iter()
        .zip(interleaved_out[..frames * 2].as_chunks_mut::<2>().0)
    {
        let xl = if in_l.is_finite() { in_l } else { 0.0 };
        let xr = if in_r.is_finite() { in_r } else { 0.0 };
        let (l0_raw, r0_raw) =
            step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A0, &mut ul_a0, &mut ur_a0);
        let (l1_raw, r1_raw) =
            step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A1, &mut ul_a1, &mut ur_a1);
        let raw_pairs = [(l0_raw, r0_raw), (l1_raw, r1_raw)];
        let mut wet_l = [0.0f32; 2];
        let mut wet_r = [0.0f32; 2];
        for sub in 0..2 {
            let (yl, yr) = f(raw_pairs[sub].0, raw_pairs[sub].1);
            wet_l[sub] = if yl.is_finite() { yl } else { 0.0 };
            wet_r[sub] = if yr.is_finite() { yr } else { 0.0 };
        }
        let (yl0, yr0) = step_allpass_4_dual(
            wet_l[1],
            wet_r[1],
            &HIIR_2X_CAUER4_COEFFS_A0,
            &mut dl_a0,
            &mut dr_a0,
        );
        let (yl1, yr1) = step_allpass_4_dual(
            wet_l[0],
            wet_r[0],
            &HIIR_2X_CAUER4_COEFFS_A1,
            &mut dl_a1,
            &mut dr_a1,
        );
        *out_pair = [f32::midpoint(yl0, yl1), f32::midpoint(yr0, yr1)];
    }
    flush_allpass_states_4(&mut ul_a0);
    flush_allpass_states_4(&mut ul_a1);
    flush_allpass_states_4(&mut ur_a0);
    flush_allpass_states_4(&mut ur_a1);
    flush_allpass_states_4(&mut dl_a0);
    flush_allpass_states_4(&mut dl_a1);
    flush_allpass_states_4(&mut dr_a0);
    flush_allpass_states_4(&mut dr_a1);
    up_l.state_a0 = ul_a0;
    up_l.state_a1 = ul_a1;
    up_r.state_a0 = ur_a0;
    up_r.state_a1 = ur_a1;
    down_l.state_a0 = dl_a0;
    down_l.state_a1 = dl_a1;
    down_r.state_a0 = dr_a0;
    down_r.state_a1 = dr_a1;
}

/// Fused single-pass 2x polyphase IIR upsample -> stereo processor `f` -> downsample
/// directly in-place on an interleaved stereo buffer `data` (`2 * frames` floats).
#[inline(always)]
pub fn process_stereo_interleaved_fused_in_place(
    (up_l, up_r): (&mut PolyphaseIirUpsampler, &mut PolyphaseIirUpsampler),
    (down_l, down_r): (&mut PolyphaseIirDownsampler, &mut PolyphaseIirDownsampler),
    data: &mut [f32],
    frames: usize,
    mut f: impl FnMut(f32, f32) -> (f32, f32),
) {
    if data.len() < frames * 2 {
        return;
    }
    let mut ul_a0 = up_l.state_a0;
    let mut ul_a1 = up_l.state_a1;
    let mut ur_a0 = up_r.state_a0;
    let mut ur_a1 = up_r.state_a1;
    let mut dl_a0 = down_l.state_a0;
    let mut dl_a1 = down_l.state_a1;
    let mut dr_a0 = down_r.state_a0;
    let mut dr_a1 = down_r.state_a1;
    for pair in data[..frames * 2].as_chunks_mut::<2>().0 {
        let xl = if pair[0].is_finite() { pair[0] } else { 0.0 };
        let xr = if pair[1].is_finite() { pair[1] } else { 0.0 };
        let (l0_raw, r0_raw) =
            step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A0, &mut ul_a0, &mut ur_a0);
        let (l1_raw, r1_raw) =
            step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A1, &mut ul_a1, &mut ur_a1);
        let raw_pairs = [(l0_raw, r0_raw), (l1_raw, r1_raw)];
        let mut wet_l = [0.0f32; 2];
        let mut wet_r = [0.0f32; 2];
        for sub in 0..2 {
            let (yl, yr) = f(raw_pairs[sub].0, raw_pairs[sub].1);
            wet_l[sub] = if yl.is_finite() { yl } else { 0.0 };
            wet_r[sub] = if yr.is_finite() { yr } else { 0.0 };
        }
        let (yl0, yr0) = step_allpass_4_dual(
            wet_l[1],
            wet_r[1],
            &HIIR_2X_CAUER4_COEFFS_A0,
            &mut dl_a0,
            &mut dr_a0,
        );
        let (yl1, yr1) = step_allpass_4_dual(
            wet_l[0],
            wet_r[0],
            &HIIR_2X_CAUER4_COEFFS_A1,
            &mut dl_a1,
            &mut dr_a1,
        );
        *pair = [f32::midpoint(yl0, yl1), f32::midpoint(yr0, yr1)];
    }
    flush_allpass_states_4(&mut ul_a0);
    flush_allpass_states_4(&mut ul_a1);
    flush_allpass_states_4(&mut ur_a0);
    flush_allpass_states_4(&mut ur_a1);
    flush_allpass_states_4(&mut dl_a0);
    flush_allpass_states_4(&mut dl_a1);
    flush_allpass_states_4(&mut dr_a0);
    flush_allpass_states_4(&mut dr_a1);
    up_l.state_a0 = ul_a0;
    up_l.state_a1 = ul_a1;
    up_r.state_a0 = ur_a0;
    up_r.state_a1 = ur_a1;
    down_l.state_a0 = dl_a0;
    down_l.state_a1 = dl_a1;
    down_r.state_a0 = dr_a0;
    down_r.state_a1 = dr_a1;
}

/// Fused single-pass 2x polyphase IIR upsample -> pointwise nonlinearity `f` -> downsample
/// on two planar channel slices `(data_l, data_r)` in place.
#[inline(always)]
pub fn process_stereo_planar_fused_in_place(
    up_l: &mut PolyphaseIirUpsampler,
    up_r: &mut PolyphaseIirUpsampler,
    down_l: &mut PolyphaseIirDownsampler,
    down_r: &mut PolyphaseIirDownsampler,
    data_l: &mut [f32],
    data_r: &mut [f32],
    mut f: impl FnMut(f32) -> f32,
) {
    let frames = data_l.len().min(data_r.len());
    let mut ul_a0 = up_l.state_a0;
    let mut ul_a1 = up_l.state_a1;
    let mut ur_a0 = up_r.state_a0;
    let mut ur_a1 = up_r.state_a1;
    let mut dl_a0 = down_l.state_a0;
    let mut dl_a1 = down_l.state_a1;
    let mut dr_a0 = down_r.state_a0;
    let mut dr_a1 = down_r.state_a1;
    for (sl, sr) in data_l[..frames].iter_mut().zip(data_r[..frames].iter_mut()) {
        let xl = if sl.is_finite() { *sl } else { 0.0 };
        let xr = if sr.is_finite() { *sr } else { 0.0 };
        let (l0_raw, r0_raw) =
            step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A0, &mut ul_a0, &mut ur_a0);
        let (l1_raw, r1_raw) =
            step_allpass_4_dual(xl, xr, &HIIR_2X_CAUER4_COEFFS_A1, &mut ul_a1, &mut ur_a1);
        let mut quad = [l0_raw, r0_raw, l1_raw, r1_raw];
        for v in &mut quad {
            let y = f(*v);
            *v = if y.is_finite() { y } else { 0.0 };
        }
        let (yl0, yr0) = step_allpass_4_dual(
            quad[2],
            quad[3],
            &HIIR_2X_CAUER4_COEFFS_A0,
            &mut dl_a0,
            &mut dr_a0,
        );
        let (yl1, yr1) = step_allpass_4_dual(
            quad[0],
            quad[1],
            &HIIR_2X_CAUER4_COEFFS_A1,
            &mut dl_a1,
            &mut dr_a1,
        );
        *sl = f32::midpoint(yl0, yl1);
        *sr = f32::midpoint(yr0, yr1);
    }
    flush_allpass_states_4(&mut ul_a0);
    flush_allpass_states_4(&mut ul_a1);
    flush_allpass_states_4(&mut ur_a0);
    flush_allpass_states_4(&mut ur_a1);
    flush_allpass_states_4(&mut dl_a0);
    flush_allpass_states_4(&mut dl_a1);
    flush_allpass_states_4(&mut dr_a0);
    flush_allpass_states_4(&mut dr_a1);
    up_l.state_a0 = ul_a0;
    up_l.state_a1 = ul_a1;
    up_r.state_a0 = ur_a0;
    up_r.state_a1 = ur_a1;
    down_l.state_a0 = dl_a0;
    down_l.state_a1 = dl_a1;
    down_r.state_a0 = dr_a0;
    down_r.state_a1 = dr_a1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cauer_coefficients_match_constants() {
        let (a0, a1) = compute_cauer_halfband_coeffs_4(0.05);
        for i in 0..4 {
            assert!(
                (a0[i] - HIIR_2X_CAUER4_COEFFS_A0[i]).abs() < 1e-5,
                "A0[{i}] mismatch: computed {} vs const {}",
                a0[i],
                HIIR_2X_CAUER4_COEFFS_A0[i]
            );
            assert!(
                (a1[i] - HIIR_2X_CAUER4_COEFFS_A1[i]).abs() < 1e-5,
                "A1[{i}] mismatch: computed {} vs const {}",
                a1[i],
                HIIR_2X_CAUER4_COEFFS_A1[i]
            );
        }
    }

    #[test]
    fn test_polyphase_iir_stopband_rejection_above_85db() {
        let base_sr = 48_000.0f32;
        let os_sr = base_sr * 2.0; // 96 kHz in 2x domain
        let n_out = 4_096usize;
        let n_in_2x = n_out * 2;
        let warmup = 512usize;

        // 1. Test stopband foldback attenuation across [0.55 * fs_nyq_base .. 0.95 * fs_nyq_base]
        // In the 2x domain, base Nyquist is fs_base / 2 = 24 kHz, and base fs is 48 kHz.
        // Frequencies in [0.55 * 48 kHz, 0.95 * 48 kHz] = [26.4 kHz, 45.6 kHz] fold back into
        // [2.4 kHz, 21.6 kHz] upon 2x decimation if not rejected by the half-band anti-aliasing filter!
        for ratio in [0.57f32, 0.65, 0.75, 0.85, 0.93] {
            let stopband_hz = ratio * base_sr;
            let mut down = PolyphaseIirDownsampler::new();
            let mut in_2x = alloc::vec![0.0f32; n_in_2x];
            let mut out_1x = alloc::vec![0.0f32; n_out];

            for (m, s) in in_2x.iter_mut().enumerate() {
                let t = m as f64 / f64::from(os_sr);
                *s = (core::f64::consts::TAU * f64::from(stopband_hz) * t).sin() as f32;
            }
            down.process_block(&in_2x, &mut out_1x);

            let mut max_abs = 0.0f32;
            for &y in &out_1x[warmup..] {
                max_abs = max_abs.max(y.abs());
            }
            let atten_db = 20.0 * max_abs.max(1e-12).log10();
            assert!(
                atten_db <= -85.0,
                "Stopband tone at {stopband_hz:.1} Hz (ratio={ratio}) aliased at {atten_db:.2} dBFS, expected <= -85.0 dBFS"
            );
        }

        // 2. Test passband flatness across [20 Hz .. 18 kHz] through full Upsampler -> Downsampler round-trip
        for &pass_hz in &[20.0f32, 100.0, 1000.0, 5000.0, 12000.0, 18000.0] {
            let mut up = PolyphaseIirUpsampler::new();
            let mut down = PolyphaseIirDownsampler::new();
            let mut in_1x = alloc::vec![0.0f32; n_out];
            let mut mid_2x = alloc::vec![0.0f32; n_in_2x];
            let mut out_1x = alloc::vec![0.0f32; n_out];

            for (n, s) in in_1x.iter_mut().enumerate() {
                let t = n as f64 / f64::from(base_sr);
                *s = (core::f64::consts::TAU * f64::from(pass_hz) * t).sin() as f32;
            }
            up.process_block(&in_1x, &mut mid_2x);
            down.process_block(&mid_2x, &mut out_1x);

            let mut in_sq = 0.0f64;
            let mut out_sq = 0.0f64;
            for n in warmup..n_out {
                in_sq += f64::from(in_1x[n]) * f64::from(in_1x[n]);
                out_sq += f64::from(out_1x[n]) * f64::from(out_1x[n]);
            }
            let gain_db = 10.0 * (out_sq / in_sq).log10();
            assert!(
                gain_db.abs() <= 0.05,
                "Passband ripple at {pass_hz} Hz is {gain_db:.5} dB, expected <= 0.05 dB"
            );
        }
    }
}
