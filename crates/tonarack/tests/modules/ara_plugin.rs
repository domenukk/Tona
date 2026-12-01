use audio_engine::modules::ara_plugin::AraPluginNode;
use tonarack::audio::{
    buffer_pool::AudioBufferPool,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
};

#[test]
fn test_ara_plugin_parameters() {
    let mut node = AraPluginNode::default();

    // The AraPluginNode doesn't have explicitly defined audio_node parameters.
    // We test that get/set on an arbitrary parameter behaves correctly (does not panic and returns None).
    node.set_parameter("dummy", DataValue::Control(1.0));
    assert!(node.get_parameter("dummy").is_none());
}

#[test]
fn test_ara_plugin_process() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = AraPluginNode::default();

    // Ensure it is active
    node.is_active = true;

    let frames = 64;
    let mut input_buf = pool.get_audio_buffer(frames, 2);

    // Fill with some data
    for i in 0..frames {
        input_buf.as_raw_mut()[i] = (i as f32) * 0.01;
    }

    let mut inputs = DataBatch::default();
    inputs.push(DataValue::Audio(input_buf));

    let output = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_eq!(output.len(), 1);
    if let DataValue::Audio(out_buf) = &output[0] {
        assert_eq!(out_buf.channels(), 2);
        for i in 0..frames {
            assert_eq!(out_buf.as_raw()[i], (i as f32) * 0.01);
        }
    } else {
        panic!("Expected audio output from AraPluginNode");
    }
}

#[test]
fn test_ara_plugin_inactive_process() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = AraPluginNode::default();

    // Set to inactive
    node.is_active = false;

    let frames = 64;
    let mut input_buf = pool.get_audio_buffer(frames, 2);

    for i in 0..frames {
        input_buf.as_raw_mut()[i] = (i as f32) * 0.01;
    }

    let mut inputs = DataBatch::default();
    inputs.push(DataValue::Audio(input_buf));

    let output = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_eq!(output.len(), 1);
    if let DataValue::Audio(out_buf) = &output[0] {
        assert_eq!(out_buf.channels(), 2);
        for i in 0..frames {
            // When inactive, it is still configured as passthrough in the current code
            assert_eq!(out_buf.as_raw()[i], (i as f32) * 0.01);
        }
    } else {
        panic!("Expected audio output from AraPluginNode");
    }
}

#[test]
fn test_ara_plugin_stubs() {
    let mut node = AraPluginNode::default();

    // AraPluginNode uses default fallbacks for these methods.
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
    assert!(node.get_midi_output().is_none());
}
