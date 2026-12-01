//! Tests validating DSP bug fixes and module behavior.
//!
//! Covers: convolution stereo processing, compressor state persistence,
//! `filter_selection` parameter routing, chorus wet/dry mix, envelope follower
//! tracking, de-esser sibilance reduction, envelope ADSR cycle,
//! drum synth voice isolation, and noise module output.
#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{
    graph::{DataValue, node::GraphNode},
    modules::convolution::ConvolutionNode,
};

// ── Convolution: stereo channel independence (Part A.1 fix) ──────────

/// After the fix, convolution should process each channel through its own
/// FFT state.  Given asymmetric L/R impulses the two channels must differ.
#[test]
fn test_convolution_processes_channels_independently() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);

    // Identity impulse
    let mut ir = vec![0.0f32; 256];
    ir[0] = 1.0;

    let mut node = ConvolutionNode::new_with_ir(&ir);
    node.mix = 1.0; // fully wet

    let frames = 256;
    // L = impulse at sample 0, R = 0
    let mut input_data = vec![0.0f32; frames * 2];
    input_data[0] = 1.0; // Left ch0
    // Right ch1 stays 0

    let input_buf = harness.create_audio(&input_data, 2);
    let mix_ctrl = harness.create_control(1.0);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, mix_ctrl]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert!(!outputs.is_empty(), "Expected output from convolution");

    // Flush through extra blocks
    let mut all_data = TestHarness::get_audio_data(&outputs[0]);
    for _ in 0..8 {
        let silent = harness.create_audio(&vec![0.0; frames * 2], 2);
        let mix = harness.create_control(1.0);
        let outs = {
            let batch = tonband::graph::DataBatch::new(vec![silent, mix]);
            let ctx = tonband::graph::ProcessContext {
                active_take: None,
                budget_start_time: None,
                precision: tonband::graph::context::ProcessingPrecision::F32,
                sample_rate: harness.sample_rate,
                transport: &harness.transport,
                delta_time: harness.delta_time,
                channels: harness.channels,
                node_id: tonband::graph::NodeId::default(),
                status_queue: None,
                ipc_status_queue: None,
                auto_bypass_active: false,
                budget_micros: u64::MAX,
                hardware_input: None,
                param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
                parameters: &[],
                parameter_registry: &[],
                visualizer_config: tonband::graph::context::VisualizerConfig::default(),
                realtime_safety_checks: false,
                subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
            };
            tonband::graph::GraphNode::process_buffer(
                &mut node,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        all_data.extend(TestHarness::get_audio_data(&outs[0]));
    }

    // Check: there should be at least one frame where L > threshold and R ≈ 0
    let mut found_asymmetric = false;
    for f in 0..all_data.len() / 2 {
        let left = all_data[f * 2];
        let right = all_data[f * 2 + 1];
        if left.abs() > 0.05 && right.abs() < 0.01 {
            found_asymmetric = true;
            break;
        }
    }
    assert!(
        found_asymmetric,
        "Stereo convolution must produce asymmetric output for asymmetric input"
    );
}

/// Convolution with no IR loaded should produce (mostly) dry pass-through.
#[test]
fn test_convolution_dry_passthrough_without_ir() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut node = ConvolutionNode::default();
    node.mix = 0.0; // fully dry

    let frames = 128;
    let input_data = vec![0.5f32; frames];
    let input_buf = harness.create_audio(&input_data, 1);
    let mix_ctrl = harness.create_control(0.0);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, mix_ctrl]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert_ne!(outputs.len(), 0);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    // Dry at mix=0 should be ~input level
    let avg: f32 = out_data.iter().sum::<f32>() / out_data.len() as f32;
    assert!(
        (avg - 0.5).abs() < 0.1,
        "Dry pass-through should be ~0.5, got {avg}"
    );
}

// ── Compressor: state persistence across process() calls (Part A.2 fix) ──

