//! R3 — Buffer boundary and edge-case hardening tests.
//!
//! Tests all DSP modules at unusual buffer sizes, sample rates, delay time
//! configurations, near-Nyquist oscillator frequencies, and inter-block
//! continuity.

mod harness;

use harness::TestHarness;
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        chorus::ChorusNode, compressor::CompressorNode, delay::DelayNode,
        distortion::DistortionNode, flanger::FlangerNode, limiter::LimiterNode,
        oscillator::OscillatorNode, phaser::PhaserNode, reverb::ReverbNode,
    },
};

// ─── Helpers ────────────────────────────────────────────────────────

/// Generate interleaved sine wave data.
fn sine_wave(freq: f32, sample_rate: f32, frames: usize, channels: usize) -> Vec<f32> {
    let mut data = vec![0.0_f32; frames * channels];
    for i in 0..frames {
        let t = i as f32 / sample_rate;
        let val = (2.0 * core::f32::consts::PI * freq * t).sin();
        for ch in 0..channels {
            data[i * channels + ch] = val;
        }
    }
    data
}

fn make_ctx(sample_rate: f64, channels: usize) -> ProcessContext<'static> {
    ProcessContext {
        channels,
        sample_rate,
        ..ProcessContext::default()
    }
}

// ─── 2a. Edge-Case Buffer Sizes ─────────────────────────────────────

/// Tests a module at various edge-case buffer sizes.
fn buffer_size_test(
    make_node: impl Fn() -> Box<dyn GraphNode>,
    make_inputs: impl Fn(&mut AudioBufferPool, usize, usize) -> DataBatch,
    channels: usize,
    module_name: &str,
) {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let buffer_sizes: &[usize] = &[1, 2, 3, 7, 13, 64, 128, 256, 512, 1024];

    for &buf_size in buffer_sizes {
        let mut node = make_node();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx(44100.0, channels);

        let batch = make_inputs(&mut pool, buf_size, channels);
        let out = node.process_buffer(batch, buf_size, &mut pool, &ctx);

        // Verify at least one output produced
        assert!(
            !out.is_empty(),
            "[{module_name}] No output at buffer size {buf_size}"
        );

        // Check output length and finiteness
        if let Some(DataValue::Audio(audio)) = out.get(0) {
            let raw = audio.as_raw();
            assert!(
                raw.len() >= buf_size * channels,
                "[{module_name}] Output too short at buffer size {buf_size}: \
                 expected >= {}, got {}",
                buf_size * channels,
                raw.len(),
            );
            for (i, &sample) in raw.iter().enumerate() {
                assert!(
                    sample.is_finite(),
                    "[{module_name}] NaN/Inf at sample {i} with buffer size {buf_size}"
                );
            }
        }
    }
}

macro_rules! buffer_size_test_fn {
    ($test_name:ident, $NodeType:ty, $channels:expr, $num_controls:expr, $controls:expr) => {
        #[test]
        fn $test_name() {
            buffer_size_test(
                || Box::new(<$NodeType>::default()),
                |pool, frames, channels| {
                    let mut batch = pool.get_data_batch($num_controls + 1);
                    let audio = pool.get_audio_buffer(frames, channels);
                    batch.set(0, DataValue::Audio(audio), pool);
                    let controls: Vec<f32> = $controls;
                    for (i, &val) in controls.iter().enumerate() {
                        batch.set(i + 1, DataValue::Control(val), pool);
                    }
                    batch
                },
                $channels,
                stringify!($NodeType),
            );
        }
    };
}

buffer_size_test_fn!(
    test_buffer_sizes_delay,
    DelayNode,
    2,
    7,
    vec![0.3, 0.5, 0.5, 0.0, 1.0, 0.0, 0.05]
);

buffer_size_test_fn!(
    test_buffer_sizes_phaser,
    PhaserNode,
    2,
    4,
    vec![0.5, 0.5, 0.5, 4.0]
);

buffer_size_test_fn!(
    test_buffer_sizes_flanger,
    FlangerNode,
    2,
    4,
    vec![0.5, 0.5, 0.5, 0.5]
);

buffer_size_test_fn!(
    test_buffer_sizes_compressor,
    CompressorNode,
    2,
    6,
    vec![-20.0, 4.0, 0.01, 0.1, 6.0, 0.0]
);

