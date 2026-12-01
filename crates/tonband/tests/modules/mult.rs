use std::sync::Arc;

use tonband::{
    graph::{GraphMessage, GraphNode},
    modules::mult::{MultNode, UpdatePortCount},
};

use crate::harness::TestHarness;

#[test]
fn test_mult_split() {
    let mut harness = TestHarness::new();
    let mut mult = MultNode::default(); // default is 2 outputs

    let frames = 100;
    let input_data = vec![1.0; frames * 2]; // Stereo input
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut mult, vec![input_buf], frames);

    assert_eq!(outputs.len(), 2);

    // Check output 1
    let data1 = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(data1.len(), frames * 2);
    assert!(data1.iter().all(|&x| (x - 1.0).abs() < 1e-6));

    // Check output 2
    let data2 = TestHarness::get_audio_data(&outputs[1]);
    assert_eq!(data2.len(), frames * 2);
    assert!(data2.iter().all(|&x| (x - 1.0).abs() < 1e-6));
}

#[test]
fn test_mult_update_port_count() {
    let mut harness = TestHarness::new();
    let mut mult = MultNode::default();

    // Update port count to 4
    let msg = GraphMessage::Custom(Arc::new(UpdatePortCount { count: 4 }));
    mult.handle_message(msg);

    assert_eq!(mult.output_count, 4);

    let frames = 100;
    let input_data = vec![1.0; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut mult, vec![input_buf], frames);

    assert_eq!(outputs.len(), 4);

    for output in &outputs {
        let data = TestHarness::get_audio_data(output);
        assert_eq!(data.len(), frames * 2);
        assert!(data.iter().all(|&x| (x - 1.0).abs() < 1e-6));
    }
}

#[test]
fn test_mult_parameters() {
    let mut node = MultNode::default();

    node.set_parameter_impl("output_count", tonband::graph::DataValue::Control(4.0));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter_impl("output_count") {
        assert_eq!(v, 4.0);
    } else {
        panic!("Failed to get output_count parameter");
    }
}
