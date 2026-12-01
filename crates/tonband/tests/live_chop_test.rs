#![cfg(feature = "super-nodes")]

use tonband::{
    DataBatch, DataValue, GraphNode, ProcessContext,
    buffer_pool::AudioBufferPool,
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphMessage,
    modules::sampler::SamplerNode,
};

#[test]
fn test_live_chopping_mpc_style() {
    let mut node: SamplerNode = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut sample_data = vec![0.0; 44_100];
    for (i, sample) in sample_data.iter_mut().enumerate() {
        *sample = if (i / 1000) % 2 == 0 { 0.5 } else { -0.5 };
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    assert_eq!(node.state.slices.len(), 0);

    let mut inputs = DataBatch::new(Vec::new());
    let evts = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];
    inputs.push(DataValue::Midi(AudioBufferPool::midi_from(evts)));
    node.process_buffer(inputs, 128, &mut pool, &context);
    for _ in 1..4 {
        let empty_inputs = DataBatch::new(Vec::new());
        node.process_buffer(empty_inputs, 128, &mut pool, &context);
    }

    // Call drop marker, which will read the playhead (around 512 for a 512 buffer!)
    node.handle_message(GraphMessage::DropMarker);

    assert_eq!(node.state.slices.len(), 2);
    // Since it's precise to current pos, let's just check it splits correctly
    assert!(node.state.slices[0].1 >= 512 && node.state.slices[0].1 <= 1024);
    assert_eq!(node.state.slices[0].0, 0);
    assert_eq!(node.state.slices[1].1, 44_100);

    let inputs2 = DataBatch::new(Vec::new());
    node.process_buffer(inputs2, 128, &mut pool, &context);
    for _ in 1..4 {
        let empty_inputs = DataBatch::new(Vec::new());
        node.process_buffer(empty_inputs, 128, &mut pool, &context);
    }

    node.handle_message(GraphMessage::DropMarker);

    assert_eq!(node.state.slices.len(), 3);
    assert!(node.state.slices[1].1 > node.state.slices[1].0);
    assert_eq!(node.state.slices[2].1, 44_100);

    let mut trigger_inputs = DataBatch::new(Vec::new());
    let trigger_evts = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 37,
            velocity: 1.0,
        }, // Pad 2 -> Note 37 -> idx 1
    }];
    trigger_inputs.push(DataValue::Midi(AudioBufferPool::midi_from(trigger_evts)));

    node.process_buffer(trigger_inputs, 128, &mut pool, &context);
    for _ in 1..2 {
        let empty_inputs = DataBatch::new(Vec::new());
        node.process_buffer(empty_inputs, 128, &mut pool, &context);
    }

    let v = &node
        .voices
        .iter()
        .find(|v| v.playing && v.note == 37)
        .unwrap();
    assert!(v.playing);
    assert!(v.slice_range.is_some());
    let expected_slice = (node.state.slices[1].0, node.state.slices[1].1);
    assert_eq!(v.slice_range.unwrap(), expected_slice);
    assert!(
        v.pos >= f64::from(node.state.slices[1].0) && v.pos < f64::from(node.state.slices[1].1)
    );
}
