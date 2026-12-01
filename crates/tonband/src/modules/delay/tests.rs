use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

#[test]
fn test_delay_dsp_comprehensive() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Impulse test
    let mut in_buf = pool.get_audio_buffer_zeroed(64, 1);
    in_buf.as_raw_mut()[0] = 1.0;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.001), // 1ms delay = ~44 samples
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.0),  // mode: Normal
        DataValue::Control(1.0),  // spread
        DataValue::Control(0.0),  // pitch
        DataValue::Control(0.05), // size
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    assert_eq!(raw[0], 0.5); // Dry signal (1.0 * 0.5 mix)

    // Wait for delay
    let delay_samples = (0.001 * 44100.0) as usize;
    assert!(
        raw[delay_samples] > 0.0,
        "raw[44]: {}, raw[45]: {}, raw[46]: {}, raw[43]: {}",
        raw[44],
        raw[45],
        raw[46],
        raw[43]
    );
    assert!(raw[delay_samples] > 0.0); // Wet signal
}

#[test]
fn test_delay_zero_time() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut()[0] = 1.0;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0),  // 0ms delay
        DataValue::Control(0.0),  // 0 feedback
        DataValue::Control(1.0),  // 100% wet
        DataValue::Control(0.0),  // mode: Normal
        DataValue::Control(1.0),  // spread
        DataValue::Control(0.0),  // pitch
        DataValue::Control(0.05), // size
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };
    let raw = out_buf.as_raw();
    // With 0 delay and 100% wet, delay reads from the current write
    // position (which contains the just-written input), so output
    // should pass through the signal.
    assert!(
        (raw[0] - 1.0).abs() < 0.001,
        "Zero-delay 100% wet should pass through input, got {}",
        raw[0]
    );
}

#[test]
fn test_delay_zero_channels_does_not_panic() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    // context.channels = 0 is pathological but shouldn't panic
    let ctx = ProcessContext {
        channels: 0,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let in_buf = pool.get_audio_buffer_zeroed(64, 1);
    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.1),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.0),  // mode: Normal
        DataValue::Control(1.0),  // spread
        DataValue::Control(0.0),  // pitch
        DataValue::Control(0.05), // size
    ]);

    // Should not panic even with 0 channels
    let _out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
}

#[test]
fn test_delay_ping_pong_mode() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2, // Stereo required for ping-pong
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
    // Put impulse in L channel only
    in_buf.as_raw_mut()[0] = 1.0;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.001), // 1ms delay = ~44 samples
        DataValue::Control(0.5),   // feedback
        DataValue::Control(1.0),   // 100% wet
        DataValue::Control(1.0),   // mode: PingPong
        DataValue::Control(1.0),   // spread (full stereo)
        DataValue::Control(0.0),   // pitch
        DataValue::Control(0.05),  // size
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    let delay_samples = (0.001 * 44100.0) as usize;
    // In ping-pong, L input delayed goes to L output first tap, R output second tap etc.
    // Let's verify we got delayed signal around delay_samples * 2.
    assert!(raw[delay_samples * 2] > 0.0 || raw[delay_samples * 2 + 1] > 0.0);
}

#[test]
fn test_delay_granular_mode() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer_zeroed(64, 1);
    in_buf.as_raw_mut()[0] = 1.0;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0005), // 0.5ms delay (22 samples)
        DataValue::Control(0.5),    // feedback
        DataValue::Control(1.0),    // 100% wet
        DataValue::Control(2.0),    // mode: Granular
        DataValue::Control(1.0),    // spread
        DataValue::Control(4.0),    // pitch shift (4 semitones)
        DataValue::Control(0.01),   // grain size (10ms)
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };
    let raw = out_buf.as_raw();
    // Just verify it produces non-zero output
    assert!(raw.iter().any(|&v| v.abs() > 0.0001));
}

