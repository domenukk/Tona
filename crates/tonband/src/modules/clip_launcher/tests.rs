use super::*;
use crate::graph::GraphNode;

fn make_launcher_with_clip(track: usize, slot: usize) -> ClipLauncherNode {
    let mut node = ClipLauncherNode::new(4);
    if node.state.tracks[track].clips.len() <= slot {
        node.state.tracks[track].clips.resize(slot + 1, None);
    }
    node.state.tracks[track].clips[slot] = Some(ClipSlot {
        pattern_index: 0,
        name: String::from("Test Clip"),
        loop_length_beats: 4.0,
        loop_start_beats: 0.0,
        loop_end_beats: 4.0,
        play_mode: ClipPlayMode::Loop,
        pitch_offset_semitones: 0.0,
        warp_mode: crate::data_model::arranger::WarpMode::default(),
        follow_action: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        fade_curve: FadeCurve::default(),
        automation_envelopes: Vec::new(),
        length_override: None,
        dynamic_length_variations: Vec::new(),
        preset_override: None,
        stop_button_enabled: true,
    });
    node
}

#[test]
fn test_trigger_clip_immediate_with_zero_quantization() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.quantization = 0.0;

    node.trigger_clip(0, 0);

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(0),
        "Clip should be playing immediately with zero quantization"
    );
    assert_eq!(node.state.queued_clip_index[0], None);
    assert_eq!(node.state.clip_play_time_beats[0], 0.0);
}

#[test]
fn test_trigger_clip_queued_with_quantization() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.quantization = 4.0;

    node.trigger_clip(0, 0);

    assert_eq!(
        node.state.playing_clip_index[0], None,
        "Clip should be queued, not playing yet"
    );
    assert_eq!(
        node.state.queued_clip_index[0],
        Some(0),
        "Clip should be queued"
    );
}

#[test]
fn test_trigger_same_clip_toggles_off_immediate() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.quantization = 0.0;
    node.state.playing_clip_index[0] = Some(0);

    node.trigger_clip(0, 0);

    assert_eq!(
        node.state.playing_clip_index[0], None,
        "Re-triggering the same clip should stop it"
    );
}

#[test]
fn test_trigger_same_clip_queues_stop_with_quantization() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.quantization = 4.0;
    node.state.playing_clip_index[0] = Some(0);

    node.trigger_clip(0, 0);

    assert_eq!(
        node.state.queued_clip_index[0],
        Some(usize::MAX),
        "Re-trigger with quant should queue stop sentinel"
    );
}

#[test]
fn test_stop_track_clears_all_state() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.playing_clip_index[0] = Some(0);
    node.state.queued_clip_index[0] = Some(1);
    node.state.recording_clip_index[0] = Some(0);
    node.state.clip_play_time_beats[0] = 5.0;

    node.stop_track(0);

    assert_eq!(node.state.playing_clip_index[0], None);
    assert_eq!(node.state.queued_clip_index[0], None);
    assert_eq!(node.state.recording_clip_index[0], None);
    assert_eq!(node.state.clip_play_time_beats[0], 0.0);
}

#[test]
fn test_record_clip_creates_slot_and_triggers() {
    let mut node = ClipLauncherNode::new(4);
    node.state.quantization = 0.0;

    node.record_clip(0, 2);

    assert!(
        node.state.tracks[0].clips.len() > 2,
        "Clips vec should have been resized"
    );
    assert!(
        node.state.tracks[0].clips[2].is_some(),
        "Clip slot should have been created"
    );
    assert_eq!(
        node.state.recording_clip_index[0],
        Some(2),
        "Recording index should be set"
    );
    assert_eq!(
        node.state.playing_clip_index[0],
        Some(2),
        "Clip should be playing after record_clip"
    );
}

#[test]
fn test_stop_track_out_of_bounds_does_not_panic() {
    let mut node = ClipLauncherNode::new(4);
    node.stop_track(100);
}

#[test]
fn test_trigger_clip_out_of_bounds_does_not_panic() {
    let mut node = ClipLauncherNode::new(4);
    node.trigger_clip(100, 0);
}

