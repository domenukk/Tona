use audio_engine::modules::mult::MultNode;
use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::mult::{MULT_MIN_OUTPUTS, compute_mult_target_output_count},
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

const TEST_FRAMES: usize = 64;
const STEREO_CHANNELS: usize = 2;
const TEST_SAMPLE_VALUE: f32 = 0.77;
const EXPANDED_OUTPUT_COUNT: usize = 4;

#[test]
fn test_mult_split() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MultNode {
        output_count: EXPANDED_OUTPUT_COUNT,
    };
    let inputs = vec![create_audio_input(
        TEST_FRAMES,
        STEREO_CHANNELS,
        TEST_SAMPLE_VALUE,
    )];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), EXPANDED_OUTPUT_COUNT, "Expected 4 outputs");
    for i in 0..EXPANDED_OUTPUT_COUNT {
        let buf = expect_audio_output(&outputs, i, TEST_FRAMES, STEREO_CHANNELS);
        for s in buf {
            assert!((s - TEST_SAMPLE_VALUE).abs() < 1e-5);
        }
    }
}

#[test]
fn test_mult_dynamic_n_plus_one_and_zero_indexed_ports() {
    let node = MultNode::default();
    let def = node.definition();
    let out_names: Vec<&str> = def.outputs.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(out_names, vec!["out0", "out1"]);
    assert_eq!(compute_mult_target_output_count(None), MULT_MIN_OUTPUTS);
    assert_eq!(compute_mult_target_output_count(Some(0)), 2);
    assert_eq!(compute_mult_target_output_count(Some(1)), 3);
    assert_eq!(compute_mult_target_output_count(Some(2)), 4);
}
