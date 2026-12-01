use tonband::{
    graph::{DataValue, GraphNode},
    modules::howler::HowlerNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_howler_silence_on_idle() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = HowlerNode::default();

    let frames = 512;
    // By default, gate is 0.0, so it should be silent.
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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

    // Ensure all 512 * 2 samples are absolutely zero when not gated.
    for &sample in &out_data {
        assert_eq!(
            sample, 0.0,
            "Howler MUST output absolute silence when not gated."
        );
    }
}

#[test]
fn test_howler_unison_phase_correlation() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = HowlerNode::default();

    // Trigger gate
    let mut inputs = vec![
        DataValue::Control(440.0), // freq
        DataValue::Control(1.0),   // gate
    ];
    // Pad to 10 inputs
    while inputs.len() < 10 {
        inputs.push(DataValue::Control(0.0));
    }

    {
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut node,
            batch,
            128,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // Verify initial phase correlation
    let p0 = node.oscillators[0].phase;
    let p7 = node.oscillators[7].phase;
    let diff = (p7 - p0).abs();

    assert!(
        diff > 0.0 && diff < 0.3,
        "Unison phases should be tightly correlated but not identical (Monkey's Soul identity), diff was {diff}"
    );
}

#[test]
fn test_howler_ladder_filter_saturation() {
    let mut harness = TestHarness::new().with_channels(1);

    // Node 1: Color = 0.0 (no drive)
    let mut node1 = HowlerNode::default();
    let inputs1 = vec![
        DataValue::Control(440.0),  // freq
        DataValue::Control(1.0),    // gate
        DataValue::Control(0.0),    // model
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.1),    // decay
        DataValue::Control(0.0),    // color (drive = 0.0)
        DataValue::Control(0.5),    // timbre
        DataValue::Control(2000.0), // cutoff
        DataValue::Control(0.0),    // resonance
        DataValue::Control(1.0),    // unison
    ];
    let outputs1 = {
        let batch = tonband::graph::DataBatch::new(inputs1);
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
        tonband::graph::GraphNode::process_buffer(&mut node1, batch, 128, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data1 = TestHarness::get_audio_data(&outputs1[0]);
    let max1 = data1.iter().fold(0.0f32, |m, x| m.max(x.abs()));

    // Node 2: Color = 1.0 (max drive)
    let mut node2 = HowlerNode::default();
    let inputs2 = vec![
        DataValue::Control(440.0),  // freq
        DataValue::Control(1.0),    // gate
        DataValue::Control(0.0),    // model
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.1),    // decay
        DataValue::Control(1.0),    // color (high saturation)
        DataValue::Control(0.5),    // timbre
        DataValue::Control(2000.0), // cutoff
        DataValue::Control(0.0),    // resonance
        DataValue::Control(1.0),    // unison
    ];
    let outputs2 = {
        let batch = tonband::graph::DataBatch::new(inputs2);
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
        tonband::graph::GraphNode::process_buffer(&mut node2, batch, 128, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data2 = TestHarness::get_audio_data(&outputs2[0]);
    let max2 = data2.iter().fold(0.0f32, |m, x| m.max(x.abs()));

    assert!(
        max1 != max2,
        "Ladder filter saturation (via color) should affect output levels: max1={max1}, max2={max2}"
    );
}

#[test]
fn test_howler_unison_phase_correlation_thickness() {
    let mut harness = TestHarness::new().with_channels(1);

    // Setup 1: High correlation (timbre = 0.0 -> zero phase spread)
    let mut node_correlated = HowlerNode::default();
    let inputs1 = vec![
        DataValue::Control(220.0),  // freq
        DataValue::Control(1.0),    // gate
        DataValue::Control(0.0),    // model (Saw)
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.1),    // decay
        DataValue::Control(0.0),    // color
        DataValue::Control(0.0),    // timbre = 0.0 (highly correlated starting phases)
        DataValue::Control(2000.0), // cutoff
        DataValue::Control(0.0),    // resonance
        DataValue::Control(8.0),    // unison = 8
    ];
    let outputs1 = harness.process(&mut node_correlated, inputs1, 128);
    let data_correlated = TestHarness::get_audio_data(&outputs1[0]);
    let peak_correlated = data_correlated.iter().fold(0.0f32, |m, x| m.max(x.abs()));

    // Setup 2: High decorrelation (timbre = 1.0 -> maximum phase spread / thicker)
    let mut node_thick = HowlerNode::default();
    let inputs2 = vec![
        DataValue::Control(220.0),  // freq
        DataValue::Control(1.0),    // gate
        DataValue::Control(0.0),    // model (Saw)
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.1),    // decay
        DataValue::Control(0.0),    // color
        DataValue::Control(1.0),    // timbre = 1.0 (decorrelated starting phases -> thicker)
        DataValue::Control(2000.0), // cutoff
        DataValue::Control(0.0),    // resonance
        DataValue::Control(8.0),    // unison = 8
    ];
    let outputs2 = harness.process(&mut node_thick, inputs2, 128);
    let data_thick = TestHarness::get_audio_data(&outputs2[0]);
    let peak_thick = data_thick.iter().fold(0.0f32, |m, x| m.max(x.abs()));

    // Highly correlated phases must construct a sharper initial transient spike (higher peak)
    // than the thick/decorrelated phases (lower peak)
    assert!(
        peak_correlated > peak_thick * 1.05,
        "Correlated starting phases (timbre=0.0) should produce a higher transient peak ({peak_correlated}) than thicker decorrelated starting phases ({peak_thick})"
    );
}