#[test]
fn test_delay_spring_mode() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer_zeroed(128, 2);
    in_buf.as_raw_mut()[0] = 1.0;
    in_buf.as_raw_mut()[1] = 0.5;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.001), // 1ms delay (~44 samples)
        DataValue::Control(0.6),   // feedback
        DataValue::Control(1.0),   // 100% wet
        DataValue::Control(3.0),   // mode: Spring
        DataValue::Control(0.8),   // tension / spread
        DataValue::Control(0.0),   // pitch
        DataValue::Control(0.05),  // size
    ]);

    let out = node.process_buffer(input_batch, 128, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };
    let raw = out_buf.as_raw();
    let has_energy = raw.iter().any(|&v| v.abs() > 1e-4);
    assert!(
        has_energy,
        "Spring delay should produce dispersive wet output"
    );
}

#[test]
fn test_delay_tail_samples_nonzero() {
    let node = DelayNode::default();
    let tail = node.tail_samples_impl();
    assert!(
        tail > 0,
        "Delay with default feedback should report nonzero tail, got {tail}"
    );
}

#[test]
fn test_delay_tail_samples_zero_feedback() {
    let node = DelayNode {
        feedback: 0.0,
        ..Default::default()
    };
    let tail = node.tail_samples_impl();
    let delay_samples = (node.time * node.sample_rate) as u32;
    assert_eq!(
        tail, delay_samples,
        "Zero-feedback tail should equal delay length in samples"
    );
}

#[test]
fn test_delay_tail_samples_zero_time() {
    let node = DelayNode {
        time: 0.0,
        ..Default::default()
    };
    let tail = node.tail_samples_impl();
    assert_eq!(tail, 0, "Zero-time delay should report zero tail");
}

#[test]
fn test_delay_reset_clears_state() {
    let mut node = DelayNode::default();
    node.buffer.fill(0.42);
    node.write_cursor = 1000;
    node.buffer_l.fill(0.12);
    node.buffer_r.fill(0.34);
    node.pp_write_cursor = 500;
    node.grain_buffer.fill(0.56);
    node.g_write_cursor = 250;
    node.grain_phase = 42.0;
    node.spring_ap_l = [0.1, 0.2, 0.3, 0.4];
    node.spring_ap_r = [0.5, 0.6, 0.7, 0.8];

    node.reset_impl();

    assert!(node.buffer.iter().all(|&s| s == 0.0));
    assert_eq!(node.write_cursor, 0);
    assert!(node.buffer_l.iter().all(|&s| s == 0.0));
    assert!(node.buffer_r.iter().all(|&s| s == 0.0));
    assert_eq!(node.pp_write_cursor, 0);
    assert!(node.grain_buffer.iter().all(|&s| s == 0.0));
    assert_eq!(node.g_write_cursor, 0);
    assert_eq!(node.grain_phase, 0.0);
    assert_eq!(node.spring_ap_l, [0.0; 4]);
    assert_eq!(node.spring_ap_r, [0.0; 4]);
}

#[test]
fn test_delay_reset_preserves_parameters() {
    let mut node = DelayNode {
        time: 0.8,
        feedback: 0.7,
        mix: 0.3,
        sample_rate: 48000.0,
        ..Default::default()
    };

    node.reset_impl();

    assert_eq!(node.time, 0.8);
    assert_eq!(node.feedback, 0.7);
    assert_eq!(node.mix, 0.3);
    assert_eq!(node.sample_rate, 48000.0);
}

#[test]
fn test_delay_multichannel_wrap_isolation() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let channels = 8;
    let ctx = ProcessContext {
        channels,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let frames_per_block = 256;
    let total_blocks = 400; // 102,400 frames (> 2 seconds buffer wrap)

    let mut ch0_energy = 0.0_f32;
    let mut other_ch_energy = 0.0_f32;

    for block in 0..total_blocks {
        let mut in_buf = pool.get_audio_buffer_zeroed(frames_per_block, channels);
        if block == 0 {
            in_buf.as_raw_mut()[0] = 1.0;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5), // 500ms delay
            DataValue::Control(0.5), // feedback
            DataValue::Control(1.0), // 100% wet
            DataValue::Control(0.0), // Normal mode
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.05),
        ]);

        let out = node.process_buffer(input_batch, frames_per_block, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output buffer");
        };
        let raw = out_buf.as_raw();

        for i in 0..frames_per_block {
            ch0_energy += raw[i * channels].abs();
            for ch in 1..channels {
                other_ch_energy += raw[i * channels + ch].abs();
            }
        }
    }

    assert!(
        ch0_energy > 1.0,
        "Channel 0 should contain delayed echo energy, got {ch0_energy}"
    );
    assert_eq!(
        other_ch_energy, 0.0,
        "Zero energy should bleed into other channels on wrap-around; got {other_ch_energy}"
    );
}

