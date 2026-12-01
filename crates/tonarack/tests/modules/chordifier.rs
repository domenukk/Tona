use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::chordifier::ChordifierNode,
};
use tonarack::{core::module::TonaRackModule, modules::chordifier::ChordifierModule};

#[test]
fn test_chordifier_module_metadata() {
    let module = ChordifierModule;
    assert_eq!(module.name(), "Chordifier");
    assert_eq!(module.category(), "Logic");
    assert_ne!(module.documentation().len(), 0);

    let state = module.default_state();
    assert!(
        state
            .as_any()
            .downcast_ref::<audio_engine::modules::chordifier::ChordifierState>()
            .is_some()
    );

    let audio_node = module.spawn_audio_node();
    assert_eq!(audio_node.definition().name, "Chordifier");
}

#[test]
fn test_chordifier_parameters() {
    let mut node = ChordifierNode::default();

    node.set_parameter("scheme", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("scheme") {
        assert_eq!(v, 1.0);
    } else {
        panic!("Failed to get scheme parameter");
    }

    node.set_parameter("inversion", DataValue::Control(-1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("inversion") {
        assert_eq!(v, -1.0);
    } else {
        panic!("Failed to get inversion parameter");
    }

    node.set_parameter("strum", DataValue::Control(50.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("strum") {
        assert_eq!(v, 50.0);
    } else {
        panic!("Failed to get strum parameter");
    }

    node.set_parameter("vel_spread", DataValue::Control(0.5));
    if let Some(DataValue::Control(v)) = node.get_parameter("vel_spread") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get vel_spread parameter");
    }

    node.set_parameter("humanize", DataValue::Control(0.2));
    if let Some(DataValue::Control(v)) = node.get_parameter("humanize") {
        assert_eq!(v, 0.2);
    } else {
        panic!("Failed to get humanize parameter");
    }
}

#[test]
fn test_chordifier_process() {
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
    let mut node = ChordifierNode::default();

    let mut midi_in = pool.get_midi_buffer();
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let inputs = vec![
        DataValue::Midi(midi_in),
        DataValue::Control(0.0), // scheme
        DataValue::Control(0.0), // inversion
        DataValue::Control(0.0), // strum
        DataValue::Control(0.0), // vel_spread
        DataValue::Control(0.0), // humanize
    ];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Midi(midi_out)) = outputs.pop() {
        let events = midi_out.as_vec();
        assert!(!events.is_empty(), "Expected MIDI output events");

        let mut has_base = false;
        for event in events {
            if let MidiEvent::NoteOn { note, .. } = event.event
                && note == 60
            {
                has_base = true;
            }
        }
        assert!(has_base, "Base note not present");
    } else {
        panic!("Expected MIDI output");
    }
}

#[test]
fn test_chordifier_mocks() {
    let mut node = ChordifierNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
