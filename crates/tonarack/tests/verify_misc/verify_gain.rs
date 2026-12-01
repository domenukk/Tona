use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, GraphNode},
    modules::amplifier::AmplifierNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_audio_buffer_lazy_gain() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer(64, 2);
    buf.fill(1.0);

    // Apply lazy gain
    buf.apply_gain(0.5);

    // as_raw should show unscaled data (but warn: this is "unsafe" if you expect scaled data)
    assert_eq!(
        buf.as_raw()[0],
        1.0,
        "as_raw should return internal buffer as-is"
    );
    assert_eq!(buf.gain, 0.5, "Gain should be applied");

    // Bake gain
    buf.bake_gain();

    assert_eq!(buf.as_raw()[0], 0.5, "baked buffer should be scaled");
    assert_eq!(buf.gain, 1.0, "gain should be reset to 1.0 after bake");
}

#[test]
fn test_audio_buffer_mix_gain() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut dest = pool.get_audio_buffer(64, 2);
    dest.fill(0.1); // Initial content

    let mut source = pool.get_audio_buffer(64, 2);
    source.fill(1.0);
    source.apply_gain(0.5); // Lazy gain on source

    dest.mix_from(&source, 0.5).unwrap();

    let raw = dest.as_raw();
    assert!(
        (raw[0] - 0.35).abs() < 1e-5,
        "Mix failed: got {}, expected 0.35",
        raw[0]
    );
}

#[test]
fn test_gain_node_integration() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = AmplifierNode::default();
    let frames = 64;

    // Input 1.0, Gain 0.5
    let inputs = vec![
        create_audio_input(frames, 2, 1.0),
        create_control_input(0.5),
    ];

    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // expect_audio_output applies gain manually if present
    let out = expect_audio_output(&outputs, 0, frames, 2);
    let expected = 0.5;
    assert!(
        (out[0] - expected).abs() < 0.1,
        "AmplifierNode failed: got {}, expected {} (smoothing reset on init)",
        out[0],
        expected
    );
}

#[test]
fn test_no_auto_baking_on_access() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer(64, 1);
    buf.fill(1.0);
    buf.apply_gain(0.5);

    // Initial state
    assert_eq!(buf.gain, 0.5);

    // as_raw_mut should NOT bake
    let raw = buf.as_raw_mut();
    assert_eq!(raw[0], 1.0);
    raw[0] = 2.0;

    // After access, gain should still be 0.5
    assert_eq!(buf.gain, 0.5);

    // access via get() should return EFFECTIVE value (applying lazy gain)
    // Raw 2.0 * Gain 0.5 = 1.0
    assert_eq!(buf.get(0, 0).unwrap(), 1.0);
}

#[test]
fn test_pool_not_empty_on_init() {
    let mut pool = tonarack::audio::graph::AudioBufferPool::new();
    let buf = pool.get_audio_buffer(64, 2);
    assert_eq!(buf.frames(), 64);
}
