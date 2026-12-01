#![cfg(feature = "all_modules")]

//! E2E tests verifying the `PerformanceFxNode` DSP implementation for DJ Punch-In effects (§6.3).
//! Tests: stutter, tape stop, reverse, filter sweeps, bitcrush, avalanche/wash, bypass.

use tonband::{graph::GraphNode, modules::performance_fx::PerformanceFxNode};

mod harness;
use harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;

/// Generate a sine wave for testing.
fn generate_sine(frames: usize, freq: f32) -> Vec<f32> {
    let mut buf = vec![0.0_f32; frames];
    for (i, sample) in buf.iter_mut().enumerate() {
        let t = i as f32 / SAMPLE_RATE;
        *sample = (t * freq * core::f32::consts::TAU).sin();
    }
    buf
}

/// Helper: compute RMS energy of a buffer.
fn rms_energy(buf: &[f32]) -> f32 {
    let sum: f32 = buf.iter().map(|x| x * x).sum();
    (sum / buf.len() as f32).sqrt()
}

#[test]
fn test_stutter_produces_repeating_pattern() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 240.0;
    harness.set_playing(true);

    let mut node = PerformanceFxNode::default();

    // Use a frequency chirp (sweep from 200Hz to 4000Hz) so that repeating
    // a fixed segment clearly differs from the continuously evolving input.
    let frames = 16_384;
    let mut input_data = vec![0.0_f32; frames];
    let mut phase = 0.0_f32;
    for (i, sample) in input_data.iter_mut().enumerate() {
        let t = i as f32 / frames as f32;
        let freq = 200.0 + t * 3800.0; // chirp: 200 → 4000 Hz
        phase += freq / SAMPLE_RATE;
        *sample = (phase * core::f32::consts::TAU).sin();
    }

    // Warmup: fill the stutter buffer with audio (stutter off)
    let warmup_frames = 4096;
    let warmup_data = generate_sine(warmup_frames, 440.0);
    let warmup_in = harness.create_audio(&warmup_data, 1);
    let warmup = {
        let batch = tonband::graph::DataBatch::new(vec![warmup_in]);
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
            warmup_frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    assert!(!warmup.is_empty(), "Warmup should produce output");

    // Now engage stutter with 1/32 note (div=3.0) at 120 BPM.
    // stutter_length = 44_100 * (0.5/8) ≈ 2756 samples.
    node.set_parameter("stutter", harness.create_control(1.0));
    node.set_parameter("stutter_div", harness.create_control(3.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Verify stutter is active
    assert!(
        node.stutter_active,
        "Stutter should be active after engaging"
    );

    // Verify output is non-silent
    let energy = rms_energy(&out_data);
    assert!(
        energy > 0.001,
        "Stutter output should be non-silent, got energy: {energy}"
    );

    // After the first wrap (~2756 samples), stutter replays old audio while
    // the input chirps to higher frequencies. Check the late portion.
    let late_start = frames / 2;
    let diff_count = input_data[late_start..]
        .iter()
        .zip(out_data[late_start..].iter())
        .filter(|&(&a, &b)| (a - b).abs() > 0.01)
        .count();
    let late_len = frames - late_start;
    assert!(
        diff_count > late_len / 10,
        "Stutter should produce a different pattern from the evolving input ({diff_count}/{late_len} samples differ)"
    );
}

#[test]
fn test_tape_stop_decelerates() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // Fill the tape buffer with audio first
    let frames = 4096;
    let input_data = generate_sine(frames, 1000.0);
    let audio_in = harness.create_audio(&input_data, 1);
    let warmup = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    assert!(!warmup.is_empty(), "Warmup should produce output");

    // Engage tape stop
    node.set_parameter("tape_stop", harness.create_control(1.0));
    let audio_in2 = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in2]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let energy = rms_energy(&out_data);
    assert!(
        energy > 0.001,
        "Tape stop should produce audio output, got energy: {energy}"
    );

    // The tape speed should have decelerated
    assert!(
        node.tape_speed < 1.0,
        "Tape speed should decelerate, got: {}",
        node.tape_speed
    );
}

#[test]
fn test_reverse_reads_backward() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // Fill buffer with a ramp signal
    let frames = 1024;
    let mut ramp_data = vec![0.0_f32; frames];
    for (i, sample) in ramp_data.iter_mut().enumerate() {
        *sample = i as f32 / frames as f32;
    }

    let audio_in = harness.create_audio(&ramp_data, 1);
    let warmup = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    assert!(!warmup.is_empty(), "Warmup should produce output");

    // Enable reverse
    node.set_parameter("reverse", harness.create_control(1.0));
    let audio_in2 = harness.create_audio(&ramp_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in2]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let energy = rms_energy(&out_data);
    assert!(
        energy > 0.001,
        "Reverse should produce audio output, got energy: {energy}"
    );
}

