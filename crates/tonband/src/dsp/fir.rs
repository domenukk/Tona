use alloc::{vec, vec::Vec};

/// Minimum valid sample rate for FIR filter design (Hz).
const MIN_SAMPLE_RATE: f32 = 1.0;
#[cfg(feature = "time-stretch")]
use num_complex::Complex;

#[cfg(feature = "time-stretch")]
use crate::dsp::microfft_wrapper::{
    Fft128, Fft256, Fft512, Fft1024, Fft2048, Fft4096, Fft8192, FftImpl,
};

#[cfg(feature = "time-stretch")]
const FFT_SIZE_128: usize = 128;
#[cfg(feature = "time-stretch")]
const FFT_SIZE_256: usize = 256;
#[cfg(feature = "time-stretch")]
const FFT_SIZE_512: usize = 512;
#[cfg(feature = "time-stretch")]
const FFT_SIZE_1024: usize = 1024;
#[cfg(feature = "time-stretch")]
const FFT_SIZE_2048: usize = 2048;
#[cfg(feature = "time-stretch")]
const FFT_SIZE_4096: usize = 4096;
const FFT_SIZE_8192: usize = 8192;

#[cfg(feature = "time-stretch")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FftDirection {
    Forward,
    Inverse,
}

#[cfg(feature = "time-stretch")]
fn perform_fft(
    size: usize,
    buffer: &mut [Complex<f32>],
    direction: FftDirection,
) -> Result<(), &'static str> {
    match size {
        FFT_SIZE_128 => {
            if direction == FftDirection::Forward {
                Fft128::forward(buffer);
            } else {
                Fft128::inverse(buffer);
            }
            Ok(())
        }
        FFT_SIZE_256 => {
            if direction == FftDirection::Forward {
                Fft256::forward(buffer);
            } else {
                Fft256::inverse(buffer);
            }
            Ok(())
        }
        FFT_SIZE_512 => {
            if direction == FftDirection::Forward {
                Fft512::forward(buffer);
            } else {
                Fft512::inverse(buffer);
            }
            Ok(())
        }
        FFT_SIZE_1024 => {
            if direction == FftDirection::Forward {
                Fft1024::forward(buffer);
            } else {
                Fft1024::inverse(buffer);
            }
            Ok(())
        }
        FFT_SIZE_2048 => {
            if direction == FftDirection::Forward {
                Fft2048::forward(buffer);
            } else {
                Fft2048::inverse(buffer);
            }
            Ok(())
        }
        FFT_SIZE_4096 => {
            if direction == FftDirection::Forward {
                Fft4096::forward(buffer);
            } else {
                Fft4096::inverse(buffer);
            }
            Ok(())
        }
        FFT_SIZE_8192 => {
            if direction == FftDirection::Forward {
                Fft8192::forward(buffer);
            } else {
                Fft8192::inverse(buffer);
            }
            Ok(())
        }
        _ => Err("Unsupported FFT size"),
    }
}

/// FIR Filter implementation supporting both direct convolution and FFT-based fast convolution.
#[derive(Debug, Clone)]
pub struct FirFilter {
    kernel: Vec<f32>,
    history: Vec<f32>,
    write_idx: usize,
    #[cfg(feature = "time-stretch")]
    use_fft: bool,
    #[cfg(feature = "time-stretch")]
    fft_size: usize,
    // For FFT convolution (Overlap-Add)
    #[cfg(feature = "time-stretch")]
    kernel_fft: Vec<Complex<f32>>,
    #[cfg(feature = "time-stretch")]
    overlap_buffer: Vec<f32>,
    #[cfg(feature = "time-stretch")]
    fft_buffer: Vec<Complex<f32>>,
    #[cfg(feature = "time-stretch")]
    block_size: usize,
}