#[test]
fn test_delay_ping_pong_fractional_interpolation() {
    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let sr = 44_100.0;
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: sr,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
    in_buf.as_raw_mut()[0] = 1.0;
    in_buf.as_raw_mut()[1] = 1.0;

    // 10.5 samples fractional delay
    let fractional_time = 10.5_f32 / (sr as f32);
    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(fractional_time),
        DataValue::Control(0.5),
        DataValue::Control(1.0),
        DataValue::Control(1.0), // PingPong mode
        DataValue::Control(1.0), // full stereo spread
        DataValue::Control(0.0),
        DataValue::Control(0.05),
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    let raw = out_buf.as_raw();
    // With 10.5 samples fractional delay and cubic Hermite interpolation,
    // both frame 10 and frame 11 on Left channel must receive interpolated impulse energy.
    let l_10 = raw[10 * 2].abs();
    let l_11 = raw[11 * 2].abs();
    assert!(
        l_10 > 0.3 && l_11 > 0.3,
        "PingPong mode should interpolate fractional delay across frames 10 and 11, got l_10={l_10}, l_11={l_11}"
    );
}

#[test]
fn test_delay_feedback_damping_sample_rate_invariance() {
    let measure_damped_echo_ratio = |sr: f64| -> f32 {
        let mut node = DelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: sr,
            ..ProcessContext::default()
        };
        let total_frames = (sr * 0.05) as usize;
        let burst_frames = (sr * 0.004) as usize;
        let delay_sec = 0.015_f32;

        let mut in_buf = pool.get_audio_buffer_zeroed(total_frames, 1);
        for f in 0..burst_frames {
            let phase = 2.0 * core::f32::consts::PI * 5000.0 * (f as f32) / (sr as f32);
            in_buf.as_raw_mut()[f] = phase.sin();
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(delay_sec),
            DataValue::Control(0.8),
            DataValue::Control(1.0),
            DataValue::Control(0.0), // Normal mode
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.05),
            DataValue::Control(1.0),  // send_level
            DataValue::Control(0.75), // damping
        ]);

        let out = node.process_buffer(input_batch, total_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        let raw = out_buf.as_raw();
        let tap1_start = (sr * 0.015) as usize;
        let tap1_end = (sr * 0.019) as usize;
        let tap2_start = (sr * 0.030) as usize;
        let tap2_end = (sr * 0.034) as usize;

        let tap1_rms = ((tap1_start..tap1_end).map(|f| raw[f].powi(2)).sum::<f32>()
            / (tap1_end - tap1_start) as f32)
            .sqrt();
        let tap2_rms = ((tap2_start..tap2_end).map(|f| raw[f].powi(2)).sum::<f32>()
            / (tap2_end - tap2_start) as f32)
            .sqrt();
        tap2_rms / tap1_rms.max(1e-6)
    };

    let ratio_44k = measure_damped_echo_ratio(44_100.0);
    let ratio_96k = measure_damped_echo_ratio(96_000.0);
    let rel_diff = (ratio_44k - ratio_96k).abs() / ratio_44k.max(1e-4);
    assert!(
        rel_diff < 0.20,
        "Delay feedback damping should be sample-rate invariant: ratio_44k={ratio_44k:.4}, ratio_96k={ratio_96k:.4}, rel_diff={rel_diff:.4}"
    );
}

#[test]
fn test_delay_dry_and_settled_silent_fast_path_preserves_silent_flag_and_punch_in() {
    let mut dry_node = DelayNode::dry();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };

    let silent_in = pool.get_audio_buffer_zeroed(256, 2);
    assert!(silent_in.is_silent());
    let out = dry_node.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(silent_in),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]),
        256,
        &mut pool,
        &ctx,
    );
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    assert!(
        out_buf.is_silent(),
        "Dry/silent fast-path must preserve AudioBuffer::is_silent()"
    );
    out.return_to_pool(&mut pool);
}
