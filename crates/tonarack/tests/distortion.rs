use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::distortion::DistortionNode,
};

#[test]
fn test_distortion_instantiation() {
    let node = DistortionNode::default();
    let def = node.definition();
    assert!(def.inputs.iter().any(|p| p.name == "drive"));
    assert!(def.inputs.iter().any(|p| p.name == "mix"));
    assert!(def.inputs.iter().any(|p| p.name == "gain"));
}

#[test]
fn test_distortion_processing_no_oversample() {
    let mut node = DistortionNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("drive", DataValue::Control(0.5));
    node.set_parameter("output_gain", DataValue::Control(1.0));

    let frames = 64;
    let mut pool = AudioBufferPool::new();
    let mut inputs = DataBatch::new(Vec::new());

    // Create sine wave input
    let mut buffer = pool.get_audio_buffer(frames, 2);
    let raw = buffer.as_raw_mut();
    for i in 0..frames {
        let t = i as f32 / 44100.0;
        let val = (t * 440.0 * 2.0 * std::f32::consts::PI).sin();
        raw[i * 2] = val;
        raw[i * 2 + 1] = val;
    }
    inputs.push(DataValue::Audio(buffer));

    let context = ProcessContext::default();

    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_ne!(outputs.len(), 0);
    if let DataValue::Audio(out_buf) = &outputs[0] {
        assert_eq!(out_buf.frames(), frames);
        let raw_out = out_buf.as_raw();
        // Check for distortion (hard to check exactly, but check not silent and clipped)
        let max_val = raw_out.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(max_val > 0.0);
        assert!(max_val <= 1.05); // Output output_gain is 1.0, tanh <= 1.0. slight tolerance.
    }
    outputs.clear(&mut pool);
}

#[test]
fn test_distortion_processing_oversample() {
    let mut node = DistortionNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("drive", DataValue::Control(0.8));
    node.set_parameter("output_gain", DataValue::Control(1.0));

    let frames = 64;
    let mut pool = AudioBufferPool::new();
    let mut inputs = DataBatch::new(Vec::new());

    // Input
    let buffer = pool.get_audio_buffer(frames, 2);
    inputs.push(DataValue::Audio(buffer)); // Silent input first for state init?

    let context = ProcessContext::default();

    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    // Check output
    if let DataValue::Audio(out_buf) = &outputs[0] {
        assert_eq!(out_buf.frames(), frames);
    }
    outputs.clear(&mut pool);
}
