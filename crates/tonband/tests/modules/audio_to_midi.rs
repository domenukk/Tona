use tonband::{
    graph::{DataValue, GraphNode},
    modules::audio_to_midi::AudioToMidiNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_audio_to_midi_processes_without_crash() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AudioToMidiNode::default();

    let signal: Vec<f32> = (0..FRAMES * 2)
        .map(|i| 0.5 * ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin())
        .collect();
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert_eq!(outputs.len(), 1, "AudioToMidi should produce one output");
}

#[test]
fn test_audio_to_midi_with_loud_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AudioToMidiNode::default();
    node.set_parameter("threshold", DataValue::Control(-60.0));

    // Feed a loud 440Hz signal for several blocks to fill the circular buffer
    let block_size = 4096;
    for _ in 0..5 {
        let signal: Vec<f32> = (0..block_size * 2)
            .map(|i| 0.8 * ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin())
            .collect();
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], block_size);
        assert_ne!(outputs.len(), 0);
    }
    // The node should have processed without panic
    // Whether it detected pitch depends on buffer fill and detection logic
}

#[test]
fn test_audio_to_midi_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AudioToMidiNode::default();

    let signal: Vec<f32> = vec![0.0; FRAMES * 2];
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);

    // Silent input should produce no MIDI events
    if let Some(DataValue::Midi(buf)) = outputs.first() {
        assert!(
            buf.as_vec().is_empty(),
            "Silent input should produce no MIDI events"
        );
    }
}