impl FirFilter {
    #[must_use]
    pub fn new(mut kernel: Vec<f32>, block_size: usize) -> Self {
        if kernel.len() > FFT_SIZE_8192 {
            kernel.truncate(FFT_SIZE_8192);
        }
        let n = kernel.len();
        let history = vec![0.0; n];
        // `block_size` only participates in FFT convolution setup, which is
        // gated behind the `time-stretch` feature.
        #[cfg(not(feature = "time-stretch"))]
        core::hint::black_box(block_size);

        // Decide whether to use FFT based on kernel size and minimum block size.
        #[cfg(feature = "time-stretch")]
        let mut use_fft = n > 128 && block_size >= 64 && n + block_size <= FFT_SIZE_8192;

        #[cfg(feature = "time-stretch")]
        let mut fft_size = 0;
        #[cfg(feature = "time-stretch")]
        let mut kernel_fft = Vec::new();
        #[cfg(feature = "time-stretch")]
        let overlap_buffer = if use_fft {
            // FFT size N must be >= kernel_size M + block_size L - 1.
            fft_size = 1;
            while fft_size < n + block_size {
                fft_size *= 2;
            }
            // Cap at 8192 for microfft
            fft_size = fft_size.clamp(FFT_SIZE_128, FFT_SIZE_8192);

            // Pre-calculate kernel FFT
            kernel_fft = vec![Complex::new(0.0, 0.0); fft_size];
            for (i, &val) in kernel.iter().take(fft_size).enumerate() {
                kernel_fft[i] = Complex::new(val, 0.0);
            }

            // We'll need to call the right FftImpl based on fft_size. This is handled in process_block_fft.
            if perform_fft(fft_size, &mut kernel_fft, FftDirection::Forward).is_err() {
                crate::logging::error!(
                    "FIR: FFT kernel init failed for size {fft_size}, falling back to direct convolution"
                );
                use_fft = false;
            }

            vec![0.0; fft_size]
        } else {
            Vec::new()
        };

        #[cfg(feature = "time-stretch")]
        let fft_buffer = if use_fft {
            vec![Complex::new(0.0, 0.0); fft_size]
        } else {
            Vec::new()
        };

        Self {
            kernel,
            history,
            write_idx: 0,
            #[cfg(feature = "time-stretch")]
            use_fft,
            #[cfg(feature = "time-stretch")]
            fft_size,
            #[cfg(feature = "time-stretch")]
            kernel_fft,
            #[cfg(feature = "time-stretch")]
            overlap_buffer,
            #[cfg(feature = "time-stretch")]
            fft_buffer,
            #[cfg(feature = "time-stretch")]
            block_size,
        }
    }

