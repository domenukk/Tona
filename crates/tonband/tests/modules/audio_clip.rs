use std::sync::Arc;

use tonband::{
    graph::{DataValue, GraphNode},
    modules::audio_clip::AudioClipNode,
};

use crate::harness::TestHarness;

#[test]
fn test_audio_clip_plays_sample() {
    let mut harness = TestHarness::new();
    let mut node = AudioClipNode::default();
    node.activate_impl(harness.sample_rate, 2048);

    // Create mock sample data (1 second of 440Hz sine wave)
    let sample_rate = 44_100.0;
    let frames = 44_100;
    let freq = 440.0;
    let sample_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * freq * 2.0 * core::f32::consts::PI / sample_rate).sin())
        .collect();

    node.sample_data = Some(Arc::new(sample_data));
    node.channels = 1;
    node.sample_rate = sample_rate;
    node.source_bpm = 120.0;
    node.target_bpm = 120.0;
    node.start_beat = 0.0;
    node.length_beats = 4.0;

    // Set parameters
    node.set_parameter("playing", DataValue::Control(1.0));

    // Create position input (0.0 beats)
    let frames = 2048;
    let pos_data = vec![0.0f32; frames];
    // Process multiple buffers to overcome vocoder latency
    let mut all_zeros = true;
    for _ in 0..20 {
        let pos_buf = harness.create_audio(&pos_data, 1);
        let outputs = harness.process(&mut node, vec![pos_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &v in &data {
            if v != 0.0 {
                all_zeros = false;
                break;
            }
        }
        if !all_zeros {
            break;
        }
    }
    assert!(!all_zeros, "Audio clip produced only zeros after 20 blocks");
}
