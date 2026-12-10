use super::*;

#[test]
fn test_convolution_default_state() {
    use crate::data_model::NodeState as _;
    let mut node = ConvolutionNode::default();
    assert_eq!(node.mix, 0.5);
    assert_eq!(node.ir_partitions.len(), 0);
    assert_eq!(node.num_ir_partitions, 0);
    assert_eq!(
        node.channel_states.len(),
        0,
        "default() defers channel FFT allocations until activate_impl()"
    );
    node.activate_impl(48_000.0, 256);
    assert_eq!(node.channel_states.len(), MAX_CHANNELS);

    let mut st = ConvolutionState::default();
    st.set_string_parameter("ir_path", "assets/ir/hall.wav");
    assert_eq!(
        st.get_string_parameter("ir_path").as_deref(),
        Some("assets/ir/hall.wav")
    );
}

#[test]
fn test_convolution_new_with_short_ir() {
    // A very short impulse response (just a single-sample unit impulse)
    let ir = vec![1.0];
    let node = ConvolutionNode::new_with_ir(&ir);
    assert_eq!(node.num_ir_partitions, 1);
    assert_eq!(node.ir_partitions.len(), 1);
    assert_eq!(node.mix, 0.5);
}

#[test]
fn test_convolution_set_ir_replaces_partitions() {
    let mut node = ConvolutionNode::new_with_ir(&[1.0; 512]);
    assert_eq!(node.num_ir_partitions, 1);

    // Replace with a longer IR
    let long_ir = vec![0.5; 2048];
    node.set_ir(&long_ir);
    // 2048 samples / 512 block_size = 4 partitions
    assert_eq!(node.num_ir_partitions, 4);
    assert_eq!(node.ir_partitions.len(), 4);
    // Channel states should be preserved (reset in-place, not cleared)
    assert_eq!(node.channel_states.len(), MAX_CHANNELS);
    // All states should be reset (input_pos == 0)
    for state in &node.channel_states {
        assert_eq!(state.input_pos, 0);
        assert_eq!(state.history_pos, 0);
        // input_history should have been resized to new partition count
        assert_eq!(state.input_history.len(), 4);
    }
}

#[test]
fn test_convolution_empty_ir_passthrough() {
    let node = ConvolutionNode::default();
    assert_eq!(node.num_ir_partitions, 0, "no IR loaded means passthrough");
}

#[test]
fn test_convolution_state_default() {
    let state = ConvolutionState::default();
    assert_eq!(state.mix, 0.5);
    assert!(state.ir_path.is_none());
}

#[test]
fn test_convolution_unit_impulse_ir_passthrough() {
    // Unit impulse IR should reproduce input after overlap-save settling.
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let block_size = 512; // Fft1024::SIZE / 2
    let mut ir = vec![0.0_f32; block_size];
    ir[0] = 1.0; // unit impulse

    let mut node = ConvolutionNode::new_with_ir(&ir);
    node.mix = 1.0; // 100% wet
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Feed a constant signal for several blocks to fill the overlap-save buffer
    let num_blocks = 4;
    let mut last_output = vec![0.0_f32; block_size];
    for block_idx in 0..num_blocks {
        let mut in_buf = pool.get_audio_buffer(block_size, 1);
        in_buf.as_raw_mut().fill(0.5);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // mix = 1.0
        ]);
        let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
        if let Some(DataValue::Audio(b)) = out.get(0) {
            last_output = b.as_raw().to_vec();
        }
        // After the first block, the overlap-save should start producing output.
        if block_idx >= 2 {
            // After settling, output should be near 0.5 (the input)
            let avg: f32 = last_output.iter().sum::<f32>() / last_output.len() as f32;
            assert!(
                (avg - 0.5).abs() < 0.1,
                "Unit impulse IR should reproduce input after settling, block {block_idx}, avg={avg}"
            );
        }
    }
}

