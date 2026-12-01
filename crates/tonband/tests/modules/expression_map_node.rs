#![cfg(feature = "all_modules")]

use tonband::{
    data_model::expression_map::{Articulation, ArticulationTrigger, ExpressionMap, KeyswitchMode},
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::expression_map_node::ExpressionMapNode,
};

#[test]
fn test_expression_map_node_process() {
    let mut map = ExpressionMap::new("Test Map");
    map.add_articulation(Articulation {
        name: "Octave Up".to_string(),
        trigger: ArticulationTrigger::KeySwitch { note: 24 }, // C0
        color_index: 1,
        note_offset: 12,
        velocity_offset: 10,
        mode: KeyswitchMode::Latch,
    });

    let mut node = ExpressionMapNode { map };
    let mut pool = AudioBufferPool::new();
    let mut midi_in_buffer = pool.get_midi_buffer();

    // Send KeySwitch to activate "Octave Up"
    midi_in_buffer.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 24,
            velocity: 1.0,
        },
    });

    // Send a normal note to be shifted
    midi_in_buffer.as_vec_mut().push(TimedMidiEvent {
        timing: 100,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.5,
        },
    });

    let inputs = vec![DataValue::Midi(midi_in_buffer)];
    let context = ProcessContext::default();

    let outputs = node
        .process_buffer(DataBatch::new(inputs), 512, &mut pool, &context)
        .into_inner();

    let midi_out_val = outputs.into_iter().next().unwrap();
    if let DataValue::Midi(midi_out_buffer) = midi_out_val {
        let events = midi_out_buffer.as_vec();
        assert_eq!(events.len(), 2);

        match events[1].event {
            MidiEvent::NoteOn { note, velocity, .. } => {
                assert_eq!(note, 72); // 60 + 12
                assert!((velocity - (0.5 + 10.0 / 127.0)).abs() < 0.001);
            }
            _ => panic!("Expected NoteOn event"),
        }
    } else {
        panic!("Expected Midi output");
    }
}
