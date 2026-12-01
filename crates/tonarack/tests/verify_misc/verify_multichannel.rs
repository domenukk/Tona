use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::oscillator::OscillatorNode,
};

#[test]
fn test_multichannel_processing() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut node = OscillatorNode::default();
    let frames = 64;
    let mut pool = tonarack::audio::graph::AudioBufferPool::default();

    // Test Stereo (2 channels)
    let context_stereo = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        // SAFETY: Transport has private fields.
        transport: &Transport::default(),
        delta_time: 0.0,
        channels: 2,
        budget_start_time: None,
        budget_micros: 1000,
        parameters: &[],
        ..Default::default()
    };

    let inputs = DataBatch::new(vec![]);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context_stereo)
        .into_inner();
    let out_stereo = outputs;
    if let DataValue::Audio(buf) = &out_stereo[0] {
        assert_eq!(buf.frames() * buf.channels(), frames * 2);
    } else {
        panic!("Expected Audio output");
    }

    // Test Quad (4 channels)
    let context_quad = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        // SAFETY: Transport has private fields.
        transport: &Transport::default(),
        delta_time: 0.0,
        channels: 4,
        budget_start_time: None,
        budget_micros: 1000,
        parameters: &[],
        ..Default::default()
    };

    // We need to reset or just call process again.
    // OscillatorNode should respect context.channels
    let inputs = DataBatch::new(vec![]);
    let outputs_quad = node
        .process_buffer(inputs, frames, &mut pool, &context_quad)
        .into_inner();
    let out_quad = outputs_quad;
    if let DataValue::Audio(buf) = &out_quad[0] {
        assert_eq!(buf.frames() * buf.channels(), frames * 4);
    } else {
        panic!("Expected Audio output");
    }

    // Verify content is replicated across channels (Oscillator logic)
    if let DataValue::Audio(buf) = &out_quad[0] {
        let raw = buf.as_raw();
        for i in 0..frames {
            let val_ch0 = raw[i * 4];
            let val_ch1 = raw[i * 4 + 1];
            let val_ch2 = raw[i * 4 + 2];
            let val_ch3 = raw[i * 4 + 3];

            assert_eq!(val_ch0, val_ch1);
            assert_eq!(val_ch0, val_ch2);
            assert_eq!(val_ch0, val_ch3);
        }
    }
}
