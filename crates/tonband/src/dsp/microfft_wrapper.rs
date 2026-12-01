pub use num_complex::Complex;

pub trait FftImpl {
    const SIZE: usize;
    fn forward(buffer: &mut [Complex<f32>]);
    fn inverse(buffer: &mut [Complex<f32>]);
}

macro_rules! define_fft_impls {
    ($($size:expr, $name:ident, $mod_name:ident, $fft_func:ident, $fft_wrap:ident, $ifft_wrap:ident);* $(;)?) => {
        $(
            mod $mod_name {
                use super::*;
                use microfft::complex::$fft_func;

                pub fn $fft_wrap(buffer: &mut [Complex<f32>]) {
                    match buffer.try_into() {
                        Ok(arr) => {
                            let result = $fft_func(arr);
                            debug_assert_eq!(result.len(), $size);
                        }
                        Err(err) => {
                            crate::logging::error!(
                                "FFT buffer size mismatch: expected {}, got {} ({err})",
                                $size,
                                buffer.len()
                            );
                        }
                    }
                }

                pub fn $ifft_wrap(buffer: &mut [Complex<f32>]) {
                    for c in buffer.iter_mut() {
                        *c = c.conj();
                    }
                    match buffer.try_into() {
                        Ok(arr) => {
                            let result = $fft_func(arr);
                            debug_assert_eq!(result.len(), $size);
                            let scale = 1.0 / $size as f32;
                            for c in buffer.iter_mut() {
                                *c = c.conj() * scale;
                            }
                        }
                        Err(err) => {
                            crate::logging::error!(
                                "IFFT buffer size mismatch: expected {}, got {} ({err})",
                                $size,
                                buffer.len()
                            );
                        }
                    }
                }
            }

            #[derive(Debug, Clone, Copy)]
            pub struct $name;

            impl FftImpl for $name {
                const SIZE: usize = $size;
                fn forward(buffer: &mut [Complex<f32>]) {
                    $mod_name::$fft_wrap(buffer);
                }
                fn inverse(buffer: &mut [Complex<f32>]) {
                    $mod_name::$ifft_wrap(buffer);
                }
            }
        )*
    };
}

define_fft_impls! {
    4, Fft4, mod_fft4, cfft_4, wrap_fft_4, wrap_ifft_4;
    8, Fft8, mod_fft8, cfft_8, wrap_fft_8, wrap_ifft_8;
    16, Fft16, mod_fft16, cfft_16, wrap_fft_16, wrap_ifft_16;
    32, Fft32, mod_fft32, cfft_32, wrap_fft_32, wrap_ifft_32;
    64, Fft64, mod_fft64, cfft_64, wrap_fft_64, wrap_ifft_64;
    128, Fft128, mod_fft128, cfft_128, wrap_fft_128, wrap_ifft_128;
    256, Fft256, mod_fft256, cfft_256, wrap_fft_256, wrap_ifft_256;
    512, Fft512, mod_fft512, cfft_512, wrap_fft_512, wrap_ifft_512;
    1024, Fft1024, mod_fft1024, cfft_1024, wrap_fft_1024, wrap_ifft_1024;
    2048, Fft2048, mod_fft2048, cfft_2048, wrap_fft_2048, wrap_ifft_2048;
    4096, Fft4096, mod_fft4096, cfft_4096, wrap_fft_4096, wrap_ifft_4096;
    8192, Fft8192, mod_fft8192, cfft_8192, wrap_fft_8192, wrap_ifft_8192;
}

