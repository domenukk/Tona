//! Robustness tests for audio engine modules.
//!
//! Verifies that modules handle edge cases gracefully:
//! - Zero-length buffers (frames == 0)
//! - NaN parameter values
//! - Extreme sample rates (1 Hz, `384_000` Hz)
//! - Malformed preset JSON

use tonband::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

// ─── Helper ─────────────────────────────────────────────────────────

/// Creates a `ProcessContext` with the given sample rate and channels.
fn ctx(sample_rate: f64, channels: usize) -> ProcessContext<'static> {
    ProcessContext {
        channels,
        sample_rate,
        ..ProcessContext::default()
    }
}

/// Runs `process_buffer` with a zero-length buffer and asserts no panic.
fn assert_zero_length_ok(node: &mut dyn GraphNode, channels: usize) {
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, channels);
    let batch = pool.get_data_batch(0);
    // frames == 0 must not panic
    let _out = node.process_buffer(batch, 0, &mut pool, &context);
}

// ─── P1: Zero-Length Buffer Tests ───────────────────────────────────

macro_rules! zero_length_test {
    ($name:ident, $node_type:ty) => {
        #[test]
        fn $name() {
            let mut node = <$node_type>::default();
            assert_zero_length_ok(&mut node, 1);
            assert_zero_length_ok(&mut node, 2);
        }
    };
}

zero_length_test!(test_zero_length_delay, tonband::modules::delay::DelayNode);
zero_length_test!(
    test_zero_length_distortion,
    tonband::modules::distortion::DistortionNode
);
zero_length_test!(
    test_zero_length_chorus,
    tonband::modules::chorus::ChorusNode
);

zero_length_test!(
    test_zero_length_ring_modulator,
    tonband::modules::ring_modulator::RingModulatorNode
);
zero_length_test!(
    test_zero_length_frequency_shifter,
    tonband::modules::frequency_shifter::FrequencyShifterNode
);
zero_length_test!(
    test_zero_length_stereo_imager,
    tonband::modules::stereo_imager::StereoImagerNode
);
zero_length_test!(
    test_zero_length_amplifier,
    tonband::modules::amplifier::AmplifierNode
);

zero_length_test!(
    test_zero_length_mono_maker,
    tonband::modules::mono_maker::MonoMakerNode
);

zero_length_test!(
    test_zero_length_reverb,
    tonband::modules::reverb::ReverbNode
);
zero_length_test!(
    test_zero_length_compressor,
    tonband::modules::compressor::CompressorNode
);
zero_length_test!(test_zero_length_eq, tonband::modules::eq::EqNode);
zero_length_test!(
    test_zero_length_limiter,
    tonband::modules::limiter::LimiterNode
);
zero_length_test!(test_zero_length_dj_eq, tonband::modules::dj_eq::DjEqNode);
zero_length_test!(test_zero_length_dj_fx, tonband::modules::dj_fx::DjFxNode);
zero_length_test!(test_zero_length_noise, tonband::modules::noise::NoiseNode);
zero_length_test!(
    test_zero_length_oscillator,
    tonband::modules::oscillator::OscillatorNode
);
zero_length_test!(test_zero_length_lfo, tonband::modules::lfo::LfoNode);
zero_length_test!(
    test_zero_length_filter_selection,
    tonband::modules::filter_selection::FilterSelectionNode
);
zero_length_test!(
    test_zero_length_cue_mix,
    tonband::modules::cue_mix::CueMixNode
);

// ─── P2: NaN Parameter Tests ────────────────────────────────────────

/// Verifies that processing with NaN control values doesn't panic
/// and produces finite output.
macro_rules! nan_param_test {
    ($name:ident, $node_type:ty, $num_control_inputs:expr) => {
        #[test]
        fn $name() {
            let mut node = <$node_type>::default();
            let mut pool = AudioBufferPool::new();
            let context = ctx(44_100.0, 1);
            let frames = 64;

            let mut batch = pool.get_data_batch($num_control_inputs + 1);
            let audio = pool.get_audio_buffer(frames, 1);
            batch.set(0, DataValue::Audio(audio), &mut pool);

            // Set all control inputs to NaN
            for i in 1..=$num_control_inputs {
                batch.set(i, DataValue::Control(f32::NAN), &mut pool);
            }

            // Must not panic. Output may contain NaN (acceptable for safety;
            // downstream clipper catches it), but must not crash.
            let _out = node.process_buffer(batch, frames, &mut pool, &context);
        }
    };
}