#[test]
fn test_howler_saturation_distortion() {
    let mut harness = TestHarness::new().with_channels(1);

    // Setup 1: Clean (color = 0.0)
    let mut node_clean = HowlerNode::default();
    let inputs1 = vec![
        DataValue::Control(220.0),  // freq
        DataValue::Control(1.0),    // gate
        DataValue::Control(3.0),    // model (Sine)
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.1),    // decay
        DataValue::Control(0.0),    // color = 0.0 (clean)
        DataValue::Control(0.0),    // timbre
        DataValue::Control(4000.0), // cutoff (high so it doesn't attenuate fundamental)
        DataValue::Control(0.0),    // resonance
        DataValue::Control(1.0),    // unison = 1
    ];
    let outputs1 = harness.process(&mut node_clean, inputs1, 512);
    let data_clean = TestHarness::get_audio_data(&outputs1[0]);

    // Setup 2: Highly saturated (color = 1.0)
    let mut node_saturated = HowlerNode::default();
    let inputs2 = vec![
        DataValue::Control(220.0),  // freq
        DataValue::Control(1.0),    // gate
        DataValue::Control(3.0),    // model (Sine)
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.1),    // decay
        DataValue::Control(1.0),    // color = 1.0 (high saturation)
        DataValue::Control(0.0),    // timbre
        DataValue::Control(4000.0), // cutoff
        DataValue::Control(0.0),    // resonance
        DataValue::Control(1.0),    // unison = 1
    ];
    let outputs2 = harness.process(&mut node_saturated, inputs2, 512);
    let data_saturated = TestHarness::get_audio_data(&outputs2[0]);

    // Compute crest factor for clean
    let peak_clean = data_clean.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let rms_clean =
        (data_clean.iter().map(|x| x * x).sum::<f32>() / data_clean.len() as f32).sqrt();
    let crest_clean = peak_clean / rms_clean;

    // Compute crest factor for saturated
    let peak_saturated = data_saturated.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let rms_saturated =
        (data_saturated.iter().map(|x| x * x).sum::<f32>() / data_saturated.len() as f32).sqrt();
    let crest_saturated = peak_saturated / rms_saturated;

    // Non-linear saturation clips the peaks, making the signal squarer,
    // which reduces the crest factor (closer to 1.0) compared to clean sine (crest ≈ 1.414)
    assert!(
        crest_clean > crest_saturated + 0.02,
        "Saturated sine crest factor ({crest_saturated}) should be lower than clean sine crest factor ({crest_clean}) due to clipping"
    );
}

#[test]
fn test_howler_release_decay_to_silence() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = HowlerNode::default();

    // Step 1: Trigger and process
    let inputs_on = vec![
        DataValue::Control(440.0),  // freq
        DataValue::Control(1.0),    // gate ON
        DataValue::Control(0.0),    // model
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.01),   // decay (very short to decay quickly)
        DataValue::Control(0.5),    // color
        DataValue::Control(0.5),    // timbre
        DataValue::Control(2000.0), // cutoff
        DataValue::Control(0.0),    // resonance
        DataValue::Control(1.0),    // unison
    ];
    std::hint::black_box(harness.process(&mut node, inputs_on, 256));

    // Step 2: Release gate and process until active_voices is 0
    let mut active = true;
    for _ in 0..50 {
        // Max 50 blocks (about 0.3 seconds at 256 frames/block)
        let inputs_off = vec![
            DataValue::Control(440.0),  // freq
            DataValue::Control(0.0),    // gate OFF
            DataValue::Control(0.0),    // model
            DataValue::Control(0.001),  // attack
            DataValue::Control(0.01),   // decay
            DataValue::Control(0.5),    // color
            DataValue::Control(0.5),    // timbre
            DataValue::Control(2000.0), // cutoff
            DataValue::Control(0.0),    // resonance
            DataValue::Control(1.0),    // unison
        ];
        std::hint::black_box(harness.process(&mut node, inputs_off, 256));
        if node.active_voices() == 0 {
            active = false;
            break;
        }
    }
    assert!(!active, "Howler should become inactive after release");

    // Step 3: Process one more block when inactive and verify it is ABSOLUTELY SILENT (zeros)
    let inputs_idle = vec![
        DataValue::Control(440.0),  // freq
        DataValue::Control(0.0),    // gate OFF
        DataValue::Control(0.0),    // model
        DataValue::Control(0.001),  // attack
        DataValue::Control(0.01),   // decay
        DataValue::Control(0.5),    // color
        DataValue::Control(0.5),    // timbre
        DataValue::Control(2000.0), // cutoff
        DataValue::Control(0.0),    // resonance
        DataValue::Control(1.0),    // unison
    ];
    let outputs_idle = harness.process(&mut node, inputs_idle, 256);

    let data_idle = TestHarness::get_audio_data(&outputs_idle[0]);
    for &sample in &data_idle {
        assert_eq!(
            sample, 0.0,
            "Howler MUST output absolute silence when inactive/suspended."
        );
    }
}
