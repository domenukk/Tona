//! Comprehensive fidelity, stability, and invariant tests for `HighPass` and `LowPass` filter nodes.

mod harness;

use harness::TestHarness;
use tonband::modules::high_pass::{HighPassNode, LowPassNode};

const SAMPLE_RATE: f32 = 48_000.0;

fn generate_sine(freq_hz: f32, frames: usize, sample_rate: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f32 / sample_rate;
            (t * freq_hz * core::f32::consts::TAU).sin()
        })
        .collect()
}

fn compute_rms(samples: &[f32], skip_frames: usize) -> f32 {
    let sub = &samples[skip_frames..];
    if sub.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = sub.iter().map(|&s| s * s).sum();
    (sum_sq / sub.len() as f32).sqrt()
}

#[test]
fn test_high_pass_12db_and_24db_slope_attenuation() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 4096;
    // 80 Hz sine wave
    let signal = generate_sine(80.0, frames, SAMPLE_RATE);
    let mut stereo = Vec::with_capacity(frames * 2);
    for &s in &signal {
        stereo.push(s);
        stereo.push(s);
    }

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    // Test 1: 12 dB/oct slope (slope = 12.0) with cutoff = 400 Hz
    let mut hp_12 = HighPassNode::default();
    let in_audio_12 = harness.create_audio(&stereo, 2);
    let out_12 = harness.process(
        &mut hp_12,
        vec![
            in_audio_12,
            harness.create_control(400.0), // cutoff
            harness.create_control(0.707), // resonance
            harness.create_control(12.0),  // slope 12 dB
            harness.create_control(0.0),   // bypass
        ],
        frames,
    );
    let data_12 = TestHarness::get_audio_data(&out_12[0]);
    let rms_12 = compute_rms(&data_12, 512);

    // Test 2: 24 dB/oct slope (slope = 24.0) with cutoff = 400 Hz
    let mut hp_24 = HighPassNode::default();
    let in_audio_24 = harness.create_audio(&stereo, 2);
    let out_24 = harness.process(
        &mut hp_24,
        vec![
            in_audio_24,
            harness.create_control(400.0), // cutoff
            harness.create_control(0.707), // resonance
            harness.create_control(24.0),  // slope 24 dB
            harness.create_control(0.0),   // bypass
        ],
        frames,
    );
    let data_24 = TestHarness::get_audio_data(&out_24[0]);
    let rms_24 = compute_rms(&data_24, 512);

    assert!(
        rms_12 > 0.0,
        "12 dB/oct filtered signal must produce non-zero RMS"
    );
    assert!(
        rms_24 > 0.0,
        "24 dB/oct filtered signal must produce non-zero RMS"
    );
    assert!(
        rms_24 < rms_12 * 0.35,
        "24 dB/oct slope should attenuate substantially more than 12 dB/oct: rms_24={rms_24:.5}, rms_12={rms_12:.5}"
    );
}

#[test]
fn test_high_pass_passes_high_frequencies_flat() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 4096;
    // 4000 Hz sine wave well above 120 Hz cutoff
    let signal = generate_sine(4000.0, frames, SAMPLE_RATE);
    let mut stereo = Vec::with_capacity(frames * 2);
    for &s in &signal {
        stereo.push(s);
        stereo.push(s);
    }
    let dry_rms = compute_rms(&stereo, 512);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut hp = HighPassNode::default();
    let in_audio = harness.create_audio(&stereo, 2);
    let out = harness.process(
        &mut hp,
        vec![
            in_audio,
            harness.create_control(120.0),
            harness.create_control(0.707),
            harness.create_control(24.0),
            harness.create_control(0.0),
        ],
        frames,
    );
    let data = TestHarness::get_audio_data(&out[0]);
    let wet_rms = compute_rms(&data, 512);

    let ratio = wet_rms / dry_rms;
    assert!(
        (ratio - 1.0).abs() < 0.06,
        "Passband gain should be within 6% of unity, got ratio={ratio:.4}"
    );
}

#[test]
fn test_low_pass_slope_and_attenuation() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 4096;
    // 4000 Hz high frequency sine wave
    let high_signal = generate_sine(4000.0, frames, SAMPLE_RATE);
    let mut high_stereo = Vec::with_capacity(frames * 2);
    for &s in &high_signal {
        high_stereo.push(s);
        high_stereo.push(s);
    }

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut lp_24 = LowPassNode::default();
    let in_audio = harness.create_audio(&high_stereo, 2);
    let out = harness.process(
        &mut lp_24,
        vec![
            in_audio,
            harness.create_control(400.0), // cutoff at 400 Hz (4 kHz is 3.3 octaves above)
            harness.create_control(0.707),
            harness.create_control(24.0),
            harness.create_control(0.0),
        ],
        frames,
    );
    let data = TestHarness::get_audio_data(&out[0]);
    let wet_rms = compute_rms(&data, 512);

    assert!(
        wet_rms < 0.02,
        "LowPass filter should strongly attenuate 4 kHz when cutoff is 400 Hz, got rms={wet_rms:.5}"
    );
}