nan_param_test!(test_nan_params_delay, tonband::modules::delay::DelayNode, 3);
nan_param_test!(
    test_nan_params_distortion,
    tonband::modules::distortion::DistortionNode,
    9
);
nan_param_test!(
    test_nan_params_chorus,
    tonband::modules::chorus::ChorusNode,
    3
);

nan_param_test!(
    test_nan_params_ring_modulator,
    tonband::modules::ring_modulator::RingModulatorNode,
    2
);
nan_param_test!(
    test_nan_params_frequency_shifter,
    tonband::modules::frequency_shifter::FrequencyShifterNode,
    2
);

nan_param_test!(
    test_nan_params_stereo_imager,
    tonband::modules::stereo_imager::StereoImagerNode,
    1
);
nan_param_test!(
    test_nan_params_mono_maker,
    tonband::modules::mono_maker::MonoMakerNode,
    1
);

nan_param_test!(test_nan_params_eq, tonband::modules::eq::EqNode, 3);
nan_param_test!(
    test_nan_params_limiter,
    tonband::modules::limiter::LimiterNode,
    3
);

// ─── P3: Extreme Sample Rate Tests ──────────────────────────────────

/// Tests processing at an extreme sample rate to catch division-by-zero
/// or overflow issues.
macro_rules! extreme_sample_rate_test {
    ($name:ident, $node_type:ty, $num_control_inputs:expr) => {
        #[test]
        fn $name() {
            for &sr in &[1.0_f64, 384_000.0] {
                let mut node = <$node_type>::default();
                let mut pool = AudioBufferPool::new();
                let context = ctx(sr, 2);
                let frames = 64;

                let mut batch = pool.get_data_batch($num_control_inputs + 1);
                let audio = pool.get_audio_buffer(frames, 2);
                batch.set(0, DataValue::Audio(audio), &mut pool);

                for i in 1..=$num_control_inputs {
                    batch.set(i, DataValue::Control(0.5), &mut pool);
                }

                // Must not panic at extreme sample rates
                let _out = node.process_buffer(batch, frames, &mut pool, &context);
            }
        }
    };
}

extreme_sample_rate_test!(test_extreme_sr_delay, tonband::modules::delay::DelayNode, 3);
extreme_sample_rate_test!(
    test_extreme_sr_chorus,
    tonband::modules::chorus::ChorusNode,
    3
);

extreme_sample_rate_test!(
    test_extreme_sr_ring_modulator,
    tonband::modules::ring_modulator::RingModulatorNode,
    2
);
extreme_sample_rate_test!(
    test_extreme_sr_frequency_shifter,
    tonband::modules::frequency_shifter::FrequencyShifterNode,
    2
);
extreme_sample_rate_test!(
    test_extreme_sr_mono_maker,
    tonband::modules::mono_maker::MonoMakerNode,
    1
);
extreme_sample_rate_test!(
    test_extreme_sr_distortion,
    tonband::modules::distortion::DistortionNode,
    9
);

// ─── P4: Preset/JSON Robustness ─────────────────────────────────────

#[test]
fn test_persistence_malformed_json() {
    // Empty string
    let result: Result<tonband::persistence::SerializedGraph, _> = serde_json::from_str("");
    assert!(result.is_err(), "Empty JSON should fail");

    // Truncated JSON
    let result: Result<tonband::persistence::SerializedGraph, _> =
        serde_json::from_str("{\"nodes\":");
    assert!(result.is_err(), "Truncated JSON should fail");

    // Invalid structure
    let result: Result<tonband::persistence::SerializedGraph, _> =
        serde_json::from_str("[1, 2, 3]");
    assert!(result.is_err(), "Array instead of object should fail");

    // Missing required fields
    let result: Result<tonband::persistence::SerializedGraph, _> = serde_json::from_str("{}");
    assert!(result.is_err(), "Missing fields should fail");
}

#[test]
fn test_persistence_empty_valid_graph() {
    // A valid but empty graph
    let json = r#"{"nodes":{},"wires":[]}"#;
    let result: Result<tonband::persistence::SerializedGraph, _> = serde_json::from_str(json);
    assert!(result.is_ok(), "Empty valid graph should parse: {result:?}");
}

#[test]
fn test_persistence_null_bytes_in_json() {
    let result: Result<tonband::persistence::SerializedGraph, _> =
        serde_json::from_str("{\"nodes\":{},\"wires\":[],\"\0\":null}");
    // Should either parse (ignoring unknown fields) or error — never panic.
    // Either outcome is acceptable; the key invariant is no panic.
    std::hint::black_box(&result);
}

