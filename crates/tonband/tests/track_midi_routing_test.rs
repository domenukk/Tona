#![cfg(test)]
use tonband::{
    buffer_pool::AudioBufferPool,
    commands::{AudioCommand, TrackRoutingData},
    engine::{AudioThreadState, CommandReceiver},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        DataBatch, DataValue, ExecutionUnit, GraphNode, NodeDefinition, NodeId, PortDefinition,
        PortType, ProcessContext,
    },
    track::TrackInputRouting,
};

#[derive(Debug)]
struct ConstantMidiNode {
    is_source: bool,
}

impl GraphNode for ConstantMidiNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn is_generator(&self) -> bool {
        self.is_source
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "ConstantMidiNode".into(),
            inputs: vec![PortDefinition::new(
                "input",
                vec![tonband::graph::DataType::Midi],
                PortType::Optional,
                "",
            )],
            outputs: vec![PortDefinition::new(
                "output",
                vec![tonband::graph::DataType::Midi],
                PortType::Optional,
                "",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        let mut out = pool.get_midi_buffer();

        if self.is_source {
            out.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            });
        } else if let Some(DataValue::Midi(in_buf)) = inputs.get(0) {
            out.as_vec_mut().extend_from_slice(in_buf.as_vec());
        }

        let mut batch = pool.get_data_batch(1);
        batch.push_with_pool(DataValue::Midi(out), pool);
        batch
    }
}

struct DummyCmdReceiver;

impl CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_track_to_track_midi_routing() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let track2_in_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantMidiNode { is_source: true }),
    ));

    state.handle_command(AudioCommand::SpawnNode(
        track2_in_id,
        Box::new(ConstantMidiNode { is_source: false }),
    ));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: None,
            first_fx_node: None,
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: 2,
            input: Some(TrackInputRouting::MidiTrackBus(1)),
            output_node: None,
            output_routing: None,
            first_fx_node: Some(track2_in_id),
            sends: None,
        },
    )));

    let dummy_out_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        dummy_out_id,
        Box::new(ConstantMidiNode { is_source: false }),
    ));

    let all_wires = vec![tonband::commands::RenderWire {
        source: track2_in_id,
        source_port: 0,
        target: dummy_out_id,
        target_port: 0,
        feedback: false,
    }];

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: all_wires,
        execution_order: vec![
            vec![ExecutionUnit::Node(track1_out_id)],
            vec![ExecutionUnit::Node(track2_in_id)],
            vec![ExecutionUnit::Node(dummy_out_id)],
        ],
        definitions: vec![],
    });

    state.handle_command(AudioCommand::SetMasterOutput(Some(dummy_out_id)));
    state.handle_command(AudioCommand::ForceRebuild);

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];

    state.process_without_finish(&mut out_buffer, None, &dummy_rx);

    // Verify track2_in_id output
    let t2_dense = state.node_id_to_dense.get(&track2_in_id).copied().unwrap();
    let alloc2 = state.node_allocations[t2_dense].as_ref().unwrap();
    if let tonband::engine::BufferRef::Midi(idx) = alloc2.outputs[0] {
        let val2 = state.midi_buffers[idx].as_ref().unwrap();
        let events = val2.as_midi().unwrap().as_vec();
        assert_eq!(events.len(), 1);
        if let MidiEvent::NoteOn { note, .. } = events[0].event {
            assert_eq!(note, 60);
        } else {
            panic!("Expected NoteOn event");
        }
    } else {
        panic!("Expected MIDI buffer");
    }

    state.process_finish_only(&mut out_buffer);
}