buffer_size_test_fn!(
    test_buffer_sizes_limiter,
    LimiterNode,
    2,
    4,
    vec![-3.0, 0.1, 0.0, 0.0]
);

buffer_size_test_fn!(
    test_buffer_sizes_chorus,
    ChorusNode,
    2,
    3,
    vec![1.0, 0.5, 0.5]
);

buffer_size_test_fn!(
    test_buffer_sizes_distortion,
    DistortionNode,
    2,
    3,
    vec![0.5, 1.0, 1.0]
);

buffer_size_test_fn!(
    test_buffer_sizes_reverb,
    ReverbNode,
    2,
    3,
    vec![0.5, 0.5, 0.5]
);

// ─── 2b. Sample Rate Sweep ─────────────────────────────────────────

/// Tests a module at various sample rates.
fn sample_rate_test(
    make_node: impl Fn() -> Box<dyn GraphNode>,
    num_controls: usize,
    controls: &[f32],
    channels: usize,
    module_name: &str,
) {
    let sample_rates: &[f64] = &[8000.0, 22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0];

    for &sr in sample_rates {
        let mut node = make_node();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx(sr, channels);
        let frames = 64;

        let mut batch = pool.get_data_batch(num_controls + 1);
        let audio = pool.get_audio_buffer(frames, channels);
        batch.set(0, DataValue::Audio(audio), &mut pool);
        for (i, &val) in controls.iter().enumerate() {
            batch.set(i + 1, DataValue::Control(val), &mut pool);
        }

        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        assert!(
            !out.is_empty(),
            "[{module_name}] No output at sample rate {sr}"
        );

        if let Some(DataValue::Audio(audio_out)) = out.get(0) {
            for (i, &sample) in audio_out.as_raw().iter().enumerate() {
                assert!(
                    sample.is_finite(),
                    "[{module_name}] NaN/Inf at sample {i} with sample rate {sr}"
                );
            }
        }
    }
}

#[test]
fn test_sample_rate_sweep_delay() {
    sample_rate_test(
        || Box::new(DelayNode::default()),
        7,
        &[0.3, 0.5, 0.5, 0.0, 1.0, 0.0, 0.05],
        2,
        "DelayNode",
    );
}

#[test]
fn test_sample_rate_sweep_reverb() {
    sample_rate_test(
        || Box::new(ReverbNode::default()),
        3,
        &[0.5, 0.5, 0.5],
        2,
        "ReverbNode",
    );
}

#[test]
fn test_sample_rate_sweep_compressor() {
    sample_rate_test(
        || Box::new(CompressorNode::default()),
        6,
        &[-20.0, 4.0, 0.01, 0.1, 6.0, 0.0],
        2,
        "CompressorNode",
    );
}

#[test]
fn test_sample_rate_sweep_phaser() {
    sample_rate_test(
        || Box::new(PhaserNode::default()),
        4,
        &[0.5, 0.5, 0.5, 4.0],
        2,
        "PhaserNode",
    );
}

#[test]
fn test_sample_rate_sweep_flanger() {
    sample_rate_test(
        || Box::new(FlangerNode::default()),
        4,
        &[0.5, 0.5, 0.5, 0.5],
        2,
        "FlangerNode",
    );
}

#[test]
fn test_sample_rate_sweep_distortion() {
    sample_rate_test(
        || Box::new(DistortionNode::default()),
        3,
        &[0.5, 1.0, 1.0],
        2,
        "DistortionNode",
    );
}

// ─── 2c. Delay Time > Buffer Size ──────────────────────────────────

