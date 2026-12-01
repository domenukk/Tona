use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    core::module::TonaRackModule,
    modules::timeline::{TimelineModule, TimelineNode},
};

use crate::common::TestContextBuilder;

const TEST_FRAMES: usize = 64;
const TRIGGER_ON: f32 = 1.0;
const TRIGGER_OFF: f32 = 0.0;

#[test]
fn test_timeline_module_metadata() {
    let module = TimelineModule;
    assert_eq!(module.name(), "Timeline");
    assert_eq!(module.category(), "Arrangement");
    let node = module.spawn_audio_node();
    assert_eq!(node.definition().name, "Timeline");
    let state = module.default_state();
    assert_eq!(state.typetag_name(), "Timeline");
}

#[test]
fn test_timeline_triggers() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = TimelineNode::default();

    // Inputs: [Play_Control, Stop_Control, Record_Control]
    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Control(TRIGGER_ON)); // Play trigger
    inputs.push(DataValue::Control(TRIGGER_OFF)); // Stop trigger
    inputs.push(DataValue::Control(TRIGGER_OFF)); // Record state

    let outputs = node
        .process_buffer(inputs, TEST_FRAMES, &mut pool, &context)
        .into_inner();
    assert_ne!(outputs.len(), 0);
    assert!(node.state.playing);

    // Stop trigger resets playing and position
    let mut stop_inputs = DataBatch::new(vec![]);
    stop_inputs.push(DataValue::Control(TRIGGER_OFF));
    stop_inputs.push(DataValue::Control(TRIGGER_ON));
    stop_inputs.push(DataValue::Control(TRIGGER_OFF));

    let stop_outputs = node
        .process_buffer(stop_inputs, TEST_FRAMES, &mut pool, &context)
        .into_inner();
    assert_ne!(stop_outputs.len(), 0);
    assert!(!node.state.playing);
    assert_eq!(node.state.current_position_beats, 0.0);
}
