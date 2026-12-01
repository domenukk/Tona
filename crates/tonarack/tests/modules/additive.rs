use audio_engine::data_model::NodeState;
use tonarack::{
    audio::graph::{DataValue, GraphNode},
    modules::additive::{AdditiveNode, AdditiveState},
};

#[test]
fn test_additive_parameter_setting() {
    let mut state = AdditiveState::default();

    // Test set and get
    state.set_parameter("mix", DataValue::Control(0.5));
    if let Some(DataValue::Control(v)) = state.get_parameter("mix") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get mix parameter");
    }

    state.set_parameter("attack", DataValue::Control(0.123));
    if let Some(DataValue::Control(v)) = state.get_parameter("attack") {
        assert_eq!(v, 0.123);
    } else {
        panic!("Failed to get attack parameter");
    }
}

#[test]
fn test_additive_process() {
    let (mut pool, context) = crate::common::TestContextBuilder::default().build();
    let mut node = AdditiveNode::default();
    let frames = 64;

    let midi_input = DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(Vec::<
        tonarack::core::data_model::TimedMidiEvent,
    >::new(
    )));
    let mix_input = DataValue::Control(1.0);
    let blur_input = DataValue::Control(0.0);

    let inputs = vec![midi_input, mix_input, blur_input];
    let inputs = audio_engine::graph::DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);

    if let DataValue::Audio(buf) = outputs.remove(0) {
        assert_eq!(buf.frames(), frames);
        pool.return_audio_buffer(buf);
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_additive_stub_methods() {
    let mut node = AdditiveNode::default();

    let active_voices = node.active_voices_impl();
    assert_eq!(active_voices, 0);

    let status = node.poll_status_impl();
    assert!(status.is_none());

    node.handle_message_impl(audio_engine::graph::GraphMessage::HardStop);
    let active_voices_after_stop = node.active_voices_impl();
    assert_eq!(active_voices_after_stop, 0);
}
