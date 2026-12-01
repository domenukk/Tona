use tonband::{
    graph::{DataValue, GraphNode},
    modules::effects_processor::EffectsNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;
const TEST_FREQ: f32 = 440.0;

fn make_stereo_sine(frames: usize) -> Vec<f32> {
    (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect()
}

#[test]
fn test_effects_processor_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = EffectsNode::default();
    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_effects_processor_drive_changes_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let mut node_clean = EffectsNode::default();
    let audio_clean = harness.create_audio(&signal, 2);
    let out_clean = harness.process(&mut node_clean, vec![audio_clean], FRAMES);
    let data_clean = TestHarness::get_audio_data(&out_clean[0]);

    let mut node_driven = EffectsNode::default();
    node_driven.set_parameter("drive", DataValue::Control(1.0));
    let audio_driven = harness.create_audio(&signal, 2);
    let out_driven = harness.process(&mut node_driven, vec![audio_driven], FRAMES);
    let data_driven = TestHarness::get_audio_data(&out_driven[0]);

    let diff: f32 = data_clean
        .iter()
        .zip(data_driven.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / data_clean.len() as f32;
    assert!(
        diff > 0.001,
        "Drive should change the output, avg diff={diff}"
    );
}

#[test]
fn test_effects_processor_chorus_changes_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let mut node_clean = EffectsNode::default();
    let audio_clean = harness.create_audio(&signal, 2);
    let out_clean = harness.process(&mut node_clean, vec![audio_clean], FRAMES);
    let data_clean = TestHarness::get_audio_data(&out_clean[0]);

    let mut node_chorus = EffectsNode::default();
    node_chorus.set_parameter("chorus", DataValue::Control(1.0));
    let audio_chorus = harness.create_audio(&signal, 2);
    let out_chorus = harness.process(&mut node_chorus, vec![audio_chorus], FRAMES);
    let data_chorus = TestHarness::get_audio_data(&out_chorus[0]);

    let diff: f32 = data_clean
        .iter()
        .zip(data_chorus.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / data_clean.len() as f32;
    assert!(
        diff > 0.0001,
        "Chorus effect should change the output, avg diff={diff}"
    );
}
