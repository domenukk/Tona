//! Unit tests for windowed-sinc FIR filter design and convolution.

use super::*;

#[test]
fn test_fir_design_lowpass() {
    let sr = 44100.0;
    let cutoff = 1000.0;
    let taps = 511;
    let kernel = design_lowpass_fir(cutoff, sr, taps);

    assert_eq!(kernel.len(), taps);

    // Sum should be 1.0 (DC gain)
    let sum: f32 = kernel.iter().sum();
    assert!((sum - 1.0).abs() < 1e-5);

    // Symmetry (linear phase property)
    for i in 0..taps / 2 {
        assert!((kernel[i] - kernel[taps - 1 - i]).abs() < 1e-6);
    }
}

#[test]
fn test_fir_design_highpass() {
    let sr = 44100.0;
    let cutoff = 1000.0;
    let taps = 511;
    let kernel = design_highpass_fir(cutoff, sr, taps);

    assert_eq!(kernel.len(), taps);

    // Sum should be close to 0 (DC rejection)
    let sum: f32 = kernel.iter().sum();
    assert!(sum.abs() < 1e-3);

    // Symmetry
    for i in 0..taps / 2 {
        assert!((kernel[i] - kernel[taps - 1 - i]).abs() < 1e-6);
    }
}

#[test]
fn test_fir_filter_identity_sum() {
    // Lowpass + Highpass should equal a delay line
    let sr = 44100.0;
    let cutoff = 1000.0;
    let taps = 127; // Smaller for faster test
    let lp_kernel = design_lowpass_fir(cutoff, sr, taps);
    let hp_kernel = design_highpass_fir(cutoff, sr, taps);

    let mut lp_fir = FirFilter::new(lp_kernel, 64);
    let mut hp_fir = FirFilter::new(hp_kernel, 64);

    let delay = (taps - 1) / 2;
    let mut history = vec![0.0; delay];

    for i in 0..1000 {
        let input = (i as f32 * 0.1).sin();
        history.push(input);
        let delayed = history.remove(0);

        let lp_out = lp_fir.process_sample(input);
        let hp_out = hp_fir.process_sample(input);

        let summed = lp_out + hp_out;

        // Should match delayed input
        if i > delay {
            assert!(
                (summed - delayed).abs() < 1e-5,
                "Mismatch at {i}: summed={summed}, delayed={delayed}"
            );
        }
    }
}

#[test]
#[cfg(feature = "time-stretch")]
fn test_fir_fft_matches_direct() {
    let sr = 44100.0;
    let cutoff = 1000.0;
    let taps = 255; // Enough to trigger FFT
    let kernel = design_lowpass_fir(cutoff, sr, taps);

    let mut fir_fft = FirFilter::new(kernel.clone(), 64);
    let mut fir_direct = FirFilter::new(kernel, 64);
    // Force direct convolution for fir_direct even if taps > 128
    fir_direct.use_fft = false;

    let input = vec![1.0; 64];
    let mut output_fft = vec![0.0; 64];
    let mut output_direct = vec![0.0; 64];

    // Run a few blocks to fill history
    for _ in 0..10 {
        fir_fft.process_block(&input, &mut output_fft);
        fir_direct.process_block(&input, &mut output_direct);

        for i in 0..64 {
            assert!(
                (output_fft[i] - output_direct[i]).abs() < 0.02,
                "Mismatch at index {}: fft={}, direct={}",
                i,
                output_fft[i],
                output_direct[i]
            );
        }
    }
}
#[test]
#[cfg(feature = "time-stretch")]
fn test_fir_fft_large_block() {
    let sr = 44100.0;
    let cutoff = 1000.0;
    let taps = 255;
    let kernel = design_lowpass_fir(cutoff, sr, taps);

    let block_size = 4096;
    let mut fir_fft = FirFilter::new(kernel.clone(), block_size);
    let mut fir_direct = FirFilter::new(kernel, block_size);
    fir_direct.use_fft = false;

    let input = vec![1.0; block_size];
    let mut output_fft = vec![0.0; block_size];
    let mut output_direct = vec![0.0; block_size];

    for _ in 0..3 {
        fir_fft.process_block(&input, &mut output_fft);
        fir_direct.process_block(&input, &mut output_direct);

        for i in 0..block_size {
            assert!(
                (output_fft[i] - output_direct[i]).abs() < 0.02,
                "Mismatch at index {}: fft={}, direct={}",
                i,
                output_fft[i],
                output_direct[i]
            );
        }
    }
}

/// A non-finite or non-positive sample rate must fall back to the safe
/// minimum, producing the same (finite) kernel as `sample_rate == 1.0`.
#[test]
fn test_design_lowpass_invalid_sample_rate_falls_back() {
    let taps = 31;
    let cutoff = 0.25;
    let reference = design_lowpass_fir(cutoff, 1.0, taps);

    for bad_sr in [0.0, -44100.0, f32::NAN, f32::INFINITY] {
        let kernel = design_lowpass_fir(cutoff, bad_sr, taps);
        assert_eq!(kernel.len(), taps);
        assert!(
            kernel.iter().all(|k| k.is_finite()),
            "kernel must be finite for sample_rate={bad_sr}"
        );
        for (a, b) in kernel.iter().zip(reference.iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "invalid sample_rate={bad_sr} should match the MIN_SAMPLE_RATE fallback"
            );
        }
    }
}

