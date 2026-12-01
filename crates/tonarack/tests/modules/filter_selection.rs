use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::filter_selection::FilterSelectionNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_filter_selection_lowpass() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = FilterSelectionNode::default();

    // Set parameters
    node.set_parameter("cutoff", tonarack::audio::graph::DataValue::Control(500.0));
    node.set_parameter("res", tonarack::audio::graph::DataValue::Control(0.0));
    // Usually state has a selected filter type parameter, for example 'type'
    // By default it should probably be lowpass or similar.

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
    let out_rms: f32 = (out_buf.iter().map(|s| s * s).sum::<f32>() / out_buf.len() as f32).sqrt();

    // The state variable filter should attenuate the high frequencies.
    assert!(
        out_rms < in_rms * 0.1,
        "Filter should attenuate high frequencies"
    );
}