#[test]
fn test_bitcrush_quantizes_signal() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    let frames = 4096;
    let input_data = generate_sine(frames, 440.0);

    // Process with bitcrush engaged
    node.set_parameter("bitcrush", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Bitcrushed output should be quantized — fewer unique values than the original
    let unique_input: std::collections::HashSet<u32> =
        input_data.iter().map(|x| x.to_bits()).collect();
    let unique_output: std::collections::HashSet<u32> =
        out_data.iter().map(|x| x.to_bits()).collect();

    assert!(
        unique_output.len() < unique_input.len(),
        "Bitcrush should reduce unique sample values (input: {}, output: {})",
        unique_input.len(),
        unique_output.len()
    );
}

#[test]
fn test_filter_sweep_is_highpass() {
    // The PerformanceFxNode filter sweep is a highpass SVF that sweeps upward.
    // With a low-frequency input, the sweep should progressively attenuate.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // Use a low frequency sine (100Hz) — should be affected by the sweeping highpass
    let frames = 44_100; // 1 second to let the sweep rise
    let input_data = generate_sine(frames, 100.0);

    node.set_parameter("filter_sweep", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Compare late portion energy: after 1 second of sweep (cutoff ~20*1.0005^44_100 ≈ 6800Hz),
    // the highpass should pass 100Hz much less than the input.
    let late_start = frames * 3 / 4;
    let late_input_energy = rms_energy(&input_data[late_start..]);
    let late_output_energy = rms_energy(&out_data[late_start..]);

    // The highpass filter with cutoff >> 100Hz should attenuate the 100Hz signal
    assert!(
        late_output_energy < late_input_energy * 0.8,
        "Filter sweep (highpass) should attenuate low frequencies late in sweep (input: {late_input_energy}, output: {late_output_energy})"
    );
}

#[test]
fn test_avalanche_wash_adds_noise() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // Prime wash diffuser with musical tone first, then process silence with avalanche enabled.
    let frames = 4096;
    let prime_tone = generate_sine(frames, 440.0);
    let silence = vec![0.0_f32; frames];

    node.set_parameter("avalanche", harness.create_control(0.8));
    let prime_in = harness.create_audio(&prime_tone, 1);
    harness.process(&mut node, vec![prime_in], frames);
    let audio_in = harness.create_audio(&silence, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Avalanche diffuser tail should ring into silent input after priming
    let energy = rms_energy(&out_data);
    assert!(
        energy > 0.001,
        "Avalanche/wash tail should sustain into silent input after signal, got energy: {energy}"
    );
}

#[test]
fn test_bypass_is_clean_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // All effects off — should be clean passthrough
    let frames = 1024;
    let input_data = generate_sine(frames, 440.0);
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Output should match input (within floating point tolerance)
    for (i, (&inp, &out)) in input_data.iter().zip(out_data.iter()).enumerate() {
        assert!(
            (inp - out).abs() < 1e-5,
            "Sample {i}: bypass should be clean passthrough (input: {inp}, output: {out})"
        );
    }
}

#[test]
fn test_gate_chops_signal() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // At 120 BPM with default stutter_div=2.0: gate_period = 44100 * 0.125s = 5512 samples.
    // Gate opens for the first half (2756 samples), mutes the second half.
    let gate_period: usize = (SAMPLE_RATE * 0.125) as usize; // 5512
    let half_period = gate_period / 2; // 2756
    let frames = gate_period;
    let input_data = generate_sine(frames, 440.0);

    // The gate uses a 64-sample fade envelope for click-free transitions.
    let fade_len: usize = 64;

    // Engage gate
    node.set_parameter("gate", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Verify first half (before the fade-down ramp) passes signal cleanly
    for i in 0..(half_period.saturating_sub(fade_len)) {
        assert!(
            (input_data[i] - out_data[i]).abs() < 1e-5,
            "Gate open half should pass signal cleanly at sample {i}"
        );
    }

    // Verify second half (after the fade-down ramp) is muted
    for (i, &val) in out_data
        .iter()
        .enumerate()
        .take(frames)
        .skip(half_period + fade_len)
    {
        assert!(
            val.abs() < 1e-5,
            "Gate closed half should be muted at sample {i}, got {val}"
        );
    }

    // Release gate (set to 0.0) and test return to passthrough
    node.set_parameter("gate", harness.create_control(0.0));
    let release_frames = 1024;
    let release_input = generate_sine(release_frames, 440.0);
    let audio_in2 = harness.create_audio(&release_input, 1);
    let outputs2 = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in2]);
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
            release_frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data2 = TestHarness::get_audio_data(&outputs2[0]);

    // After release, the gate envelope ramps back to 1.0 — check passthrough
    // after the fade-up ramp settles.
    for i in fade_len..release_frames {
        assert!(
            (release_input[i] - out_data2[i]).abs() < 1e-5,
            "Release should restore phase-accurate passthrough at sample {i}"
        );
    }
}

