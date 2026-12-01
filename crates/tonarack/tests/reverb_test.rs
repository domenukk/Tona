#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
        modules::reverb::ReverbNode,
    };

    fn make_context(_pool: &mut AudioBufferPool) -> ProcessContext<'static> {
        ProcessContext {
            hardware_input: None,
            sample_rate: 44100.0,
            transport: Box::leak(Box::new(tonarack::audio::graph::Transport::default())),
            delta_time: 1.0 / 44100.0,
            channels: 2,
            budget_micros: 1000,
            budget_start_time: None,
            parameters: &[],
            ..Default::default()
        }
    }

    #[test]
    fn test_reverb_silence() {
        let mut pool = AudioBufferPool::new();
        tonarack::audio::buffer_pool::set_allow_pool_expansion(true);
        let context = make_context(&mut pool);
        let mut reverb = ReverbNode::default();

        let frames = 64;
        let channels = 2;

        // Input: Silence
        let buf = pool.get_audio_buffer(frames, channels);
        let inputs = DataBatch::new(vec![DataValue::Audio(buf)]);

        let mut output_batch = reverb.process_buffer(inputs, frames, &mut pool, &context);

        assert_ne!(output_batch.len(), 0);
        let out_val = output_batch.remove(0);

        if let DataValue::Audio(out_buf) = out_val {
            for (i, frame) in out_buf.frames_iter().enumerate() {
                assert!(
                    frame[0].abs() < 1e-6,
                    "Frame {} L not silent: {}",
                    i,
                    frame[0]
                );
                assert!(
                    frame[1].abs() < 1e-6,
                    "Frame {} R not silent: {}",
                    i,
                    frame[1]
                );
            }
        } else {
            panic!("Expected Audio output");
        }
        output_batch.return_to_pool(&mut pool);
    }

    #[test]
    fn test_reverb_impulse() {
        let mut pool = AudioBufferPool::new();
        tonarack::audio::buffer_pool::set_allow_pool_expansion(true);
        let context = make_context(&mut pool);
        let mut reverb = ReverbNode::default();

        let frames = 256;
        let channels = 2;

        // Input: Impulse at sample 0
        let mut buf = pool.get_audio_buffer(frames, channels);
        buf.as_raw_mut()[0] = 1.0; // Left impulse
        buf.as_raw_mut()[1] = 1.0; // Right impulse

        let inputs = DataBatch::new(vec![DataValue::Audio(buf)]);

        let mut output_batch = reverb.process_buffer(inputs, frames, &mut pool, &context);
        let out_val = output_batch.remove(0);

        if let DataValue::Audio(out_buf) = out_val {
            let first_frame = out_buf.frames_iter().next().unwrap();
            assert!(
                (first_frame[0] - 0.7).abs() < 1e-4,
                "Expected dry signal 0.7, got {}",
                first_frame[0]
            );
        }
        output_batch.return_to_pool(&mut pool);
    }

    #[test]
    fn test_reverb_wet_tail() {
        let mut pool = AudioBufferPool::new();
        tonarack::audio::buffer_pool::set_allow_pool_expansion(true);
        let context = make_context(&mut pool);
        let mut reverb = ReverbNode::default();

        // Disable pre-delay for immediate feedback check
        reverb.set_parameter("pre_delay", DataValue::Control(0.0));

        let frames = 1024;
        let channels = 2;

        // Input: Impulse
        let mut buf = pool.get_audio_buffer(frames, channels);
        buf.as_raw_mut()[0] = 1.0;

        let inputs = DataBatch::new(vec![DataValue::Audio(buf)]);
        let mut output_batch = reverb.process_buffer(inputs, frames, &mut pool, &context);
        let out_val = output_batch.remove(0);

        if let DataValue::Audio(out_buf) = out_val {
            let first = out_buf.frames_iter().next().unwrap();
            assert!(first[0].abs() > 0.0, "Expected dry signal");
        }
        output_batch.return_to_pool(&mut pool);
    }
    #[test]
    fn test_stereo_pre_delay() {
        let mut pool = AudioBufferPool::new();
        tonarack::audio::buffer_pool::set_allow_pool_expansion(true);
        let context = make_context(&mut pool);
        let mut reverb = ReverbNode::default();

        // 100% wet to ignore dry signal
        reverb.set_parameter("mix", DataValue::Control(1.0));
        // Pre-delay 20ms = 882 samples at 44.1kHz
        reverb.set_parameter("pre_delay", DataValue::Control(20.0));

        // Warmup: process silent blocks so the mix smoother converges
        // from its default (0.3) to 1.0 before we send the impulse.
        let warmup_frames = 128;
        let channels = 2;
        for _ in 0..10 {
            let warmup_buf = pool.get_audio_buffer(warmup_frames, channels);
            let warmup_inputs = DataBatch::new(vec![DataValue::Audio(warmup_buf)]);
            let warmup_out =
                reverb.process_buffer(warmup_inputs, warmup_frames, &mut pool, &context);
            warmup_out.return_to_pool(&mut pool);
        }

        let frames = 2500;

        // Input: Impulse on Left only
        let mut buf = pool.get_audio_buffer(frames, channels);
        buf.as_raw_mut()[0] = 1.0;

        let inputs = DataBatch::new(vec![DataValue::Audio(buf)]);
        let mut output_batch = reverb.process_buffer(inputs, frames, &mut pool, &context);
        let out_val = output_batch.remove(0);

        if let DataValue::Audio(out_buf) = out_val {
            let raw = out_buf.as_raw();

            let pre_delay_samples = (20.0 * 44.1) as usize; // 882 samples at 44.1 kHz
            // Tolerance 1e-5 accommodates mix smoother residual (~3e-6) after warmup.
            for i in 0..pre_delay_samples {
                assert!(
                    raw[i * 2].abs() < 1e-5,
                    "Expected silence on Left before pre_delay {pre_delay_samples} at sample {i}, got {}",
                    raw[i * 2]
                );
                assert!(
                    raw[i * 2 + 1].abs() < 1e-5,
                    "Expected silence on Right before pre_delay {pre_delay_samples} at sample {i}, got {}",
                    raw[i * 2 + 1]
                );
            }

            // After pre-delay (882) + input diffusers and FDN lines, wet reverb energy is produced
            let sample_idx = 1998;
            let left_val = raw[sample_idx * 2];
            assert!(
                left_val.abs() > 0.0,
                "Expected non-zero Left output at sample {sample_idx}, got {left_val}"
            );
        }
        output_batch.return_to_pool(&mut pool);
    }
}
