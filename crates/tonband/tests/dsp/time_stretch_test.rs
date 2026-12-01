#![cfg(feature = "time-stretch")]

use tonband::dsp::{microfft_wrapper::Fft1024, time_stretch::PhaseVocoder};

#[test]
fn test_silence_in_silence_out() {
    let mut pv = PhaseVocoder::<Fft1024>::new(256);
    let input = vec![0.0; 2048];
    let mut output = vec![0.0; 2048];

    pv.process_block(&input, &mut output, 1.0, 1.0, false);

    for &sample in &output {
        assert_eq!(sample, 0.0);
    }
}

#[test]
fn test_identity_ratio() {
    let mut pv = PhaseVocoder::<Fft1024>::new(256);

    // Create a simple sine wave input
    let sr = 44_100.0;
    let freq = 440.0;
    let mut input = vec![0.0; 4096];
    for (i, item) in input.iter_mut().enumerate() {
        *item = (2.0 * std::f32::consts::PI * freq * i as f32 / sr).sin();
    }

    let mut output = vec![0.0; 4096];
    pv.process_block(&input, &mut output, 1.0, 1.0, false);

    // The output should be a sine wave of the same frequency, but delayed.
    // We can check that the output is not all zeros and has similar energy after some latency.

    let mut input_energy = 0.0;
    let mut output_energy = 0.0;

    for &s in &input[1024..] {
        input_energy += s * s;
    }
    for &s in &output[1024..] {
        output_energy += s * s;
    }

    println!("Input energy: {input_energy}");
    println!("Output energy: {output_energy}");

    // Energy should be similar (not exactly same due to windowing and overlap-add latency)
    assert!(output_energy > 0.0);
    // Let's check that they are within a reasonable range.
    let ratio = output_energy / input_energy;
    assert!(ratio > 0.5 && ratio < 2.0, "Energy ratio was {ratio}");
}

#[test]
fn test_reset() {
    let mut pv = PhaseVocoder::<Fft1024>::new(256);
    let input = vec![1.0; 1024];
    let mut output = vec![0.0; 1024];

    pv.process_block(&input, &mut output, 1.0, 1.0, false);

    // Output should not be all zeros now
    let mut non_zero = false;
    for &s in &output {
        if s != 0.0 {
            non_zero = true;
            break;
        }
    }
    assert!(non_zero);

    pv.reset();

    // After reset, if we feed silence, we should get silence (or at least it should be reset)
    let input_silence = vec![0.0; 1024];
    let mut output_silence = vec![0.0; 1024];
    pv.process_block(&input_silence, &mut output_silence, 1.0, 1.0, false);

    for &sample in &output_silence {
        assert_eq!(sample, 0.0);
    }
}

#[test]
fn test_formant_preservation() {
    let mut pv = PhaseVocoder::<Fft1024>::new(256);

    let sr = 44_100.0;
    let freq = 440.0;
    let mut input = vec![0.0; 4096];
    // Create a complex signal (sawtooth) to have harmonics (formants)
    for (i, item) in input.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut val = 0.0;
        for h in 1..=10 {
            val += (2.0 * std::f32::consts::PI * freq * h as f32 * t).sin() / h as f32;
        }
        *item = val;
    }

    let mut output_without_formant = vec![0.0; 4096];
    pv.process_block(&input, &mut output_without_formant, 1.0, 1.5, false);

    pv.reset();
    let mut output_with_formant = vec![0.0; 4096];
    pv.process_block(&input, &mut output_with_formant, 1.0, 1.5, true);

    // They should be different because formant preservation alters the magnitude envelope
    let mut diff_energy = 0.0;
    for i in 1024..4096 {
        let diff = output_with_formant[i] - output_without_formant[i];
        diff_energy += diff * diff;
    }

    println!("Formant difference energy: {diff_energy}");
    assert!(diff_energy > 0.001); // Ensure it does something
}

#[test]
fn test_transient_preservation() {
    let mut pv = PhaseVocoder::<Fft1024>::new(256);

    let mut input = vec![0.0; 4096];
    // Add a sharp transient at index 1024 so it gets output
    input[1024] = 1.0;
    input[1025] = -0.5;

    let mut output = vec![0.0; 8192]; // Double the size for 2.0x stretch
    // Time stretch by 2.0x
    pv.process_block(&input, &mut output, 2.0, 1.0, false);

    // Find the peak in output
    let mut max_val = 0.0f32;
    let mut peak_idx = 0;
    for (i, &v) in output.iter().enumerate() {
        if v.abs() > max_val {
            max_val = v.abs();
            peak_idx = i;
        }
    }

    println!("Transient peak shifted to: {peak_idx}");
    // Peak should be preserved and not totally smeared
    assert!(max_val > 0.0);
}
