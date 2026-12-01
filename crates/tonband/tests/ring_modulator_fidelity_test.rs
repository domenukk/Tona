mod harness;

use harness::TestHarness;
use tonband::modules::ring_modulator::RingModulatorNode;

const SAMPLE_RATE: f32 = 44_100.0;

/// Compute DFT magnitude at a target frequency.
fn get_magnitude(data: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = data.len();
    let mut real = 0.0_f32;
    let mut imag = 0.0_f32;
    let k = target_freq * n as f32 / sample_rate;
    for (i, &sample) in data.iter().enumerate() {
        let angle = -core::f32::consts::TAU * k * i as f32 / n as f32;
        real += sample * angle.cos();
        imag += sample * angle.sin();
    }
    real.hypot(imag) / (n as f32 / 2.0)
}

#[test]
fn test_ring_modulator_sum_and_difference_frequencies() {
    // Ring modulation of a carrier at `fc` with a modulator at `fm` should
    // produce sum (fc+fm) and difference (fc-fm) frequencies.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = RingModulatorNode {
        sample_rate: SAMPLE_RATE,
        ..Default::default()
    };

    let carrier_freq = 1000.0;
    let modulator_freq = 300.0;
    let frames = 44_100; // 1 second for good frequency resolution

    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * carrier_freq * core::f32::consts::TAU).sin()
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let freq_param = harness.create_control(modulator_freq);
    let mix_param = harness.create_control(1.0); // 100% wet

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, freq_param, mix_param]);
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

    // Check for sum frequency (1000 + 300 = 1300 Hz)
    let mag_sum = get_magnitude(&out_data, carrier_freq + modulator_freq, SAMPLE_RATE);
    // Check for difference frequency (1000 - 300 = 700 Hz)
    let mag_diff = get_magnitude(&out_data, carrier_freq - modulator_freq, SAMPLE_RATE);
    // The original carrier should be reduced or absent
    let mag_carrier = get_magnitude(&out_data, carrier_freq, SAMPLE_RATE);

    assert!(
        mag_sum > 0.05,
        "Sum frequency ({} Hz) should be present: magnitude={mag_sum}",
        carrier_freq + modulator_freq
    );
    assert!(
        mag_diff > 0.05,
        "Difference frequency ({} Hz) should be present: magnitude={mag_diff}",
        carrier_freq - modulator_freq
    );
    // Sum and difference should be significant compared to carrier residual
    assert!(
        mag_sum > mag_carrier * 0.5 || mag_diff > mag_carrier * 0.5,
        "Sidebands should dominate. Sum={mag_sum}, Diff={mag_diff}, Carrier={mag_carrier}"
    );
}

#[test]
fn test_ring_modulator_dry_wet_mix() {
    // With mix=0.0, output should be identical to input.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = RingModulatorNode {
        sample_rate: SAMPLE_RATE,
        ..Default::default()
    };

    let frames = 4096;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let freq_param = harness.create_control(300.0);
    let mix_param = harness.create_control(0.0); // all dry

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, freq_param, mix_param]);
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

    for (i, &val) in out_data.iter().enumerate().take(frames) {
        assert!(
            (val - input_data[i]).abs() < 1e-6,
            "Mix=0 should produce dry signal at frame {i}"
        );
    }
}

#[test]
fn test_ring_modulator_silence_input() {
    // Silence in -> silence out.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = RingModulatorNode {
        sample_rate: SAMPLE_RATE,
        ..Default::default()
    };

    let frames = 2048;
    let input_data = vec![0.0; frames];

    let in_signal = harness.create_audio(&input_data, 1);
    let freq_param = harness.create_control(440.0);
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, freq_param, mix_param]);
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

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "Silence in should produce silence out at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_ring_modulator_dc_input() {
    // DC input * sine modulator = pure sine at modulator frequency.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = RingModulatorNode {
        sample_rate: SAMPLE_RATE,
        ..Default::default()
    };

    let mod_freq = 500.0;
    let frames = 44_100;
    let input_data = vec![1.0; frames]; // DC signal

    let in_signal = harness.create_audio(&input_data, 1);
    let freq_param = harness.create_control(mod_freq);
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, freq_param, mix_param]);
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

    // The output should have energy at the modulator frequency
    let mag_mod = get_magnitude(&out_data, mod_freq, SAMPLE_RATE);
    assert!(
        mag_mod > 0.3,
        "DC * sine modulator should produce strong modulator frequency: {mag_mod}"
    );

    // Should have minimal energy at very different frequencies
    let mag_other = get_magnitude(&out_data, 2000.0, SAMPLE_RATE);
    assert!(
        mag_mod > mag_other * 5.0,
        "Modulator freq ({mag_mod}) should dominate other frequencies ({mag_other})"
    );
}
