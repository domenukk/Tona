use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphMessage,
    modules::{poly_synth::node::PolySynthNode, synth::SynthNode},
};

#[test]
fn test_synth_polyphony_limit() {
    let mut node = SynthNode::new(2); // pool size = 2 + 4 = 6 (4 steal fade-out headroom slots)
    for i in 0..6 {
        node.trigger(60 + i, 0);
    }
    assert_eq!(node.active_voices_impl(), 2);
    assert_eq!(node.voice_mgr.voices.iter().filter(|v| v.active).count(), 6);
    node.trigger(70, 0);
    // Logical non-dying polyphony stays capped at `max_voices == 2`, while the 6-slot pool
    // keeps up to 4 stolen voices fading out cleanly (`dying == true`).
    let active_non_dying = node
        .voice_mgr
        .voices
        .iter()
        .filter(|v| v.active && !v.dying)
        .count();
    assert_eq!(active_non_dying, 2);
    assert_eq!(node.active_voices_impl(), 2);
    assert_eq!(node.voice_mgr.voices.iter().filter(|v| v.active).count(), 6);
    assert_eq!(node.max_voices, 2);

    let node_large = SynthNode::new(16);
    assert_eq!(node_large.max_voices, 16);
}

#[test]
fn test_poly_synth_polyphony_limit() {
    use tonband::{
        buffer_pool::AudioBufferPool,
        graph::{DataBatch, GraphNode, ProcessContext},
        modules::poly_synth::node::STEAL_HEADROOM_VOICES,
    };

    let mut node = PolySynthNode::new(2);
    assert_eq!(node.max_voices, 2);
    // Voice pool pre-allocates `max_voices + STEAL_HEADROOM_VOICES` steal-headroom slots for click-free fade-out.
    assert_eq!(node.voices.len(), 2 + STEAL_HEADROOM_VOICES);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);
    node.handle_message_impl(GraphMessage::MidiEvent(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 62,
                velocity: 1.0,
            },
        },
    ]));
    let mut out0 = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
    out0.clear(&mut pool);
    assert_eq!(node.active_voices_impl(), 2);

    node.handle_message_impl(GraphMessage::MidiEvent(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 1.0,
        },
    }]));
    let ctx1 = ProcessContext::new(48_000.0, 2, 64);
    let mut out1 = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx1);
    out1.clear(&mut pool);
    assert_eq!(node.active_voices_impl(), 2);
    assert_eq!(node.sounding_voices_count(), 3);

    let node_large = PolySynthNode::new(8);
    let expected = if cfg!(target_os = "none") { 4 } else { 8 };
    assert_eq!(node_large.max_voices, expected);
    assert_eq!(node_large.voices.len(), expected + STEAL_HEADROOM_VOICES);
}

#[cfg(feature = "super-nodes")]
#[test]
fn test_sampler_polyphony_limit() {
    use tonband::modules::sampler::node::SamplerNode;
    let mut node = SamplerNode::new(2); // pool size = 2 + 8 = 10
    // The node initializes with pool size voices in the vec.
    assert_eq!(node.voices.len(), 10);
    assert_eq!(node.max_voices, 2);

    node.handle_message_impl(GraphMessage::TriggerPad(0));
    node.handle_message_impl(GraphMessage::TriggerPad(1));
    node.handle_message_impl(GraphMessage::TriggerPad(2));

    let node_large = SamplerNode::new(32);
    assert_eq!(node_large.max_voices, 32);
    assert_eq!(node_large.voices.len(), 40);
}
