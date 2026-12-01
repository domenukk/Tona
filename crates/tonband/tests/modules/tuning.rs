use tonband::{
    DataBatch, DataValue, GraphNode, ProcessContext,
    buffer_pool::AudioBufferPool,
    data_model::NodeState,
    events::{MidiEvent, TimedMidiEvent},
    modules::tuning_node::TuningNode,
};

#[test]
fn test_tuning_node_mpe_allocation() {
    let mut node = TuningNode::default();
    let scl = "! 19-TET\n!\n19-TET Test\n19\n!\n63.1578947\n126.315789\n189.473684\n252.631578\n315.789473\n378.947368\n442.105263\n505.263157\n568.421052\n631.578947\n694.736842\n757.894736\n821.052631\n884.210526\n947.368421\n1010.526315\n1073.68421\n1136.84210\n2/1\n";

    // Use public API to set parameter
    node.state.set_string_parameter("scl_data", scl);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::default();

    let mut in_midi = pool.get_midi_buffer();
    in_midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Midi(in_midi));

    let out_batch = node.process_buffer(batch, 100, &mut pool, &ctx);
    let out_midi = out_batch.get(0).unwrap().as_midi().unwrap();

    // We expect 2 events: A PitchBend followed by a NoteOn on MPE channel 1
    assert_eq!(out_midi.len(), 2);

    let evt1 = out_midi[0];
    let evt2 = out_midi[1];

    match evt1.event {
        MidiEvent::PitchBend { channel, value } => {
            assert_eq!(channel, 1);
            assert!(value != 0.0);
        }
        _ => panic!("Expected PitchBend first"),
    }

    match evt2.event {
        MidiEvent::NoteOn {
            channel,
            note,
            velocity,
        } => {
            assert_eq!(channel, 1);
            assert_eq!(note, 60);
            assert!((velocity - 1.0).abs() < f32::EPSILON);
        }
        _ => panic!("Expected NoteOn second"),
    }
}
