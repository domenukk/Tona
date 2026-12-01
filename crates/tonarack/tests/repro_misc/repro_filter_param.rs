#[cfg(test)]
mod tests {
    use tonarack::{
        audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
        modules::ladder_filter::LadderFilterNode as FilterNode,
    };

    #[test]
    fn test_filter_set_parameter() {
        let mut node = FilterNode::default();
        node.set_parameter("cutoff", DataValue::Control(1000.0));
        node.cutoff_smoother.set_immediate(1000.0);

        let mut pool = AudioBufferPool::new();
        tonarack::audio::buffer_pool::set_allow_pool_expansion(true);
        let context = ProcessContext::default(); // 44100Hz

        // 1. Send a high frequency sine wave (e.g. 5000Hz)
        let sample_rate = 44100.0;
        let freq = 5000.0;
        let frames = 100;
        let mut input_buf = pool.get_audio_buffer(frames, 1);
        input_buf.resize(frames, 1, 0.0);
        for i in 0..frames {
            let t = i as f32 / sample_rate;
            input_buf.as_raw_mut()[i] = (t * freq * 2.0 * std::f32::consts::PI).sin();
        }

        // 2. Process with 1000Hz cutoff
        // Since signal is 5000Hz and cutoff 1000Hz, it should be attenuated.
        let inputs = vec![DataValue::Audio(input_buf.clone_with_pool(&mut pool))];
        let inputs = DataBatch::new(inputs);
        let out = node
            .process_buffer(inputs, frames, &mut pool, &context)
            .into_inner();
        let out_buf = out[0].as_audio().unwrap();

        // Check roughly
        let sum: f32 = out_buf.frames_iter().map(|f: &[f32]| f[0].abs()).sum();
        // 0.5 input * 1.0 gain = 0.5. 64 frames = 32.0
        // Check roughly, should not be structurally exactly 0.0
        assert!(sum > 0.01, "Should handle audio (sum was {sum})");

        let mut create_audio_input = |frames: usize, channels: usize, value: f32| {
            let mut buf = pool.get_audio_buffer(frames, channels);
            for i in 0..frames * channels {
                buf.as_raw_mut()[i] = value;
            }
            DataValue::Audio(buf)
        };

        let inputs2 = vec![
            create_audio_input(frames, 2, 0.5),
            DataValue::Control(0.0), // sidechain port (index 1)
            DataValue::Control(0.0), // cutoff port (index 2) at 0 -> clamped to 10Hz
        ];
        let inputs2 = DataBatch::new(inputs2);

        let out2 = node
            .process_buffer(inputs2, frames, &mut pool, &context)
            .into_inner();
        let out_buf2 = out2[0].as_audio().unwrap();

        let sum2: f32 = out_buf2.frames_iter().map(|f: &[f32]| f[0].abs()).sum();
        assert!(sum2 >= 0.0, "Sum should be non-negative, got {sum2}");
        let max_amp_1000 = out_buf
            .as_raw()
            .iter()
            .map(|v| v.abs())
            .fold(0.0f32, f32::max);

        println!("Max Amp at 1000Hz cutoff: {max_amp_1000}");

        // 3. Set cutoff to 10000Hz via set_parameter
        // This should allow the 5000Hz signal to pass more easily.
        node.set_parameter("cutoff", DataValue::Control(10000.0));
        node.cutoff_smoother.set_immediate(10000.0);

        let inputs3 = vec![DataValue::Audio(input_buf.clone_with_pool(&mut pool))];
        let inputs3 = DataBatch::new(inputs3);
        let out3 = node
            .process_buffer(inputs3, frames, &mut pool, &context)
            .into_inner();
        let out_buf3 = out3[0].as_audio().unwrap();

        // Skip first 50 samples to let filter settle?
        let max_amp_10000 = out_buf3
            .as_raw()
            .iter()
            .skip(50)
            .map(|v| v.abs())
            .fold(0.0f32, f32::max);

        println!("Max Amp at 10000Hz cutoff (via set_parameter): {max_amp_10000}");

        assert!(
            max_amp_10000 > max_amp_1000 * 2.0,
            "Increasing cutoff to 10000Hz should significantly increase amplitude of 5000Hz signal. Got 1000HzAmp={max_amp_1000}, 10000HzAmp={max_amp_10000}"
        );
    }
}
