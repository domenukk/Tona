use std::{vec, vec::Vec};

use tonband::{
    graph::{DataValue, GraphNode},
    modules::ladder_filter::LadderFilterNode,
};

use crate::harness::TestHarness;

#[test]
fn test_ladder_filter_lowpass() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut filter = LadderFilterNode::default();

    // Set cutoff to 1000 Hz
    filter.set_parameter("cutoff", DataValue::Control(1000.0));

    let frames = 1000;
    let sample_rate = 44_100.0;

    // Generate a high frequency sine wave (10_000 Hz)
    let freq_high = 10_000.0;
    let input_high: Vec<f32> = (0..frames)
        .map(|i| (2.0 * std::f32::consts::PI * freq_high * i as f32 / sample_rate).sin())
        .collect();

    let input_buf_high = harness.create_audio(&input_high, 1);
    let outputs_high = harness.process(&mut filter, vec![input_buf_high], frames);
    let max_high = TestHarness::max_amplitude(&outputs_high[0]);

    // Generate a low frequency sine wave (100 Hz)
    let freq_low = 100.0;
    let input_low: Vec<f32> = (0..frames)
        .map(|i| (2.0 * std::f32::consts::PI * freq_low * i as f32 / sample_rate).sin())
        .collect();

    let input_buf_low = harness.create_audio(&input_low, 1);
    // Use a new filter instance to avoid history effects
    let mut filter_low = LadderFilterNode::default();
    filter_low.set_parameter("cutoff", DataValue::Control(1000.0));

    let outputs_low = harness.process(&mut filter_low, vec![input_buf_low], frames);
    let max_low = TestHarness::max_amplitude(&outputs_low[0]);

    // Low frequency should be much louder than high frequency
    assert!(
        max_low > max_high * 5.0,
        "Low freq max: {max_low}, High freq max: {max_high}"
    );
}

#[test]
fn test_ladder_filter_oversample_toggle() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut filter = LadderFilterNode::default();

    // Toggle oversample
    filter.set_parameter("oversample", DataValue::Control(1.0)); // On

    let frames = 100;
    let input_data = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut filter, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);

    // Toggle off
    filter.set_parameter("oversample", DataValue::Control(0.0)); // Off
    let input_buf2 = harness.create_audio(&input_data, 1);
    let outputs2 = harness.process(&mut filter, vec![input_buf2], frames);
    assert_eq!(outputs2.len(), 1);
}
