#![cfg(feature = "time-stretch")]

use std::sync::Arc;
mod harness;

extern crate alloc;

use harness::TestHarness;
use tonband::modules::audio_clip::AudioClipNode;

#[test]
fn test_audio_clip_basic_playback() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    let mut clip = AudioClipNode::default();

    let mut sample_data = vec![0.0; 44_100];
    for (i, sample) in sample_data.iter_mut().enumerate().take(44_100) {
        let t = i as f32 / 44_100.0;
        *sample = (t * 440.0 * 2.0 * std::f32::consts::PI).sin();
    }

    clip.sample_data = Some(Arc::new(sample_data));
    clip.channels = 1;
    clip.sample_rate = 44_100.0;
    clip.source_bpm = 120.0;
    clip.target_bpm = 120.0;
    clip.start_beat = 0.0;
    clip.length_beats = 2.0;

    clip.activate_impl(44_100.0, 2048);
    let frames = 2048;
    let mut pos_data = vec![0.0; frames];
    for (i, p) in pos_data.iter_mut().enumerate() {
        *p = (i as f32 / 44_100.0) * (120.0 / 60.0);
    }
    let pos_buf = harness.create_audio(&pos_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![pos_buf]);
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
        tonband::graph::GraphNode::process_buffer(&mut clip, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let mut total_energy = 0.0;
    for &val in &out_data {
        total_energy += val.abs();
    }

    assert!(
        total_energy > 1.0,
        "Expected significant audio output from AudioClipNode, got energy: {total_energy}"
    );
}

#[test]
fn test_audio_clip_seeking() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    let mut clip = AudioClipNode::default();

    let mut sample_data = vec![0.0; 44_100];
    // First half positive DC, second half negative DC
    for sample in sample_data.iter_mut().take(22_050) {
        *sample = 1.0;
    }
    for sample in sample_data.iter_mut().take(44_100).skip(22_050) {
        *sample = -1.0;
    }

    clip.sample_data = Some(Arc::new(sample_data));
    clip.channels = 1;
    clip.sample_rate = 44_100.0;
    clip.source_bpm = 120.0;
    clip.target_bpm = 120.0;
    clip.start_beat = 0.0;
    clip.length_beats = 2.0;

    clip.activate_impl(44_100.0, 2048);
    let frames = 2048;
    let pos_data1 = vec![0.0; frames]; // Seek to 0.0
    let pos_buf1 = harness.create_audio(&pos_data1, 1);
    let outputs1 = {
        let batch = tonband::graph::DataBatch::new(vec![pos_buf1]);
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
        tonband::graph::GraphNode::process_buffer(&mut clip, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out1 = TestHarness::get_audio_data(&outputs1[0]);

    let mut sum1 = 0.0;
    for &val in out1.iter().skip(1024) {
        // Skip initial latency
        sum1 += val;
    }
    assert!(
        sum1 > 0.0,
        "Expected positive output after seeking to first half, sum was {sum1}"
    );

    let pos_data2 = vec![1.0; frames]; // Seek to 1.0 beat (sample 22_050)
    let pos_buf2 = harness.create_audio(&pos_data2, 1);
    let outputs2 = {
        let batch = tonband::graph::DataBatch::new(vec![pos_buf2]);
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
        tonband::graph::GraphNode::process_buffer(&mut clip, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out2 = TestHarness::get_audio_data(&outputs2[0]);

    let mut sum2 = 0.0;
    for &val in out2.iter().skip(1024) {
        // Skip latency of the new block
        sum2 += val;
    }
    assert!(
        sum2 < 0.0,
        "Expected negative output after seeking to second half, sum was {sum2}"
    );
}