#[test]
fn test_follow_action_play_next() {
    let mut node = ClipLauncherNode::new(4);
    node.state.quantization = 0.0;
    node.state.tracks[0].clips = vec![
        Some(ClipSlot {
            pattern_index: 0,
            name: String::from("Clip 1"),
            loop_length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            play_mode: ClipPlayMode::Loop,
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            follow_action: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            length_override: None,
            dynamic_length_variations: Vec::new(),
            preset_override: None,
            stop_button_enabled: true,
        }),
        Some(ClipSlot {
            pattern_index: 1,
            name: String::from("Clip 2"),
            loop_length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            play_mode: ClipPlayMode::Loop,
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            follow_action: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            length_override: None,
            dynamic_length_variations: Vec::new(),
            preset_override: None,
            stop_button_enabled: true,
        }),
    ];
    node.state.playing_clip_index[0] = Some(0);

    node.apply_follow_action(0, FollowActionType::PlayNext);

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(1),
        "PlayNext should advance to clip 1"
    );
}

#[test]
fn test_follow_action_stop() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.quantization = 0.0;
    node.state.playing_clip_index[0] = Some(0);

    node.apply_follow_action(0, FollowActionType::Stop);

    assert_eq!(
        node.state.playing_clip_index[0], None,
        "Stop action should clear playing index"
    );
}

#[test]
fn test_follow_action_play_first() {
    let mut node = ClipLauncherNode::new(4);
    node.state.quantization = 0.0;
    node.state.tracks[0].clips = vec![
        None,
        Some(ClipSlot {
            pattern_index: 1,
            name: String::from("Clip 2"),
            loop_length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            play_mode: ClipPlayMode::Loop,
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            follow_action: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            length_override: None,
            dynamic_length_variations: Vec::new(),
            preset_override: None,
            stop_button_enabled: true,
        }),
        Some(ClipSlot {
            pattern_index: 2,
            name: String::from("Clip 3"),
            loop_length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            play_mode: ClipPlayMode::Loop,
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            follow_action: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            length_override: None,
            dynamic_length_variations: Vec::new(),
            preset_override: None,
            stop_button_enabled: true,
        }),
    ];
    node.state.playing_clip_index[0] = Some(2);

    node.apply_follow_action(0, FollowActionType::PlayFirst);

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(1),
        "PlayFirst should jump to the first non-None clip"
    );
}

#[test]
fn test_follow_action_jump() {
    let mut node = ClipLauncherNode::new(4);
    node.state.quantization = 0.0;
    node.state.tracks[0].clips = vec![
        Some(ClipSlot {
            pattern_index: 0,
            name: String::from("Clip 1"),
            loop_length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            play_mode: ClipPlayMode::Loop,
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            follow_action: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            length_override: None,
            dynamic_length_variations: Vec::new(),
            preset_override: None,
            stop_button_enabled: true,
        }),
        None,
        Some(ClipSlot {
            pattern_index: 2,
            name: String::from("Clip 3"),
            loop_length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            play_mode: ClipPlayMode::Loop,
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            follow_action: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            length_override: None,
            dynamic_length_variations: Vec::new(),
            preset_override: None,
            stop_button_enabled: true,
        }),
    ];
    node.state.playing_clip_index[0] = Some(0);

    node.apply_follow_action(0, FollowActionType::Jump(2));

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(2),
        "Jump(2) should set playing to clip 2"
    );
}

#[test]
fn test_default_state() {
    let state = ClipLauncherState::default();
    assert_eq!(state.tracks.len(), 16);
    assert_eq!(state.quantization, 4.0);
    assert!(state.playing_clip_index.iter().all(|c| c.is_none()));
}

#[test]
fn test_active_voices_always_zero() {
    let node = ClipLauncherNode::default();
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn test_transport_mode_arrangement_sync() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.transport_mode = TransportMode::Arrangement;
    node.state.playing_clip_index[0] = Some(0);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        sample_rate: 44100.0,
        channels: 1,
        ..Default::default()
    };

    let mut pos_buf = pool.get_audio_buffer(64, 1);
    pos_buf.as_raw_mut().fill(6.5); // Global position 6.5 beats

    let inputs = ClipLauncherNodeInputs {
        position_in: Some(pos_buf),
        _marker: std::marker::PhantomData,
    };

    let mut output_batch = crate::graph::DataBatch::default();
    let mut writer = ClipLauncherNodeOutputsWriter {
        batch: &mut output_batch,
        port_0_idx: 0,
        port_1_idx: 1,
        port_2_idx: 2,
    };
    node.process(inputs, &mut writer, 64, &mut pool, &ctx);

    // clip play time should sync to 6.5 % 4.0 = 2.5 beats
    assert_eq!(
        node.state.clip_play_time_beats[0], 2.5,
        "Arrangement transport mode should sync clip play time to global timeline % clip length"
    );
}

