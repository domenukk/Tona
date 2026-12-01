use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::loudness_normalizer::LoudnessNormalizerNode,
};

use crate::common::TestContextBuilder;

#[test]
fn test_loudness_normalizer_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = LoudnessNormalizerNode::default();
    node.activate(44_100.0, 64);

    let frames = 64;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..(frames * 2) {
        in_buf.as_raw_mut()[i] = ((i as f32) * 0.1).sin() * 0.25;
    }

    let batch = DataBatch::new(vec![DataValue::Audio(in_buf)]);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    if let Some(DataValue::Audio(out_buf)) = outputs.first() {
        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "Loudness Normalizer output samples must be finite"
        );
    }
    node.reset();
}
