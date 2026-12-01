use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId},
    modules::drum_machine::DrumMachineNode,
};

#[test]
fn test_wire_connection_logic() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<tonarack::core::state::TonaRackState>(); // Added

    let graph = app.world().resource::<AudioGraph>();
    assert_eq!(graph.wires.len(), 0);

    let src_id = NodeId::default();
    let dst_id = NodeId::default();

    let world = app.world_mut();
    world.resource_scope::<tonarack::audio::graph::AudioGraph, _>(|world, mut graph| {
        world.resource_scope::<tonarack::core::state::TonaRackState, _>(|_, mut state| {
            tonarack::ui::ui_actions::spawn_connection(
                &mut graph,
                &mut state,
                src_id,
                "out".to_string(),
                dst_id,
                "in".to_string(),
            );
        });
    });

    let graph = app.world().resource::<AudioGraph>();
    assert_eq!(graph.wires.len(), 1);
    assert_eq!(graph.wires[0].source_node, src_id);
    assert_eq!(graph.wires[0].target_node, dst_id);
}

#[test]
fn test_drum_machine_audio_output() {
    use tonarack::{
        audio::graph::{DataValue, GraphNode},
        core::data_model::{MidiEvent, TimedMidiEvent},
    };

    // Unit test for DrumMachineNode processing
    let mut node = DrumMachineNode::default();
    let mut pool = tonarack::audio::graph::AudioBufferPool::new();

    // Inject MIDI Note On
    let midi_buf = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: 36, // Kick
            velocity: 1.0,
        },
    }];

    // Process
    let inputs = vec![DataValue::Midi(
        audio_engine::graph::AudioBufferPool::midi_from(midi_buf),
    )];
    let context = tonarack::audio::graph::ProcessContext::default();
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, 128, &mut pool, &context)
        .into_inner();

    // Verify
    assert_ne!(outputs.len(), 0);
    if let DataValue::Audio(buf) = &outputs[0] {
        assert_eq!(buf.as_raw().len(), 128 * 2); // Stereo
    } else {
        panic!("Expected Audio output");
    }
    // Smoke test passed (no panic)
}
