use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::ladder_filter::LadderFilterNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_ladder_filter_lowpass() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = LadderFilterNode::default();

    // Set parameters
    // Low cutoff to filter out high freq
    node.set_parameter("cutoff", tonarack::audio::graph::DataValue::Control(500.0));
    node.set_parameter("reso", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter("drive", tonarack::audio::graph::DataValue::Control(0.0));

    let frames = 64;
    // Create high frequency input (e.g. 10kHz sine)
    let mut high_freq_buf = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / 44100.0;
        let s = (t * 10000.0 * std::f32::consts::TAU).sin();
        high_freq_buf.push(s);
        high_freq_buf.push(s);
    }

    // Process a few blocks to settle
    for _ in 0..10 {
        let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(
            audio_engine::graph::AudioBufferPool::audio_from(high_freq_buf.clone(), 2),
        )]);
        node.process_buffer(batch, frames, &mut pool, &context)
            .return_to_pool(&mut pool);
    }

    // Check attenuation
    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(
        audio_engine::graph::AudioBufferPool::audio_from(high_freq_buf.clone(), 2),
    )]);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // RMS of input
    let in_rms: f32 =
        (high_freq_buf.iter().map(|s| s * s).sum::<f32>() / high_freq_buf.len() as f32).sqrt();
    // RMS of output
    let out_rms: f32 = (out_buf.iter().map(|s| s * s).sum::<f32>() / out_buf.len() as f32).sqrt();

    println!("Input RMS: {in_rms}, Output RMS: {out_rms}");

    // Expect significant attenuation (e.g. < 0.1 of input)
    assert!(
        out_rms < in_rms * 0.1,
        "Ladder filter should attenuate high frequencies"
    );
}
