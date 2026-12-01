use audio_engine::modules::wasm_dsp::WasmDspNode;
use tonarack::audio::graph::{DataBatch, GraphNode};

use crate::common::{TestContextBuilder, create_audio_input};

#[test]
fn test_wasm_dsp_default_no_panic() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = WasmDspNode::default();
    let frames = 64;

    let inputs = vec![
        create_audio_input(frames, 2, 0.5), // Audio input
    ];

    // Process buffer should not panic even if no WASM is loaded.
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();

    // Verify it returns a buffer.
    assert_ne!(outputs.len(), 0);
}