#[test]
fn test_quantization_mode_to_beats() {
    assert_eq!(QuantizationMode::None.to_beats(), 0.0);
    assert_eq!(QuantizationMode::Sixteenth.to_beats(), 0.25);
    assert_eq!(QuantizationMode::Quarter.to_beats(), 1.0);
    assert_eq!(QuantizationMode::OneBar.to_beats(), 4.0);
    assert_eq!(QuantizationMode::TwoBars.to_beats(), 8.0);
    assert_eq!(QuantizationMode::FourBars.to_beats(), 16.0);
}

#[test]
fn test_follow_action_repeat() {
    let mut node = make_launcher_with_clip(0, 0);
    node.state.playing_clip_index[0] = Some(0);

    node.apply_follow_action(0, FollowActionType::Repeat);

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(0),
        "Repeat action should maintain the playing clip index"
    );
}

#[test]
fn test_sub_block_frame_quantization_offset() {
    let mut node = make_launcher_with_clip(0, 1);
    node.state.quantization = 4.0;
    node.state.queued_clip_index[0] = Some(1);
    node.last_global_position = 3.9;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        sample_rate: 44100.0,
        channels: 1,
        ..Default::default()
    };

    let mut pos_buf = pool.get_audio_buffer(1, 1);
    pos_buf.as_raw_mut()[0] = 4.1; // Crosses 4.0 boundary by 0.1 beats

    let inputs = ClipLauncherNodeInputs {
        position_in: Some(pos_buf),
        _marker: std::marker::PhantomData,
    };

    let mut output_batch = crate::graph::DataBatch::default();
    let mut writer = ClipLauncherNodeOutputsWriter {
        batch: &mut output_batch,
        port_0_idx: 0,
        port_1_idx: 1,
        port_2_idx: 2,
    };
    node.process(inputs, &mut writer, 1, &mut pool, &ctx);

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(1),
        "Queued clip should start playing after boundary cross"
    );
    assert!(
        (node.state.clip_play_time_beats[0] - 0.1).abs() < 1e-3,
        "Clip play time beats should account for sub-block boundary offset (expected 0.1, got {})",
        node.state.clip_play_time_beats[0]
    );
}

/// At the default 120 BPM (2 beats/s) this rate advances the timeline by a
/// quarter beat per frame, so 1-frame blocks land exactly on loop bounds.
const QUARTER_BEAT_SAMPLE_RATE: f64 = 8.0;
const BEATS_PER_FRAME: f64 = 0.25;
const ONE_BEAT_LOOP: f64 = 1.0;

/// Runs one 1-frame block with the timeline at `global_pos` beats and returns every
/// output CV sample (pattern, volume, length for each track) in batch order.
fn process_single_frame(node: &mut ClipLauncherNode, global_pos: f64) -> Vec<f32> {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        sample_rate: QUARTER_BEAT_SAMPLE_RATE,
        channels: 1,
        ..Default::default()
    };
    let mut pos_buf = pool.get_audio_buffer(1, 1);
    pos_buf.as_raw_mut()[0] = global_pos as f32;
    let inputs = ClipLauncherNodeInputs {
        position_in: Some(pos_buf),
        _marker: std::marker::PhantomData,
    };
    let mut output_batch = crate::graph::DataBatch::default();
    let mut writer = ClipLauncherNodeOutputsWriter {
        batch: &mut output_batch,
        port_0_idx: 0,
        port_1_idx: 1,
        port_2_idx: 2,
    };
    node.process(inputs, &mut writer, 1, &mut pool, &ctx);
    output_batch
        .iter()
        .filter_map(DataValue::as_audio)
        .flat_map(|buf| buf.as_raw().iter().copied())
        .collect()
}