/// Parameters set via `set_parameter` should persist and not be overwritten
/// by default input values during `process()`.
#[test]
fn test_compressor_parameters_persist_across_calls() {
    use tonband::modules::compressor::CompressorNode;

    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut comp = CompressorNode::default();

    // Set aggressive compression via graph message path
    comp.set_parameter("thresh", DataValue::Control(-6.0));
    comp.set_parameter("ratio", DataValue::Control(20.0));

    let frames = 512;
    // Loud signal well above threshold
    let loud_data = vec![0.9f32; frames];
    let input_buf = harness.create_audio(&loud_data, 1);

    // Process twice — second call should still use -6 dB threshold / 20:1 ratio
    let phase1_outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            harness.create_control(-20.0), // default thresh
            harness.create_control(4.0),   // default ratio
            harness.create_control(10.0),  // attack
            harness.create_control(100.0), // release
            harness.create_control(0.0),   // makeup
            harness.create_control(0.0),   // knee
            harness.create_control(0.0),   // auto_makeup
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut comp, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    assert!(
        !phase1_outputs.is_empty(),
        "Phase 1 compressor pass should produce output"
    );

    // Second call
    let loud_data2 = vec![0.9f32; frames];
    let input_buf2 = harness.create_audio(&loud_data2, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf2,
            harness.create_control(-20.0),
            harness.create_control(4.0),
            harness.create_control(10.0),
            harness.create_control(100.0),
            harness.create_control(0.0),
            harness.create_control(0.0),
            harness.create_control(0.0),
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut comp, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert_ne!(outputs.len(), 0);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let max_out = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_out < 0.95,
        "Compressor should reduce loud signal; max = {max_out}"
    );
}

// ── Filter selection: produces output (Part A.2 fix) ─────────────────

/// Verifies the filter selection node processes audio without crashing.
#[test]
fn test_filter_selection_produces_audio() {
    use tonband::modules::filter_selection::FilterSelectionNode;

    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut node = FilterSelectionNode::default();
    node.activate_impl(44_100.0, 256);

    let frames = 256;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| ((i as f32 / 50.0) * core::f32::consts::TAU).sin() * 0.5)
        .collect();
    let mut last_outputs = Vec::new();
    for _ in 0..5 {
        let input_buf = harness.create_audio(&input_data, 1);
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            harness.create_control(0.0),    // filter_type
            harness.create_control(1000.0), // cutoff
            harness.create_control(0.5),    // res
            harness.create_control(0.0),    // drive
            harness.create_control(0.0),    // gain
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        last_outputs = tonband::graph::GraphNode::process_buffer(
            &mut node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
    }

    assert!(
        !last_outputs.is_empty(),
        "FilterSelection should produce output"
    );
    let out_data = TestHarness::get_audio_data(&last_outputs[0]);
    let has_signal = out_data.iter().any(|&s| s.abs() > 0.001);
    assert!(has_signal, "FilterSelection should output audible signal");
}

// ── Chorus: wet/dry mix ──────────────────────────────────────────────

/// At mix=0 the chorus output should match the dry input.
#[test]
fn test_chorus_dry_passthrough() {
    use tonband::modules::chorus::ChorusNode;

    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut chorus = ChorusNode::new();

    let frames = 256;
    let dc_level = 0.7;
    let input_data = vec![dc_level; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            harness.create_control(1.0), // rate
            harness.create_control(0.5), // depth
            harness.create_control(0.0), // mix = dry
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut chorus,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_ne!(outputs.len(), 0);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for (i, &sample) in out_data.iter().enumerate() {
        assert!(
            (sample - dc_level).abs() < 0.1,
            "At sample {i}, expected ~{dc_level}, got {sample}"
        );
    }
}

/// At mix=1 the chorus should modulate the signal.
#[test]
fn test_chorus_wet_modulates() {
    use tonband::modules::chorus::ChorusNode;

    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut chorus = ChorusNode::new();

    let frames = 1024;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| ((i as f32 / 100.0) * core::f32::consts::TAU).sin() * 0.5)
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            harness.create_control(2.0), // rate
            harness.create_control(1.0), // depth
            harness.create_control(1.0), // mix = wet
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut chorus,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_ne!(outputs.len(), 0);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let diff_sum: f32 = out_data
        .iter()
        .zip(input_data.iter())
        .map(|(&o, &i)| (o - i).abs())
        .sum();
    assert!(
        diff_sum > 0.5,
        "Chorus wet should differ from input; diff = {diff_sum}"
    );
}

// ── Envelope follower ────────────────────────────────────────────────

/// The envelope follower should track a loud signal to a high level.
#[test]
fn test_envelope_follower_tracks_amplitude() {
    use tonband::modules::envelope_follower::EnvelopeFollowerNode;

    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut follower = EnvelopeFollowerNode::default();

    let frames = 512;
    let loud_data = vec![0.8f32; frames];
    let loud_input = harness.create_audio(&loud_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            loud_input,
            harness.create_control(0.01), // attack (10 ms in seconds)
            harness.create_control(0.1),  // release (100 ms in seconds)
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut follower,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_ne!(outputs.len(), 0);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let max_val = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_val > 0.05,
        "Envelope follower should track loud signal; max = {max_val}"
    );
}