#[test]
fn test_high_pass_and_low_pass_extreme_sample_rates() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let rates = [8_000.0, 22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0];
    let frames = 512;

    for &sr in &rates {
        let signal = generate_sine(300.0, frames, sr);
        let mut stereo = Vec::with_capacity(frames * 2);
        for &s in &signal {
            stereo.push(s);
            stereo.push(s);
        }

        let mut harness = TestHarness::new().with_sample_rate(sr).with_channels(2);

        let mut hp = HighPassNode::default();
        let in_audio = harness.create_audio(&stereo, 2);
        let out_hp = harness.process(
            &mut hp,
            vec![
                in_audio,
                harness.create_control(200.0),
                harness.create_control(0.707),
                harness.create_control(24.0),
                harness.create_control(0.0),
            ],
            frames,
        );
        let data_hp = TestHarness::get_audio_data(&out_hp[0]);
        for &s in &data_hp {
            assert!(
                s.is_finite(),
                "HighPass output must be finite at sr={sr}, got {s}"
            );
        }

        let mut lp = LowPassNode::default();
        let in_audio_lp = harness.create_audio(&stereo, 2);
        let out_lp = harness.process(
            &mut lp,
            vec![
                in_audio_lp,
                harness.create_control(1000.0),
                harness.create_control(0.707),
                harness.create_control(24.0),
                harness.create_control(0.0),
            ],
            frames,
        );
        let data_lp = TestHarness::get_audio_data(&out_lp[0]);
        for &s in &data_lp {
            assert!(
                s.is_finite(),
                "LowPass output must be finite at sr={sr}, got {s}"
            );
        }
    }
}

#[test]
fn test_high_pass_numerical_safety_nan_inf_denormals() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let test_inputs = [
        vec![f32::NAN; 256],
        vec![f32::INFINITY; 256],
        vec![f32::NEG_INFINITY; 256],
        vec![1e-38_f32; 256],  // subnormal denormals
        vec![1000.0_f32; 256], // extreme peak amplitude
    ];

    for raw in test_inputs {
        let mut hp = HighPassNode::default();
        let in_audio = harness.create_audio(&raw, 2);
        let out = harness.process(
            &mut hp,
            vec![
                in_audio,
                harness.create_control(150.0),
                harness.create_control(0.707),
                harness.create_control(24.0),
                harness.create_control(0.0),
            ],
            128,
        );
        let data = TestHarness::get_audio_data(&out[0]);
        assert_eq!(data.len(), 256);
        // Ensure no panics occurred and node recovery is functional
        hp.reset_impl();
    }
}

#[test]
fn test_high_pass_arbitrary_chunk_sizes() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let chunk_sizes = [1, 3, 7, 16, 31, 64, 127, 256, 512, 1024];
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut hp = HighPassNode::default();
    for frames in chunk_sizes {
        let signal = generate_sine(250.0, frames, SAMPLE_RATE);
        let mut stereo = Vec::with_capacity(frames * 2);
        for &s in &signal {
            stereo.push(s);
            stereo.push(s);
        }
        let in_audio = harness.create_audio(&stereo, 2);
        let out = harness.process(
            &mut hp,
            vec![
                in_audio,
                harness.create_control(180.0),
                harness.create_control(0.707),
                harness.create_control(24.0),
                harness.create_control(0.0),
            ],
            frames,
        );
        let data = TestHarness::get_audio_data(&out[0]);
        assert_eq!(data.len(), frames * 2);
        for &s in &data {
            assert!(s.is_finite(), "Chunk size {frames} sample must be finite");
        }
    }
}

#[test]
fn test_high_pass_bypass_exactness() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 256;
    let signal = generate_sine(100.0, frames, SAMPLE_RATE);
    let mut stereo = Vec::with_capacity(frames * 2);
    for &s in &signal {
        stereo.push(s);
        stereo.push(s * 0.7);
    }

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut hp = HighPassNode::default();
    let in_audio = harness.create_audio(&stereo, 2);
    let out = harness.process(
        &mut hp,
        vec![
            in_audio,
            harness.create_control(500.0),
            harness.create_control(0.707),
            harness.create_control(24.0),
            harness.create_control(1.0), // Bypass active
        ],
        frames,
    );
    let data = TestHarness::get_audio_data(&out[0]);
    assert_eq!(
        data, stereo,
        "Bypassed high-pass must pass audio identically"
    );
}
