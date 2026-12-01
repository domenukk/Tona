use tonband::{graph::GraphNode, modules::clap_host::ClapNode};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_clap_node_definition() {
    let node = ClapNode::default();
    let def = node.definition();
    assert_eq!(def.name, "Clap", "Node name should be Clap");
    assert!(
        !def.inputs.is_empty(),
        "ClapNode should declare at least one input"
    );
    // Main output + 4 aux outputs = 5 total.
    assert_eq!(
        def.outputs.len(),
        5,
        "ClapNode should have 5 outputs (main + 4 aux)"
    );
}

#[test]
fn test_clap_node_default_latency_zero() {
    let node = ClapNode::default();
    assert_eq!(
        node.latency_samples_impl(),
        0,
        "Default latency should be 0 without a loaded plugin"
    );
    assert_eq!(
        node.tail_samples_impl(),
        0,
        "Default tail should be 0 without a loaded plugin"
    );
}

#[test]
fn test_clap_node_aux_output_capping() {
    let mut node = ClapNode::default();
    node.set_num_aux_outputs(100);
    assert_eq!(
        node.num_aux_outputs, 8,
        "Aux outputs should be capped at MAX_AUX_OUTPUTS (8)"
    );
    node.set_num_aux_outputs(2);
    assert_eq!(node.num_aux_outputs, 2);
}

#[test]
fn test_clap_node_process_without_daemon() {
    let mut harness = TestHarness::new();
    let mut node = ClapNode::default();

    let input_data: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.02).sin()).collect();
    let input = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut node, vec![input], FRAMES);

    // Without a daemon, the node should pass audio through.
    assert!(!outputs.is_empty(), "Should produce at least one output");
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), FRAMES * 2, "Output should be stereo");
}

#[test]
fn test_clap_node_process_no_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ClapNode::default();

    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert!(
        !outputs.is_empty(),
        "Should produce output even without input"
    );
    // Output should be silence (zeroed buffer).
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &out_data {
        assert_eq!(sample, 0.0, "No-input output should be silence");
    }
}
