use std::{vec, vec::Vec};

use tonband::{
    graph::{DataValue, GraphNode},
    modules::zdf_filter::{ZdfFilterNode, ZdfFilterType},
};

use crate::harness::TestHarness;

#[test]
fn test_zdf_filter_svf_lowpass() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut filter = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    filter.set_parameter("cutoff", DataValue::Control(1000.0));
    filter.set_parameter("resonance", DataValue::Control(0.1));

    let frames = 1000;
    let sample_rate = 44_100.0;

    let freq_high = 10_000.0;
    let input_high: Vec<f32> = (0..frames)
        .map(|i| (2.0 * std::f32::consts::PI * freq_high * i as f32 / sample_rate).sin())
        .collect();
    let input_buf_high = harness.create_audio(&input_high, 1);
    let outputs_high = harness.process(&mut filter, vec![input_buf_high], frames);
    let max_high = TestHarness::max_amplitude(&outputs_high[0]);

    let mut filter_low = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    filter_low.set_parameter("cutoff", DataValue::Control(1000.0));
    filter_low.set_parameter("resonance", DataValue::Control(0.1));

    let freq_low = 100.0;
    let input_low: Vec<f32> = (0..frames)
        .map(|i| (2.0 * std::f32::consts::PI * freq_low * i as f32 / sample_rate).sin())
        .collect();
    let input_buf_low = harness.create_audio(&input_low, 1);
    let outputs_low = harness.process(&mut filter_low, vec![input_buf_low], frames);
    let max_low = TestHarness::max_amplitude(&outputs_low[0]);

    assert!(
        max_low > max_high * 5.0,
        "Low freq max: {max_low}, High freq max: {max_high}"
    );
}

#[test]
fn test_zdf_filter_oversampling_modes() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut filter = ZdfFilterNode::new(ZdfFilterType::Ladder24dB);
    filter.set_parameter("cutoff", DataValue::Control(2000.0));
    filter.set_parameter("oversample", DataValue::Control(2.0));

    let frames = 128;
    let input_data = vec![0.5; frames];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut filter, vec![input_buf], frames);

    assert_eq!(outputs.len(), 1);
    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    assert!(max_amp.is_finite());
}
