use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::random::RandomNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_random_sample_and_hold() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = RandomNode::default();

    node.set_parameter("mode", DataValue::Control(0.0)); // SampleAndHold

    let frames = 64;
    let input_lin = 0.5;

    // First run with no trigger - should be zero
    let inputs = vec![
        create_audio_input(frames, 2, input_lin), // in
        create_audio_input(frames, 2, 0.0),       // trig
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    assert_eq!(out_buf[0], 0.0);

    // Second run with trigger - should hold input
    let inputs = vec![
        create_audio_input(frames, 2, input_lin),
        create_audio_input(frames, 2, 1.0), // trig
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    assert!(out_buf[0] > 0.49 && out_buf[0] < 0.51);
}

#[test]
fn test_random_perlin() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = RandomNode {
        mode: 2.0,
        rate: 100.0,
        ..Default::default()
    };

    let frames = 256;
    let inputs = DataBatch::new(vec![]);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    let mut diffs = 0;
    for i in 1..frames {
        if (out_buf[i * 2] - out_buf[(i - 1) * 2]).abs() > 0.00001 {
            diffs += 1;
        }
    }
    assert!(diffs > 0, "Perlin noise should change over time");
}
