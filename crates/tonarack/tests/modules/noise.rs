use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::noise::NoiseNode,
};

#[test]
fn test_noise_generation() {
    let mut node = NoiseNode::default();
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        channels: 1,
        transport: &transport,
        delta_time: 1.0 / 44100.0,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        ..Default::default()
    };

    let frames = 128;
    // No inputs
    let inputs = DataBatch::new(vec![]);

    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);

    if let DataValue::Audio(buf) = &outputs[0] {
        assert_eq!(buf.frames(), frames);
        assert_eq!(buf.channels(), 1);

        let raw = buf.as_raw();
        // Check range -1.0 to 1.0
        for &sample in raw {
            assert!(
                (-1.0..=1.0).contains(&sample),
                "Sample {sample} out of range"
            );
        }

        // precise randomness check is hard, but we can check it's not silent
        let mut non_zero = false;
        for &sample in raw {
            if sample.abs() > 0.0001 {
                non_zero = true;
                break;
            }
        }
        assert!(non_zero, "Noise should not be silent");
    } else {
        panic!("Expected audio output");
    }

    // Cleanup
    for out in outputs {
        if let DataValue::Audio(buf) = out {
            pool.return_audio_buffer(buf);
        }
    }
}
