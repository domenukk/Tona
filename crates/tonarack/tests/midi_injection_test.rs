#[cfg(test)]
mod tests {
    use audio_engine::graph::ExecutionUnit;
    use bevy::prelude::*;
    use tonarack::{
        audio::{
            backend::{AudioCommand, AudioThreadState},
            graph::{DataValue, GraphNode, NodeId},
        },
        core::data_model::{MidiEvent, TimedMidiEvent},
        modules::midi_input::MidiInputNode,
    };
    use uuid::Uuid;

    #[test]
    fn test_verify_keyboard_input_fix() {
        // 1. Setup AudioThreadState
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        // We need a separate monitor channel for constructor
        let (monitor_tx, _monitor_rx) = crossbeam_channel::unbounded();
        let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

        // 2. Spawn two MidiInputNodes and connect them to force allocation
        let node_id1 = NodeId::default();
        let node_id2 = NodeId(Uuid::new_v4());
        let node1 = MidiInputNode::default();
        let node2 = MidiInputNode::default();

        let mut definitions = audio_engine::hashbrown::HashMap::new();
        definitions.insert(node_id1.into(), node1.definition());
        definitions.insert(node_id2.into(), node2.definition());

        cmd_tx
            .send(AudioCommand::SpawnNode(node_id1.into(), Box::new(node1)))
            .unwrap();
        cmd_tx
            .send(AudioCommand::SpawnNode(node_id2.into(), Box::new(node2)))
            .unwrap();

        cmd_tx
            .send(AudioCommand::UpdateTopology {
                wires: vec![audio_engine::commands::RenderWire {
                    source: node_id1.into(),
                    source_port: 0,
                    target: node_id2.into(),
                    target_port: 0,
                    feedback: false,
                }],
                execution_order: vec![vec![
                    ExecutionUnit::Node(node_id1.into()),
                    ExecutionUnit::Node(node_id2.into()),
                ]],
                definitions: definitions.into_iter().collect(),
                modulations: vec![],
            })
            .unwrap();

        // 3. Init buffers
        let mut output = vec![0.0; 256];
        state.process(&mut output, None, &cmd_rx);

        // 4. Send "InjectMidi" (The FIX)
        let events = vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }];

        cmd_tx
            .send(AudioCommand::InjectMidi(node_id1.into(), events.clone()))
            .unwrap();

        // 5. Process (defer final buffer cleanup until after inspecting midi_buffers)
        state.process_without_finish(&mut output, None, &cmd_rx);

        // 6. Verify Output
        let engine_id: audio_engine::graph::NodeId = node_id1.into();
        let dense_id = state.node_id_to_dense.get(&engine_id).copied().unwrap();
        let alloc = state.node_allocations[dense_id].as_ref().unwrap();

        // We need to find which buffer is output.
        // NodeDefinition outputs: [out, midi_out]

        // We check outputs[0] because it is the mandatory output of the node.
        let out_ref = alloc.outputs[0];
        let audio_engine::engine::BufferRef::Midi(midi_idx) = out_ref else {
            panic!("Expected Midi buffer in outputs");
        };

        let buffer = state.midi_buffers[midi_idx].as_ref().unwrap();
        let DataValue::Midi(midi_data) = buffer else {
            panic!("Expected Midi DataValue");
        };

        assert!(
            !midi_data.is_empty(),
            "InjectMidi should work for MidiInputNode!"
        );
        assert_eq!(midi_data[0].event, events[0].event);

        state.process_finish_only(&mut output);
    }
}
