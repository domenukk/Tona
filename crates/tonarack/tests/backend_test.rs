use std::sync::{Arc, Mutex};

use audio_engine::graph::ExecutionUnit;
use bevy::prelude::*;
use crossbeam_channel::unbounded;
use tonarack::{
    audio::{
        backend::{AudioCommand, AudioThreadState},
        graph::{
            AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, NodeDefinition, NodeId,
            ProcessContext,
        },
    },
    core::data_model::{MidiEvent, TimedMidiEvent},
};

// --- Test Node Infrastructure ---

#[derive(Debug, Clone)]
struct TestMessage(String);

#[derive(Debug)]
struct CommandSpyNode {
    pub received_messages: Arc<Mutex<Vec<String>>>,
    pub received_midi: Arc<Mutex<Vec<TimedMidiEvent>>>,
    pub float_param: Arc<Mutex<f32>>,
}

impl CommandSpyNode {
    fn new() -> Self {
        Self {
            received_messages: Arc::new(Mutex::new(Vec::new())),
            received_midi: Arc::new(Mutex::new(Vec::new())),
            float_param: Arc::new(Mutex::new(0.0)),
        }
    }
}

impl GraphNode for CommandSpyNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "BackendTest".into(),
            inputs: vec![audio_engine::graph::PortDefinition::new(
                "midi",
                vec![audio_engine::graph::DataType::Midi],
                false.into(),
                "",
            )],
            outputs: vec![],
        }
    }

    fn handle_message(&mut self, message: GraphMessage) {
        match message {
            GraphMessage::Custom(msg) => {
                println!("Received custom message: {msg:?}");
                if let Some(test_msg) = msg.as_any().downcast_ref::<TestMessage>() {
                    println!("Downcast success: {test_msg:?}");
                    // NOLINT: lock() only errors if a prior panic poisoned the mutex; then the test has already failed and dropping this message is harmless.
                    if let Ok(mut lock) = self.received_messages.lock() {
                        lock.push(test_msg.0.clone());
                    }
                } else {
                    eprintln!("Downcast failed for message: {msg:?}");
                }
            }
            GraphMessage::MidiEvent(events) => {
                // NOLINT: lock() only errors if a prior panic poisoned the mutex; then the test has already failed and dropping these events is harmless.
                if let Ok(mut lock) = self.received_midi.lock() {
                    lock.extend(events);
                }
            }
            _ => {
                eprintln!("Received other message: {message:?}");
            }
        }
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if name == "test_param"
            && let Some(v) = value.as_control()
            && let Ok(mut lock) = self.float_param.lock()
        {
            *lock = v;
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        // Check for MIDI input (injected or wired)
        // inputs is a DataBatch (Vec<DataValue>)
        if !inputs.is_empty() {
            // We can check the first item
            if let Some(val) = inputs.first()
                && let DataValue::Midi(buf) = val
                && let Ok(mut lock) = self.received_midi.lock()
            {
                lock.extend_from_slice(buf);
            }
            // Clear inputs for hygiene
            inputs.clear(pool);
        }
        inputs
    }
}

#[test]
fn test_backend_commands() {
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);
    let (tx, rx) = unbounded();

    // 1. Spawning
    let node_id = NodeId::default();
    let spy_node = CommandSpyNode::new();

    // Keep handles to verify state
    let messages = spy_node.received_messages.clone();
    let midi_store = spy_node.received_midi.clone();
    let param_store = spy_node.float_param.clone();

    let mut definitions = audio_engine::hashbrown::HashMap::new();
    definitions.insert(node_id.into(), spy_node.definition());

    tx.send(AudioCommand::SpawnNode(node_id.into(), Box::new(spy_node)))
        .unwrap();

    tx.send(AudioCommand::UpdateTopology {
        wires: vec![],
        execution_order: vec![vec![ExecutionUnit::Node(node_id.into())]],
        definitions: definitions.into_iter().collect(),
        modulations: vec![],
    })
    .unwrap();

    // 2. Test SendNodeMessage
    let msg = TestMessage("Hello Backend".to_string());
    tx.send(AudioCommand::SendNodeMessage(
        node_id.into(),
        GraphMessage::Custom(std::sync::Arc::new(msg)),
    ))
    .unwrap();

    {
        // Must process one block to handle commands from channel
        let mut output_buf = vec![0.0; 256];
        state.process(&mut output_buf, None, &rx);

        let first_msg = {
            let lock = messages.lock().unwrap();
            assert_eq!(lock.len(), 1);
            lock[0].clone()
        };
        assert_eq!(first_msg, "Hello Backend");
    }

    // 3. Test UpdateParam
    tx.send(AudioCommand::UpdateParam(
        node_id.into(),
        "test_param".to_string().into(),
        42.0,
    ))
    .unwrap();

    {
        // Process again to handle commands
        let mut output_buf = vec![0.0; 256];
        state.process(&mut output_buf, None, &rx);

        let lock = param_store.lock().unwrap();
        assert!((*lock - 42.0).abs() < 0.001);
        drop(lock);
    }

    let midi_events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.5,
        },
    }];
    tx.send(AudioCommand::InjectMidi(node_id.into(), midi_events))
        .unwrap();

    // Must run `process` to flush pending MIDI
    let frames = 128;
    let mut output_buf = vec![0.0; frames * 2];
    state.process(&mut output_buf, None, &rx);

    {
        let lock = midi_store.lock().unwrap();
        assert_eq!(lock.len(), 1);
        if let MidiEvent::NoteOn { note, .. } = lock[0].event {
            assert_eq!(note, 60);
        } else {
            panic!("Wrong event type");
        }
    }
}
