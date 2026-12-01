use tonband::{
    graph::{DataValue, GraphNode},
    modules::wfs::WavefieldSynthesisNode,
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
fn test_wfs_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavefieldSynthesisNode::default();
    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_wfs_position_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_x = |harness: &mut TestHarness, x: f32| -> Vec<f32> {
        let mut node = WavefieldSynthesisNode::default();
        node.set_parameter("x", DataValue::Control(x));
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_left = process_with_x(&mut harness, -5.0);
    let out_right = process_with_x(&mut harness, 5.0);

    let diff: f32 = out_left
        .iter()
        .zip(out_right.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_left.len() as f32;
    assert!(
        diff > 0.0001,
        "Different X positions should produce different output, avg diff={diff}"
    );
}
