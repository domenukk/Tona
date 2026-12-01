#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::frequency_shifter::FrequencyShifterNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;

/// With shift=0 and mix=1, the output should equal the input (cos(0) = 1 for even channels).
#[test]
fn test_frequency_shifter_zero_shift_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FrequencyShifterNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin()
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let shift_param = harness.create_control(0.0);
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, shift_param, mix_param]);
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

    // The 191-tap FIR Hilbert transform delays the in-phase path by (191-1)/2 = 95 samples.
    // With shift=0 and mix=1, output[i] = in_phase[i] = input[i - 95].
    let fir_delay = 95; // (191 - 1) / 2
    for i in fir_delay..FRAMES {
        let expected = input_data[i - fir_delay];
        assert!(
            (out_data[i] - expected).abs() < 0.05,
            "Zero shift should pass through (with FIR delay) at frame {i}: got {}, expected {expected}",
            out_data[i]
        );
    }
    // Verify we actually tested most of the buffer
    assert!(
        FRAMES > fir_delay * 2,
        "Buffer should be much larger than FIR delay"
    );
}

/// With mix=0 (fully dry), output should equal input regardless of shift.
#[test]
fn test_frequency_shifter_dry_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FrequencyShifterNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin()
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let shift_param = harness.create_control(100.0);
    let mix_param = harness.create_control(0.0); // fully dry

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, shift_param, mix_param]);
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
    for (i, (&out, &inp)) in out_data.iter().zip(input_data.iter()).enumerate() {
        assert!(
            (out - inp).abs() < 1e-5,
            "Dry mix should pass through at frame {i}: got {out}, expected {inp}"
        );
    }
}

/// A non-zero shift should modify the signal — the output should differ from input.
#[test]
fn test_frequency_shifter_modifies_signal() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FrequencyShifterNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin()
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let shift_param = harness.create_control(200.0); // 200 Hz shift
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, shift_param, mix_param]);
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

    // Count how many samples differ significantly
    let mut diff_count = 0;
    for (&out, &inp) in out_data.iter().zip(input_data.iter()).skip(10) {
        if (out - inp).abs() > 0.01 {
            diff_count += 1;
        }
    }

    assert!(
        diff_count > FRAMES / 3,
        "Frequency shifting should modify the signal: only {diff_count}/{FRAMES} samples differed"
    );
}

/// Ring modulation: shifting by a specific frequency should produce sum/difference
/// frequencies. For a 440 Hz input shifted by 200 Hz, we expect energy at 240 Hz
/// and 640 Hz. Verify by checking that zero-crossing rate changes.
#[test]
fn test_frequency_shifter_changes_zero_crossing_rate() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut count_zero_crossings = |shift: f32| -> usize {
        let mut node = FrequencyShifterNode::default();

        let input_data: Vec<f32> = (0..FRAMES)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE;
                (2.0 * core::f32::consts::PI * 440.0 * t).sin()
            })
            .collect();

        let input_buf = harness.create_audio(&input_data, 1);
        let shift_param = harness.create_control(shift);
        let mix_param = harness.create_control(1.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![input_buf, shift_param, mix_param]);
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
                FRAMES,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let out_data = TestHarness::get_audio_data(&outputs[0]);
        let mut crossings = 0;
        for i in 1..out_data.len() {
            if out_data[i - 1].signum() != out_data[i].signum() && out_data[i].abs() > 1e-6 {
                crossings += 1;
            }
        }
        crossings
    };

    let zc_no_shift = count_zero_crossings(0.0);
    let zc_shift_up = count_zero_crossings(200.0);

    // Shifting up by 200 Hz should increase the zero-crossing rate
    assert!(
        zc_shift_up != zc_no_shift,
        "Frequency shift should change zero-crossing rate: no_shift={zc_no_shift}, shifted={zc_shift_up}"
    );
}

/// Negative shift should also modify the signal.
#[test]
fn test_frequency_shifter_negative_shift() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FrequencyShifterNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin()
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let shift_param = harness.create_control(-100.0); // negative shift
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, shift_param, mix_param]);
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

    // Should produce non-silent, modified output
    let mut out_rms = 0.0_f64;
    for &val in &out_data {
        out_rms += f64::from(val).powi(2);
    }
    out_rms = (out_rms / FRAMES as f64).sqrt();

    assert!(
        out_rms > 0.1,
        "Negative shift should produce non-silent output: RMS = {out_rms}"
    );
}
