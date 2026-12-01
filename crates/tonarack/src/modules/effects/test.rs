#[cfg(test)]
mod tests {
    use audio_engine::{
        graph::{DataValue, GraphNode},
        modules::effects_processor::EffectsNode,
    };

    #[test]
    fn test_effects_processing_chain() {
        let mut effects = EffectsNode::default();
        effects.set_parameter("drive", DataValue::Control(0.5));
        effects.set_parameter("crush", DataValue::Control(0.1)); // Mild crush
        // Tremolo/Chorus off for deterministic amplitude check without time dependency complexity
        effects.set_parameter("trem", DataValue::Control(0.0));
        effects.set_parameter("chorus", DataValue::Control(0.0));

        // Input 128 samples (Stereo Interleaved = 64 frames)
        // Creating fake stereo signal (0.5 on both channels)
        let input = vec![0.5; 128];
        let mut pool = audio_engine::graph::AudioBufferPool::new();

        let audio_buf = audio_engine::graph::AudioBufferPool::audio_from(input, 2);
        let inputs = vec![DataValue::Audio(audio_buf)];
        let context = audio_engine::graph::ProcessContext::default();

        // process_buffer returns DataBatch, inputs must be DataBatch
        let inputs = audio_engine::graph::DataBatch::new(inputs);
        let outputs = effects
            .process_buffer(inputs, 64, &mut pool, &context)
            .into_inner();

        // Assert Output 0 is Audio
        let DataValue::Audio(output) = &outputs[0] else {
            panic!("Expected Audio output");
        };

        // Check settled steady-state boosted signal (past oversampler anti-aliasing filter group delay) tamed by compensation.
        let val = *output.as_raw().last().expect("Expected non-empty output");
        assert!(
            val > 0.6,
            "Output should be boosted by distortion. Got {val}"
        );
        assert!(
            val < 0.9,
            "Output should be tamed by compensation. Got {val}"
        );
        // Return output buffers to pool
        for out in outputs {
            if let DataValue::Audio(buf) = out {
                pool.return_audio_buffer(buf);
            }
        }
    }

    #[test]
    fn test_decimator_active() {
        let mut effects = EffectsNode::default();
        effects.set_parameter("lofi", DataValue::Control(0.5)); // Step ~ 26

        // Ramp input (Stereo Interleaved)
        // L0=0, R0=0, L1=0.01, R1=0.01...
        let input: Vec<f32> = (0..100)
            .flat_map(|x| {
                let v = x as f32 * 0.01;
                [v, v]
            })
            .collect(); // 100 frames, 200 samples

        let audio_buf = audio_engine::graph::AudioBufferPool::audio_from(input, 2);
        let inputs = vec![DataValue::Audio(audio_buf)];

        // 100 frames
        let context = audio_engine::graph::ProcessContext::default();

        let inputs = audio_engine::graph::DataBatch::new(inputs);
        let mut pool = audio_engine::graph::AudioBufferPool::new();
        let outputs = effects
            .process_buffer(inputs, 100, &mut pool, &context)
            .into_inner();

        let DataValue::Audio(output) = &outputs[0] else {
            panic!("Expected Audio output");
        };

        // Should see steps (repeated values)
        // Check if we have sequences of identical values
        let mut repeats = 0;
        // output is stereo interleaved. Check L channel steps.
        // i iterates frames
        for i in 2..100 {
            // Decimator should hold samples constant across multiple frames.
            if (output.as_raw()[i * 2] - output.as_raw()[(i - 1) * 2]).abs() < 0.0001 {
                repeats += 1;
            }
        }

        assert!(
            repeats > 20,
            "Decimator should hold samples constant. Repeats found: {repeats}"
        );
        // Return output buffers to pool
        for out in outputs {
            if let DataValue::Audio(buf) = out {
                pool.return_audio_buffer(buf);
            }
        }
    }
}