#[test]
fn test_convolution_empty_ir_attenuates_by_mix() {
    // With no IR loaded, the node should pass through dry signal scaled by (1 - mix).
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let mut node = ConvolutionNode {
        mix: 0.5,
        ..ConvolutionNode::default()
    };
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut().fill(1.0);
    let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(0.5)]);
    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output")
    };

    // With mix=0.5 and no IR: output = input * (1 - 0.5) = 0.5
    for &s in out_buf.as_raw() {
        assert!(
            (s - 0.5).abs() < 0.01,
            "Empty IR with mix=0.5 should output 0.5, got {s}"
        );
    }
}

#[test]
fn test_convolution_ir_longer_than_one_partition() {
    // An IR spanning multiple partitions should still work correctly
    let ir = vec![0.5_f32; 1024]; // 2 partitions for FFT-1024 (block=512)
    let node = ConvolutionNode::new_with_ir(&ir);
    assert_eq!(node.num_ir_partitions, 2);
    assert_eq!(node.ir_partitions.len(), 2);
}

#[test]
fn test_convolution_tail_samples_matches_ir_length() {
    let block_size = Fft1024::SIZE / 2;
    // IR that spans exactly 2 partitions
    let ir = vec![0.1; block_size + 10];
    let node = ConvolutionNode::new_with_ir(&ir);
    let tail = node.tail_samples_impl();
    // Should be num_partitions * block_size
    let expected = (node.num_ir_partitions * block_size) as u32;
    assert_eq!(tail, expected);
}

#[test]
fn test_convolution_tail_samples_empty_ir() {
    let node = ConvolutionNode::default();
    assert_eq!(
        node.tail_samples_impl(),
        0,
        "No IR loaded should report zero tail"
    );
}

#[test]
fn test_convolution_reset_clears_channel_state() {
    let ir = vec![1.0; 100];
    let mut node = ConvolutionNode::new_with_ir(&ir);
    // Manually create a channel state
    node.ensure_channel_states(2);
    // Pollute state
    node.channel_states[0].input_pos = 42;
    node.channel_states[0].overlap_buffer[0] = 1.0;

    node.reset_impl();

    assert_eq!(node.channel_states[0].input_pos, 0);
    assert_eq!(node.channel_states[0].overlap_buffer[0], 0.0);
    assert_eq!(node.channel_states[0].history_pos, 0);
    // IR should be preserved
    assert_eq!(node.num_ir_partitions, 1);
}

#[test]
fn test_convolution_no_rt_allocation_multichannel() {
    // After activate_impl, channel_states should have MAX_CHANNELS entries,
    // so process() never needs to allocate for up to 8 channels.
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let ir = vec![1.0_f32; 512];
    let mut node = ConvolutionNode::new_with_ir(&ir);
    node.activate_impl(44100.0, 512);

    // Verify pre-allocation
    assert_eq!(
        node.channel_states.len(),
        MAX_CHANNELS,
        "activate_impl should pre-allocate MAX_CHANNELS states"
    );

    let mut pool = AudioBufferPool::new();

    // Test with various channel counts from 1 up to MAX_CHANNELS
    for num_channels in 1..=MAX_CHANNELS {
        let ctx = ProcessContext {
            channels: num_channels,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let frames = 64;
        let mut in_buf = pool.get_audio_buffer(frames, num_channels);
        in_buf.as_raw_mut().fill(0.1);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5), // mix
        ]);
        node.process_buffer(batch, frames, &mut pool, &ctx);

        // Channel states should still be exactly MAX_CHANNELS (no growth)
        assert_eq!(
            node.channel_states.len(),
            MAX_CHANNELS,
            "process() should not allocate new channel states for {num_channels} channels"
        );
    }
}

