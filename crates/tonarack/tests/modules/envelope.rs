use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode},
    core::{
        data_model::{MidiEvent, TimedMidiEvent},
        module::TonaRackModule,
    },
    modules::envelope::{EnvelopeModule, EnvelopeNode},
};

use crate::common::{TestContextBuilder, create_control_input, expect_audio_output};

const TEST_FRAMES: usize = 64;
const MIDDLE_C_NOTE: u8 = 60;
const DEFAULT_ATTACK_SECS: f32 = 0.1;
const UPDATED_ATTACK_SECS: f32 = 0.5;
const UPDATED_DECAY_SECS: f32 = 0.2;
const UPDATED_SUSTAIN: f32 = 0.8;
const UPDATED_RELEASE_SECS: f32 = 1.5;
const DEFAULT_SUSTAIN: f32 = 0.5;
const DEFAULT_RELEASE_SECS: f32 = 0.5;

#[test]
fn test_envelope_module_metadata() {
    let module = EnvelopeModule;
    assert_eq!(module.name(), "Envelope");
    assert_eq!(module.category(), "Modulation");
    assert_ne!(module.documentation(), "");
    let node = module.spawn_audio_node();
    assert_eq!(node.definition().name, "Envelope");
    let state = module.default_state();
    assert_eq!(state.typetag_name(), "Envelope");
}

#[test]
fn test_envelope_parameters() {
    let mut node = EnvelopeNode::default();

    if let Some(DataValue::Control(v)) = node.get_parameter("attack") {
        assert_eq!(v, DEFAULT_ATTACK_SECS);
    } else {
        panic!("Expected attack parameter");
    }

    node.set_parameter("attack", DataValue::Control(UPDATED_ATTACK_SECS));
    node.set_parameter("decay", DataValue::Control(UPDATED_DECAY_SECS));
    node.set_parameter("sustain", DataValue::Control(UPDATED_SUSTAIN));
    node.set_parameter("release", DataValue::Control(UPDATED_RELEASE_SECS));

    if let Some(DataValue::Control(v)) = node.get_parameter("attack") {
        assert_eq!(v, UPDATED_ATTACK_SECS);
    } else {
        panic!("Expected updated attack parameter");
    }
    if let Some(DataValue::Control(v)) = node.get_parameter("decay") {
        assert_eq!(v, UPDATED_DECAY_SECS);
    } else {
        panic!("Expected updated decay parameter");
    }
    if let Some(DataValue::Control(v)) = node.get_parameter("sustain") {
        assert_eq!(v, UPDATED_SUSTAIN);
    } else {
        panic!("Expected updated sustain parameter");
    }
    if let Some(DataValue::Control(v)) = node.get_parameter("release") {
        assert_eq!(v, UPDATED_RELEASE_SECS);
    } else {
        panic!("Expected updated release parameter");
    }

    node.set_parameter("invalid_param", DataValue::Control(1.0));
    let none = node.get_parameter("invalid_param");
    assert!(none.is_none());
}

#[test]
fn test_envelope_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = EnvelopeNode::default();

    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: MIDDLE_C_NOTE,
            velocity: 1.0,
        },
    };

    let midi_buf = AudioBufferPool::midi_from(vec![note_on]);

    let inputs = vec![
        DataValue::Midi(midi_buf),
        create_control_input(DEFAULT_ATTACK_SECS),
        create_control_input(DEFAULT_ATTACK_SECS),
        create_control_input(DEFAULT_SUSTAIN),
        create_control_input(DEFAULT_RELEASE_SECS),
    ];

    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, TEST_FRAMES, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);

    let audio_out = expect_audio_output(&outputs, 0, TEST_FRAMES, context.channels);
    assert_eq!(audio_out.len(), TEST_FRAMES * context.channels);

    let max_val = audio_out.iter().fold(0.0f32, |a, &b| a.max(b));
    assert!(max_val > 0.0, "Envelope did not rise during attack phase");
}

#[test]
fn test_envelope_stub_methods() {
    let mut node = EnvelopeNode::default();

    let status = node.poll_status();
    assert!(status.is_none());

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let (mut pool, context) = TestContextBuilder::default().build();

    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: MIDDLE_C_NOTE,
            velocity: 1.0,
        },
    };
    let midi_buf = AudioBufferPool::midi_from(vec![note_on]);

    let inputs = vec![
        DataValue::Midi(midi_buf),
        create_control_input(DEFAULT_ATTACK_SECS),
        create_control_input(DEFAULT_ATTACK_SECS),
        create_control_input(DEFAULT_SUSTAIN),
        create_control_input(DEFAULT_RELEASE_SECS),
    ];

    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, TEST_FRAMES, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);

    let voices_active = node.active_voices();
    assert_eq!(voices_active, 1);

    node.reset();
    let voices_reset = node.active_voices();
    assert_eq!(voices_reset, 0);
    assert!(node.envelope.is_idle());
    assert!(node.dahdsr.is_idle());
}
