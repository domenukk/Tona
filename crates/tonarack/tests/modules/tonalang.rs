use audio_engine::modules::tonalang::TonalangNode;
use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::tonalang::format_tonalang_preview,
};

use crate::common::{TestContextBuilder, create_control_input, expect_audio_output};

#[test]
fn test_tonalang_module_process_and_preview() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = TonalangNode::default();
    node.activate(44100.0, 64);

    let frames = 64;
    let inputs = vec![
        DataValue::None,
        DataValue::None,
        create_control_input(0.0),  // program
        create_control_input(3.0),  // recursion
        create_control_input(0.65), // macro_x
        create_control_input(0.45), // macro_y
        create_control_input(1.0),  // time_scale
        create_control_input(1.0),  // mix
        create_control_input(0.85), // gain
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();

    let out = expect_audio_output(&outputs, 0, frames, 2);
    let peak = out.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
    assert!(
        peak > 0.001,
        "Expected non-zero audio output from TonalangNode"
    );

    let preview = format_tonalang_preview(0, 3);
    assert!(preview.contains("WE HAVE TO GO DEEPER"));
    assert!(preview.contains("L3: SUB-GRAPH"));
    assert!(preview.contains("Tona(depth: 3)"));
}
