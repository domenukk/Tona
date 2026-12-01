use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::spectral_demask::SpectralDemaskNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_spectral_demask_passthrough_without_sidechain() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SpectralDemaskNode::default();
    let frames = 64;

    let inputs = vec![create_audio_input(frames, 2, 0.5)];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    assert!(
        (out_buf[0] - 0.5).abs() < 1e-4,
        "Expected passthrough 0.5, got {}",
        out_buf[0]
    );
}

#[test]
fn test_spectral_demask_with_sidechain_carves_audio() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SpectralDemaskNode::default();
    let frames = 2048;
    let sr = context.sample_rate as f32;

    let mut main_pcm = Vec::with_capacity(frames * 2);
    let mut sc_pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let phase = 2.0 * std::f32::consts::PI * 1000.0 * (i as f32 / sr);
        let s = phase.sin();
        main_pcm.push(0.8 * s);
        main_pcm.push(0.8 * s);
        sc_pcm.push(0.9 * s);
        sc_pcm.push(0.9 * s);
    }

    let inputs = vec![
        tonarack::audio::graph::DataValue::Audio(audio_engine::graph::AudioBufferPool::audio_from(
            main_pcm, 2,
        )),
        tonarack::audio::graph::DataValue::Audio(audio_engine::graph::AudioBufferPool::audio_from(
            sc_pcm, 2,
        )),
        tonarack::audio::graph::DataValue::Control(1.0),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    let tail_peak = out_buf[frames..]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        tail_peak > 0.05 && tail_peak < 0.72,
        "Expected mid-band demasking attenuation below 0.72 on 0.8 peak 1kHz signal, got {tail_peak}"
    );
}