/// A launcher holding an idle one-beat clip in `play_mode` on track 0, launching immediately.
fn one_beat_clip_launcher(play_mode: ClipPlayMode) -> ClipLauncherNode {
    let mut node = make_launcher_with_clip(0, 0);
    let clip = node.state.ensure_slot(0, 0);
    clip.play_mode = play_mode;
    clip.loop_length_beats = ONE_BEAT_LOOP;
    clip.loop_end_beats = ONE_BEAT_LOOP;
    node.state.quantization = 0.0;
    node
}

/// A launcher playing a one-beat clip in `play_mode` on track 0 from beat 0.
fn playing_one_beat_clip(play_mode: ClipPlayMode) -> ClipLauncherNode {
    let mut node = one_beat_clip_launcher(play_mode);
    node.trigger_clip(0, 0);
    node
}

fn playing(offset_beats: f64, direction: ClipPlayDirection) -> ClipPosition {
    ClipPosition::Playing {
        offset_beats,
        direction,
    }
}

#[test]
fn test_play_mode_position_turns_at_loop_bounds() {
    let len = 4.0;
    let forward = ClipPlayDirection::Forward;
    let reverse = ClipPlayDirection::Reverse;
    assert_eq!(ClipPlayMode::Loop.position(5.0, len), playing(1.0, forward));
    assert_eq!(
        ClipPlayMode::PingPong.position(2.0, len),
        playing(2.0, forward)
    );
    assert_eq!(
        ClipPlayMode::PingPong.position(4.0, len),
        playing(4.0, reverse)
    );
    assert_eq!(
        ClipPlayMode::PingPong.position(5.0, len),
        playing(3.0, reverse)
    );
    assert_eq!(
        ClipPlayMode::PingPong.position(8.0, len),
        playing(0.0, forward)
    );
    assert_eq!(
        ClipPlayMode::PingPong.position(9.0, len),
        playing(1.0, forward)
    );
    assert_eq!(
        ClipPlayMode::OneShot.position(3.75, len),
        playing(3.75, forward)
    );
    assert_eq!(
        ClipPlayMode::OneShot.position(4.0, len),
        ClipPosition::Finished
    );
}

#[test]
fn test_play_mode_from_param_rejects_unknown_values() {
    for mode in ClipPlayMode::ALL {
        assert_eq!(
            ClipPlayMode::from_param(f32::from(mode.index())),
            Some(mode)
        );
    }
    for invalid in [3.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(ClipPlayMode::from_param(invalid), None, "value {invalid}");
    }
}

#[test]
fn test_ping_pong_direction_flips_sample_accurately_in_process() {
    let mut node = playing_one_beat_clip(ClipPlayMode::PingPong);
    let forward = ClipPlayDirection::Forward;
    let reverse = ClipPlayDirection::Reverse;
    let expected = [
        playing(0.25, forward),
        playing(0.5, forward),
        playing(0.75, forward),
        playing(1.0, reverse),
        playing(0.75, reverse),
        playing(0.5, reverse),
        playing(0.25, reverse),
        playing(0.0, forward),
        playing(0.25, forward),
    ];
    for (frame, want) in expected.into_iter().enumerate() {
        let global_pos = BEATS_PER_FRAME * (frame + 1) as f64;
        process_single_frame(&mut node, global_pos);
        assert_eq!(node.clip_position(0), Some(want), "frame {frame}");
    }
    assert_eq!(node.state.playing_clip_index[0], Some(0));
}

#[test]
fn test_one_shot_clip_stops_after_one_pass() {
    let mut node = playing_one_beat_clip(ClipPlayMode::OneShot);
    let frames_per_pass = 4;
    for frame in 1..frames_per_pass {
        process_single_frame(&mut node, BEATS_PER_FRAME * f64::from(frame));
        assert_eq!(node.state.playing_clip_index[0], Some(0), "frame {frame}");
    }
    process_single_frame(&mut node, BEATS_PER_FRAME * f64::from(frames_per_pass));
    assert_eq!(node.state.playing_clip_index[0], None);
    assert_eq!(node.clip_position(0), None);
}