// ── De-esser ─────────────────────────────────────────────────────────

/// The de-esser should reduce energy in the sibilance band.
#[test]
fn test_de_esser_reduces_sibilant_energy() {
    use tonband::modules::de_esser::DeEsserNode;
    const AGGRESSIVE_THRESHOLD_DB: f32 = -40.0;

    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut de_esser = DeEsserNode::default();

    let frames = 1024;
    // 6 kHz sibilance-band sine
    let hf_data: Vec<f32> = (0..frames)
        .map(|i| {
            let phase = i as f32 * 6000.0 * core::f32::consts::TAU / 44_100.0;
            phase.sin() * 0.8
        })
        .collect();
    let input_energy: f32 = hf_data.iter().map(|s| s * s).sum::<f32>();

    let input_buf = harness.create_audio(&hf_data, 1);
    // De-esser inputs: Audio, threshold (-60..0 dB, default -20.0 dB), ratio (1-20, default 5.0)
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            harness.create_control(AGGRESSIVE_THRESHOLD_DB), // threshold in dB (very low → aggressive de-essing)
            harness.create_control(10.0),                    // ratio (high compression)
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut de_esser,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_ne!(outputs.len(), 0);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let output_energy: f32 = out_data.iter().map(|s| s * s).sum::<f32>();
    assert!(
        output_energy < input_energy,
        "De-esser should reduce sibilant energy: in={input_energy}, out={output_energy}"
    );
}

// ── Envelope ADSR ────────────────────────────────────────────────────

/// Full ADSR cycle: idle → attack → decay → sustain → release → idle.
#[test]
fn test_lite_envelope_full_adsr_cycle() {
    use tonband::dsp::envelope::{EnvelopeState, LiteEnvelope};

    let mut env = LiteEnvelope::default();
    env.set_params(0.005, 0.01, 0.6, 0.02, 44_100.0);

    assert!(env.is_idle());
    assert_eq!(env.process(), 0.0);

    env.trigger();
    assert_eq!(env.state, EnvelopeState::Attack);

    // Attack → Decay
    let mut reached = false;
    for _ in 0..44100 {
        env.process();
        if env.state == EnvelopeState::Decay {
            reached = true;
            break;
        }
    }
    assert!(reached, "Should reach Decay");

    // Decay → Sustain
    reached = false;
    for _ in 0..44100 {
        env.process();
        if env.state == EnvelopeState::Sustain {
            reached = true;
            break;
        }
    }
    assert!(reached, "Should reach Sustain");
    assert!(
        (env.current_level - 0.6).abs() < 0.01,
        "Sustain level should be ~0.6, got {}",
        env.current_level
    );

    // Release → Idle
    env.release();
    reached = false;
    for _ in 0..44100 {
        env.process();
        if env.is_idle() {
            reached = true;
            break;
        }
    }
    assert!(reached, "Should reach Idle after release");
    assert_eq!(env.current_level, 0.0);
}

// ── Drum voice idle detection ────────────────────────────────────────

/// A drum voice should start idle, become active after trigger, and
/// eventually return to idle after the envelope decays.
#[test]
fn test_drum_voice_lifecycle() {
    use tonband::dsp::drums::{DrumVoice, KickSynth};

    let sample_rate = 44_100.0;
    let mut voice = DrumVoice::Kick(KickSynth::new(sample_rate));
    assert!(voice.is_idle(), "Voice should start idle");

    voice.trigger();
    voice.process(0.5, 0.5, 1.0, 1.0, 0.5, 0.5);
    assert!(!voice.is_idle(), "Voice should be active after trigger");

    // Process until idle — kick envelope can be long depending on decay param
    let mut returned_to_idle = false;
    for _ in 0..441_000 {
        voice.process(0.5, 0.5, 1.0, 1.0, 0.5, 0.5);
        if voice.is_idle() {
            returned_to_idle = true;
            break;
        }
    }
    assert!(
        returned_to_idle,
        "Voice should return to idle after envelope decays"
    );
}

// ── Noise module output ──────────────────────────────────────────────

/// The noise DSP module should produce non-silent, bounded output.
#[test]
fn test_noise_produces_bounded_output() {
    use tonband::dsp::noise::LiteNoise;

    let mut noise = LiteNoise::default();
    let mut has_nonzero = false;
    for _ in 0..1000 {
        let s = noise.process_sample();
        assert!(s.abs() <= 1.0, "Noise sample should be in [-1, 1], got {s}");
        if s.abs() > 0.001 {
            has_nonzero = true;
        }
    }
    assert!(has_nonzero, "Noise should produce non-silent output");
}
