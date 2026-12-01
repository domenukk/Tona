//! 32-Tap / 17-Tap Symmetric Linear-Phase Half-Band FIR Oversampler (`OversampleMode::LinearPhaseFir`).
//!
//! Guarantees zero phase dispersion across $0\text{ Hz}..\text{Nyquist}$ and exact integer
//! Plugin Delay Compensation (PDC) group delay at the base $1\times$ sample rate:
//! - `2x` (1 stage): `8` samples
//! - `4x` (2 stages): `12` samples ($8 + 4$)
//! - `8x` (3 stages): `14` samples ($8 + 4 + 2$)

use crate::fast_math::FastMathExt;

/// Circular history buffer length (power of two).
const FIR_HISTORY_LEN: usize = 32;
/// Bitmask for circular history indexing (`31`).
const FIR_HISTORY_MASK: usize = FIR_HISTORY_LEN - 1;

/// Kaiser-windowed (`beta = 5.2`) symmetric half-band FIR odd-tap coefficients `[c_1, c_2, c_3, c_4]`.
///
/// Normalized such that `c_1 + c_2 + c_3 + c_4 = 0.25` (exact `0.0 dB` DC and passband unity gain).
pub const FIR_HALFBAND_ODD_TAPS: [f32; 4] =
    [0.305_966_88, -0.077_619_02, 0.025_965_32, -0.004_313_18];

/// Doubled odd-tap coefficients `[2 * c_1, 2 * c_2, 2 * c_3, 2 * c_4]` for the 2x upsampler odd polyphase branch.
pub const FIR_UPSAMPLE_ODD_TAPS: [f32; 4] = [
    2.0 * FIR_HALFBAND_ODD_TAPS[0],
    2.0 * FIR_HALFBAND_ODD_TAPS[1],
    2.0 * FIR_HALFBAND_ODD_TAPS[2],
    2.0 * FIR_HALFBAND_ODD_TAPS[3],
];

/// Exact 2x Linear-Phase Half-Band FIR Upsampler (group delay = 8 samples in the `2x` domain).
#[derive(Debug, Clone, Copy)]
pub struct LinearPhaseFirUpsampler {
    /// Circular history buffer of base-rate input samples `x[n]`.
    history: [f32; FIR_HISTORY_LEN],
    /// Next write index into `history`.
    write_idx: usize,
}

impl Default for LinearPhaseFirUpsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl LinearPhaseFirUpsampler {
    /// Creates a new zero-initialized linear-phase FIR 2x upsampler.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            history: [0.0; FIR_HISTORY_LEN],
            write_idx: 0,
        }
    }

    /// Resets the internal history buffer to silence.
    #[inline]
    pub const fn reset(&mut self) {
        self.history = [0.0; FIR_HISTORY_LEN];
        self.write_idx = 0;
    }

    /// Primes the FIR delay history to a constant DC level `dc` for step-free block-0 start.
    #[inline]
    pub const fn prime_dc(&mut self, dc: f32) {
        let x = if dc.is_finite() { dc } else { 0.0 };
        self.history = [x; FIR_HISTORY_LEN];
        self.write_idx = 0;
    }

    /// Upsamples one base-rate sample `x[n]` into two `2x`-rate samples `(even, odd)`.
    ///
    /// - `even` (`y[2n] = x[n - 4]`) has delay `8` samples in the `2x` domain.
    /// - `odd` (`y[2n + 1] = sum_{m=1}^4 2 * c_m * (x[n - 4 + m] + x[n - 3 - m])`) also has delay `8` samples in the `2x` domain.
    #[inline(always)]
    pub fn process_sample(&mut self, input: f32) -> (f32, f32) {
        let x = if input.is_finite() { input } else { 0.0 };
        let w = self.write_idx & FIR_HISTORY_MASK;
        self.history[w] = x;
        self.write_idx = w.wrapping_add(1) & FIR_HISTORY_MASK;

        let x0 = x;
        let x1 = self.history[w.wrapping_sub(1) & FIR_HISTORY_MASK];
        let x2 = self.history[w.wrapping_sub(2) & FIR_HISTORY_MASK];
        let x3 = self.history[w.wrapping_sub(3) & FIR_HISTORY_MASK];
        let x4 = self.history[w.wrapping_sub(4) & FIR_HISTORY_MASK];
        let x5 = self.history[w.wrapping_sub(5) & FIR_HISTORY_MASK];
        let x6 = self.history[w.wrapping_sub(6) & FIR_HISTORY_MASK];
        let x7 = self.history[w.wrapping_sub(7) & FIR_HISTORY_MASK];

        let even = x4;
        let odd = FIR_UPSAMPLE_ODD_TAPS[0].fast_mul_add(
            x3 + x4,
            FIR_UPSAMPLE_ODD_TAPS[1].fast_mul_add(
                x2 + x5,
                FIR_UPSAMPLE_ODD_TAPS[2]
                    .fast_mul_add(x1 + x6, FIR_UPSAMPLE_ODD_TAPS[3] * (x0 + x7)),
            ),
        );
        (even, odd)
    }

    /// Upsamples a block of `N` samples into `2 * N` samples.
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        let n = input.len();
        if output.len() < n * 2 {
            return;
        }
        for (i, &sample) in input.iter().enumerate() {
            let (even, odd) = self.process_sample(sample);
            output[2 * i] = even;
            output[2 * i + 1] = odd;
        }
    }
}

