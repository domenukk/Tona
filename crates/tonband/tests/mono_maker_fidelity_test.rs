mod harness;

use harness::TestHarness;
use tonband::modules::mono_maker::MonoMakerNode;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

/// Generate a sine wave at a given frequency.
fn sine_wave(freq: f32, frames: usize, sample_rate: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f32 / sample_rate;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect()
}

/// Interleave two mono signals into a stereo buffer.
fn interleave_stereo(left: &[f32], right: &[f32]) -> Vec<f32> {
    let mut stereo = Vec::with_capacity(left.len() + right.len());
    for (&l, &r) in left.iter().zip(right.iter()) {
        stereo.push(l);
        stereo.push(r);
    }
    stereo
}

#[test]
fn test_mono_maker_dc_signal_summed_to_mono() {
    // A stereo DC signal with different L/R values should have its low
    // frequencies summed to mono after settling.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = MonoMakerNode::default();
    node.sample_rate = SAMPLE_RATE;

    // Left = +1.0 DC, Right = -1.0 DC
    let left = vec![1.0; FRAMES];
    let right = vec![-1.0; FRAMES];
    let stereo_data = interleave_stereo(&left, &right);

    let in_signal = harness.create_audio(&stereo_data, 2);
    let crossover_param = harness.create_control(120.0);
    let stereo_width = harness.create_control(1.0);
    let mono_amount = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            crossover_param,
            stereo_width,
            mono_amount,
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Left (+1.0) and Right (-1.0) DC low frequencies are summed to mono:
    // (1.0 + -1.0) / 2.0 = 0.0, so both channels cancel to centered mono (0.0).
    let settle_start = FRAMES * 3 / 4;
    for i in settle_start..FRAMES {
        let l = out_data[i * 2];
        let r = out_data[i * 2 + 1];
        assert!(
            l.is_finite() && r.is_finite(),
            "Output must be finite. Frame {i}: L={l}, R={r}"
        );
        assert!(
            l.abs() < 1e-3 && r.abs() < 1e-3 && (l - r).abs() < 1e-4,
            "Opposing DC low frequencies must cancel to mono (0.0). Frame {i}: L={l}, R={r}"
        );
    }
}

#[test]
fn test_mono_maker_low_freq_summed_high_freq_preserved() {
    // 50 Hz on L, 5 kHz on R, crossover at 120 Hz: low should mono-sum, high stays on R
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = MonoMakerNode::default();
    node.sample_rate = SAMPLE_RATE;

    let low_sine = sine_wave(50.0, FRAMES, SAMPLE_RATE);
    let high_sine = sine_wave(5000.0, FRAMES, SAMPLE_RATE);
    let stereo_data = interleave_stereo(&low_sine, &high_sine);

    let in_signal = harness.create_audio(&stereo_data, 2);
    let crossover_param = harness.create_control(120.0);
    let stereo_width = harness.create_control(1.0);
    let mono_amount = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            crossover_param,
            stereo_width,
            mono_amount,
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // After filter settling, measure RMS of high frequency on both channels.
    // The high-freq sine should remain predominantly on the right channel.
    let analysis_start = FRAMES / 2;
    let analysis_len = FRAMES - analysis_start;

    let mut left_high_rms = 0.0_f32;
    let mut right_rms = 0.0_f32;

    for i in analysis_start..FRAMES {
        let l = out_data[i * 2];
        let r = out_data[i * 2 + 1];
        left_high_rms += l * l;
        right_rms += r * r;
    }
    left_high_rms = (left_high_rms / analysis_len as f32).sqrt();
    right_rms = (right_rms / analysis_len as f32).sqrt();

    // Right channel should have significant energy (the high-freq sine).
    assert!(
        right_rms > 0.1,
        "Right channel should have high-freq energy, got RMS={right_rms}"
    );

    // The left channel will have some low-freq mono content but much less
    // high-freq than the right.
    assert!(
        right_rms > left_high_rms * 0.5,
        "Right channel RMS ({right_rms}) should be comparable or larger than left ({left_high_rms})"
    );
}

#[test]
fn test_mono_maker_mono_passthrough() {
    // A mono input should pass through unchanged.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = MonoMakerNode::default();
    node.sample_rate = SAMPLE_RATE;

    let input_data = sine_wave(440.0, FRAMES, SAMPLE_RATE);
    let in_signal = harness.create_audio(&input_data, 1);
    let crossover_param = harness.create_control(120.0);
    let stereo_width = harness.create_control(1.0);
    let mono_amount = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            crossover_param,
            stereo_width,
            mono_amount,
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate().take(FRAMES) {
        assert!(
            (val - input_data[i]).abs() < 1e-6,
            "Mono input should pass through unchanged at frame {i}"
        );
    }
}

#[test]
fn test_mono_maker_identical_stereo_unchanged() {
    // If L and R are identical, the output should be very close to the input.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = MonoMakerNode::default();
    node.sample_rate = SAMPLE_RATE;

    let mono_signal = sine_wave(100.0, FRAMES, SAMPLE_RATE);
    let stereo_data = interleave_stereo(&mono_signal, &mono_signal);

    let in_signal = harness.create_audio(&stereo_data, 2);
    let crossover_param = harness.create_control(120.0);
    let stereo_width = harness.create_control(1.0);
    let mono_amount = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            crossover_param,
            stereo_width,
            mono_amount,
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // After settling, L and R should be approximately equal (they were identical).
    let settle_start = FRAMES / 4;
    for i in settle_start..FRAMES {
        let l = out_data[i * 2];
        let r = out_data[i * 2 + 1];
        assert!(
            (l - r).abs() < 1e-4,
            "Identical stereo should remain identical. Frame {i}: L={l}, R={r}"
        );
    }
}
