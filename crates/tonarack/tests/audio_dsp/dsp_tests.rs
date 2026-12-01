#[cfg(test)]
mod tests {

    use tonarack::{
        audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
        modules::{
            eq::EqNode, limiter::LimiterNode, mod_effect::ModEffectNode, noise_gate::NoiseGateNode,
        },
    };

    fn create_context(channels: usize) -> ProcessContext<'static> {
        ProcessContext {
            hardware_input: None,
            sample_rate: 44100.0,
            channels,
            parameters: &[],
            ..Default::default()
        }
    }

    fn get_audio_input(
        pool: &mut AudioBufferPool,
        frames: usize,
        channels: usize,
        val: f32,
    ) -> DataBatch {
        let mut batch = pool.get_data_batch(1);
        let mut buf = pool.get_audio_buffer(frames, channels);
        buf.fill(val);
        batch.push(DataValue::Audio(buf));
        batch
    }

    fn get_sine_input(
        pool: &mut AudioBufferPool,
        frames: usize,
        channels: usize,
        freq: f32,
    ) -> DataBatch {
        let mut batch = pool.get_data_batch(1);
        let mut buf = pool.get_audio_buffer(frames, channels);
        let raw = buf.as_raw_mut();
        for i in 0..frames {
            let s = (i as f32 * freq * 2.0 * std::f32::consts::PI / 44100.0).sin();
            for ch in 0..channels {
                raw[i * channels + ch] = s;
            }
        }
        batch.push(DataValue::Audio(buf));
        batch
    }

    #[test]
    fn test_eq_basic_processing() {
        let mut pool = AudioBufferPool::new();
        let context = create_context(2);
        let mut eq = EqNode::default();

        let inputs = get_audio_input(&mut pool, 256, 2, 0.5);
        let mut output = eq.process_buffer(inputs, 256, &mut pool, &context);

        let out_buf = output[0].as_audio().unwrap().clone_with_pool(&mut pool);
        output.clear(&mut pool);

        assert_eq!(out_buf.frames(), 256);
        let raw = out_buf.as_raw();
        let sample = raw[128 * 2];
        pool.return_audio_buffer(out_buf); // Clean up our clone

        assert!(
            (sample - 0.5).abs() < 0.001,
            "Expected flat response, got {sample}"
        );
    }

    #[test]
    fn test_limiter_reduction() {
        let mut pool = AudioBufferPool::new();
        let context = create_context(2);
        let mut limiter = LimiterNode::default();

        limiter.set_parameter("ceiling", DataValue::Control(-6.0));
        limiter.set_parameter("release", DataValue::Control(10.0));

        let inputs = get_audio_input(&mut pool, 512, 2, 1.0);
        let mut output = limiter.process_buffer(inputs, 512, &mut pool, &context);

        let out_buf = output[0].as_audio().unwrap().clone_with_pool(&mut pool);
        output.clear(&mut pool);

        let raw = out_buf.as_raw();
        let last_sample = raw[raw.len() - 1];
        pool.return_audio_buffer(out_buf);

        assert!(
            last_sample.abs() < 0.51,
            "Limiter failed to limit: {last_sample}"
        );
    }

    #[test]
    fn test_noise_gate() {
        let mut pool = AudioBufferPool::new();
        let context = create_context(2);
        let mut gate = NoiseGateNode::default();

        gate.set_parameter("threshold", DataValue::Control(-20.0));
        gate.set_parameter("hysteresis", DataValue::Control(0.0));
        gate.set_parameter("attack", DataValue::Control(0.1));
        gate.set_parameter("release", DataValue::Control(5.0));

        // 1. Process Silence
        let inputs = get_audio_input(&mut pool, 128, 2, 0.0);
        let mut output = gate.process_buffer(inputs, 128, &mut pool, &context);
        let out_buf = output[0].as_audio().unwrap().clone_with_pool(&mut pool);
        output.clear(&mut pool);

        let raw = out_buf.as_raw();
        let val0 = raw[64];
        pool.return_audio_buffer(out_buf);
        assert!(val0.abs() < 0.001);

        // 2. Process Loud Signal
        let inputs2 = get_audio_input(&mut pool, 128, 2, 0.5);
        let mut output2 = gate.process_buffer(inputs2, 128, &mut pool, &context);
        let out_buf2 = output2[0].as_audio().unwrap().clone_with_pool(&mut pool);
        output2.clear(&mut pool);

        let raw2 = out_buf2.as_raw();
        let val1 = raw2[127];
        pool.return_audio_buffer(out_buf2);
        assert!(val1.abs() > 0.4, "Gate did not open: {val1}");

        let inputs3 = get_audio_input(&mut pool, 8192, 2, 0.05);
        let mut output3 = gate.process_buffer(inputs3, 8192, &mut pool, &context);
        {
            let raw3 = output3[0].as_audio().unwrap().as_raw();
            // Should ramp down.
            let val2 = raw3[raw3.len() - 1];
            assert!(val2.abs() < 0.01, "Gate did not close: {val2}");
        }
        output3.clear(&mut pool);
    }

    #[test]
    fn test_mod_effect_chorus() {
        let mut pool = AudioBufferPool::new();
        let context = create_context(2);
        let mut chorus = ModEffectNode::default();

        // Defaults OK.
        let inputs = get_sine_input(&mut pool, 512, 2, 440.0);
        let mut output = chorus.process_buffer(inputs, 512, &mut pool, &context);

        let out_buf = output[0].as_audio().unwrap().clone_with_pool(&mut pool);
        output.clear(&mut pool);

        let raw = out_buf.as_raw();
        let mut energy = 0.0f32;
        for s in raw {
            energy += s.abs();
        }
        pool.return_audio_buffer(out_buf);

        assert!(energy > 1.0);
    }
}