/// Exact 2x Linear-Phase Half-Band FIR Downsampler (group delay = 8 samples in the $2\times$ domain).
///
/// Combined with [`LinearPhaseFirUpsampler`], total round-trip delay is $8 + 8 = 16$ samples
/// in the $2\times$ domain = **exact 8 samples** at the base $1\times$ rate.
#[derive(Debug, Clone, Copy)]
pub struct LinearPhaseFirDownsampler {
    /// Circular history buffer of $2\times$-rate samples $v[m]$.
    history: [f32; FIR_HISTORY_LEN],
    /// Next write index into `history`.
    write_idx: usize,
}

impl Default for LinearPhaseFirDownsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl LinearPhaseFirDownsampler {
    /// Creates a new zero-initialized linear-phase FIR 2x downsampler.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            history: [0.0; FIR_HISTORY_LEN],
            write_idx: 0,
        }
    }

    /// Resets the internal history buffer to silence.
    #[inline]
    pub const fn reset(&mut self) {
        self.history = [0.0; FIR_HISTORY_LEN];
        self.write_idx = 0;
    }

    /// Primes the FIR delay history to a constant DC level `dc` for step-free block-0 start.
    #[inline]
    pub const fn prime_dc(&mut self, dc: f32) {
        let x = if dc.is_finite() { dc } else { 0.0 };
        self.history = [x; FIR_HISTORY_LEN];
        self.write_idx = 0;
    }

    /// Filters and decimates two 2x-rate samples `(in_even, in_odd)` = `(v[2n], v[2n + 1])`
    /// into one base-rate sample `y[n] = sum_{k=0..=16} h[k] * v[2n - k]`.
    #[inline(always)]
    pub fn process_pair(&mut self, in_even: f32, in_odd: f32) -> f32 {
        let v_even = if in_even.is_finite() { in_even } else { 0.0 };
        let v_odd = if in_odd.is_finite() { in_odd } else { 0.0 };

        // Write v[2n] at index w0, and v[2n+1] at index w1 = w0 + 1
        let w0 = self.write_idx & FIR_HISTORY_MASK;
        self.history[w0] = v_even;
        let w1 = w0.wrapping_add(1) & FIR_HISTORY_MASK;
        self.history[w1] = v_odd;
        self.write_idx = w1.wrapping_add(1) & FIR_HISTORY_MASK;

        // Evaluate (h * v)[2n] centered at w0 - 8 (which is v[2n - 8]):
        let center = self.history[w0.wrapping_sub(8) & FIR_HISTORY_MASK];
        let p1 = self.history[w0.wrapping_sub(7) & FIR_HISTORY_MASK]
            + self.history[w0.wrapping_sub(9) & FIR_HISTORY_MASK];
        let p3 = self.history[w0.wrapping_sub(5) & FIR_HISTORY_MASK]
            + self.history[w0.wrapping_sub(11) & FIR_HISTORY_MASK];
        let p5 = self.history[w0.wrapping_sub(3) & FIR_HISTORY_MASK]
            + self.history[w0.wrapping_sub(13) & FIR_HISTORY_MASK];
        let p7 = self.history[w0.wrapping_sub(1) & FIR_HISTORY_MASK]
            + self.history[w0.wrapping_sub(15) & FIR_HISTORY_MASK];

        0.5f32.fast_mul_add(
            center,
            FIR_HALFBAND_ODD_TAPS[0].fast_mul_add(
                p1,
                FIR_HALFBAND_ODD_TAPS[1].fast_mul_add(
                    p3,
                    FIR_HALFBAND_ODD_TAPS[2].fast_mul_add(p5, FIR_HALFBAND_ODD_TAPS[3] * p7),
                ),
            ),
        )
    }

    /// Downsamples a block of `2 * N` samples into `N` samples.
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        let n_out = output.len();
        if input.len() < n_out * 2 {
            return;
        }
        for (i, out_sample) in output.iter_mut().enumerate() {
            *out_sample = self.process_pair(input[2 * i], input[2 * i + 1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_linear_phase_fir_exact_group_delay_2x_4x_8x() {
        let n = 64usize;
        let mut impulse = [0.0f32; 64];
        impulse[0] = 1.0;

        // 2x: expected peak at exact sample 8
        let mut up1 = LinearPhaseFirUpsampler::new();
        let mut down1 = LinearPhaseFirDownsampler::new();
        let mut buf_2x = [0.0f32; 128];
        let mut out_2x = [0.0f32; 64];
        up1.process_block(&impulse, &mut buf_2x);
        down1.process_block(&buf_2x, &mut out_2x);
        let peak_2x = out_2x
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        assert_eq!(peak_2x, 8, "2x LinearPhaseFir peak must be at sample 8");

        // 4x: expected peak at exact sample 12
        let mut up1 = LinearPhaseFirUpsampler::new();
        let mut up2 = LinearPhaseFirUpsampler::new();
        let mut down2 = LinearPhaseFirDownsampler::new();
        let mut down1 = LinearPhaseFirDownsampler::new();
        let mut s1 = [0.0f32; 128];
        let mut s2 = [0.0f32; 256];
        let mut d1 = [0.0f32; 128];
        let mut out_4x = [0.0f32; 64];
        up1.process_block(&impulse, &mut s1);
        up2.process_block(&s1, &mut s2);
        down2.process_block(&s2, &mut d1);
        down1.process_block(&d1, &mut out_4x);
        let peak_4x = out_4x
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        assert_eq!(peak_4x, 12, "4x LinearPhaseFir peak must be at sample 12");

        // Verify symmetry around peak_4x = 12 (linear phase)
        for k in 1..=10 {
            assert!(
                (out_4x[12 - k] - out_4x[12 + k]).abs() < 1e-6,
                "Impulse response at 4x must be symmetric around n=12: left={} right={}",
                out_4x[12 - k],
                out_4x[12 + k]
            );
        }

        // 8x: expected peak at exact sample 14
        let mut u1 = LinearPhaseFirUpsampler::new();
        let mut u2 = LinearPhaseFirUpsampler::new();
        let mut u3 = LinearPhaseFirUpsampler::new();
        let mut dw3 = LinearPhaseFirDownsampler::new();
        let mut dw2 = LinearPhaseFirDownsampler::new();
        let mut dw1 = LinearPhaseFirDownsampler::new();
        let mut b2 = [0.0f32; 128];
        let mut b4 = [0.0f32; 256];
        let mut b8 = [0.0f32; 512];
        let mut r4 = [0.0f32; 256];
        let mut r2 = [0.0f32; 128];
        let mut out_8x = [0.0f32; 64];
        u1.process_block(&impulse[..n], &mut b2);
        u2.process_block(&b2, &mut b4);
        u3.process_block(&b4, &mut b8);
        dw3.process_block(&b8, &mut r4);
        dw2.process_block(&r4, &mut r2);
        dw1.process_block(&r2, &mut out_8x);
        let peak_8x = out_8x
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        assert_eq!(peak_8x, 14, "8x LinearPhaseFir peak must be at sample 14");
    }
}
