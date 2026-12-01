#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{graph::DataValue, modules::arranger_clock::ArrangerClockNode};

const SAMPLE_RATE: f32 = 44_100.0;
const CHANNELS: usize = 2;
const DEFAULT_BPM: f32 = 120.0;
const HALF_BPM: f32 = 60.0;
const EPSILON: f32 = 1e-5;

const BLOCK_SIZE_HALF_BEAT_120BPM: usize = 11_025;
const BLOCK_SIZE_FULL_BEAT_120BPM: usize = 22_050;

#[test]
fn test_arranger_clock_stopped() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(CHANNELS);

    harness.set_playing(false);
    harness.transport.bpm = DEFAULT_BPM;

    let mut node = ArrangerClockNode::new();

    // Process a few blocks, position should remain 0 since transport is stopped
    for _ in 0..4 {
        let output = harness.process(&mut node, vec![], BLOCK_SIZE_FULL_BEAT_120BPM);
        assert_eq!(output.len(), 2, "Expected 2 outputs (Phase, Beat)");

        let phase = extract_control_value(&output[0]);
        let beat = extract_control_value(&output[1]);

        assert!(
            (phase - 0.0).abs() < EPSILON,
            "Phase should be 0.0 when stopped, got {phase}"
        );
        assert!(
            (beat - 0.0).abs() < EPSILON,
            "Beat should be 0.0 when stopped, got {beat}"
        );
    }
}

#[test]
fn test_arranger_clock_playing_120bpm() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(CHANNELS);

    harness.set_playing(true);
    harness.transport.bpm = DEFAULT_BPM;

    let mut node = ArrangerClockNode::new();

    let expected_values = vec![
        (0.0, 0.0), // Block 1: initial state
        (0.5, 0.5), // Block 2: after 0.5 beats
        (0.0, 1.0), // Block 3: after 1.0 beats
        (0.5, 1.5), // Block 4: after 1.5 beats
    ];

    for (expected_phase, expected_beat) in expected_values {
        let output = harness.process(&mut node, vec![], BLOCK_SIZE_HALF_BEAT_120BPM);
        assert_eq!(output.len(), 2, "Expected 2 outputs (Phase, Beat)");

        let phase = extract_control_value(&output[0]);
        let beat = extract_control_value(&output[1]);

        assert!(
            (phase - expected_phase).abs() < EPSILON,
            "Expected phase {expected_phase}, got {phase}"
        );
        assert!(
            (beat - expected_beat).abs() < EPSILON,
            "Expected beat {expected_beat}, got {beat}"
        );
    }
}

#[test]
fn test_arranger_clock_playing_60bpm() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(CHANNELS);

    harness.set_playing(true);
    harness.transport.bpm = HALF_BPM;

    let mut node = ArrangerClockNode::new();

    // At 60 BPM, 1 beat is 1 second, which is 44_100 frames.
    // We will use blocks of 11_025 frames, which corresponds to 0.25 beats.
    let block_size = 11_025;

    let expected_values = vec![
        (0.0, 0.0),   // Block 1: initial state
        (0.25, 0.25), // Block 2: after 0.25 beats
        (0.50, 0.50), // Block 3: after 0.50 beats
        (0.75, 0.75), // Block 4: after 0.75 beats
        (0.0, 1.0),   // Block 5: after 1.00 beats
    ];

    for (expected_phase, expected_beat) in expected_values {
        let output = harness.process(&mut node, vec![], block_size);
        assert_eq!(output.len(), 2, "Expected 2 outputs (Phase, Beat)");

        let phase = extract_control_value(&output[0]);
        let beat = extract_control_value(&output[1]);

        assert!(
            (phase - expected_phase).abs() < EPSILON,
            "Expected phase {expected_phase}, got {phase}"
        );
        assert!(
            (beat - expected_beat).abs() < EPSILON,
            "Expected beat {expected_beat}, got {beat}"
        );
    }
}

fn extract_control_value(value: &DataValue) -> f32 {
    match value {
        DataValue::Control(val) => *val,
        _ => panic!("Expected DataValue::Control"),
    }
}