/// Computes a Hann-windowed 512-point FFT magnitude spectrum from `samples` and smooths it into `spectrum_buffer`.
pub fn compute_real_spectrum(samples: &[f32], spectrum_buffer: &mut [f32]) {
    const FFT_SIZE: usize = 512;
    const HALF_FFT: usize = FFT_SIZE / 2;

    let spec_len = spectrum_buffer.len();
    if spec_len == 0 || samples.is_empty() {
        return;
    }

    let mut fft_buf = [Complex::new(0.0_f32, 0.0_f32); FFT_SIZE];
    let n = samples.len().min(FFT_SIZE);
    let denom = (n.saturating_sub(1)).max(1) as f32;
    for (i, &s) in samples.iter().take(n).enumerate() {
        let w =
            0.5 * (1.0 - crate::fast_math::fast_cos(core::f32::consts::TAU * (i as f32) / denom));
        fft_buf[i] = Complex::new(s * w, 0.0);
    }

    Fft512::forward(&mut fft_buf);

    let norm = 2.0 / (n as f32);
    let bins_per_slot = (HALF_FFT / spec_len).max(1);
    for (i, slot) in spectrum_buffer.iter_mut().enumerate() {
        let start_bin = (i * HALF_FFT) / spec_len;
        let end_bin = ((start_bin + bins_per_slot).min(HALF_FFT)).max(start_bin + 1);
        let mut mag_sum = 0.0_f32;
        for c in &fft_buf[start_bin..end_bin.min(HALF_FFT)] {
            mag_sum += libm::sqrtf(c.re * c.re + c.im * c.im) * norm;
        }
        let val = mag_sum / ((end_bin - start_bin).max(1) as f32);
        *slot = *slot * 0.75 + val * 0.25;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn test_fft_forward_inverse_roundtrip_16() {
        let mut buf: Vec<Complex<f32>> =
            (0..16).map(|i| Complex::new(i as f32 * 0.1, 0.0)).collect();
        let original: Vec<Complex<f32>> = buf.clone();

        Fft16::forward(&mut buf);
        Fft16::inverse(&mut buf);

        for (i, (got, expected)) in buf.iter().zip(original.iter()).enumerate() {
            assert!(
                (got.re - expected.re).abs() < 0.01,
                "Roundtrip mismatch at {i}: got {}, expected {}",
                got.re,
                expected.re
            );
        }
    }

    #[test]
    fn test_fft_dc_input_concentrates_energy_in_bin_zero() {
        // A constant (DC) signal should have all energy in bin 0
        let mut buf = vec![Complex::new(1.0, 0.0); 16];
        Fft16::forward(&mut buf);

        // Bin 0 should have magnitude = 16 (sum of all inputs)
        let dc_mag = buf[0].norm();
        assert!(
            (dc_mag - 16.0).abs() < 0.1,
            "DC bin should have magnitude ~16, got {dc_mag}"
        );

        // All other bins should be near zero
        for (i, c) in buf.iter().enumerate().skip(1) {
            assert!(
                c.norm() < 0.1,
                "Non-DC bin {i} should be near zero, got {}",
                c.norm()
            );
        }
    }

    #[test]
    fn test_fft_zero_input_produces_zero_output() {
        let mut buf = vec![Complex::new(0.0, 0.0); 32];
        Fft32::forward(&mut buf);

        for (i, c) in buf.iter().enumerate() {
            assert!(
                c.norm() < f32::EPSILON,
                "Zero input should produce zero FFT output at bin {i}, got {}",
                c.norm()
            );
        }
    }

    #[test]
    fn test_fft_forward_modifies_data() {
        let mut buf: Vec<Complex<f32>> = (0..8)
            .map(|i| Complex::new((i as f32 * 0.5).sin(), 0.0))
            .collect();
        let original: Vec<Complex<f32>> = buf.clone();

        Fft8::forward(&mut buf);

        let any_changed = buf
            .iter()
            .zip(original.iter())
            .any(|(a, b)| (a.re - b.re).abs() > 0.001 || (a.im - b.im).abs() > 0.001);
        assert!(any_changed, "FFT forward should modify the data");
    }

    #[test]
    fn test_fft_size_constants() {
        assert_eq!(Fft4::SIZE, 4);
        assert_eq!(Fft8::SIZE, 8);
        assert_eq!(Fft16::SIZE, 16);
        assert_eq!(Fft32::SIZE, 32);
        assert_eq!(Fft64::SIZE, 64);
        assert_eq!(Fft128::SIZE, 128);
        assert_eq!(Fft256::SIZE, 256);
        assert_eq!(Fft512::SIZE, 512);
        assert_eq!(Fft1024::SIZE, 1024);
        assert_eq!(Fft2048::SIZE, 2048);
        assert_eq!(Fft4096::SIZE, 4096);
        assert_eq!(Fft8192::SIZE, 8192);
    }
}
