use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::wfs::WavefieldSynthesisNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_wfs_output_non_zero() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = WavefieldSynthesisNode::default();
    let frames = 64;

    // WFS has ~257 samples delay (2m at 343m/s). 5 blocks * 64 frames = 320 frames > 257.
    let mut non_zero_found = false;
    for _ in 0..10 {
        let inputs = vec![
            create_audio_input(frames, 1, 0.5), // Mono input
        ];

        let outputs = node
            .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, context.channels);

        if out_buf.iter().any(|&x| x != 0.0) {
            non_zero_found = true;
            break;
        }
    }

    assert!(non_zero_found, "Expected non-zero output after 10 blocks");
}