#[test]
fn test_convolution_long_ir_2_seconds_48khz() {
    // 2-second IR at 48kHz = 96000 samples.
    // Partition count = ceil(96000 / 512) = 188.
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let ir_len: usize = 96_000;
    let block_size = Fft1024::SIZE / 2; // 512
    let expected_partitions = ir_len.div_ceil(block_size);
    assert_eq!(expected_partitions, 188);

    // Build an IR that decays exponentially (a realistic reverb-like shape).
    let ir: Vec<f32> = (0..ir_len)
        .map(|i| (-3.0 * i as f32 / ir_len as f32).exp() * 0.5)
        .collect();

    let node = ConvolutionNode::new_with_ir(&ir);
    assert_eq!(node.num_ir_partitions, expected_partitions);
    assert_eq!(node.ir_partitions.len(), expected_partitions);

    // Process several blocks through the node to ensure no panic.
    let mut node = node;
    node.mix = 1.0;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 48000.0,
        ..ProcessContext::default()
    };

    let frames = block_size;
    for _ in 0..10 {
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        in_buf.as_raw_mut().fill(0.1);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        // Verify we get audio output without panic.
        assert!(out.get(0).is_some(), "Expected audio output from long IR");
    }
}

#[test]
fn test_convolution_fft_matches_direct() {
    // Compare FFT convolution output to naive time-domain convolution
    // for a short, non-trivial IR.
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let block_size = Fft1024::SIZE / 2; // 512

    // Non-trivial IR: 32 samples with decaying values.
    let ir_len = 32;
    let ir: Vec<f32> = (0..ir_len).map(|i| 0.5_f32.powi(i as i32)).collect();

    // Input signal: a few blocks of a simple pattern (impulse + ramp).
    let num_blocks = 6;
    let total_samples = num_blocks * block_size;
    let input_signal: Vec<f32> = (0..total_samples)
        .map(|i| {
            if i == 0 {
                1.0
            } else if i < 100 {
                0.01 * (i as f32)
            } else {
                0.0
            }
        })
        .collect();

    // --- Naive direct convolution (reference) ---
    let mut direct_output = vec![0.0_f32; total_samples];
    for n in 0..total_samples {
        let mut sum = 0.0_f32;
        for k in 0..ir_len {
            if n >= k {
                sum += input_signal[n - k] * ir[k];
            }
        }
        direct_output[n] = sum;
    }

    // --- FFT convolution via the node ---
    let mut node = ConvolutionNode::new_with_ir(&ir);
    node.mix = 1.0;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut fft_output = Vec::with_capacity(total_samples);
    for block_idx in 0..num_blocks {
        let start = block_idx * block_size;
        let mut in_buf = pool.get_audio_buffer(block_size, 1);
        in_buf.as_raw_mut()[..block_size].copy_from_slice(&input_signal[start..start + block_size]);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
        let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
        if let Some(DataValue::Audio(b)) = out.get(0) {
            fft_output.extend_from_slice(b.as_raw());
        }
    }

    // The overlap-save algorithm introduces exactly one block of latency:
    // output at sample i corresponds to direct convolution at sample
    // (i - block_size).  Skip the first block (all zeros) and compare
    // with the latency offset.
    let tolerance = 1e-3;
    for (i, (fft_val, direct_val)) in fft_output[block_size..]
        .iter()
        .zip(direct_output.iter())
        .enumerate()
    {
        let sample_idx = i + block_size;
        let diff = (fft_val - direct_val).abs();
        assert!(
            diff < tolerance,
            "FFT vs direct mismatch at sample {sample_idx}: fft={fft_val}, direct[{i}]={direct_val}, diff={diff}",
        );
    }
}

