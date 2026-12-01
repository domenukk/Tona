//! Comprehensive fidelity, harmonic synthesis, and stability tests for `ExciterNode`.

mod harness;

use harness::TestHarness;
use tonband::modules::exciter::{
    EXCITER_DEFAULT_DRIVE, EXCITER_DEFAULT_FREQ_HZ, EXCITER_DEFAULT_MIX, ExciterNode,
};

const SAMPLE_RATE: f32 = 48_000.0;

fn generate_sine(freq_hz: f32, frames: usize, sample_rate: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f32 / sample_rate;
            (t * freq_hz * core::f32::consts::TAU).sin() * 0.5
        })
        .collect()
}

fn compute_high_frequency_energy(samples: &[f32], split_alpha: f32) -> f32 {
    let mut prev_in = 0.0f32;
    let mut prev_out = 0.0f32;
    let mut sum_sq = 0.0f32;
    for &s in samples.iter().skip(256) {
        let hp = split_alpha * (prev_out + s - prev_in);
        prev_in = s;
        prev_out = hp;
        sum_sq += hp * hp;
    }
    sum_sq
}

#[test]
fn test_exciter_harmonic_generation_above_split_freq() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 4096;
    // 3000 Hz sine wave
    let signal = generate_sine(3000.0, frames, SAMPLE_RATE);
    let mut stereo = Vec::with_capacity(frames * 2);
    for &s in &signal {
        stereo.push(s);
        stereo.push(s);
    }

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut exciter = ExciterNode::default();
    let in_audio = harness.create_audio(&stereo, 2);
    let out = harness.process(
        &mut exciter,
        vec![
            in_audio,
            harness.create_control(2500.0), // split frequency at 2.5 kHz
            harness.create_control(0.75),   // high drive
            harness.create_control(0.60),   // 60% wet mix
            harness.create_control(0.0),    // bypass off
        ],
        frames,
    );
    let wet_data = TestHarness::get_audio_data(&out[0]);

    // Simple 1st-order HP filter around ~5 kHz (where upper harmonics live)
    let alpha = 0.65f32;
    let dry_hf_energy = compute_high_frequency_energy(&stereo, alpha);
    let wet_hf_energy = compute_high_frequency_energy(&wet_data, alpha);

    assert!(
        wet_hf_energy > dry_hf_energy * 1.15,
        "Exciter must synthesize additional upper harmonic energy: wet_hf={wet_hf_energy:.4}, dry_hf={dry_hf_energy:.4}"
    );
}

#[test]
fn test_exciter_low_frequency_immunity() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 4096;
    // 120 Hz sub/bass tone
    let signal = generate_sine(120.0, frames, SAMPLE_RATE);
    let mut stereo = Vec::with_capacity(frames * 2);
    for &s in &signal {
        stereo.push(s);
        stereo.push(s);
    }

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut exciter = ExciterNode::default();
    let in_audio = harness.create_audio(&stereo, 2);
    let out = harness.process(
        &mut exciter,
        vec![
            in_audio,
            harness.create_control(4000.0), // high split frequency at 4 kHz
            harness.create_control(0.8),
            harness.create_control(0.5),
            harness.create_control(0.0),
        ],
        frames,
    );
    let wet_data = TestHarness::get_audio_data(&out[0]);

    // Sub-bass should pass un-distorted since it is far below the exciter split frequency
    let mut max_diff = 0.0f32;
    for (&w, &d) in wet_data.iter().zip(stereo.iter()).skip(512) {
        max_diff = max_diff.max((w - d).abs());
    }
    assert!(
        max_diff < 0.015,
        "Exciter must not distort or alter sub-bass frequencies below cutoff, got max_diff={max_diff:.5}"
    );
}

#[test]
fn test_exciter_zero_dc_drift_under_heavy_drive() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 8192;
    let signal = generate_sine(2000.0, frames, SAMPLE_RATE);
    let mut stereo = Vec::with_capacity(frames * 2);
    for &s in &signal {
        stereo.push(s);
        stereo.push(s);
    }

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut exciter = ExciterNode::default();
    let in_audio = harness.create_audio(&stereo, 2);
    let out = harness.process(
        &mut exciter,
        vec![
            in_audio,
            harness.create_control(1500.0),
            harness.create_control(1.0), // Maximum asymmetric saturation drive
            harness.create_control(1.0), // 100% wet
            harness.create_control(0.0),
        ],
        frames,
    );
    let wet_data = TestHarness::get_audio_data(&out[0]);

    let steady_samples = &wet_data[1024..];
    let mean_dc = steady_samples.iter().sum::<f32>() / steady_samples.len() as f32;
    assert!(
        mean_dc.abs() < 1e-3,
        "Exciter DC blocker must remove DC offset from asymmetric drive, got mean_dc={mean_dc:.6}"
    );
}