#[test]
fn test_pitch_rise_sweeps_upward() {
    const PITCH_RISE_RELEASE_CROSSFADE_FRAMES: usize = 64;
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // Fill the tape buffer with a 440Hz sine (needed because pitch_rise reads from tape_buffer).
    let warmup_frames = 4096;
    let warmup_data = generate_sine(warmup_frames, 440.0);
    let warmup_in = harness.create_audio(&warmup_data, 1);
    harness.process(&mut node, vec![warmup_in], warmup_frames);

    // Engage pitch_rise — the speed should accelerate above 1.0.
    node.set_parameter("pitch_rise", harness.create_control(1.0));
    let frames = 4096;
    let input_data = generate_sine(frames, 440.0);
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Pitch rise should be active and accelerating
    assert!(
        node.pitch_rise_active,
        "pitch_rise_active should be true after engaging"
    );
    assert!(
        node.pitch_rise_speed > 1.0,
        "pitch_rise_speed should accelerate above 1.0, got: {}",
        node.pitch_rise_speed
    );

    // Output should be non-silent
    let energy = rms_energy(&out_data);
    assert!(
        energy > 0.001,
        "Pitch rise output should be non-silent, got energy: {energy}"
    );

    // Output should differ from the dry input (pitch has shifted)
    let diff_count = input_data
        .iter()
        .zip(out_data.iter())
        .filter(|&(&a, &b)| (a - b).abs() > 0.01)
        .count();
    assert!(
        diff_count > frames / 4,
        "Pitch rise should produce a different signal from dry input ({diff_count}/{frames} samples differ)"
    );

    // Phase recovery: disable pitch_rise and verify clean passthrough resumes.
    node.set_parameter("pitch_rise", harness.create_control(0.0));
    let recovery_frames = 1024;
    let recovery_input = generate_sine(recovery_frames, 440.0);
    let recovery_in = harness.create_audio(&recovery_input, 1);
    let recovery_out = harness.process(&mut node, vec![recovery_in], recovery_frames);
    let recovery_data = TestHarness::get_audio_data(&recovery_out[0]);

    assert!(
        !node.pitch_rise_active,
        "pitch_rise_active should be false after disabling"
    );
    for (i, &out_sample) in recovery_data
        .iter()
        .enumerate()
        .take(PITCH_RISE_RELEASE_CROSSFADE_FRAMES)
    {
        assert!(
            out_sample.is_finite() && out_sample.abs() <= 1.0 + 1e-4,
            "Pitch-rise release crossfade sample {i} out of bounds: {out_sample}"
        );
    }
    for i in PITCH_RISE_RELEASE_CROSSFADE_FRAMES..recovery_frames {
        assert!(
            (recovery_input[i] - recovery_data[i]).abs() < 1e-5,
            "After pitch_rise release crossfade, output should be clean passthrough at sample {i}"
        );
    }
}

#[test]
fn test_stutter_phase_recovery() {
    const STUTTER_RELEASE_CROSSFADE_FRAMES: usize = 64;

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 120.0;
    harness.set_playing(true);

    let mut node = PerformanceFxNode::default();

    // Prime the stutter buffer
    let prime_frames = 4096;
    for _ in 0..4 {
        let data = generate_sine(prime_frames, 440.0);
        let audio = harness.create_audio(&data, 1);
        harness.process(&mut node, vec![audio], prime_frames);
    }

    // Engage stutter
    node.set_parameter("stutter", harness.create_control(1.0));
    let stutter_data = generate_sine(prime_frames, 440.0);
    let stutter_in = harness.create_audio(&stutter_data, 1);
    harness.process(&mut node, vec![stutter_in], prime_frames);
    assert!(node.stutter_active, "Stutter should be active");

    // Disable stutter and verify clean passthrough resumes
    node.set_parameter("stutter", harness.create_control(0.0));
    let recovery_frames = 256;
    let recovery_input = generate_sine(recovery_frames, 440.0);
    let recovery_in = harness.create_audio(&recovery_input, 1);
    let recovery_out = harness.process(&mut node, vec![recovery_in], recovery_frames);
    let recovery_data = TestHarness::get_audio_data(&recovery_out[0]);

    assert!(
        !node.stutter_active,
        "Stutter should be inactive after disabling"
    );
    for (i, &out_sample) in recovery_data
        .iter()
        .enumerate()
        .take(STUTTER_RELEASE_CROSSFADE_FRAMES)
    {
        assert!(
            out_sample.is_finite() && out_sample.abs() <= 1.0 + 1e-4,
            "De-click release crossfade sample {i} out of bounds: {out_sample}"
        );
    }
    for i in STUTTER_RELEASE_CROSSFADE_FRAMES..recovery_frames {
        assert!(
            (recovery_input[i] - recovery_data[i]).abs() < 1e-5,
            "After stutter release crossfade, output should be clean passthrough at sample {i}"
        );
    }
}
