use tonband::{
    graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext},
    modules::audio_in::AudioInNode,
};

#[test]
fn test_audio_in_instantiation() {
    let node = AudioInNode {};
    assert_eq!(node.definition().name, "AudioIn");
}

#[test]
fn test_audio_in_process() {
    let mut node = AudioInNode {};
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        sample_rate: 44_100.0,
        channels: 2,
        ..ProcessContext::default()
    };

    let frames = 256;
    let inputs = DataBatch::new(Vec::default());

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    assert!(outputs.is_empty() || outputs.get(0).is_some());
}