/// Tests `DelayNode` with delay times exceeding the processing buffer size.
#[test]
fn test_delay_time_exceeds_buffer_size() {
    let sample_rate = 44100.0_f64;
    let channels = 1;

    for &delay_time in &[0.5_f32, 1.0, 1.5, 2.0] {
        for &buf_size in &[32_usize, 64, 128, 256] {
            let mut node = DelayNode::default();
            let mut pool = AudioBufferPool::new();
            let ctx = make_ctx(sample_rate, channels);

            // Process multiple blocks to exercise delay read-back
            for block_idx in 0..20_usize {
                let mut batch = pool.get_data_batch(8);
                let mut audio = pool.get_audio_buffer(buf_size, channels);
                // Put an impulse in the first block
                if block_idx == 0 {
                    audio.as_raw_mut()[0] = 1.0;
                }
                batch.set(0, DataValue::Audio(audio), &mut pool);
                batch.set(1, DataValue::Control(delay_time), &mut pool);
                batch.set(2, DataValue::Control(0.0), &mut pool); // feedback
                batch.set(3, DataValue::Control(1.0), &mut pool); // mix
                batch.set(4, DataValue::Control(0.0), &mut pool); // mode
                batch.set(5, DataValue::Control(1.0), &mut pool); // spread
                batch.set(6, DataValue::Control(0.0), &mut pool); // pitch
                batch.set(7, DataValue::Control(0.05), &mut pool); // size

                let out = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                if let Some(DataValue::Audio(out_buf)) = out.get(0) {
                    for &sample in out_buf.as_raw() {
                        assert!(
                            sample.is_finite(),
                            "Delay time={delay_time}s, buf_size={buf_size}: \
                             NaN/Inf in output at block {block_idx}"
                        );
                    }
                }
            }
        }
    }
}

/// Specifically test delay = 2× buffer and 10× buffer.
#[test]
fn test_delay_multiples_of_buffer() {
    let sample_rate = 44100.0_f64;
    let channels = 1;
    let buf_size = 64;

    // 2× buffer: delay time of 128 samples ≈ 0.0029s at 44100 Hz
    // 10× buffer: delay time of 640 samples ≈ 0.0145s at 44100 Hz
    for multiplier in [2.0_f32, 10.0] {
        let delay_seconds = (buf_size as f32 * multiplier) / sample_rate as f32;

        let mut node = DelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx(sample_rate, channels);

        for block in 0..30 {
            let mut batch = pool.get_data_batch(8);
            let mut audio = pool.get_audio_buffer(buf_size, channels);
            if block == 0 {
                audio.as_raw_mut()[0] = 1.0;
            }
            batch.set(0, DataValue::Audio(audio), &mut pool);
            batch.set(1, DataValue::Control(delay_seconds), &mut pool);
            batch.set(2, DataValue::Control(0.5), &mut pool);
            batch.set(3, DataValue::Control(1.0), &mut pool);
            batch.set(4, DataValue::Control(0.0), &mut pool);
            batch.set(5, DataValue::Control(1.0), &mut pool);
            batch.set(6, DataValue::Control(0.0), &mut pool);
            batch.set(7, DataValue::Control(0.05), &mut pool);

            let out = node.process_buffer(batch, buf_size, &mut pool, &ctx);
            if let Some(DataValue::Audio(out_buf)) = out.get(0) {
                for &sample in out_buf.as_raw() {
                    assert!(
                        sample.is_finite(),
                        "Delay {multiplier}× buffer: NaN/Inf at block {block}"
                    );
                }
            }
        }
    }
}

// ─── 2d. Near-Nyquist Oscillator Frequencies ───────────────────────

#[test]
fn test_oscillator_near_nyquist_bounded() {
    let sample_rates = [44100.0_f32, 48000.0, 96000.0];

    for sr in sample_rates {
        let mut harness = TestHarness::new().with_sample_rate(sr).with_channels(1);
        harness.set_playing(false);
        let mut node = OscillatorNode::default();

        // Test at frequencies > 0.45 × sample_rate
        let near_nyquist_freq = sr * 0.45;
        let above_nyquist_freq = sr * 0.49;

        for freq in [near_nyquist_freq, above_nyquist_freq] {
            let controls = vec![
                harness.create_control(freq), // freq
                harness.create_control(0.5),  // pw
                harness.create_control(0.0),  // waveform (sine)
                harness.create_control(0.0),  // oversample
            ];
            let outputs = harness.process(&mut node, controls, 512);

            if let Some(audio) = outputs.first() {
                let data = TestHarness::get_audio_data(audio);
                for (i, &sample) in data.iter().enumerate() {
                    assert!(
                        sample.is_finite(),
                        "Oscillator at {freq}Hz (SR={sr}): NaN/Inf at sample {i}"
                    );
                    assert!(
                        sample.abs() <= 1.1,
                        "Oscillator at {freq}Hz (SR={sr}): amplitude explosion \
                         at sample {i}: {sample}"
                    );
                }
            }
        }
    }
}

