use tonarack::audio::resample::{Downsampler, Oversampler2x, Upsampler};

#[test]
fn test_upsampler_unity_gain() {
    let mut up = Upsampler::new();
    let input = vec![1.0; 256];
    let mut output = vec![0.0; 512];

    up.process_block(&input, &mut output);

    // Check DC gain preservation (skip filter ring-up transient; tolerance 1e-3 matches Cauer equiripple)
    for (i, &val) in output.iter().enumerate().skip(200) {
        assert!(
            (val - 1.0).abs() < 1e-3,
            "Sample {i} mismatch: got {val}, expected 1.0"
        );
    }
}

#[test]
fn test_downsampler_unity_gain() {
    let mut down = Downsampler::new();
    let input = vec![1.0; 512];
    let mut output = vec![0.0; 256];

    down.process_block(&input, &mut output);

    for (i, &val) in output.iter().enumerate().skip(100) {
        assert!(
            (val - 1.0).abs() < 1e-3,
            "Sample {i} mismatch: got {val}, expected 1.0"
        );
    }
}

#[test]
fn test_round_trip() {
    let mut oversampler = Oversampler2x::new();
    let input: Vec<f32> = (0..100).map(|i| (i as f32 * 0.1).sin()).collect();
    let mut up_buffer = vec![0.0; 200];
    let mut down_buffer = vec![0.0; 100];

    oversampler.upsample(&input, &mut up_buffer);
    oversampler.downsample(&up_buffer, &mut down_buffer);

    let avg_power_in: f32 = input.iter().map(|x| x * x).sum::<f32>() / input.len() as f32;
    // Skip startup transient
    let avg_power_out: f32 =
        down_buffer.iter().skip(10).map(|x| x * x).sum::<f32>() / (down_buffer.len() - 10) as f32;

    println!("Power In: {avg_power_in}, Power Out: {avg_power_out}");

    // Half-band filters should preserve energy in passband.
    assert!(
        (avg_power_in - avg_power_out).abs() < 0.1,
        "Power mismatch! In: {avg_power_in}, Out: {avg_power_out}"
    );
}