    /// Process a single sample using direct convolution.
    /// Note: FFT convolution is not efficient for single samples due to buffering requirements.
    #[inline]
    pub fn process_sample(&mut self, input: f32) -> f32 {
        let n = self.kernel.len();
        if n == 0 {
            return 0.0;
        }

        self.history[self.write_idx] = input;

        let w = self.write_idx;
        let mut output = 0.0;

        let k_first = &self.kernel[..=w];
        let h_first = &self.history[..=w];
        for (k, h) in k_first.iter().zip(h_first.iter().rev()) {
            output += k * h;
        }

        let k_second = &self.kernel[w + 1..];
        let h_second = &self.history[w + 1..];
        for (k, h) in k_second.iter().zip(h_second.iter().rev()) {
            output += k * h;
        }

        let next_idx = w + 1;
        self.write_idx = if next_idx >= n { 0 } else { next_idx };
        output
    }

    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        #[cfg(feature = "time-stretch")]
        if self.use_fft {
            if input.len() == self.block_size {
                self.process_block_fft(input, output);
                return;
            }
            self.use_fft = false;
        }
        for (i, &s) in input.iter().enumerate() {
            output[i] = self.process_sample(s);
        }
    }

    #[cfg(feature = "time-stretch")]
    fn process_block_fft(&mut self, input: &[f32], output: &mut [f32]) {
        let l = input.len();
        let n = self.fft_size;

        // 1. Prepare FFT buffer
        let (active, padding) = self.fft_buffer.split_at_mut(l);
        for (dst, &src) in active.iter_mut().zip(input) {
            *dst = Complex::new(src, 0.0);
        }
        for dst in padding {
            *dst = Complex::new(0.0, 0.0);
        }

        // 2. Forward FFT
        if perform_fft(n, &mut self.fft_buffer, FftDirection::Forward).is_err() {
            return;
        }

        // 3. Point-wise multiplication
        for i in 0..n {
            self.fft_buffer[i] *= self.kernel_fft[i];
        }

        // 4. Inverse FFT
        if perform_fft(n, &mut self.fft_buffer, FftDirection::Inverse).is_err() {
            return;
        }

        // 5. Overlap-Add
        for (i, val_complex) in self.fft_buffer.iter().enumerate().take(n) {
            let val = val_complex.re;
            if i < l {
                output[i] = val + self.overlap_buffer[i];
            } else {
                self.overlap_buffer[i - l] = val + self.overlap_buffer[i];
            }
        }
        // Zero out the rest of overlap buffer
        for over_val in self.overlap_buffer.iter_mut().take(n).skip(n - l) {
            *over_val = 0.0;
        }

        // Update history for direct convolution fallback
        for &s in input {
            self.history[self.write_idx] = s;
            self.write_idx = (self.write_idx + 1) % self.kernel.len();
        }
    }
}

/// Design a windowed-sinc lowpass FIR filter.
#[must_use]
pub fn design_lowpass_fir(cutoff_hz: f32, sample_rate: f32, num_taps: usize) -> Vec<f32> {
    if num_taps == 0 {
        return Vec::new();
    }
    if num_taps == 1 {
        return vec![1.0];
    }
    let sample_rate = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        MIN_SAMPLE_RATE
    };
    let mut kernel = vec![0.0; num_taps];
    let m = (num_taps - 1) as f32 / 2.0;
    let fc = cutoff_hz / sample_rate;

    for (i, k) in kernel.iter_mut().enumerate().take(num_taps) {
        let n = i as f32 - m;
        if n.abs() < 1e-6 {
            *k = 2.0 * fc;
        } else {
            let x = 2.0 * core::f32::consts::PI * fc * n;
            *k = crate::fast_math::fast_sin(x) / (core::f32::consts::PI * n);
        }

        // Hamming window (better side-lobe rejection than Blackman for some cases, but let's use Blackman) Blackman window
        let window = 0.42
            - 0.5
                * crate::fast_math::fast_cos(
                    2.0 * core::f32::consts::PI * i as f32 / (num_taps - 1) as f32,
                )
            + 0.08
                * crate::fast_math::fast_cos(
                    4.0 * core::f32::consts::PI * i as f32 / (num_taps - 1) as f32,
                );
        *k *= window;
    }

    // Normalize to unity gain at DC
    let sum: f32 = kernel.iter().sum();
    if sum.abs() > 1e-9 {
        for x in &mut kernel {
            *x /= sum;
        }
    }

    kernel
}

/// Design a windowed-sinc highpass FIR filter by spectral inversion.
#[must_use]
pub fn design_highpass_fir(cutoff_hz: f32, sample_rate: f32, num_taps: usize) -> Vec<f32> {
    if num_taps <= 1 {
        return vec![1.0; num_taps];
    }
    let sample_rate = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        MIN_SAMPLE_RATE
    };
    let mut kernel = design_lowpass_fir(cutoff_hz, sample_rate, num_taps);

    // Spectral inversion: h_hp[n] = delta[n-m] - h_lp[n]
    let m = num_taps / 2;
    for k in kernel.iter_mut().take(num_taps) {
        *k = -*k;
    }
    kernel[m] += 1.0;

    kernel
}
#[cfg(test)]
mod tests;
