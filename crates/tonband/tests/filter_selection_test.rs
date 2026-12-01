#![cfg(feature = "all_modules")]
mod harness;
use harness::TestHarness;
use tonband::{
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
        PortType, ProcessContext,
    },
    modules::filter_selection::{FilterSelectionNode, SelectedFilterType},
};

/// Simple white noise generator for testing filters.
/// This is a "dummy" node as requested, using the actual `GraphNode` trait.
#[derive(Debug, Default)]
struct WhiteNoiseNode {
    seed: u32,
}

impl WhiteNoiseNode {
    const fn new(seed: u32) -> Self {
        Self { seed }
    }
}

impl GraphNode for WhiteNoiseNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "FilterSelectionTest".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Noise",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        mut _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext,
    ) -> DataBatch {
        let channels = context.channels;
        let mut out = pool.get_audio_buffer(frames, channels);
        let raw = out.as_raw_mut();

        for item in raw.iter_mut() {
            // Simple LCG for deterministic noise
            self.seed = self
                .seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            *item = ((f32::from(u16::try_from(self.seed & 0xFFFF).unwrap()) / f32::from(u16::MAX))
                * 2.0
                - 1.0)
                * 0.5;
        }

        DataBatch::new(vec![DataValue::Audio(out)])
    }
}

fn calculate_rms(data: &[f32]) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = data.iter().map(|&x| x * x).sum();
    (sum_sq / f32::from(u16::try_from(data.len()).expect("u16 out of bounds"))).sqrt()
}

#[test]
fn test_filter_selection_ladder_switching() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut noise = WhiteNoiseNode::new(12_345);
    let mut filter = FilterSelectionNode::default();

    let frames = 1000;

    // 1. Get baseline noise RMS
    let noise_batch = {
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
        tonband::graph::GraphNode::process_buffer(
            &mut noise,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let noise_data = TestHarness::get_audio_data(&noise_batch[0]);
    let noise_rms = calculate_rms(&noise_data);
    assert!(noise_rms > 0.1, "Noise should have significant energy");

    // 2. Test Ladder Mode (LowPass)
    filter.set_parameter(
        "filter_type",
        DataValue::Control(f32::from(SelectedFilterType::Ladder as u8)),
    );
    filter.set_parameter("cutoff", DataValue::Control(100.0)); // Very low
    filter.set_parameter("res", DataValue::Control(0.0));

    let noise_batch_2 = {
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
        tonband::graph::GraphNode::process_buffer(
            &mut noise,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_batch = {
        let batch = tonband::graph::DataBatch::new(noise_batch_2);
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
            &mut filter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&out_batch[0]);
    let out_rms = calculate_rms(&out_data);

    assert!(
        out_rms < noise_rms * 0.2,
        "Ladder Filter (LP) should significantly reduce noise energy at low cutoff. Got RMS: {out_rms}, Noise RMS: {noise_rms}"
    );

    // 3. Test EQ Mode
    filter.set_parameter(
        "filter_type",
        DataValue::Control(f32::from(SelectedFilterType::Eq as u8)),
    );
    filter.set_parameter("cutoff", DataValue::Control(1000.0));
    filter.set_parameter("gain", DataValue::Control(-24.0)); // Heavy cut

    let noise_batch_3 = {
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
        tonband::graph::GraphNode::process_buffer(
            &mut noise,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let noise_rms_3 = calculate_rms(&TestHarness::get_audio_data(&noise_batch_3[0]));

    let out_batch_3 = {
        let batch = tonband::graph::DataBatch::new(noise_batch_3);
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
            &mut filter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data_3 = TestHarness::get_audio_data(&out_batch_3[0]);
    let out_rms_3 = calculate_rms(&out_data_3);

    // EQ Filter should change noise somehow. We check it's not identical to input.
    assert!(
        (out_rms_3 - noise_rms_3).abs() > f32::EPSILON,
        "EQ Filter should change noise energy when cutting"
    );
}

#[test]
fn test_filter_selection_parameter_forwarding() {
    let mut harness = TestHarness::new();
    let mut filter = FilterSelectionNode::default();

    // Set parameters on the wrapper
    filter.set_parameter("cutoff", DataValue::Control(500.0));
    filter.set_parameter("res", DataValue::Control(2.0));

    // We must process at least one frame to let the wrapper forward parameters to children
    let inputs = harness.pool.get_data_batch(0);
    {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
        let res = tonband::graph::GraphNode::process_buffer(
            &mut filter,
            batch,
            1,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        assert!(!res.is_empty(), "Process buffer should return outputs");
    };

    // 1. Verify Ladder (default mode)
    assert!(
        (filter
            .ladder
            .get_parameter("cutoff")
            .unwrap()
            .as_control()
            .unwrap()
            - 500.0)
            .abs()
            < f32::EPSILON
    );
    assert!(
        (filter
            .ladder
            .get_parameter("res")
            .unwrap()
            .as_control()
            .unwrap()
            - 2.0)
            .abs()
            < f32::EPSILON
    );

    // 2. Switch to EQ and process again
    filter.set_parameter(
        "filter_type",
        DataValue::Control(f32::from(SelectedFilterType::Eq as u8)),
    );
    let inputs = harness.pool.get_data_batch(0);
    {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
        let res = tonband::graph::GraphNode::process_buffer(
            &mut filter,
            batch,
            1,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        assert!(!res.is_empty(), "Process buffer should return outputs");
    };

    // 3. Verify EQ
    assert!(
        (filter
            .eq
            .get_parameter("low_freq")
            .unwrap()
            .as_control()
            .unwrap()
            - 500.0)
            .abs()
            < f32::EPSILON
    );
    assert!(
        (filter
            .eq
            .get_parameter("peak1_q")
            .unwrap()
            .as_control()
            .unwrap()
            - 2.0)
            .abs()
            < f32::EPSILON
    );
}

#[test]
fn test_filter_selection_mode_switching_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut noise = WhiteNoiseNode::new(999);
    let mut filter = FilterSelectionNode::default();

    let frames = 100;
    filter.set_parameter("cutoff", DataValue::Control(1000.0));

    // Create same noise input for both tests
    let noise_input = {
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
        tonband::graph::GraphNode::process_buffer(
            &mut noise,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let noise_data = TestHarness::get_audio_data(&noise_input[0]);

    filter.set_parameter(
        "filter_type",
        DataValue::Control(f32::from(SelectedFilterType::Ladder as u8)),
    );
    let inputs = DataBatch::new(noise_input);
    let out_ladder = {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
            &mut filter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    filter.set_parameter(
        "filter_type",
        DataValue::Control(f32::from(SelectedFilterType::Eq as u8)),
    );
    let mut buf2 = harness.pool.get_audio_buffer(frames, 1);
    buf2.as_raw_mut().copy_from_slice(&noise_data);
    let inputs_eq = DataBatch::new(vec![DataValue::Audio(buf2)]);
    let out_eq = {
        let batch = tonband::graph::DataBatch::new(inputs_eq.into_inner());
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
            &mut filter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let data_ladder = TestHarness::get_audio_data(&out_ladder[0]);
    let data_eq = TestHarness::get_audio_data(&out_eq[0]);

    assert!(
        data_ladder
            .iter()
            .zip(data_eq.iter())
            .any(|(a, b)| (a - b).abs() > f32::EPSILON),
        "Ladder and EQ outputs should differ for same input"
    );
}