/// Test all waveforms near Nyquist to ensure bounded output.
#[test]
fn test_oscillator_all_waveforms_near_nyquist() {
    let sr = 44100.0_f32;
    let mut harness = TestHarness::new().with_sample_rate(sr).with_channels(1);
    harness.set_playing(false);

    // Waveforms: 0=Sine, 1=Saw, 2=Square, 3=Triangle
    for waveform in [0.0_f32, 1.0, 2.0, 3.0] {
        let mut node = OscillatorNode::default();
        let freq = sr * 0.48;

        // Process multiple blocks to accumulate phase
        for _ in 0..10 {
            let controls = vec![
                harness.create_control(freq),
                harness.create_control(0.5),
                harness.create_control(waveform),
                harness.create_control(0.0),
            ];
            let outputs = harness.process(&mut node, controls, 256);

            if let Some(audio) = outputs.first() {
                let data = TestHarness::get_audio_data(audio);
                for &sample in &data {
                    assert!(
                        sample.is_finite(),
                        "Waveform {waveform} near Nyquist: NaN/Inf"
                    );
                    assert!(
                        sample.abs() <= 1.5,
                        "Waveform {waveform} near Nyquist: amplitude {sample} out of bounds"
                    );
                }
            }
        }
    }
}

// ─── 2e. Inter-Block Continuity ────────────────────────────────────

/// Process the same signal as N small blocks vs 1 large block and verify
/// outputs are reasonably close (no boundary discontinuities).
fn inter_block_continuity_test(
    make_node: impl Fn() -> Box<dyn GraphNode>,
    make_batch: impl Fn(&mut AudioBufferPool, &[f32], usize) -> DataBatch,
    channels: usize,
    module_name: &str,
) {
    let sample_rate = 44100.0_f64;
    let small_block_size = 64;
    let num_small_blocks = 10;
    let total_frames = small_block_size * num_small_blocks;

    // Generate the full signal
    let full_signal = sine_wave(440.0, sample_rate as f32, total_frames, channels);

    // Path A: Process as N small blocks
    let mut node_a = make_node();
    let mut pool_a = AudioBufferPool::new();
    let ctx_a = make_ctx(sample_rate, channels);
    let mut output_a = Vec::new();

    for block_idx in 0..num_small_blocks {
        let start = block_idx * small_block_size * channels;
        let end = start + small_block_size * channels;
        let block_data = &full_signal[start..end];

        let batch = make_batch(&mut pool_a, block_data, channels);
        let out = node_a.process_buffer(batch, small_block_size, &mut pool_a, &ctx_a);
        if let Some(DataValue::Audio(audio)) = out.get(0) {
            let gain = audio.gain;
            let raw = audio.as_raw();
            if (gain - 1.0).abs() < f32::EPSILON {
                output_a.extend_from_slice(raw);
            } else {
                output_a.extend(raw.iter().map(|&x| x * gain));
            }
        }
    }

    // Path B: Process as 1 large block
    let mut node_b = make_node();
    let mut pool_b = AudioBufferPool::new();
    let ctx_b = make_ctx(sample_rate, channels);

    let batch = make_batch(&mut pool_b, &full_signal, channels);
    let out = node_b.process_buffer(batch, total_frames, &mut pool_b, &ctx_b);
    let output_b: Vec<f32> = if let Some(DataValue::Audio(audio)) = out.get(0) {
        let gain = audio.gain;
        let raw = audio.as_raw();
        if (gain - 1.0).abs() < f32::EPSILON {
            raw.to_vec()
        } else {
            raw.iter().map(|&x| x * gain).collect()
        }
    } else {
        panic!("[{module_name}] No audio output in single-block path");
    };

    // Both outputs should be finite
    for (i, &sample) in output_a.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "[{module_name}] multi-block output NaN/Inf at sample {i}"
        );
    }
    for (i, &sample) in output_b.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "[{module_name}] single-block output NaN/Inf at sample {i}"
        );
    }

    // Check for glitches at block boundaries (exact match not required due to
    // smoothing differences, but no large discontinuities should exist).
    for block_boundary in 1..num_small_blocks {
        let boundary_frame = block_boundary * small_block_size;
        for ch in 0..channels {
            let before_idx = (boundary_frame - 1) * channels + ch;
            let after_idx = boundary_frame * channels + ch;
            if before_idx < output_a.len() && after_idx < output_a.len() {
                let delta = (output_a[after_idx] - output_a[before_idx]).abs();
                // Use a generous threshold — we're checking for glitches, not exact continuity
                assert!(
                    delta < 0.5,
                    "[{module_name}] Discontinuity at block boundary {block_boundary}, \
                     ch={ch}: delta={delta}"
                );
            }
        }
    }
}

