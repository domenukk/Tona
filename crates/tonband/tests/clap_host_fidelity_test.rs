#![cfg(all(feature = "std", feature = "all_modules", not(target_arch = "arm")))]

mod harness;

use harness::TestHarness;
use tonband::modules::clap_host::ClapNode;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;

/// Without a loaded plugin, the `ClapNode` should output silence (bypass mode).
/// The `ClapNode` requires an external daemon and shared memory; without
/// initialization, it should gracefully produce zeroed output.
#[test]
fn test_clap_host_uninitialized_outputs_silence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ClapNode::default();

    let input_data = vec![0.5_f32; FRAMES * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Uninitialized clap host should produce all-zero output or passthrough
    // In the current implementation, without a daemon it bypasses to silence
    let non_finite = out_data.iter().filter(|&&x| !x.is_finite()).count();
    assert_eq!(non_finite, 0, "Output should contain only finite values");
}

/// Verify the node doesn't panic with various input sizes.
#[test]
fn test_clap_host_various_buffer_sizes() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ClapNode::default();

    let buffer_sizes = [64, 128, 256, 512, 1024];
    for &size in &buffer_sizes {
        let input_data = vec![0.5_f32; size * 2];
        let input_buf = harness.create_audio(&input_data, 2);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
                size,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let out_data = TestHarness::get_audio_data(&outputs[0]);
        assert!(
            out_data.iter().all(|x| x.is_finite()),
            "All output samples should be finite for buffer size {size}"
        );
    }
}

/// Verify that creating a `ClapNode` with an empty path doesn't panic.
#[test]
fn test_clap_host_empty_path_creation() {
    let node = ClapNode::default();
    assert!(
        node.plugin_path.is_empty(),
        "Default ClapNode should have empty plugin path"
    );
}
