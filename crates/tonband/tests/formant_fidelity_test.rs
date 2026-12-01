#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::formant::FormantNode;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

/// Helper to compute Discrete Fourier Transform magnitude at a specific target frequency.
fn dft_magnitude_at_freq(samples: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let omega = 2.0 * core::f32::consts::PI * target_freq / sample_rate;
    let mut re = 0.0f32;
    let mut im = 0.0f32;
    for (i, &x) in samples.iter().enumerate() {
        let angle = omega * i as f32;
        re += x * angle.cos();
        im -= x * angle.sin();
    }
    re.hypot(im) / (n as f32)
}

#[test]
fn test_formant_vowel_spectral_peaks() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Cardinal vowel 'a': F1=730 Hz, F2=1090 Hz, F3=2440 Hz
    // Generate white noise input to excite all frequencies
    let mut input_data = vec![0.0f32; FRAMES];
    let mut seed: u32 = 123_456_789;
    for x in &mut input_data {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *x = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
    }

    let mut node = FormantNode::default();
    let input_val = harness.create_audio(&input_data, 1);
    let vowel_val = harness.create_control(0.0); // 'a'
    let res_val = harness.create_control(1.0); // full resonance wet

    let outputs = harness.process(&mut node, vec![input_val, vowel_val, res_val], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Check that spectral energy around F1 (730 Hz) is significantly higher than a rejection frequency (e.g. 150 Hz)
    let mag_f1 = dft_magnitude_at_freq(&out_data, 730.0, SAMPLE_RATE);
    let mag_low_stop = dft_magnitude_at_freq(&out_data, 150.0, SAMPLE_RATE);

    assert!(
        mag_f1 > mag_low_stop * 2.0,
        "Formant 'a' F1 peak (730 Hz) mag {mag_f1} should be much stronger than stopband (150 Hz) mag {mag_low_stop}"
    );
}

#[test]
fn test_formant_vowel_morph_progression() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Test vowel 'i' (vowel = 0.5): F1=270 Hz, F2=2290 Hz, F3=3010 Hz
    // Feed a sine wave at 270 Hz vs 730 Hz. For vowel 'i', 270 Hz should have higher gain than for vowel 'a'.
    let freq_i_f1 = 270.0;
    let input_270hz: Vec<f32> = (0..FRAMES)
        .map(|i| (2.0 * core::f32::consts::PI * freq_i_f1 * (i as f32) / SAMPLE_RATE).sin())
        .collect();

    // 1. Process through vowel 'i' (vowel=0.5)
    let mut node_i = FormantNode::default();
    let out_i = harness.process(
        &mut node_i,
        vec![
            harness.create_audio(&input_270hz, 1),
            harness.create_control(0.5),
            harness.create_control(1.0),
        ],
        FRAMES,
    );
    let data_i = TestHarness::get_audio_data(&out_i[0]);
    let mag_i_at_270 = dft_magnitude_at_freq(&data_i[FRAMES / 2..], freq_i_f1, SAMPLE_RATE);

    // 2. Process through vowel 'a' (vowel=0.0, where F1 is 730 Hz)
    let mut node_a = FormantNode::default();
    let out_a = harness.process(
        &mut node_a,
        vec![
            harness.create_audio(&input_270hz, 1),
            harness.create_control(0.0),
            harness.create_control(1.0),
        ],
        FRAMES,
    );
    let data_a = TestHarness::get_audio_data(&out_a[0]);
    let mag_a_at_270 = dft_magnitude_at_freq(&data_a[FRAMES / 2..], freq_i_f1, SAMPLE_RATE);

    assert!(
        mag_i_at_270 > mag_a_at_270,
        "Vowel 'i' (F1=270Hz) should have higher response at 270 Hz ({mag_i_at_270}) than vowel 'a' ({mag_a_at_270})"
    );
}

#[test]
fn test_formant_resonance_dry_wet_blend() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let input_data: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.05).sin()).collect();

    let mut node = FormantNode::default();

    // Resonance = 0.0 (fully dry passthrough)
    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&input_data, 1),
            harness.create_control(0.0),
            harness.create_control(0.0), // dry
        ],
        FRAMES,
    );
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, (&out, &inp)) in out_data.iter().zip(input_data.iter()).enumerate() {
        assert!(
            (out - inp).abs() < 1e-5,
            "Dry formant output at frame {i} ({out}) should match input ({inp})"
        );
    }
}

#[test]
fn test_formant_multichannel_and_nan_safety() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = FormantNode::default();
    let stereo_in = vec![0.5f32; FRAMES * 2];

    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&stereo_in, 2),
            harness.create_control(0.75), // 'o'
            harness.create_control(0.85),
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), FRAMES * 2);
    for (i, &s) in out_data.iter().enumerate() {
        assert!(s.is_finite(), "Output at {i} must be finite, got {s}");
    }
}