/// The highpass designer shares the same sample-rate guard.
#[test]
fn test_design_highpass_invalid_sample_rate_falls_back() {
    let taps = 31;
    let cutoff = 0.25;
    let reference = design_highpass_fir(cutoff, 1.0, taps);

    for bad_sr in [0.0, -1.0, f32::NAN] {
        let kernel = design_highpass_fir(cutoff, bad_sr, taps);
        assert_eq!(kernel.len(), taps);
        assert!(kernel.iter().all(|k| k.is_finite()));
        for (a, b) in kernel.iter().zip(reference.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }
}

/// A single-tap kernel simply scales the input every sample; this also
/// exercises the `write_idx % n` wraparound with `n == 1`.
#[test]
fn test_process_sample_single_tap_scales_input() {
    let mut fir = FirFilter::new(vec![2.0], 1);
    assert_eq!(fir.process_sample(1.0), 2.0);
    assert_eq!(fir.process_sample(-0.5), -1.0);
    assert_eq!(fir.process_sample(0.0), 0.0);
}

/// A delayed-delta kernel `[0, 0, 1]` reproduces the input delayed by two
/// samples, driving the circular buffer through the wraparound index branch
/// (`write_idx + n - i`).
#[test]
fn test_process_sample_delayed_delta_wraparound() {
    let mut fir = FirFilter::new(vec![0.0, 0.0, 1.0], 4);
    // Feed a unit impulse followed by zeros; kernel[2] taps the sample from
    // two steps earlier, so the impulse should reappear at output index 2.
    let inputs = [1.0, 0.0, 0.0, 0.0, 0.0];
    let mut outputs = [0.0; 5];
    for (i, &x) in inputs.iter().enumerate() {
        outputs[i] = fir.process_sample(x);
    }
    assert_eq!(outputs[0], 0.0);
    assert_eq!(outputs[1], 0.0);
    assert_eq!(outputs[2], 1.0, "impulse should be delayed by two samples");
    assert_eq!(outputs[3], 0.0);
    assert_eq!(outputs[4], 0.0);
}

/// `process_block` (scalar path) must match sample-by-sample processing.
#[test]
fn test_process_block_matches_process_sample() {
    let kernel = design_lowpass_fir(0.2, 1.0, 15);
    let mut fir_block = FirFilter::new(kernel.clone(), 8);
    let mut fir_sample = FirFilter::new(kernel, 8);

    let input: Vec<f32> = (0..40).map(|i| (i as f32 * 0.3).sin()).collect();
    let mut block_out = vec![0.0; input.len()];
    fir_block.process_block(&input, &mut block_out);

    for (i, &x) in input.iter().enumerate() {
        let expected = fir_sample.process_sample(x);
        assert!(
            (block_out[i] - expected).abs() < 1e-6,
            "block/sample mismatch at {i}: block={}, sample={expected}",
            block_out[i]
        );
    }
}

#[test]
fn test_fir_variable_block_sizes_no_discontinuity() {
    let kernel = design_lowpass_fir(1000.0, 44100.0, 255);
    let mut fir_init_1 = FirFilter::new(kernel.clone(), 1);
    let mut fir_init_64 = FirFilter::new(kernel.clone(), 64);
    let mut fir_ref = FirFilter::new(kernel, 1);

    let block_sizes = [1usize, 64, 256, 1, 64, 17, 1, 64, 1, 128];
    let total: usize = block_sizes.iter().sum();
    let input: Vec<f32> = (0..total).map(|i| (i as f32 * 0.17).sin()).collect();

    let mut cursor = 0;
    for &bs in &block_sizes {
        let slice = &input[cursor..cursor + bs];
        let mut out1 = vec![0.0; bs];
        let mut out64 = vec![0.0; bs];
        fir_init_1.process_block(slice, &mut out1);
        fir_init_64.process_block(slice, &mut out64);
        for j in 0..bs {
            let expected = fir_ref.process_sample(slice[j]);
            assert!(
                (out1[j] - expected).abs() < 1e-4,
                "init_1 mismatch at sample {}: got {}, expected {}",
                cursor + j,
                out1[j],
                expected
            );
            assert!(
                (out64[j] - expected).abs() < 0.02,
                "init_64 mismatch at sample {}: got {}, expected {}",
                cursor + j,
                out64[j],
                expected
            );
        }
        cursor += bs;
    }
}

#[test]
fn test_fir_filter_oversized_kernel_truncates_safely() {
    let oversized = vec![0.01; 10_000];
    let mut fir = FirFilter::new(oversized, 64);
    assert_eq!(fir.kernel.len(), 8192);
    let input = vec![1.0; 64];
    let mut output = vec![0.0; 64];
    fir.process_block(&input, &mut output);
    assert!(output.iter().all(|s| s.is_finite()));
}

#[test]
fn test_design_fir_single_or_zero_taps_does_not_divide_by_zero() {
    assert_eq!(design_lowpass_fir(1000.0, 48000.0, 0).len(), 0);
    assert_eq!(design_highpass_fir(1000.0, 48000.0, 0).len(), 0);
    let lp_1 = design_lowpass_fir(1000.0, 48000.0, 1);
    let hp_1 = design_highpass_fir(1000.0, 48000.0, 1);
    assert_eq!(lp_1, vec![1.0]);
    assert_eq!(hp_1, vec![1.0]);
}
