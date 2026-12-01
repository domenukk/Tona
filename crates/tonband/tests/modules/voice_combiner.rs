use tonband::{graph::GraphNode, modules::voice_combiner::VoiceCombinerNode};

use crate::harness::TestHarness;

#[test]
fn test_voice_combiner_summing() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = VoiceCombinerNode::default();

    // Create two audio buffers filled with constant values
    let data1 = vec![1.0; 200]; // 100 frames, 2 channels
    let data2 = vec![2.0; 200];

    let buf1 = harness.create_audio(&data1, 2);
    let buf2 = harness.create_audio(&data2, 2);

    // Pass them to the node
    let inputs = vec![buf1, buf2];
    let outputs = harness.process(&mut node, inputs, 100);

    assert_eq!(outputs.len(), 1);

    let output_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(output_data.len(), 200);

    // VoiceCombiner sums the two voices (1.0 + 2.0 = 3.0) and applies smoothed
    // equal-power gain compensation toward 1 / sqrt(2) with alpha = 0.05 on the first block.
    let target_gain = 1.0 / 2.0_f32.sqrt();
    let expected_first_block_gain = 1.0 + 0.05 * (target_gain - 1.0);
    let expected = 3.0 * expected_first_block_gain;
    for &val in &output_data {
        assert!(
            (val - expected).abs() < 1e-3,
            "Expected gain-compensated sum ~{expected}, got {val}"
        );
    }
}

#[test]
fn test_voice_combiner_parameters() {
    let mut node = VoiceCombinerNode::default();
    node.set_parameter("input_count", tonband::graph::DataValue::Control(16.0));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter("input_count") {
        assert_eq!(v, 16.0);
    } else {
        panic!("Failed to get input_count parameter");
    }
}