#[test]
fn test_convolution_delay_ir() {
    // Create a "delay" IR: zeros with a single 1.0 at sample N.
    // Verify the output is the input delayed by N samples (after settling).
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let block_size = Fft1024::SIZE / 2; // 512
    let delay_samples = 100;

    // Build delay IR: zeros with a 1.0 at position `delay_samples`.
    let ir_len = delay_samples + 1;
    let mut ir = vec![0.0_f32; ir_len];
    ir[delay_samples] = 1.0;

    let mut node = ConvolutionNode::new_with_ir(&ir);
    node.mix = 1.0;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Feed a known signal: block of 1.0 followed by blocks of 0.0.
    let num_blocks = 6;
    let mut all_input = vec![0.0_f32; num_blocks * block_size];
    // Fill first block_size samples with 1.0.
    for s in all_input.iter_mut().take(block_size) {
        *s = 1.0;
    }

    let mut all_output = Vec::with_capacity(num_blocks * block_size);
    for block_idx in 0..num_blocks {
        let start = block_idx * block_size;
        let mut in_buf = pool.get_audio_buffer(block_size, 1);
        in_buf.as_raw_mut()[..block_size].copy_from_slice(&all_input[start..start + block_size]);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
        let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
        if let Some(DataValue::Audio(b)) = out.get(0) {
            all_output.extend_from_slice(b.as_raw());
        }
    }

    // The overlap-save algorithm introduces one block of latency.
    // Output at sample i corresponds to the convolution result for input
    // sample (i - block_size).  The total observed delay is therefore
    // block_size (algorithmic latency) + delay_samples (IR delay).
    let total_delay = block_size + delay_samples;
    let check_start = block_size;
    let check_end = (num_blocks * block_size).min(all_output.len());
    let tolerance = 1e-3;
    for i in check_start..check_end {
        let expected = if i >= total_delay {
            all_input[i - total_delay]
        } else {
            0.0
        };
        let diff = (all_output[i] - expected).abs();
        assert!(
            diff < tolerance,
            "Delay IR mismatch at sample {i}: output={}, expected={expected}, diff={diff}",
            all_output[i],
        );
    }
}

#[test]
fn test_convolution_5_second_ir() {
    // 5-second IR at 48kHz = 240000 samples.
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let ir_len: usize = 240_000;
    let block_size = Fft1024::SIZE / 2;
    let expected_partitions = ir_len.div_ceil(block_size);

    // Build a decaying IR.
    let ir: Vec<f32> = (0..ir_len)
        .map(|i| (-5.0 * i as f32 / ir_len as f32).exp() * 0.3)
        .collect();

    let node = ConvolutionNode::new_with_ir(&ir);
    assert_eq!(
        node.num_ir_partitions, expected_partitions,
        "5s IR at 48kHz should have {expected_partitions} partitions"
    );
    assert_eq!(node.ir_partitions.len(), expected_partitions);

    // Verify tail length.
    let tail = node.tail_samples_impl();
    assert_eq!(tail, (expected_partitions * block_size) as u32);

    // Process a few blocks to confirm basic processing works.
    let mut node = node;
    node.mix = 1.0;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 48000.0,
        ..ProcessContext::default()
    };
    for _ in 0..5 {
        let mut in_buf = pool.get_audio_buffer(block_size, 1);
        in_buf.as_raw_mut().fill(0.05);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
        let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
        assert!(out.get(0).is_some(), "Expected audio output from 5s IR");
    }
}