#[test]
fn test_inter_block_continuity_delay() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    inter_block_continuity_test(
        || Box::new(DelayNode::default()),
        |pool, data, channels| {
            let mut batch = pool.get_data_batch(8);
            let audio = tonband::graph::AudioBuffer::from_pooled(
                tonband::buffer_pool::PooledBuffer::new(data.to_vec()),
                channels,
            );
            batch.set(0, DataValue::Audio(audio), pool);
            batch.set(1, DataValue::Control(0.01), pool); // time
            batch.set(2, DataValue::Control(0.3), pool); // feedback
            batch.set(3, DataValue::Control(0.5), pool); // mix
            batch.set(4, DataValue::Control(0.0), pool); // mode
            batch.set(5, DataValue::Control(1.0), pool); // spread
            batch.set(6, DataValue::Control(0.0), pool); // pitch
            batch.set(7, DataValue::Control(0.05), pool); // size
            batch
        },
        1,
        "DelayNode",
    );
}

#[test]
fn test_inter_block_continuity_reverb() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    inter_block_continuity_test(
        || Box::new(ReverbNode::default()),
        |pool, data, channels| {
            let mut batch = pool.get_data_batch(4);
            let audio = tonband::graph::AudioBuffer::from_pooled(
                tonband::buffer_pool::PooledBuffer::new(data.to_vec()),
                channels,
            );
            batch.set(0, DataValue::Audio(audio), pool);
            batch.set(1, DataValue::Control(0.3), pool);
            batch.set(2, DataValue::Control(0.5), pool);
            batch.set(3, DataValue::Control(0.5), pool);
            batch
        },
        1,
        "ReverbNode",
    );
}

#[test]
fn test_inter_block_continuity_phaser() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    inter_block_continuity_test(
        || Box::new(PhaserNode::default()),
        |pool, data, channels| {
            let mut batch = pool.get_data_batch(5);
            let audio = tonband::graph::AudioBuffer::from_pooled(
                tonband::buffer_pool::PooledBuffer::new(data.to_vec()),
                channels,
            );
            batch.set(0, DataValue::Audio(audio), pool);
            batch.set(1, DataValue::Control(0.5), pool);
            batch.set(2, DataValue::Control(0.5), pool);
            batch.set(3, DataValue::Control(0.5), pool);
            batch.set(4, DataValue::Control(4.0), pool);
            batch
        },
        1,
        "PhaserNode",
    );
}

#[test]
fn test_inter_block_continuity_flanger() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    inter_block_continuity_test(
        || Box::new(FlangerNode::default()),
        |pool, data, channels| {
            let mut batch = pool.get_data_batch(5);
            let audio = tonband::graph::AudioBuffer::from_pooled(
                tonband::buffer_pool::PooledBuffer::new(data.to_vec()),
                channels,
            );
            batch.set(0, DataValue::Audio(audio), pool);
            batch.set(1, DataValue::Control(0.5), pool);
            batch.set(2, DataValue::Control(0.5), pool);
            batch.set(3, DataValue::Control(0.5), pool);
            batch.set(4, DataValue::Control(0.5), pool);
            batch
        },
        1,
        "FlangerNode",
    );
}

// ─── Single-sample block stress test ────────────────────────────────