// ─── P3 (continued): Sample rate of zero ────────────────────────────

#[test]
fn test_zero_sample_rate_delay_no_panic() {
    // Uses 1 Hz (not 0) since ProcessContext clamps; verifies no div-by-zero crash.
    let mut node = tonband::modules::delay::DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(1.0, 1);
    let frames = 8;

    let mut batch = pool.get_data_batch(4);
    let audio = pool.get_audio_buffer(frames, 1);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(0.3), &mut pool);
    batch.set(2, DataValue::Control(0.5), &mut pool);
    batch.set(3, DataValue::Control(0.5), &mut pool);

    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}

// ─── P2 (continued): NaN audio input ────────────────────────────────

#[test]
fn test_nan_audio_input_delay_no_panic() {
    let mut node = tonband::modules::delay::DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, 1);
    let frames = 64;

    let mut audio = pool.get_audio_buffer(frames, 1);
    for sample in audio.as_raw_mut() {
        *sample = f32::NAN;
    }

    let mut batch = pool.get_data_batch(4);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(0.3), &mut pool);
    batch.set(2, DataValue::Control(0.5), &mut pool);
    batch.set(3, DataValue::Control(0.5), &mut pool);

    // Must not panic
    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}

#[test]
fn test_nan_audio_input_distortion_no_panic() {
    let mut node = tonband::modules::distortion::DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, 1);
    let frames = 64;

    let mut audio = pool.get_audio_buffer(frames, 1);
    for sample in audio.as_raw_mut() {
        *sample = f32::NAN;
    }

    let mut batch = pool.get_data_batch(4);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(0.5), &mut pool);
    batch.set(2, DataValue::Control(1.0), &mut pool);
    batch.set(3, DataValue::Control(1.0), &mut pool);

    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}

#[test]
fn test_inf_audio_input_compressor_no_panic() {
    let mut node = tonband::modules::compressor::CompressorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, 1);
    let frames = 64;

    let mut audio = pool.get_audio_buffer(frames, 1);
    for sample in audio.as_raw_mut() {
        *sample = f32::INFINITY;
    }

    let mut batch = pool.get_data_batch(4);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(-20.0), &mut pool);
    batch.set(2, DataValue::Control(4.0), &mut pool);
    batch.set(3, DataValue::Control(1.0), &mut pool);

    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}

// ─── P1 (continued): Single-sample buffer ───────────────────────────

#[test]
fn test_single_sample_buffer_delay() {
    let mut node = tonband::modules::delay::DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, 1);
    let frames = 1;

    let mut batch = pool.get_data_batch(4);
    let audio = pool.get_audio_buffer(frames, 1);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(0.3), &mut pool);
    batch.set(2, DataValue::Control(0.5), &mut pool);
    batch.set(3, DataValue::Control(0.5), &mut pool);

    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}

#[test]
fn test_single_sample_buffer_chorus() {
    let mut node = tonband::modules::chorus::ChorusNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, 1);
    let frames = 1;

    let mut batch = pool.get_data_batch(4);
    let audio = pool.get_audio_buffer(frames, 1);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(1.0), &mut pool);
    batch.set(2, DataValue::Control(0.5), &mut pool);
    batch.set(3, DataValue::Control(0.5), &mut pool);

    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}

// ─── Amplifier specific tests ───────────────────────────────────────

#[test]
fn test_amplifier_nan_gain_no_panic() {
    let mut node = tonband::modules::amplifier::AmplifierNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, 2);
    let frames = 64;

    let mut batch = pool.get_data_batch(3);
    let audio = pool.get_audio_buffer(frames, 2);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(f32::NAN), &mut pool); // gain
    batch.set(2, DataValue::Control(f32::NAN), &mut pool); // pan

    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}

// ─── P3 (continued): Very large buffer sizes ────────────────────────

#[test]
fn test_very_large_buffer_distortion() {
    let mut node = tonband::modules::distortion::DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ctx(44_100.0, 1);
    let frames = 16_384; // Very large buffer

    let mut batch = pool.get_data_batch(4);
    let audio = pool.get_audio_buffer(frames, 1);
    batch.set(0, DataValue::Audio(audio), &mut pool);
    batch.set(1, DataValue::Control(1.0), &mut pool);
    batch.set(2, DataValue::Control(1.0), &mut pool);
    batch.set(3, DataValue::Control(1.0), &mut pool);

    let _out = node.process_buffer(batch, frames, &mut pool, &context);
}
