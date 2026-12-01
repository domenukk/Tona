use tonband::{
    graph::{DataValue, GraphNode},
    modules::comping::CompingNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_comping_node_definition() {
    let node = CompingNode::default();
    let def = node.definition();
    assert_eq!(def.name, "Comping", "Node name should be Comping");
    assert!(
        !def.outputs.is_empty(),
        "CompingNode should have at least one output"
    );
}

#[test]
fn test_comping_node_default_state() {
    let node = CompingNode::default();
    assert_eq!(node.channels, 0, "Default channels should be 0");
    assert_eq!(
        node.sample_rate, 44_100.0,
        "Default sample rate should be 44_100"
    );
    assert!(
        node.comping_state.is_none(),
        "Default comping state should be None"
    );
    assert!(node.takes.is_empty(), "Default takes should be empty");
}

#[test]
fn test_comping_no_state_outputs_silence() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = CompingNode::default();

    // Provide a position ramp as input.
    let pos_data: Vec<f32> = (0..FRAMES).map(|i| i as f32 / FRAMES as f32).collect();
    let pos_input = harness.create_audio(&pos_data, 1);
    let outputs = harness.process(&mut node, vec![pos_input], FRAMES);

    assert!(!outputs.is_empty(), "Should produce output");
    if let DataValue::Audio(buf) = &outputs[0] {
        for &sample in buf.as_raw() {
            assert_eq!(sample, 0.0, "No comping state should produce silence");
        }
    }
}

#[test]
fn test_comping_no_input_outputs_silence() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = CompingNode::default();

    let outputs = harness.process(&mut node, vec![], FRAMES);

    assert!(
        !outputs.is_empty(),
        "Should produce output even without input"
    );
    if let DataValue::Audio(buf) = &outputs[0] {
        for &sample in buf.as_raw() {
            assert_eq!(sample, 0.0, "No input should produce silence");
        }
    }
}