#[test]
fn test_convolution_known_filter_response() {
    // Create a simple low-pass filter IR (sinc-based).
    // Process a signal that mixes low-frequency and high-frequency components.
    // Verify the high-frequency component is attenuated relative to the
    // low-frequency one.
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let block_size = Fft1024::SIZE / 2; // 512
    let sample_rate = 44100.0_f32;

    // Build a simple windowed-sinc low-pass IR.
    // Cutoff around 2000 Hz.
    let ir_len = 128;
    let cutoff = 2000.0 / sample_rate; // normalized cutoff
    let mid = (ir_len / 2) as f32;
    let ir: Vec<f32> = (0..ir_len)
        .map(|i| {
            let n = i as f32 - mid;
            // sinc
            let sinc = if n.abs() < 1e-6 {
                2.0 * core::f32::consts::PI * cutoff
            } else {
                (2.0 * core::f32::consts::PI * cutoff * n).sin() / n
            };
            // Hann window
            let window =
                0.5 * (1.0 - (2.0 * core::f32::consts::PI * i as f32 / ir_len as f32).cos());
            sinc * window
        })
        .collect();

    // Normalize IR so passband gain ≈ 1.
    let ir_sum: f32 = ir.iter().sum();
    let ir: Vec<f32> = ir.iter().map(|&x| x / ir_sum).collect();

    let mut node = ConvolutionNode::new_with_ir(&ir);
    node.mix = 1.0;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: sample_rate as f64,
        ..ProcessContext::default()
    };

    // Generate test signal: sum of 200 Hz sine (low) and 10000 Hz sine (high).
    let num_blocks = 20;
    let total_samples = num_blocks * block_size;
    let low_freq = 200.0_f32;
    let high_freq = 10000.0_f32;

    let input_signal: Vec<f32> = (0..total_samples)
        .map(|i| {
            let t = i as f32 / sample_rate;
            (2.0 * core::f32::consts::PI * low_freq * t).sin()
                + (2.0 * core::f32::consts::PI * high_freq * t).sin()
        })
        .collect();

    let mut output_signal = Vec::with_capacity(total_samples);
    for block_idx in 0..num_blocks {
        let start = block_idx * block_size;
        let mut in_buf = pool.get_audio_buffer(block_size, 1);
        in_buf.as_raw_mut()[..block_size].copy_from_slice(&input_signal[start..start + block_size]);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
        let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
        if let Some(DataValue::Audio(b)) = out.get(0) {
            output_signal.extend_from_slice(b.as_raw());
        }
    }

    // Measure energy of the output in two frequency bands.
    // Use the last portion of the output (after filter settling).
    let analysis_start = 10 * block_size;
    let analysis_end = total_samples.min(output_signal.len());
    let analysis_len = analysis_end - analysis_start;

    // Compute energy by correlating with low-freq and high-freq sinusoids.
    let mut low_energy = 0.0_f32;
    let mut high_energy = 0.0_f32;
    for i in 0..analysis_len {
        let t = (analysis_start + i) as f32 / sample_rate;
        let sample = output_signal[analysis_start + i];

        // Correlate with low frequency.
        let low_sin = (2.0 * core::f32::consts::PI * low_freq * t).sin();
        let low_cos = (2.0 * core::f32::consts::PI * low_freq * t).cos();
        low_energy += sample * low_sin;
        low_energy += sample * low_cos;

        // Correlate with high frequency.
        let high_sin = (2.0 * core::f32::consts::PI * high_freq * t).sin();
        let high_cos = (2.0 * core::f32::consts::PI * high_freq * t).cos();
        high_energy += sample * high_sin;
        high_energy += sample * high_cos;
    }

    low_energy = low_energy.abs() / analysis_len as f32;
    high_energy = high_energy.abs() / analysis_len as f32;

    // The low-pass filter should make low_energy >> high_energy.
    assert!(
        low_energy > high_energy * 5.0,
        "Low-pass filter should attenuate high frequencies: low_energy={low_energy}, \
         high_energy={high_energy}, ratio={}",
        low_energy / high_energy.max(1e-12),
    );
}

#[test]
fn test_convolution_load_sample_preserves_ir_amplitude_across_short_and_long_tails() {
    use crate::graph::{GraphMessage, GraphNode};

    let mut short_ir = vec![0.0_f32; 512];
    short_ir[0] = 1.0;
    let mut long_ir = vec![0.0_f32; 4096];
    long_ir[0] = 1.0;
    for (i, sample) in long_ir.iter_mut().enumerate().skip(1) {
        *sample = 0.5 * (-3.0 * (i as f32) / 4096.0).exp();
    }

    let mut short_node = ConvolutionNode::default();
    short_node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: short_ir.into(),
        sample_rate: Some(48_000.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    let mut long_node = ConvolutionNode::default();
    long_node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: long_ir.into(),
        sample_rate: Some(48_000.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    assert_eq!(short_node.num_ir_partitions, 1);
    assert_eq!(long_node.num_ir_partitions, 8);
    // The first partition of long_node must not be attenuated relative to short_node
    let short_dc = short_node.ir_partitions[0][0].norm();
    let long_dc = long_node.ir_partitions[0][0].norm();
    assert!(
        long_dc > short_dc,
        "Long reverb IR loaded via LoadSample must retain its full tail energy without L2 attenuation (short_dc={short_dc}, long_dc={long_dc})"
    );
}
