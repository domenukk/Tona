#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::frozen_track::FrozenTrackNode;

const FRAMES: usize = 256;
const SAMPLE_RATE: f32 = 44_100.0;
/// Maximum round-trip error from `f32`→`i16`→`f32` quantization: 1/`32_767` ≈ 3.05e-5
const I16_QUANTIZATION_EPSILON: f32 = 1.0 / 32_767.0;

/// With no audio loaded, the frozen track should output silence.
#[test]
fn test_frozen_track_no_audio_is_silent() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = FrozenTrackNode::new();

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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert!(
        out_data.iter().all(|&x| x.abs() < 1e-6),
        "No loaded audio should produce silence"
    );
}

/// After loading audio, the frozen track should play it back.
#[test]
fn test_frozen_track_plays_loaded_audio() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true); // playback requires transport.playing = true

    let mut node = FrozenTrackNode::new();

    // Create a short audio buffer with a known pattern
    let num_frames = FRAMES * 4;
    let audio_data: Vec<f32> = (0..num_frames * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    let audio_buf = tonband::graph::AudioBuffer::from_pooled(
        tonband::buffer_pool::PooledBuffer::new(audio_data.clone()),
        2,
    );

    node.load_frozen_audio(&audio_buf);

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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // First FRAMES worth should match the loaded audio
    for (i, (&out, &expected)) in out_data.iter().zip(audio_data.iter()).enumerate() {
        assert!(
            (out - expected).abs() < I16_QUANTIZATION_EPSILON,
            "Frozen track should play back loaded audio at sample {i}: got {out}, expected {expected}"
        );
    }
}

/// Multiple process calls should advance the playback position.
#[test]
fn test_frozen_track_advances_position() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true); // playback requires transport.playing = true

    let mut node = FrozenTrackNode::new();

    // Create audio longer than one process block
    let total_frames = FRAMES * 4;
    let audio_data: Vec<f32> = (0..total_frames * 2)
        .map(|i| {
            // Unique pattern per sample for verification
            (i as f32) * 0.0001
        })
        .collect();

    let audio_buf = tonband::graph::AudioBuffer::from_pooled(
        tonband::buffer_pool::PooledBuffer::new(audio_data.clone()),
        2,
    );

    node.load_frozen_audio(&audio_buf);

    // Process first block
    let out1 = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data1 = TestHarness::get_audio_data(&out1[0]);

    // Process second block
    let out2 = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data2 = TestHarness::get_audio_data(&out2[0]);

    // Second block should contain different data (from later in the audio)
    assert_ne!(
        data1, data2,
        "Second block should contain different audio data than first block"
    );

    // Verify the second block matches the expected position
    let offset = FRAMES * 2; // stereo interleaved
    for (i, (&out, &expected)) in data2.iter().zip(audio_data[offset..].iter()).enumerate() {
        assert!(
            (out - expected).abs() < I16_QUANTIZATION_EPSILON,
            "Second block at sample {i}: got {out}, expected {expected}"
        );
    }
}
