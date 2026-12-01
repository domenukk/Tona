use tonband::{
    graph::GraphNode,
    modules::dj_mixer::{DjMixerNode, DjStemMixerNode},
};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_dj_mixer_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjMixerNode::default();
    node.set_parameter("crossfader", harness.create_control(0.0)); // Deck A only
    node.set_parameter("master_volume", harness.create_control(1.0));
    node.reset();

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let in_audio = harness.create_audio(&signal, 2);

    // We pass Deck A and nothing to Deck B
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert!(!TestHarness::is_silent(&outputs[0]));

    let diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / signal.len() as f32;
    assert!(
        diff < 0.0001,
        "Expected transparent passthrough from Deck A when crossfader=0.0"
    );
}

#[test]
fn test_dj_stem_mixer() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjStemMixerNode::default();

    // Set gains: 1.0, 0.5, 0.0, 1.0
    node.set_parameter("gain_vocals", harness.create_control(1.0));
    node.set_parameter("gain_drums", harness.create_control(0.5));
    node.set_parameter("gain_bass", harness.create_control(0.0));
    node.set_parameter("gain_melody", harness.create_control(1.0));
    node.reset();

    let sig_voc: Vec<f32> = vec![1.0; FRAMES * 2];
    let sig_dru: Vec<f32> = vec![1.0; FRAMES * 2];
    let sig_bas: Vec<f32> = vec![1.0; FRAMES * 2];
    let sig_mel: Vec<f32> = vec![1.0; FRAMES * 2];

    let buf_voc = harness.create_audio(&sig_voc, 2);
    let buf_dru = harness.create_audio(&sig_dru, 2);
    let buf_bas = harness.create_audio(&sig_bas, 2);
    let buf_mel = harness.create_audio(&sig_mel, 2);

    let outputs = harness.process(&mut node, vec![buf_voc, buf_dru, buf_bas, buf_mel], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for val in out_data {
        // 1.0*1.0 + 1.0*0.5 + 1.0*0.0 + 1.0*1.0 = 2.5
        assert!((val - 2.5).abs() < 0.001, "Expected 2.5, got {val}");
    }
}
