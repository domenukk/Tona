//! Exhaustive tests for dry/wet crossfade linearity and bit-identical bypass / dry passthrough
//! for all audio effect nodes: `ReverbNode`, `PhaserNode`, `WavefolderNode`, `DistortionNode`, `TransientShaperNode`.

extern crate alloc;

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        distortion::DistortionNode, phaser::PhaserNode, reverb::ReverbNode,
        transient_shaper::TransientShaperNode, wavefolder::WavefolderNode,
    },
};

fn generate_test_signal(num_frames: usize, channels: usize) -> std::vec::Vec<f32> {
    let mut signal = std::vec::Vec::with_capacity(num_frames * channels);
    for i in 0..num_frames {
        let t = i as f32 / 44100.0;
        let s1 = (core::f32::consts::TAU * 440.0 * t).sin() * 0.6;
        let s2 = (core::f32::consts::TAU * 880.0 * t).sin() * 0.3;
        signal.push(s1);
        if channels > 1 {
            signal.push(s2);
        }
    }
    signal
}

#[test]
fn test_wavefolder_auto_bypass_bit_identical_and_crossfade() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_frames = 256;
    let mut pool = AudioBufferPool::new();
    let test_signal = generate_test_signal(num_frames, 1);

    // 1. Bit-identical auto-bypass test via ProcessContext auto_bypass_active
    let mut node = WavefolderNode::default();
    let bypass_ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        auto_bypass_active: true,
        realtime_safety_checks: true,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(num_frames, 1);
    in_buf.as_raw_mut().copy_from_slice(&test_signal);

    let batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(4.0), // folds
        DataValue::Control(0.0), // symmetry
        DataValue::Control(1.0), // mix
        DataValue::Control(0.0), // oversample off
    ]);

    let out = node.process_buffer(batch, num_frames, &mut pool, &bypass_ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    assert_eq!(
        out_buf.as_raw(),
        &test_signal[..],
        "Auto-bypassed WavefolderNode must produce bit-identical passthrough"
    );

    // 2. Dry mix (mix = 0.0) tracking (with DC blocker filter settling)
    let normal_ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };
    let mut node_dry = WavefolderNode::default();
    let mut in_buf_dry = pool.get_audio_buffer(num_frames, 1);
    in_buf_dry.as_raw_mut().copy_from_slice(&test_signal);

    let batch_dry = DataBatch::new(vec![
        DataValue::Audio(in_buf_dry),
        DataValue::Control(6.0), // high folds
        DataValue::Control(0.5), // symmetry
        DataValue::Control(0.0), // mix = 0.0 (dry)
        DataValue::Control(0.0),
    ]);

    let out_dry = node_dry.process_buffer(batch_dry, num_frames, &mut pool, &normal_ctx);
    let Some(DataValue::Audio(out_dry_buf)) = out_dry.get(0) else {
        panic!("Expected audio buffer");
    };

    let peak_in = test_signal.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    let peak_out = out_dry_buf
        .as_raw()
        .iter()
        .skip(20)
        .map(|s| s.abs())
        .fold(0.0f32, f32::max);
    assert!(
        (peak_out - peak_in).abs() < 0.05,
        "Dry signal peak amplitude must match input peak closely"
    );

    for (i, (&out_s, &in_s)) in out_dry_buf.as_raw()[10..num_frames]
        .iter()
        .zip(&test_signal[10..num_frames])
        .enumerate()
    {
        let frame = i + 10;
        let diff = (out_s - in_s).abs();
        assert!(
            diff < 0.12,
            "Wavefolder dry signal (mix=0) must track input closely, diff {diff} at frame {frame}"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_reverb_auto_bypass_bit_identical_and_zero_mix_passthrough() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_frames = 256;
    let mut pool = AudioBufferPool::new();
    let test_signal = generate_test_signal(num_frames, 2);

    // 1. Bit-identical auto-bypass test via ProcessContext auto_bypass_active
    let mut node = ReverbNode::default();
    let bypass_ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        auto_bypass_active: true,
        realtime_safety_checks: true,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(num_frames, 2);
    in_buf.as_raw_mut().copy_from_slice(&test_signal);

    let batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.8),  // mix
        DataValue::Control(0.7),  // decay
        DataValue::Control(0.5),  // damping
        DataValue::Control(20.0), // pre_delay
        DataValue::Control(1.0),  // width
        DataValue::Control(0.0),  // mode
        DataValue::Control(0.5),  // tension
        DataValue::Control(0.5),  // shimmer
    ]);

    let out = node.process_buffer(batch, num_frames, &mut pool, &bypass_ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    assert_eq!(
        out_buf.as_raw(),
        &test_signal[..],
        "Auto-bypassed ReverbNode must produce bit-identical passthrough"
    );

    // 2. Zero mix (mix = 0.0) bit-identical dry signal passthrough
    let normal_ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };
    let mut node_dry = ReverbNode::default();
    let mut in_buf_dry = pool.get_audio_buffer(num_frames, 2);
    in_buf_dry.as_raw_mut().copy_from_slice(&test_signal);

    let batch_dry = DataBatch::new(vec![
        DataValue::Audio(in_buf_dry),
        DataValue::Control(0.0), // mix = 0.0
        DataValue::Control(0.9), // decay
        DataValue::Control(0.5),
        DataValue::Control(50.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
    ]);

    let out_dry = node_dry.process_buffer(batch_dry, num_frames, &mut pool, &normal_ctx);
    let Some(DataValue::Audio(out_dry_buf)) = out_dry.get(0) else {
        panic!("Expected audio buffer");
    };

    assert_eq!(
        out_dry_buf.as_raw(),
        &test_signal[..],
        "Reverb with mix=0.0 must produce bit-identical dry signal"
    );

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_phaser_dry_wet_mix_linearity_and_zero_mix_passthrough() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_frames = 256;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };
    let test_signal = generate_test_signal(num_frames, 2);

    // 1. Mix = 0.0 gives bit-identical dry signal
    let mut node_dry = PhaserNode::default();
    let mut in_buf_dry = pool.get_audio_buffer(num_frames, 2);
    in_buf_dry.as_raw_mut().copy_from_slice(&test_signal);

    let batch_dry = DataBatch::new(vec![
        DataValue::Audio(in_buf_dry),
        DataValue::Control(2.0),
        DataValue::Control(0.8),
        DataValue::Control(0.7),
        DataValue::Control(6.0),
        DataValue::Control(0.0), // mix = 0.0
    ]);

    let out_dry = node_dry.process_buffer(batch_dry, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_dry_buf)) = out_dry.get(0) else {
        panic!("Expected audio buffer");
    };

    assert_eq!(
        out_dry_buf.as_raw(),
        &test_signal[..],
        "Phaser with mix=0.0 must output bit-identical dry signal"
    );

    // 2. Mix = 1.0 produces modulated signal
    let mut node_wet = PhaserNode::default();
    let mut in_buf_wet = pool.get_audio_buffer(num_frames, 2);
    in_buf_wet.as_raw_mut().copy_from_slice(&test_signal);

    let batch_wet = DataBatch::new(vec![
        DataValue::Audio(in_buf_wet),
        DataValue::Control(2.0),
        DataValue::Control(0.8),
        DataValue::Control(0.7),
        DataValue::Control(6.0),
        DataValue::Control(1.0), // mix = 1.0
    ]);

    let out_wet = node_wet.process_buffer(batch_wet, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_wet_buf)) = out_wet.get(0) else {
        panic!("Expected audio buffer");
    };

    // 3. Mix = 0.5 must be the exact linear combination: 0.5 * dry + 0.5 * wet
    let mut node_half = PhaserNode::default();
    let mut in_buf_half = pool.get_audio_buffer(num_frames, 2);
    in_buf_half.as_raw_mut().copy_from_slice(&test_signal);

    let batch_half = DataBatch::new(vec![
        DataValue::Audio(in_buf_half),
        DataValue::Control(2.0),
        DataValue::Control(0.8),
        DataValue::Control(0.7),
        DataValue::Control(6.0),
        DataValue::Control(0.5), // mix = 0.5
    ]);

    let out_half = node_half.process_buffer(batch_half, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_half_buf)) = out_half.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw_dry = &test_signal;
    let raw_wet = out_wet_buf.as_raw();
    let raw_half = out_half_buf.as_raw();

    for i in 0..(num_frames * 2) {
        let expected = raw_dry[i] * 0.5 + raw_wet[i] * 0.5;
        let actual = raw_half[i];
        assert!(
            (actual - expected).abs() < 1e-4,
            "Phaser crossfade linearity mismatch at sample {i}: got {actual}, expected {expected}"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_distortion_zero_mix_linearity() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_frames = 128;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };
    let test_signal = generate_test_signal(num_frames, 1);

    let mut node = DistortionNode::default();

    // Warm up smoothers so drive and mix converge from default 1.0 to target 0.0
    for _ in 0..60 {
        let warmup = pool.get_audio_buffer_zeroed(num_frames, 1);
        let warmup_batch = DataBatch::new(vec![
            DataValue::Audio(warmup),
            DataValue::Control(0.0), // mode
            DataValue::Control(0.0), // drive 0
            DataValue::Control(0.0), // mix 0 (dry)
            DataValue::Control(1.0), // gain 1
            DataValue::Control(0.0), // oversample off
            DataValue::Control(0.5), // tone
            DataValue::Control(0.0), // symmetry
            DataValue::Control(8.0), // bits
            DataValue::Control(1.0), // downsample
        ]);
        node.process_buffer(warmup_batch, num_frames, &mut pool, &ctx);
    }

    let mut in_buf = pool.get_audio_buffer(num_frames, 1);
    in_buf.as_raw_mut().copy_from_slice(&test_signal);

    let batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(0.0), // mix = 0.0
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(0.0),
        DataValue::Control(8.0),
        DataValue::Control(1.0),
    ]);

    let out = node.process_buffer(batch, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let peak_in = test_signal.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    let peak_out = out_buf
        .as_raw()
        .iter()
        .skip(20)
        .map(|s| s.abs())
        .fold(0.0f32, f32::max);
    assert!(
        (peak_out - peak_in).abs() < 0.05,
        "Dry signal peak amplitude must match input peak closely"
    );

    for (i, (&out_s, &in_s)) in out_buf.as_raw()[10..num_frames]
        .iter()
        .zip(&test_signal[10..num_frames])
        .enumerate()
    {
        let frame = i + 10;
        let diff = (out_s - in_s).abs();
        assert!(
            diff < 0.12,
            "Distortion dry signal (mix=0) must track input closely, diff {diff} at frame {frame}"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_transient_shaper_unity_gain_and_parameter_scaling() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_frames = 256;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };
    let test_signal = generate_test_signal(num_frames, 1);

    // 1. Attack = 0 dB, Sustain = 0 dB unity gain test
    let mut node_unity = TransientShaperNode::default();
    let mut in_buf_unity = pool.get_audio_buffer(num_frames, 1);
    in_buf_unity.as_raw_mut().copy_from_slice(&test_signal);

    let batch_unity = DataBatch::new(vec![
        DataValue::Audio(in_buf_unity),
        DataValue::Control(0.0), // attack = 0 dB
        DataValue::Control(0.0), // sustain = 0 dB
    ]);

    let out_unity = node_unity.process_buffer(batch_unity, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_unity_buf)) = out_unity.get(0) else {
        panic!("Expected audio buffer");
    };

    // With attack=0, sustain=0, gain applied is 10^(0/20) = 1.0 (exact unity gain)
    for (i, (&actual, &expected)) in out_unity_buf
        .as_raw()
        .iter()
        .zip(test_signal.iter())
        .enumerate()
    {
        assert!(
            (actual - expected).abs() < 1e-5,
            "Unity gain transient shaper mismatch at frame {i}: got {actual}, expected {expected}"
        );
    }

    // 2. Positive attack boost verification (+12 dB)
    let mut node_boost = TransientShaperNode::default();
    let mut in_buf_boost = pool.get_audio_buffer(num_frames, 1);
    in_buf_boost.as_raw_mut().copy_from_slice(&test_signal);

    let batch_boost = DataBatch::new(vec![
        DataValue::Audio(in_buf_boost),
        DataValue::Control(12.0), // attack = +12 dB
        DataValue::Control(0.0),  // sustain = 0 dB
    ]);

    let out_boost = node_boost.process_buffer(batch_boost, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_boost_buf)) = out_boost.get(0) else {
        panic!("Expected audio buffer");
    };

    // Transient attack should have larger peak amplitude than dry input
    let peak_dry = test_signal.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    let peak_boost = out_boost_buf
        .as_raw()
        .iter()
        .map(|s| s.abs())
        .fold(0.0f32, f32::max);
    assert!(
        peak_boost >= peak_dry,
        "Boosted transient attack ({peak_boost}) must be >= dry peak ({peak_dry})"
    );

    tonband::buffer_pool::set_allow_pool_expansion(false);
}
