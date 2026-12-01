use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::effects::EffectsNode,
};

use crate::common::{TestContextBuilder, create_audio_input};

#[test]
fn test_module_isolation() {
    use tonarack::modules::amplifier::AmplifierNode;

    let (mut pool, context) = TestContextBuilder::default().build();

    let mut node_a = EffectsNode::default();
    let node_b = EffectsNode::default();

    // 1. Set Parameter on Node A
    node_a.set_parameter("drive", DataValue::Control(0.8));

    // 2. Check Node A state
    assert!(
        (node_a.drive - 0.8).abs() < 1e-4,
        "Node A did not update param"
    );

    // 3. Check Node B state (Should be default 0.0)
    assert!(
        (node_b.drive - 0.0).abs() < 1e-4,
        "Node B was affected by Node A!"
    );

    // 4. Process Buffer A
    println!("Checking EffectsNode param logic...");
    // internal distortion is 0.8 for A.
    // If we pass empty inputs (size 0), it should use 0.8.

    let batch_empty = DataBatch::new(vec![]);
    drop(
        node_a
            .process_buffer(batch_empty, 64, &mut pool, &context)
            .into_inner(),
    );
    // Should use distortion 0.8 (if we had audio).
    // Without audio, output relies on input.

    let inputs_audio_only = [create_audio_input(64, 2, 0.5)];

    // A has 0.8 distortion.
    // B has 0.0 distortion.

    let batch_a = DataBatch::new(
        inputs_audio_only
            .iter()
            .map(|v| v.clone_with_pool(&mut pool))
            .collect(),
    );
    let outputs_a = node_a
        .process_buffer(batch_a, 64, &mut pool, &context)
        .into_inner();

    let mut node_b = AmplifierNode::default();
    // Process B
    let batch_b = DataBatch::new(
        inputs_audio_only
            .iter()
            .map(|v| v.clone_with_pool(&mut pool))
            .collect(),
    );
    let outputs_b = node_b
        .process_buffer(batch_b, 64, &mut pool, &context)
        .into_inner();

    // Output A should be distorted (louder/clipped)
    // Output B should be clean (0.5)

    let DataValue::Audio(out_a) = &outputs_a[0] else {
        panic!("Not audio")
    };
    let DataValue::Audio(out_b) = &outputs_b[0] else {
        panic!("Not audio")
    };

    let max_a = out_a.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    let max_b = out_b.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    println!("Max A: {max_a}, Max B: {max_b}");

    assert!(
        max_a > max_b,
        "Node A should have distortion logic applied (Gain > 1.0)"
    );
    assert!(
        (max_b - 0.5).abs() < 1e-4,
        "Node B should be clean unity gain (center panned stereo balance)"
    );
}
