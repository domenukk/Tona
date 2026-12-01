use audio_engine::{
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport,
    },
    modules::groove::GrooveNode,
};

#[test]
fn test_groove_parameters() {
    let mut node = GrooveNode::default();

    node.set_parameter("swing", DataValue::Control(0.5));
    if let Some(DataValue::Control(v)) = node.get_parameter("swing") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get swing parameter");
    }

    node.set_parameter("chance", DataValue::Control(0.8));
    if let Some(DataValue::Control(v)) = node.get_parameter("chance") {
        assert_eq!(v, 0.8);
    } else {
        panic!("Failed to get chance parameter");
    }
}

#[test]
fn test_groove_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = GrooveNode::default();

    let mut inputs = DataBatch::with_capacity_and_pool(6, &mut pool);
    inputs.push_with_pool(DataValue::None, &mut pool); // midi_in
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // swing
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // humanize
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // chance
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // ratchet
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // bypass

    let mut outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Midi(_out_buf)) = outputs.pop() {
        // Output is a MIDI buffer
    } else {
        panic!("Output is not midi");
    }
}

#[test]
fn test_groove_handle_message() {
    let mut node = GrooveNode::default();
    node.handle_message(GraphMessage::KillLowestPriorityVoice);
}
