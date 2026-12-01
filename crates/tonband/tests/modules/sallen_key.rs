use std::{vec, vec::Vec};

use tonband::{
    graph::{DataValue, GraphMessage, GraphNode},
    modules::zdf_filter::sallen_key::{SallenKeyMode, SallenKeyNode, SallenKeyState},
    resample::OversampleMode,
};

use crate::harness::TestHarness;

const TEST_FRAMES: usize = 1024;
const TEST_SAMPLE_RATE: f32 = 48_000.0;
const LOW_FREQ_HZ: f32 = 120.0;
const HIGH_FREQ_HZ: f32 = 12_000.0;
const CUTOFF_HZ: f32 = 1_000.0;

#[test]
fn test_sallen_key_lowpass_and_highpass_frequency_discrimination() {
    let mut harness = TestHarness::new()
        .with_channels(1)
        .with_sample_rate(TEST_SAMPLE_RATE);

    let low_sine: Vec<f32> = (0..TEST_FRAMES)
        .map(|i| (core::f32::consts::TAU * LOW_FREQ_HZ * i as f32 / TEST_SAMPLE_RATE).sin())
        .collect();
    let high_sine: Vec<f32> = (0..TEST_FRAMES)
        .map(|i| (core::f32::consts::TAU * HIGH_FREQ_HZ * i as f32 / TEST_SAMPLE_RATE).sin())
        .collect();

    let mut lpf_low = SallenKeyNode::new(SallenKeyMode::LowPass12);
    lpf_low.set_parameter("cutoff", DataValue::Control(CUTOFF_HZ));
    lpf_low.set_parameter("resonance", DataValue::Control(0.2));
    let out_lpf_low = harness.process(
        &mut lpf_low,
        vec![harness.create_audio(&low_sine, 1)],
        TEST_FRAMES,
    );
    let max_lpf_low = TestHarness::max_amplitude(&out_lpf_low[0]);

    let mut lpf_high = SallenKeyNode::new(SallenKeyMode::LowPass12);
    lpf_high.set_parameter("cutoff", DataValue::Control(CUTOFF_HZ));
    lpf_high.set_parameter("resonance", DataValue::Control(0.2));
    let out_lpf_high = harness.process(
        &mut lpf_high,
        vec![harness.create_audio(&high_sine, 1)],
        TEST_FRAMES,
    );
    let max_lpf_high = TestHarness::max_amplitude(&out_lpf_high[0]);

    assert!(
        max_lpf_low > max_lpf_high * 4.0,
        "LPF12 must pass 120 Hz ({max_lpf_low}) and attenuate 12 kHz ({max_lpf_high})"
    );

    let mut hpf_low = SallenKeyNode::new(SallenKeyMode::HighPass12);
    hpf_low.set_parameter("cutoff", DataValue::Control(CUTOFF_HZ));
    hpf_low.set_parameter("resonance", DataValue::Control(0.2));
    let out_hpf_low = harness.process(
        &mut hpf_low,
        vec![harness.create_audio(&low_sine, 1)],
        TEST_FRAMES,
    );
    let max_hpf_low = TestHarness::max_amplitude(&out_hpf_low[0]);

    let mut hpf_high = SallenKeyNode::new(SallenKeyMode::HighPass12);
    hpf_high.set_parameter("cutoff", DataValue::Control(CUTOFF_HZ));
    hpf_high.set_parameter("resonance", DataValue::Control(0.2));
    let out_hpf_high = harness.process(
        &mut hpf_high,
        vec![harness.create_audio(&high_sine, 1)],
        TEST_FRAMES,
    );
    let max_hpf_high = TestHarness::max_amplitude(&out_hpf_high[0]);

    assert!(
        max_hpf_high > max_hpf_low * 3.0,
        "HPF12 must pass 12 kHz ({max_hpf_high}) and attenuate 120 Hz ({max_hpf_low})"
    );
}

#[test]
fn test_sallen_key_oversampling_state_and_reset() {
    let mut harness = TestHarness::new()
        .with_channels(2)
        .with_sample_rate(TEST_SAMPLE_RATE);
    let mut filter = SallenKeyNode::default();

    let state = SallenKeyState {
        cutoff: 1800.0,
        resonance: 0.65,
        drive: 6.0,
        mode: 0.0,
        oversample: 4.0,
        oversample_mode: 1.0,
    };
    filter.handle_message(GraphMessage::Custom(std::sync::Arc::new(state.clone())));
    assert_eq!(filter.get_state(), state);
    assert_eq!(filter.oversample_mode, OversampleMode::LinearPhaseFir);
    assert!(filter.latency_samples() > 0);

    let frames = 128;
    let input: Vec<f32> = (0..frames * 2)
        .map(|i| ((i as f32) * 0.1).sin() * 0.5)
        .collect();
    let out = harness.process(&mut filter, vec![harness.create_audio(&input, 2)], frames);
    assert!(TestHarness::max_amplitude(&out[0]) > 0.01);
    assert_ne!(filter.integrator_states(0), (0.0, 0.0));

    filter.reset();
    assert_eq!(filter.integrator_states(0), (0.0, 0.0));
    assert_eq!(filter.integrator_states(1), (0.0, 0.0));
}
