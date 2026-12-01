#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
    modules::{mod_effect::ModEffectNode, oscillator::OscillatorNode},
};

#[test]
fn test_oscillator_high_rate_fm_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut osc = OscillatorNode::default();

    // Create a high frequency modulation signal (1kHz modulation at 44.1kHz sample rate)
    let frames = 512;
    let mut mod_data = vec![0.0; frames];
    for (i, val) in mod_data.iter_mut().enumerate() {
        let t = i as f32 / 44_100.0;
        *val = 1000.0 * (t * 2.0 * core::f32::consts::PI * 1000.0).sin();
    }
    let mod_buf = harness.create_audio(&mod_data, 1);

    // Inputs: freq, pw, waveform, oversample
    let inputs = vec![mod_buf, DataValue::None, DataValue::None, DataValue::None];

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
        tonband::graph::GraphNode::process_buffer(&mut osc, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), frames);
    for (i, &val) in data.iter().enumerate() {
        assert!(val.is_finite(), "NaN or Inf at sample {i} in Oscillator FM");
    }
}

#[test]
fn test_mod_effect_interpolation_boundary() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut mod_effect = ModEffectNode::default();

    // Set parameters to exercise interpolation with large depth and high rate
    mod_effect.time = 10.0; // ms
    mod_effect.depth = 8.0; // ms (close to time, will cause delay to vary between 2 and 18 ms)
    mod_effect.rate = 20.0; // Hz

    // Input: A constant signal to see if modulation creates artifacts
    let input_data = vec![1.0; 1000];
    let input_buf = harness.create_audio(&input_data, 1);

    let inputs = vec![input_buf];

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
            &mut mod_effect,
            batch,
            1000,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), 1000);
    for (i, &val) in data.iter().enumerate() {
        assert!(val.is_finite(), "NaN or Inf at sample {i} in ModEffect");
        // Verify output stays bounded (delay interpolation may filter slightly).
        assert!(
            val.abs() <= 2.0,
            "ModEffect output blew up at sample {i}: {val}"
        );
    }
}

#[test]
fn test_oscillator_pw_modulation_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut osc = OscillatorNode {
        waveform: 2.0,
        ..OscillatorNode::default()
    };

    // Create a modulation signal for pulse width (0.5 +/- 0.4)
    let frames = 512;
    let mut mod_data = vec![0.0; frames];
    for (i, val) in mod_data.iter_mut().enumerate() {
        let t = i as f32 / 44_100.0;
        *val = 0.4 * (t * 2.0 * core::f32::consts::PI * 50.0).sin();
    }
    let mod_buf = harness.create_audio(&mod_data, 1);

    // Inputs: freq, pw, waveform, oversample
    // Frequency is default (440), PW is modulated.
    let inputs = vec![DataValue::None, mod_buf, DataValue::None, DataValue::None];

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
        tonband::graph::GraphNode::process_buffer(&mut osc, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), frames);
    for (i, &val) in data.iter().enumerate() {
        assert!(
            val.is_finite(),
            "NaN or Inf at sample {i} in Oscillator PWM"
        );
        assert!(
            val.abs() <= 1.0,
            "Oscillator output out of bounds at sample {i}: {val}"
        );
    }
}

#[test]
fn test_oscillator_audio_rate_mod_stress() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut osc = OscillatorNode::default();

    let frames = 1024;
    let mut mod_data = vec![0.0; frames];
    let mut rng = 12345u32;
    for val in &mut mod_data {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *val = (rng as f32 / u32::MAX as f32) * 2.0 - 1.0;
        *val *= 5000.0;
    }
    let mod_buf = harness.create_audio(&mod_data, 1);

    let inputs = vec![mod_buf, DataValue::None, DataValue::None, DataValue::None];

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
        tonband::graph::GraphNode::process_buffer(&mut osc, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), frames);
    for (i, &val) in data.iter().enumerate() {
        assert!(
            val.is_finite(),
            "NaN or Inf at sample {i} in Oscillator Audio-Rate Mod Stress"
        );
        assert!(
            val.abs() <= 1.0,
            "Oscillator output out of bounds at sample {i}: {val}"
        );
    }
}

#[test]
fn test_oscillator_negative_frequency_behavior() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut osc = OscillatorNode {
        waveform: 0.0, // Sine
        ..OscillatorNode::default()
    };

    let frames = 512;
    let mod_data = vec![-1000.0; frames];
    let mod_buf = harness.create_audio(&mod_data, 1);

    let inputs = vec![mod_buf, DataValue::None, DataValue::None, DataValue::None];

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
        tonband::graph::GraphNode::process_buffer(&mut osc, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), frames);

    let mut has_signal = false;
    for (i, &val) in data.iter().enumerate() {
        assert!(
            val.is_finite(),
            "NaN or Inf at sample {i} in Oscillator Negative Freq FM"
        );
        assert!(
            val.abs() <= 1.0,
            "Oscillator output out of bounds at sample {i}: {val}"
        );
        if val.abs() > 0.1 {
            has_signal = true;
        }
    }
    assert!(
        has_signal,
        "Oscillator should not be silent at negative frequency"
    );
}

#[test]
fn test_oscillator_audio_rate_fm() {
    use tonband::graph::node::GraphNode;
    let mut osc = OscillatorNode {
        freq: 440.0,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);

    let mut batch = DataBatch::with_capacity_and_pool(2, &mut pool);

    // FM input on port 0 (freq)
    let mut mod_buf = pool.get_audio_buffer(512, 1);
    for i in 0..512 {
        mod_buf.as_raw_mut()[i] =
            (i as f32 * 1000.0 * core::f32::consts::TAU / 44_100.0).sin() * 10.0;
    }
    batch.set(0, DataValue::Audio(mod_buf), &mut pool);

    let out_batch = osc.process_buffer(batch, 512, &mut pool, &ctx);
    let out_buf = out_batch.get(0).unwrap().as_audio().unwrap();

    // Just verify it doesn't crash or blow up
    for &s in out_buf.as_raw() {
        assert!(!s.is_nan());
        assert!(s.abs() <= 1.5);
    }
}
