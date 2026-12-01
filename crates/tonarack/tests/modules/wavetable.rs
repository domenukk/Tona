use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::wavetable::WavetableNode,
}; // Adjust path if needed

#[test]
fn test_wavetable_basic() {
    let mut node = WavetableNode::default();
    let frames = 128;
    let mut pool = tonarack::audio::graph::AudioBufferPool::new();

    // Setup Context
    let context = ProcessContext::default();

    // Set Freq
    node.set_parameter("freq", DataValue::Control(440.0));
    // Set Morph
    node.set_parameter("morph", DataValue::Control(0.0)); // Sine

    // Process
    let inputs = DataBatch::new(vec![]);
    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_ne!(outputs.len(), 0);
    let out_val = outputs.remove(0);

    if let DataValue::Audio(buf) = out_val {
        assert_eq!(buf.frames(), frames);
        assert_eq!(buf.channels(), 2); // default channels

        let raw = buf.as_raw();
        // Sine wave should not be all zeros
        let mut max_val = 0.0f32;
        for &s in raw {
            max_val = max_val.max(s.abs());
        }
        assert!(max_val > 0.0, "Output stuck at 0.0");
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_wavetable_morph() {
    let mut node = WavetableNode::default();
    let frames = 128;
    let mut pool = tonarack::audio::graph::AudioBufferPool::new();
    let context = ProcessContext::default();

    // Set Params
    node.set_parameter("freq", DataValue::Control(440.0));
    node.set_parameter("morph", DataValue::Control(0.5)); // Morph halfway

    // Process
    let inputs = DataBatch::new(vec![]);
    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_ne!(outputs.len(), 0);
    let out_val = outputs.remove(0);

    if let DataValue::Audio(buf) = out_val {
        let raw = buf.as_raw();
        let mut max_val = 0.0f32;
        for &s in raw {
            max_val = max_val.max(s.abs());
        }
        assert!(max_val > 0.0);
    }
}
