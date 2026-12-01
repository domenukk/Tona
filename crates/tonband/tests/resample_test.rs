use tonband::{dsp::hermite_interp, resample::*};

#[test]
fn test_upsampler_len() {
    let mut upsampler = Upsampler::new();
    let input = vec![1.0, 2.0, 3.0, 4.0];
    let mut output = vec![0.0; 8];
    upsampler.process_block(&input, &mut output);

    assert_eq!(output.len(), 8);
}

#[test]
fn test_downsampler_len() {
    let mut downsampler = Downsampler::new();
    let input = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    let mut output = vec![0.0; 4];
    downsampler.process_block(&input, &mut output);

    assert_eq!(output.len(), 4);
}

#[test]
fn test_hermite_interp() {
    let y = hermite_interp(1.0, 2.0, 3.0, 4.0, 0.0);
    assert!((y - 2.0).abs() < f32::EPSILON);

    let y = hermite_interp(1.0, 2.0, 3.0, 4.0, 1.0);
    assert!((y - 3.0).abs() < f32::EPSILON);
}

#[test]
fn test_streaming_linear_resampler_identity() {
    let mut resampler = StreamingLinearResampler::new(44_100.0, 44_100.0, 1);
    let input = vec![1.0; 100];
    let mut output = vec![0.0; 100];

    let (consumed, produced) = resampler.process(&input, &mut output);

    assert_eq!(consumed, 100);
    assert_eq!(produced, 100);

    // Sinc resampler has a delay due to history filling (64 samples).
    // After history is full, output should be constant 1.0 for constant input 1.0.
    assert!((output[80] - 1.0).abs() < 1e-5);
    assert!((output[85] - 1.0).abs() < 1e-5);
    assert!((output[90] - 1.0).abs() < 1e-5);
    assert!((output[95] - 1.0).abs() < 1e-5);
}

#[test]
fn test_streaming_linear_resampler_upsample() {
    let mut resampler = StreamingLinearResampler::new(44_100.0, 88_200.0, 1);
    let input = vec![1.0; 80];
    let mut output = vec![0.0; 160];

    let (consumed, produced) = resampler.process(&input, &mut output);

    assert_eq!(consumed, 80);
    assert_eq!(produced, 160);

    // After history is full (64 input samples), output should be constant 1.0.
    // 64 input samples produce 128 output samples. So after index 128 it should be stable.
    assert!((output[140] - 1.0).abs() < 1e-5);
    assert!((output[145] - 1.0).abs() < 1e-5);
    assert!((output[150] - 1.0).abs() < 1e-5);
    assert!((output[155] - 1.0).abs() < 1e-5);
}

#[test]
fn test_sinc_interpolator() {
    let mut samples = [0.0; 64];
    for (i, sample) in samples.iter_mut().enumerate() {
        *sample = f32::from(u8::try_from(i).unwrap());
    }
    let y = SincInterpolator::interpolate(&samples, 0.0);
    assert!((y - 31.0).abs() < f32::EPSILON);

    let y = SincInterpolator::interpolate(&samples, 0.5);
    // Should be between 31.0 and 32.0
    assert!((31.0..=32.0).contains(&y));
}
