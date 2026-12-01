use std::sync::Arc;

use tonband::{
    dsp::mixing::FadeCurve,
    graph::{GraphMessage, GraphNode},
    modules::clip_launcher::{
        ClipLauncherMessage, ClipLauncherNode, ClipSlot, FollowAction, FollowActionType,
    },
};

mod harness;
use harness::TestHarness;

fn generate_position_buffer(harness: &TestHarness, frames: usize) -> Vec<f32> {
    let mut pos_data = vec![0.0; frames];
    let mut current_pos = harness.transport.position;
    let delta_beats = f64::from(harness.transport.bpm) / 60.0 / harness.sample_rate;
    for pos in pos_data.iter_mut().take(frames) {
        *pos = current_pos as f32;
        current_pos += delta_beats;
    }
    pos_data
}

#[test]
fn test_clip_launcher_quantized_trigger() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);
    harness.transport.bpm = 120.0; // 2 beats per second = 0.5 sec per beat = 22_050 samples per beat
    // Let's set position to just before beat 4 (quantization boundary if quant=4.0)
    // 4 beats is 88_200 samples
    harness.transport.position = 3.99;
    let mut node = ClipLauncherNode::new(1);
    node.state.quantization = 4.0;

    // Add a clip
    node.state.tracks[0].clips.push(Some(ClipSlot {
        pattern_index: 42,
        name: "Test Clip".into(),
        loop_length_beats: 4.0,
        follow_action: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        length_override: None,
        preset_override: None,
        dynamic_length_variations: vec![],
        fade_curve: FadeCurve::default(),
        ..ClipSlot::default()
    }));

    // Queue trigger
    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::TriggerClip { track: 0, slot: 0 },
    )));

    // Process frames just before boundary (should not be playing yet)
    // 0.01 beats = 220.5 samples. Let's process 100 samples
    let frames = 100;
    let pos_buf = generate_position_buffer(&harness, frames);
    let inputs = vec![harness.create_audio(&pos_buf, 1)];
    let outputs = harness.process(&mut node, inputs, frames);

    let pattern_cv = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(pattern_cv[0], -1.0, "Should not be playing yet");

    // Process more frames, crossing the boundary
    let frames2 = 200; // Will cross 4.0 at sample ~121
    let pos_buf2 = generate_position_buffer(&harness, frames2);
    let inputs2 = vec![harness.create_audio(&pos_buf2, 1)];
    let outputs2 = harness.process(&mut node, inputs2, frames2);

    let pattern_cv2 = TestHarness::get_audio_data(&outputs2[0]);

    // Check if pattern switches to 42.0 when pos crosses 4.0.
    let mut switched = false;
    for &val in &pattern_cv2 {
        if val == 42.0 {
            switched = true;
            break;
        }
    }
    assert!(
        switched,
        "Clip should have triggered after crossing boundary"
    );
}

#[test]
fn test_clip_launcher_follow_action() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);
    harness.transport.bpm = 120.0;
    harness.transport.position = 0.0;

    let mut node = ClipLauncherNode::new(1);
    node.state.quantization = 0.0; // Immediate trigger for easier testing

    // Add two clips, clip 0 has follow action to play next
    node.state.tracks[0].clips.push(Some(ClipSlot {
        pattern_index: 10,
        name: "Clip 1".into(),
        loop_length_beats: 4.0,
        follow_action: Some(FollowAction {
            time_beats: 2.0,
            action_a: FollowActionType::PlayNext,
            action_b: FollowActionType::PlayNext,
            chance_a: 1.0,
            chance_b: 0.0,
        }),
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        length_override: None,
        preset_override: None,
        dynamic_length_variations: vec![],
        fade_curve: FadeCurve::default(),
        ..ClipSlot::default()
    }));

    node.state.tracks[0].clips.push(Some(ClipSlot {
        pattern_index: 20,
        name: "Clip 2".into(),
        loop_length_beats: 4.0,
        follow_action: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        length_override: None,
        preset_override: None,
        dynamic_length_variations: vec![],
        fade_curve: FadeCurve::default(),
        ..ClipSlot::default()
    }));

    // Trigger first clip
    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::TriggerClip { track: 0, slot: 0 },
    )));

    // Process 1 beat (22_050 samples)
    let frames = 22_050;
    let pos_buf = generate_position_buffer(&harness, frames);
    let inputs = vec![harness.create_audio(&pos_buf, 1)];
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    let pattern_cv = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(
        pattern_cv.last().copied().unwrap(),
        10.0,
        "Should be playing Clip 1"
    );

    // Process another 1.1 beats (24_255 samples) - should trigger follow action
    let frames2 = 24_255;
    let pos_buf2 = generate_position_buffer(&harness, frames2);
    let inputs2 = vec![harness.create_audio(&pos_buf2, 1)];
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
        tonband::graph::GraphNode::process_buffer(
            &mut node,
            batch,
            frames2,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let pattern_cv2 = TestHarness::get_audio_data(&outputs2[0]);
    assert_eq!(
        pattern_cv2.last().copied().unwrap(),
        20.0,
        "Should have followed to Clip 2"
    );
}
