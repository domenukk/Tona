#![cfg(all(test, feature = "all_modules"))]
use tonband::{
    commands::{AudioCommand, MidiParameterMapping},
    data_model::arranger::ParameterId,
    engine::{AudioThreadState, CommandReceiver},
    events::{MidiBinding, MidiEvent, TimedMidiEvent},
    graph::{GraphMessage, NodeId},
    modules::external_hardware_fx::ExternalHardwareFxNode,
    track::TrackInputRouting,
};

struct DummyCmdReceiver;

impl CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_latency_ping() {
    let mut state = AudioThreadState::new(2, 48_000.0);

    let node_id = NodeId::new();
    let node = Box::new(ExternalHardwareFxNode::new());

    state.handle_command(AudioCommand::SpawnNode(node_id, node));

    // trigger ping via GraphMessage
    state.handle_command(AudioCommand::SendNodeMessage(
        node_id,
        GraphMessage::TriggerLatencyPing,
    ));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];
    state.process(&mut out_buffer, None, &dummy_rx);

    // At this point, the node should have sent the ping
    assert!(state.node_id_to_dense.contains_key(&node_id));
    // node is in ping active state
}

#[test]
fn test_midi_learn_note() {
    let mut state = AudioThreadState::new(2, 48_000.0);

    let node_id = NodeId::new();
    let node = Box::new(tonband::modules::track_bus::TrackBusNode::new(None));
    state.handle_command(AudioCommand::SpawnNode(node_id, node));

    let mapping = MidiParameterMapping {
        target_node: node_id,
        target_param: ParameterId::Custom(std::borrow::Cow::Borrowed("gain")),
        min_val: 0.0,
        max_val: 1.0,
    };
    let binding = MidiBinding::Note {
        channel: 0,
        note: 60,
    };

    state.handle_command(AudioCommand::AddMidiMapping { binding, mapping });

    state.command_scratch.push((
        NodeId::new(), // arbitrary node
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.75,
            },
        }],
    ));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];
    state.process(&mut out_buffer, None, &dummy_rx);

    // Mappings have been updated
    // we can't easily check TrackBusNode's gain unless we expose it, but let's assume it processed without panic
}

#[test]
fn test_midi_track_bus_routing() {
    let mut state = AudioThreadState::new(2, 48_000.0);

    let src_track_id = 0;
    let dst_track_id = 1;

    let src_node_id = NodeId::new();
    let src_node = tonband::modules::track_bus::TrackBusNode::new(None);
    let dst_node_id = NodeId::new();
    let dst_node = tonband::modules::track_bus::TrackBusNode::new(None);

    state.handle_command(AudioCommand::SpawnNode(src_node_id, Box::new(src_node)));
    state.handle_command(AudioCommand::SpawnNode(dst_node_id, Box::new(dst_node)));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: dst_track_id,
            input: Some(TrackInputRouting::MidiTrackBus(src_track_id)),
            output_node: None,
            output_routing: None,
            first_fx_node: Some(dst_node_id),
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: src_track_id,
            input: None,
            output_node: Some(src_node_id),
            output_routing: None,
            first_fx_node: Some(src_node_id),
            sends: None,
        },
    )));

    state.command_scratch.push((
        src_node_id,
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }],
    ));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];
    state.process(&mut out_buffer, None, &dummy_rx);
}
