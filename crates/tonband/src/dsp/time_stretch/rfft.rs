//! Zero-allocation split-real radix-2 FFT (`no_std + alloc`) built on [`FftImpl`].
//!
//! Computes an exact `N`-point real-to-complex DFT (`0..=N/2`) and complex-to-real IDFT using a
//! single `N/2`-point complex FFT, cutting transform compute and buffer size in half relative to
//! a full complex-to-complex FFT on real audio frames.

use alloc::{vec, vec::Vec};
use core::{f32::consts::TAU, marker::PhantomData};

use num_complex::Complex;

use crate::dsp::microfft_wrapper::{Fft128, Fft256, Fft512, Fft1024, Fft2048, Fft4096, FftImpl};

/// Type-level descriptor for an `N`-point real FFT backed by an `N/2`-point complex FFT.
pub trait RealFftSpec: Copy + 'static {
    /// Underlying `N/2`-point complex FFT implementation.
    type Half: FftImpl;
    /// Full real transform length `N = 2 * Half::SIZE`.
    const SIZE: usize = Self::Half::SIZE * 2;
    /// Nyquist bin index `N / 2 = Half::SIZE`.
    const HALF: usize = Self::Half::SIZE;
}

/// 256-point real FFT backed by [`Fft128`].
#[derive(Debug, Clone, Copy)]
pub struct RealFft256;
impl RealFftSpec for RealFft256 {
    type Half = Fft128;
}

/// 512-point real FFT backed by [`Fft256`].
#[derive(Debug, Clone, Copy)]
pub struct RealFft512;
impl RealFftSpec for RealFft512 {
    type Half = Fft256;
}

/// 1024-point real FFT backed by [`Fft512`].
#[derive(Debug, Clone, Copy)]
pub struct RealFft1024;
impl RealFftSpec for RealFft1024 {
    type Half = Fft512;
}

/// 2048-point real FFT backed by [`Fft1024`].
#[derive(Debug, Clone, Copy)]
pub struct RealFft2048;
impl RealFftSpec for RealFft2048 {
    type Half = Fft1024;
}

/// 4096-point real FFT backed by [`Fft2048`].
#[derive(Debug, Clone, Copy)]
pub struct RealFft4096;
impl RealFftSpec for RealFft4096 {
    type Half = Fft2048;
}

/// 8192-point real FFT backed by [`Fft4096`].
#[derive(Debug, Clone, Copy)]
pub struct RealFft8192;
impl RealFftSpec for RealFft8192 {
    type Half = Fft4096;
}

/// Reusable precomputed split-real FFT plan with zero per-frame allocations.
#[derive(Debug, Clone)]
pub struct RealFftPlan<S: RealFftSpec> {
    twiddles: Vec<Complex<f32>>,
    packed: Vec<Complex<f32>>,
    _spec: PhantomData<S>,
}

impl<S: RealFftSpec> Default for RealFftPlan<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: RealFftSpec> RealFftPlan<S> {
    /// Builds a reusable plan with precomputed `W_N^k = exp(-j * 2π * k / N)` twiddle factors.
    #[must_use]
    pub fn new() -> Self {
        let half = S::HALF;
        let n_f = S::SIZE as f32;
        let mut twiddles = Vec::with_capacity(half);
        for k in 0..half {
            let angle = TAU * (k as f32) / n_f;
            twiddles.push(Complex::new(libm::cosf(angle), -libm::sinf(angle)));
        }
        Self {
            twiddles,
            packed: vec![Complex::new(0.0, 0.0); half],
            _spec: PhantomData,
        }
    }

    /// Computes the unnormalized forward real DFT of `input[..N]` into `spectrum[..=N/2]`.
    ///
    /// Matches the exact bin values of a full `N`-point complex DFT on zero-imaginary input.
    pub fn forward(&mut self, input: &[f32], spectrum: &mut [Complex<f32>]) {
        let half = S::HALF;
        if input.len() < S::SIZE || spectrum.len() <= half {
            return;
        }
        for (k, slot) in self.packed.iter_mut().enumerate() {
            let base = k * 2;
            *slot = Complex::new(input[base], input[base + 1]);
        }
        S::Half::forward(&mut self.packed);

        let z0 = self.packed[0];
        spectrum[0] = Complex::new(z0.re + z0.im, 0.0);
        spectrum[half] = Complex::new(z0.re - z0.im, 0.0);

        for (k, slot) in spectrum.iter_mut().enumerate().take(half).skip(1) {
            let zk = self.packed[k];
            let zmk = self.packed[half - k].conj();
            let even = Complex::new(f32::midpoint(zk.re, zmk.re), f32::midpoint(zk.im, zmk.im));
            let odd_j = Complex::new(0.5 * (zk.re - zmk.re), 0.5 * (zk.im - zmk.im));
            // X_odd[k] = -j * odd_j = (odd_j.im, -odd_j.re)
            let odd = Complex::new(odd_j.im, -odd_j.re);
            *slot = even + self.twiddles[k] * odd;
        }
    }

    /// Computes the `1/N`-normalized inverse real DFT of `spectrum[..=N/2]` into `output[..N]`.
    pub fn inverse(&mut self, spectrum: &[Complex<f32>], output: &mut [f32]) {
        let half = S::HALF;
        if spectrum.len() <= half || output.len() < S::SIZE {
            return;
        }
        let x0 = spectrum[0].re;
        let xh = spectrum[half].re;
        self.packed[0] = Complex::new(f32::midpoint(x0, xh), 0.5 * (x0 - xh));

        for k in 1..half {
            let xk = spectrum[k];
            let xmk = spectrum[half - k].conj();
            let even = Complex::new(f32::midpoint(xk.re, xmk.re), f32::midpoint(xk.im, xmk.im));
            let w_odd = Complex::new(0.5 * (xk.re - xmk.re), 0.5 * (xk.im - xmk.im));
            let odd = w_odd * self.twiddles[k].conj();
            // z[k] = even + j * odd = (even.re - odd.im, even.im + odd.re)
            self.packed[k] = Complex::new(even.re - odd.im, even.im + odd.re);
        }

        S::Half::inverse(&mut self.packed);
        for (k, c) in self.packed.iter().enumerate() {
            let base = k * 2;
            output[base] = c.re;
            output[base + 1] = c.im;
        }
    }
}
