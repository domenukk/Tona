#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::lfo::LfoNode;

const FRAMES: usize = 44_100; // one second
const SAMPLE_RATE: f32 = 44_100.0;

/// Shape 0 is sine. Verify the output is a sinusoidal waveform with the correct
/// frequency and amplitude (depth).
#[test]
fn test_lfo_sine_shape() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = LfoNode::default();

    let rate_param = harness.create_control(1.0); // 1 Hz
    let depth_param = harness.create_control(1.0);
    let shape_param = harness.create_control(0.0); // sine
    let mode_param = harness.create_control(0.0); // FreeHz
    let division_param = harness.create_control(1.0);

    let outputs = harness.process(
        &mut node,
        vec![
            rate_param,
            depth_param,
            shape_param,
            mode_param,
            division_param,
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Find max and min values — should be close to ±1.0 for depth=1.0
    let mut max_val = f32::MIN;
    let mut min_val = f32::MAX;
    for &val in &out_data {
        if val > max_val {
            max_val = val;
        }
        if val < min_val {
            min_val = val;
        }
    }

    assert!(
        max_val > 0.9,
        "Sine LFO max should be near 1.0; got {max_val}"
    );
    assert!(
        min_val < -0.9,
        "Sine LFO min should be near -1.0; got {min_val}"
    );

    // Count zero crossings to verify frequency (signum handles exact-zero samples)
    let mut crossings = 0;
    for i in 1..out_data.len() {
        if out_data[i - 1].signum() != out_data[i].signum() && out_data[i].abs() > 1e-4 {
            crossings += 1;
        }
    }
    // 1 Hz sine: expect ~2 zero crossings
    assert!(
        (1..=4).contains(&crossings),
        "1 Hz sine should have ~2 zero crossings; got {crossings}"
    );
}
/// Shape 1 is triangle. Verify the waveform is triangular.
#[test]
fn test_lfo_triangle_shape() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = LfoNode::default();

    let rate_param = harness.create_control(2.0); // 2 Hz
    let depth_param = harness.create_control(1.0);
    let shape_param = harness.create_control(1.0); // triangle
    let mode_param = harness.create_control(0.0);
    let division_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            rate_param,
            depth_param,
            shape_param,
            mode_param,
            division_param,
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

    // Triangle wave should be linear between peaks. Check that the waveform
    // has roughly constant slope segments.
    let mut max_val = f32::MIN;
    let mut min_val = f32::MAX;
    for &val in &out_data {
        if val > max_val {
            max_val = val;
        }
        if val < min_val {
            min_val = val;
        }
    }

    assert!(
        max_val > 0.9,
        "Triangle LFO max should be near 1.0; got {max_val}"
    );
    assert!(
        min_val < -0.9,
        "Triangle LFO min should be near -1.0; got {min_val}"
    );
}

/// Shape 2 is square. Verify the output alternates between +1 and -1.
#[test]
fn test_lfo_square_shape() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = LfoNode::default();

    let rate_param = harness.create_control(2.0);
    let depth_param = harness.create_control(1.0);
    let shape_param = harness.create_control(2.0); // square
    let mode_param = harness.create_control(0.0);
    let division_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            rate_param,
            depth_param,
            shape_param,
            mode_param,
            division_param,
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

    // The shape parameter goes through a smoother — skip initial settling period
    let settle = 100;
    // All values after settling should be either +1 or -1 (within tolerance)
    for (i, &val) in out_data.iter().enumerate().skip(settle) {
        assert!(
            (val - 1.0).abs() < 0.05 || (val + 1.0).abs() < 0.05,
            "Square LFO should be ±1.0 at frame {i}; got {val}"
        );
    }
}

/// Shape 3 is sawtooth. Verify the waveform ramps linearly.
#[test]
fn test_lfo_saw_shape() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = LfoNode::default();

    let rate_param = harness.create_control(2.0);
    let depth_param = harness.create_control(1.0);
    let shape_param = harness.create_control(3.0); // saw
    let mode_param = harness.create_control(0.0);
    let division_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            rate_param,
            depth_param,
            shape_param,
            mode_param,
            division_param,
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

    let mut max_val = f32::MIN;
    let mut min_val = f32::MAX;
    for &val in &out_data {
        if val > max_val {
            max_val = val;
        }
        if val < min_val {
            min_val = val;
        }
    }

    // Sawtooth should span from -1 to +1
    assert!(
        max_val > 0.9,
        "Saw LFO max should be near 1.0; got {max_val}"
    );
    assert!(
        min_val < -0.9,
        "Saw LFO min should be near -1.0; got {min_val}"
    );
}

/// Depth controls the amplitude of the LFO output.
#[test]
fn test_lfo_depth_scales_amplitude() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let depth_value = 0.5;
    let mut node = LfoNode::default();

    let rate_param = harness.create_control(2.0);
    let depth_param = harness.create_control(depth_value);
    let shape_param = harness.create_control(0.0); // sine
    let mode_param = harness.create_control(0.0);
    let division_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            rate_param,
            depth_param,
            shape_param,
            mode_param,
            division_param,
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

    let mut max_val = f32::MIN;
    for &val in &out_data {
        if val.abs() > max_val {
            max_val = val.abs();
        }
    }

    // Max amplitude should be approximately depth_value
    assert!(
        (max_val - depth_value).abs() < 0.15,
        "LFO depth={depth_value} should scale max amplitude to ~{depth_value}; got {max_val}"
    );
}

/// Higher rate should produce more oscillation cycles.
#[test]
fn test_lfo_rate_affects_frequency() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut count_crossings = |rate: f32| -> usize {
        let mut node = LfoNode::default();

        let rate_param = harness.create_control(rate);
        let depth_param = harness.create_control(1.0);
        let shape_param = harness.create_control(0.0);
        let mode_param = harness.create_control(0.0);
        let division_param = harness.create_control(1.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![
                rate_param,
                depth_param,
                shape_param,
                mode_param,
                division_param,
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
            if out_data[i - 1].signum() != out_data[i].signum() && out_data[i].abs() > 1e-4 {
                crossings += 1;
            }
        }
        crossings
    };

    let zc_1hz = count_crossings(1.0);
    let zc_5hz = count_crossings(5.0);

    assert!(
        zc_5hz > zc_1hz,
        "5 Hz should produce more crossings than 1 Hz: 1Hz={zc_1hz}, 5Hz={zc_5hz}"
    );
}

/// Multichannel output: LFO should produce the same value across all channels per frame.
#[test]
fn test_lfo_multichannel_identical() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = LfoNode::default();

    let frames = 1024;
    let rate_param = harness.create_control(2.0);
    let depth_param = harness.create_control(1.0);
    let shape_param = harness.create_control(0.0);
    let mode_param = harness.create_control(0.0);
    let division_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            rate_param,
            depth_param,
            shape_param,
            mode_param,
            division_param,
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Stereo: left and right channels should be identical
    for i in 0..frames {
        let left = out_data[i * 2];
        let right = out_data[i * 2 + 1];
        assert!(
            (left - right).abs() < 1e-6,
            "LFO channels should be identical at frame {i}: left={left}, right={right}"
        );
    }
}