#[test]
fn test_play_mode_and_loop_length_params() {
    let mut node = make_launcher_with_clip(0, 0);
    node.set_parameter_impl("play_mode", DataValue::Control(2.0));
    assert_eq!(
        node.state.tracks[0].clips[0].as_ref().map(|c| c.play_mode),
        Some(ClipPlayMode::PingPong)
    );
    assert_eq!(
        node.get_parameter_impl("play_mode"),
        Some(DataValue::Control(2.0))
    );

    node.set_parameter_impl("play_mode", DataValue::Control(7.0));
    assert_eq!(
        node.state.tracks[0].clips[0].as_ref().map(|c| c.play_mode),
        Some(ClipPlayMode::PingPong)
    );

    // Lengths below one beat are literal beats (no legacy normalized table).
    node.set_parameter_impl("loop_length", DataValue::Control(0.25));
    let clip = node.state.tracks[0].clips[0]
        .as_ref()
        .map(|c| (c.loop_length_beats, c.loop_end_beats));
    assert_eq!(clip, Some((0.25, 0.25)));

    node.set_parameter_impl("loop_length", DataValue::Control(0.0));
    let clip = node.state.tracks[0].clips[0]
        .as_ref()
        .map(|c| c.loop_length_beats);
    assert_eq!(clip, Some(0.25), "non-positive lengths are rejected");
}

#[test]
fn test_reset_returns_transport_state_to_fresh_and_matches_fresh_outputs() {
    const WARMUP_FRAMES: u32 = 6;
    const PROBE_FRAMES: u32 = 6;
    const QUEUED_SLOT: usize = 0;
    const QUEUED_TRACK: usize = 1;
    const RECORD_TRACK: usize = 2;

    let mut used = playing_one_beat_clip(ClipPlayMode::Loop);
    for frame in 1..=WARMUP_FRAMES {
        process_single_frame(&mut used, BEATS_PER_FRAME * f64::from(frame));
    }
    used.state.queued_clip_index[QUEUED_TRACK] = Some(QUEUED_SLOT);
    used.record_clip(RECORD_TRACK, QUEUED_SLOT);
    assert!(used.state.clip_play_time_beats[0] > 0.0);
    assert!(used.last_global_position > 0.0);

    used.reset();

    let mut fresh = one_beat_clip_launcher(ClipPlayMode::Loop);
    assert_eq!(
        used.state.playing_clip_index,
        fresh.state.playing_clip_index
    );
    assert_eq!(used.state.queued_clip_index, fresh.state.queued_clip_index);
    assert_eq!(
        used.state.recording_clip_index,
        fresh.state.recording_clip_index
    );
    assert_eq!(
        used.state.clip_play_time_beats,
        fresh.state.clip_play_time_beats
    );
    assert_eq!(used.last_global_position, fresh.last_global_position);
    assert!(
        used.state.get_slot(0, 0).is_some(),
        "reset must keep clip contents"
    );

    used.trigger_clip(0, 0);
    fresh.trigger_clip(0, 0);
    for frame in 1..=PROBE_FRAMES {
        let global_pos = BEATS_PER_FRAME * f64::from(frame);
        let got = process_single_frame(&mut used, global_pos);
        let want = process_single_frame(&mut fresh, global_pos);
        assert_eq!(got, want, "frame {frame}: outputs diverge after reset");
        assert_eq!(
            used.clip_position(0),
            fresh.clip_position(0),
            "frame {frame}"
        );
    }
}

#[test]
fn test_resync_track_releases_session_stop_override_back_to_arrangement() {
    let mut node = playing_one_beat_clip(ClipPlayMode::Loop);
    let playing_out = process_single_frame(&mut node, BEATS_PER_FRAME);
    assert_eq!(playing_out[0], 0.0);

    // Stopping track in Session mode marks track controlled and emits CLIP_STOPPED_CV (-2.0)
    node.stop_track(0);
    assert!(node.state.is_track_controlled(0));
    let stopped_out = process_single_frame(&mut node, BEATS_PER_FRAME * 2.0);
    assert_eq!(stopped_out[0], CLIP_STOPPED_CV);

    // Resyncing track releases control so sequencer/arrangement resumes (-1.0)
    node.resync_track(0);
    assert!(!node.state.is_track_controlled(0));
    let resynced_out = process_single_frame(&mut node, BEATS_PER_FRAME * 3.0);
    assert_eq!(resynced_out[0], -1.0);
}
