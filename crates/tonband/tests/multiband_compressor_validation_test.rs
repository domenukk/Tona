use std::f32::consts::PI;

use tonband::{fast_math::db_to_linear, modules::multiband_compressor::MultibandCompressorNode};

mod harness;
use harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 1024;

#[test]
fn test_multiband_compressor_phase_coherence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Disable compression by setting high thresholds and 1:1 ratio
    let mut comp = MultibandCompressorNode::default();
    comp.l_thresh = 0.0;
    comp.m_thresh = 0.0;
    comp.h_thresh = 0.0;
    comp.l_ratio = 1.0;
    comp.m_ratio = 1.0;
    comp.h_ratio = 1.0;

    let mut input_data = vec![0.0; FRAMES];
    // Mix of sines to cover different bands
    for (i, val) in input_data.iter_mut().enumerate() {
        let t = i as f32 / SAMPLE_RATE;
        *val = 0.3 * (2.0 * PI * 100.0 * t).sin()
            + 0.3 * (2.0 * PI * 1000.0 * t).sin()
            + 0.3 * (2.0 * PI * 5000.0 * t).sin();
    }

    let input_val = harness.create_audio(&input_data, 1);
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
        tonband::graph::GraphNode::process_buffer(&mut comp, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert_eq!(
        out.len(),
        4,
        "Expected 4 outputs (combined, low, mid, high)"
    );

    let low_data = TestHarness::get_audio_data(&out[1]);
    let mid_data = TestHarness::get_audio_data(&out[2]);
    let high_data = TestHarness::get_audio_data(&out[3]);

    // Sum the bands
    let mut summed = vec![0.0; FRAMES];
    for i in 0..FRAMES {
        summed[i] = low_data[i] + mid_data[i] + high_data[i];
    }

    let delay_samples = tonband::graph::GraphNode::latency_samples(&comp) as usize;
    // The sum should match the input delayed by delay_samples
    for i in delay_samples..FRAMES {
        let diff = (summed[i] - input_data[i - delay_samples]).abs();
        assert!(
            diff < 1e-3,
            "Phase coherence failed at sample {i}: diff={diff}"
        );
    }
}

#[test]
fn test_multiband_compressor_gain_reduction() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Set up a scenario where only the low band should compress
    let mut comp = MultibandCompressorNode::default();
    comp.crossover1 = 200.0;
    comp.crossover2 = 2000.0;
    comp.l_thresh = -20.0;
    comp.l_ratio = 10.0;
    comp.l_attack = 1.0;
    comp.l_release = 10.0;

    comp.m_thresh = 0.0;
    comp.m_ratio = 1.0;

    comp.h_thresh = 0.0;
    comp.h_ratio = 1.0;

    let frames = (SAMPLE_RATE / 2.0) as usize; // 500 ms
    let mut input_data = vec![0.0; frames];
    // 100 Hz signal, well within the low band (< 200 Hz)
    let amplitude = 1.0; // 0 dB
    for (i, val) in input_data.iter_mut().enumerate() {
        let t = i as f32 / SAMPLE_RATE;
        *val = amplitude * (2.0 * PI * 100.0 * t).sin();
    }

    let chunk_size = 1024;
    let mut processed = 0;
    let mut low_data = vec![];
    let mut high_data = vec![];

    while processed < frames {
        let current_chunk = chunk_size.min(frames - processed);
        let chunk_input = &input_data[processed..processed + current_chunk];
        let input_val = harness.create_audio(chunk_input, 1);
        let out = {
            let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
                &mut comp,
                batch,
                current_chunk,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        assert_eq!(
            out.len(),
            4,
            "Expected 4 outputs (combined, low, mid, high)"
        );

        let chunk_low = TestHarness::get_audio_data(&out[1]);
        let chunk_high = TestHarness::get_audio_data(&out[3]);

        low_data.extend(chunk_low);
        high_data.extend(chunk_high);

        processed += current_chunk;
    }

    // Check settled amplitude
    let settled_max = low_data[frames - 1000..]
        .iter()
        .fold(0.0f32, |a, b| a.max(b.abs()));

    // Expected reduction: 20 dB overshoot / 10 ratio = 2 dB output overshoot.
    // Output level = -20 + 2 = -18 dB.
    let expected_approx = db_to_linear(-18.0);

    assert!(
        (settled_max - expected_approx).abs() < 0.05,
        "Gain reduction not as expected. Max amplitude: {settled_max}, Expected approx: {expected_approx}"
    );

    // Verify high band is near zero
    let high_max = high_data.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    assert!(
        high_max < 0.05,
        "High band should be silent, but max was {high_max}"
    );
}