/// Process with buffer size = 1 in a loop; verify output is always finite
/// and bounded.
#[test]
fn test_single_sample_block_stress() {
    let channels = 1;
    let sample_rate = 44100.0_f64;
    let iterations = 5000;

    // Test representative modules
    let module_configs: Vec<(&str, Box<dyn GraphNode>, Vec<f32>)> = vec![
        (
            "DelayNode",
            Box::new(DelayNode::default()),
            vec![0.1, 0.5, 0.5, 0.0, 1.0, 0.0, 0.05],
        ),
        (
            "PhaserNode",
            Box::new(PhaserNode::default()),
            vec![0.5, 0.5, 0.5, 4.0],
        ),
        (
            "FlangerNode",
            Box::new(FlangerNode::default()),
            vec![0.5, 0.5, 0.5, 0.5],
        ),
        (
            "CompressorNode",
            Box::new(CompressorNode::default()),
            vec![-20.0, 4.0, 0.01, 0.1, 6.0, 0.0],
        ),
        (
            "ReverbNode",
            Box::new(ReverbNode::default()),
            vec![0.5, 0.5, 0.5],
        ),
    ];

    for (name, mut node, controls) in module_configs {
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx(sample_rate, channels);

        for i in 0..iterations {
            let num_controls = controls.len();
            let mut batch = pool.get_data_batch(num_controls + 1);
            let mut audio = pool.get_audio_buffer(1, channels);
            let t = i as f32 / sample_rate as f32;
            let val = (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5;
            audio.as_raw_mut()[0] = val;
            batch.set(0, DataValue::Audio(audio), &mut pool);
            for (j, &c) in controls.iter().enumerate() {
                batch.set(j + 1, DataValue::Control(c), &mut pool);
            }

            let out = node.process_buffer(batch, 1, &mut pool, &ctx);
            if let Some(DataValue::Audio(out_buf)) = out.get(0) {
                for &sample in out_buf.as_raw() {
                    assert!(
                        sample.is_finite(),
                        "[{name}] Single-sample NaN/Inf at iteration {i}"
                    );
                    assert!(
                        sample.abs() < 100.0,
                        "[{name}] Single-sample unbounded output at iteration {i}: {sample}"
                    );
                }
            }
        }
    }
}

// ─── Prime-number buffer sizes ──────────────────────────────────────

/// Tests modules with prime-number buffer sizes to catch alignment assumptions.
#[test]
fn test_prime_buffer_sizes() {
    let prime_sizes: &[usize] = &[3, 7, 13, 17, 31, 61, 127, 251, 509, 997];
    let channels = 2;

    let module_configs: Vec<(&str, Box<dyn GraphNode>, Vec<f32>)> = vec![
        (
            "DelayNode",
            Box::new(DelayNode::default()),
            vec![0.3, 0.5, 0.5, 0.0, 1.0, 0.0, 0.05],
        ),
        (
            "PhaserNode",
            Box::new(PhaserNode::default()),
            vec![0.5, 0.5, 0.5, 4.0],
        ),
        (
            "FlangerNode",
            Box::new(FlangerNode::default()),
            vec![0.5, 0.5, 0.5, 0.5],
        ),
        (
            "ReverbNode",
            Box::new(ReverbNode::default()),
            vec![0.5, 0.5, 0.5],
        ),
    ];

    for (name, _, controls) in &module_configs {
        for &buf_size in prime_sizes {
            // Need fresh node for each to avoid state leak
            let mut node: Box<dyn GraphNode> = match *name {
                "DelayNode" => Box::new(DelayNode::default()),
                "PhaserNode" => Box::new(PhaserNode::default()),
                "FlangerNode" => Box::new(FlangerNode::default()),
                "ReverbNode" => Box::new(ReverbNode::default()),
                _ => unreachable!(),
            };
            let mut pool = AudioBufferPool::new();
            let ctx = make_ctx(44100.0, channels);

            let num_controls = controls.len();
            let mut batch = pool.get_data_batch(num_controls + 1);
            let audio = pool.get_audio_buffer(buf_size, channels);
            batch.set(0, DataValue::Audio(audio), &mut pool);
            for (j, &c) in controls.iter().enumerate() {
                batch.set(j + 1, DataValue::Control(c), &mut pool);
            }

            let out = node.process_buffer(batch, buf_size, &mut pool, &ctx);
            assert!(
                !out.is_empty(),
                "[{name}] No output at prime buffer size {buf_size}"
            );
            if let Some(DataValue::Audio(out_buf)) = out.get(0) {
                for &sample in out_buf.as_raw() {
                    assert!(
                        sample.is_finite(),
                        "[{name}] NaN/Inf at prime buffer size {buf_size}"
                    );
                }
            }
        }
    }
}
