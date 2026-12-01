use tonband::{
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::tonalang::TonalangNode,
};

#[test]
fn test_tonalang_recursive_depths_and_midi_transposition() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        playing: true,
        bpm: 132.0,
        ..Default::default()
    };
    let mut context = ProcessContext::new(DEFAULT_SAMPLE_RATE, 2, 0);
    context.transport = &transport;

    let mut node = TonalangNode::default();
    node.activate(f64::from(DEFAULT_SAMPLE_RATE), 256);

    let mut midi_in = pool.get_midi_buffer();
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    });

    let batch = DataBatch::new(vec![
        DataValue::None,
        DataValue::Midi(midi_in),
        DataValue::Control(1.0), // BerlinSubgraph
        DataValue::Control(4.0), // recursion depth 4 ("Inception")
        DataValue::Control(0.75),
        DataValue::Control(0.60),
        DataValue::Control(2.0),
        DataValue::Control(1.0),
        DataValue::Control(0.9),
    ]);

    let outputs = node
        .process_buffer(batch, 256, &mut pool, &context)
        .into_inner();
    assert_eq!(outputs.len(), 5);
    assert_eq!(node.root_midi, 60);

    if let DataValue::Audio(ref out) = outputs[0] {
        let rms =
            (out.as_raw().iter().map(|s| s * s).sum::<f32>() / out.as_raw().len() as f32).sqrt();
        assert!(
            rms > 0.005,
            "Expected audible recursive Tona output, got rms={rms}"
        );
    } else {
        panic!("Expected Audio on out port");
    }
}