#[test]
fn test_multiband_compressor_crossover_sweep() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let crossovers = vec![
        (100.0, 1000.0),
        (200.0, 2000.0),
        (500.0, 5000.0),
        (1000.0, 10_000.0),
    ];

    for (cross1, cross2) in crossovers {
        let mut comp = MultibandCompressorNode::default();
        comp.crossover1 = cross1;
        comp.crossover2 = cross2;
        // Disable compression
        comp.l_thresh = 0.0;
        comp.m_thresh = 0.0;
        comp.h_thresh = 0.0;
        comp.l_ratio = 1.0;
        comp.m_ratio = 1.0;
        comp.h_ratio = 1.0;

        let mut input_data = vec![0.0; FRAMES];
        for (i, val) in input_data.iter_mut().enumerate() {
            let t = i as f32 / SAMPLE_RATE;
            *val = 0.3 * (2.0 * PI * 100.0 * t).sin()
                + 0.3 * (2.0 * PI * 1000.0 * t).sin()
                + 0.3 * (2.0 * PI * 5000.0 * t).sin();
        }

        let input_val = harness.create_audio(&input_data, 1);
        let out = {
            let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
                &mut comp,
                batch,
                FRAMES,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        assert_eq!(
            out.len(),
            4,
            "Expected 4 outputs (combined, low, mid, high)"
        );

        let low_data = TestHarness::get_audio_data(&out[1]);
        let mid_data = TestHarness::get_audio_data(&out[2]);
        let high_data = TestHarness::get_audio_data(&out[3]);

        let mut summed = vec![0.0; FRAMES];
        for i in 0..FRAMES {
            summed[i] = low_data[i] + mid_data[i] + high_data[i];
        }

        let delay_samples = tonband::graph::GraphNode::latency_samples(&comp) as usize;
        for i in delay_samples..FRAMES {
            let diff = (summed[i] - input_data[i - delay_samples]).abs();
            assert!(
                diff < 1e-3,
                "Phase coherence failed at crossover ({cross1}, {cross2}), sample {i}: diff={diff}"
            );
        }
    }
}

#[test]
fn test_multiband_compressor_white_noise_stress() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut comp_bypass = MultibandCompressorNode::default();
    comp_bypass.crossover1 = 200.0;
    comp_bypass.crossover2 = 2000.0;
    comp_bypass.l_ratio = 1.0;
    comp_bypass.m_ratio = 1.0;
    comp_bypass.h_ratio = 1.0;

    let mut comp_stress = MultibandCompressorNode::default();
    comp_stress.crossover1 = 200.0;
    comp_stress.crossover2 = 2000.0;
    comp_stress.l_thresh = -20.0;
    comp_stress.l_ratio = 10.0;
    comp_stress.m_thresh = -20.0;
    comp_stress.m_ratio = 10.0;
    comp_stress.h_thresh = -20.0;
    comp_stress.h_ratio = 10.0;

    let mut seed = 12345u32;
    let mut input_data = vec![0.0; FRAMES];
    for val in &mut input_data {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *val = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
    }

    let input_val_bypass = harness.create_audio(&input_data, 1);
    let out_bypass = {
        let batch = tonband::graph::DataBatch::new(vec![input_val_bypass]);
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
            &mut comp_bypass,
            batch,
            FRAMES,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let input_val_stress = harness.create_audio(&input_data, 1);
    let out_stress = {
        let batch = tonband::graph::DataBatch::new(vec![input_val_stress]);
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
            &mut comp_stress,
            batch,
            FRAMES,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_eq!(out_bypass.len(), 4);
    assert_eq!(out_stress.len(), 4);

    for i in 1..=3 {
        let bypass_data = TestHarness::get_audio_data(&out_bypass[i]);
        let stress_data = TestHarness::get_audio_data(&out_stress[i]);

        let bypass_max = bypass_data.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        let stress_max = stress_data.iter().fold(0.0f32, |a, b| a.max(b.abs()));

        assert!(
            stress_max < bypass_max,
            "Band {i} failed stress test: stress_max={stress_max}, bypass_max={bypass_max}"
        );
    }
}