#[test]
fn test_exciter_bypass_and_zero_mix() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let frames = 512;
    let signal = generate_sine(1000.0, frames, SAMPLE_RATE);
    let mut stereo = Vec::with_capacity(frames * 2);
    for &s in &signal {
        stereo.push(s);
        stereo.push(s * 0.7);
    }

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    // 1. Bypass = 1.0
    let mut exciter = ExciterNode::default();
    let in_audio = harness.create_audio(&stereo, 2);
    let out_bypassed = harness.process(
        &mut exciter,
        vec![
            in_audio,
            harness.create_control(EXCITER_DEFAULT_FREQ_HZ),
            harness.create_control(EXCITER_DEFAULT_DRIVE),
            harness.create_control(EXCITER_DEFAULT_MIX),
            harness.create_control(1.0),
        ],
        frames,
    );
    assert_eq!(TestHarness::get_audio_data(&out_bypassed[0]), stereo);

    // 2. Mix = 0.0
    let mut exciter_dry = ExciterNode::default();
    let in_audio_dry = harness.create_audio(&stereo, 2);
    let out_dry = harness.process(
        &mut exciter_dry,
        vec![
            in_audio_dry,
            harness.create_control(EXCITER_DEFAULT_FREQ_HZ),
            harness.create_control(EXCITER_DEFAULT_DRIVE),
            harness.create_control(0.0), // mix 0.0
            harness.create_control(0.0),
        ],
        frames,
    );
    assert_eq!(TestHarness::get_audio_data(&out_dry[0]), stereo);
}

#[test]
fn test_exciter_extreme_sample_rates() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let rates = [8_000.0, 22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0];
    let frames = 512;

    for &sr in &rates {
        let signal = generate_sine(1000.0, frames, sr);
        let mut stereo = Vec::with_capacity(frames * 2);
        for &s in &signal {
            stereo.push(s);
            stereo.push(s);
        }

        let mut harness = TestHarness::new().with_sample_rate(sr).with_channels(2);

        let mut exciter = ExciterNode::default();
        let in_audio = harness.create_audio(&stereo, 2);
        let out = harness.process(
            &mut exciter,
            vec![
                in_audio,
                harness.create_control(3000.0),
                harness.create_control(0.5),
                harness.create_control(0.3),
                harness.create_control(0.0),
            ],
            frames,
        );
        let data = TestHarness::get_audio_data(&out[0]);
        for &s in &data {
            assert!(
                s.is_finite(),
                "Exciter sample must be finite at sample_rate={sr}, got {s}"
            );
        }
    }
}

#[test]
fn test_exciter_numerical_safety_nan_inf() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let inputs = [
        vec![f32::NAN; 256],
        vec![f32::INFINITY; 256],
        vec![f32::NEG_INFINITY; 256],
        vec![1e-38_f32; 256],
        vec![50.0_f32; 256],
    ];

    for raw in inputs {
        let mut exciter = ExciterNode::default();
        let in_audio = harness.create_audio(&raw, 2);
        let out = harness.process(
            &mut exciter,
            vec![
                in_audio,
                harness.create_control(3000.0),
                harness.create_control(0.5),
                harness.create_control(0.3),
                harness.create_control(0.0),
            ],
            128,
        );
        let data = TestHarness::get_audio_data(&out[0]);
        assert_eq!(data.len(), 256);
        exciter.reset_impl();
    }
}

#[test]
fn test_exciter_in_place_multichannel_processing() {
    let channel_counts = [1, 2, 4, 6, 12];
    let frames = 256;

    for &channels in &channel_counts {
        let mut exciter = ExciterNode::default();
        let mut buffer = vec![0.3f32; frames * channels];

        exciter.process_interleaved_in_place(&mut buffer, channels, frames, SAMPLE_RATE);

        for (i, &s) in buffer.iter().enumerate() {
            assert!(
                s.is_finite(),
                "In-place processing channel {channels} failed at index {i}, sample={s}"
            );
        }
    }
}
