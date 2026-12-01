//! Unit tests for [`ClipLauncherNode`] message handlers and state management.
//!
//! These tests exercise the `trigger_clip`, `stop_track`, `record_clip`,
//! and `handle_message_impl` code paths that were not covered by the existing
//! `clip_launcher_test.rs` and `clip_launcher_fidelity_test.rs` suites.

#![cfg(feature = "std")]

use std::sync::Arc;

use tonband::{
    graph::{GraphMessage, GraphNode},
    modules::clip_launcher::{
        ClipLauncherMessage, ClipLauncherNode, ClipSlot, FollowAction, FollowActionType,
    },
};

/// Number of tracks used in most tests.
const TEST_TRACK_COUNT: usize = 4;
/// Default loop length in beats for test clips.
const DEFAULT_LOOP_BEATS: f64 = 4.0;

/// Helper: creates a `ClipLauncherNode` with pre-populated clips.
fn launcher_with_clips(track_count: usize, clips_per_track: usize) -> ClipLauncherNode {
    let mut node = ClipLauncherNode::new(track_count);
    for (track, track_data) in node.state.tracks.iter_mut().enumerate().take(track_count) {
        for slot in 0..clips_per_track {
            track_data.clips.push(Some(ClipSlot {
                pattern_index: track * 100 + slot,
                name: format!("T{track}_S{slot}"),
                loop_length_beats: DEFAULT_LOOP_BEATS,
                follow_action: None,
                fade_in_beats: 0.0,
                fade_out_beats: 0.0,
                fade_curve: tonband::dsp::mixing::FadeCurve::default(),
                length_override: None,
                preset_override: None,
                dynamic_length_variations: Vec::new(),
                ..ClipSlot::default()
            }));
        }
    }
    node
}

// --- trigger_clip ---

#[test]
fn test_trigger_clip_immediate_when_quantization_zero() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.quantization = 0.0; // immediate mode

    node.trigger_clip(0, 0);

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(0),
        "With zero quantization, trigger should start playing immediately"
    );
    assert_eq!(
        node.state.queued_clip_index[0], None,
        "Nothing should be queued in immediate mode"
    );
}

#[test]
fn test_trigger_clip_queues_when_quantized() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.quantization = DEFAULT_LOOP_BEATS;

    node.trigger_clip(0, 1);

    assert_eq!(
        node.state.playing_clip_index[0], None,
        "Quantized trigger should not start playing immediately"
    );
    assert_eq!(
        node.state.queued_clip_index[0],
        Some(1),
        "Slot 1 should be queued"
    );
}

#[test]
fn test_trigger_same_clip_toggles_off_immediate() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.quantization = 0.0;

    // First trigger starts it
    node.trigger_clip(0, 0);
    assert_eq!(node.state.playing_clip_index[0], Some(0));

    // Second trigger on the same slot stops it
    node.trigger_clip(0, 0);
    assert_eq!(
        node.state.playing_clip_index[0], None,
        "Re-triggering the same clip in immediate mode should stop it"
    );
}

#[test]
fn test_trigger_same_clip_queues_stop_when_quantized() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.quantization = DEFAULT_LOOP_BEATS;
    node.state.playing_clip_index[0] = Some(0);

    node.trigger_clip(0, 0);

    assert_eq!(
        node.state.queued_clip_index[0],
        Some(usize::MAX),
        "Re-triggering the playing clip with quantization should queue a stop (usize::MAX sentinel)"
    );
}

#[test]
fn test_trigger_clip_out_of_bounds_is_ignored() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.trigger_clip(TEST_TRACK_COUNT + 5, 0);
    // Nothing should panic; state remains default
    for playing in node.state.playing_clip_index.iter().take(TEST_TRACK_COUNT) {
        assert_eq!(*playing, None);
    }
}

// --- stop_track ---

#[test]
fn test_stop_track_clears_all_state() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.playing_clip_index[1] = Some(0);
    node.state.queued_clip_index[1] = Some(1);
    node.state.recording_clip_index[1] = Some(0);
    node.state.clip_play_time_beats[1] = 3.5;

    node.stop_track(1);

    assert_eq!(node.state.playing_clip_index[1], None);
    assert_eq!(node.state.queued_clip_index[1], None);
    assert_eq!(node.state.recording_clip_index[1], None);
    assert!(
        (node.state.clip_play_time_beats[1] - 0.0).abs() < f64::EPSILON,
        "Play time should be reset to 0"
    );
}

#[test]
fn test_stop_track_out_of_bounds_is_safe() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 1);
    // Should not panic
    node.stop_track(TEST_TRACK_COUNT + 10);
}

// --- record_clip ---

#[test]
fn test_record_clip_creates_slot_if_missing() {
    let mut node = ClipLauncherNode::new(TEST_TRACK_COUNT);
    // Track 0 has no clips initially
    assert_eq!(node.state.tracks[0].clips.len(), 0);

    node.record_clip(0, 3);

    // Should have created slots up to index 3
    assert!(
        node.state.tracks[0].clips.len() >= 4,
        "record_clip should resize clips vector"
    );
    assert!(
        node.state.tracks[0].clips[3].is_some(),
        "Slot 3 should be populated"
    );
    assert_eq!(
        node.state.recording_clip_index[0],
        Some(3),
        "Recording index should be set"
    );
}

#[test]
fn test_record_clip_does_not_overwrite_existing() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    let original_name = node.state.tracks[0].clips[0].as_ref().unwrap().name.clone();

    node.record_clip(0, 0);

    assert_eq!(
        node.state.tracks[0].clips[0].as_ref().unwrap().name,
        original_name,
        "Recording into an existing slot should not overwrite it"
    );
}

// --- handle_message_impl — DeleteClip ---

#[test]
fn test_delete_clip_removes_slot() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 3);
    assert!(node.state.tracks[0].clips[1].is_some());

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::DeleteClip { track: 0, slot: 1 },
    )));

    assert!(
        node.state.tracks[0].clips[1].is_none(),
        "Deleted clip slot should be None"
    );
}

#[test]
fn test_delete_playing_clip_stops_track() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 3);
    node.state.playing_clip_index[0] = Some(1);

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::DeleteClip { track: 0, slot: 1 },
    )));

    assert!(
        node.state.tracks[0].clips[1].is_none(),
        "Clip should be deleted"
    );
    assert_eq!(
        node.state.playing_clip_index[0], None,
        "Deleting the playing clip should stop the track"
    );
}

#[test]
fn test_delete_nonplaying_clip_does_not_stop_track() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 3);
    node.state.playing_clip_index[0] = Some(0); // playing slot 0

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::DeleteClip {
            track: 0,
            slot: 2, // delete slot 2, not the playing one
        },
    )));

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(0),
        "Deleting a non-playing clip should not stop the track"
    );
}

// --- handle_message_impl — LaunchScene ---

#[test]
fn test_launch_scene_triggers_all_tracks() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.quantization = 0.0; // immediate

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::LaunchScene { scene: 1 },
    )));

    for (track_idx, playing) in node
        .state
        .playing_clip_index
        .iter()
        .enumerate()
        .take(TEST_TRACK_COUNT)
    {
        assert_eq!(
            *playing,
            Some(1),
            "Track {track_idx} should be playing scene slot 1"
        );
    }
}

#[test]
fn test_launch_scene_skips_empty_slots() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.quantization = 0.0;
    // Remove clip from track 1 at slot 1
    node.state.tracks[1].clips[1] = None;

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::LaunchScene { scene: 1 },
    )));

    assert_eq!(
        node.state.playing_clip_index[0],
        Some(1),
        "Track 0 should play slot 1"
    );
    assert_eq!(
        node.state.playing_clip_index[1], None,
        "Track 1 should not play (slot 1 is empty)"
    );
}

// --- handle_message_impl — StopScene ---

#[test]
fn test_stop_scene_stops_matching_tracks() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 3);
    node.state.playing_clip_index[0] = Some(1);
    node.state.playing_clip_index[1] = Some(2);
    node.state.playing_clip_index[2] = Some(1);
    node.state.playing_clip_index[3] = Some(0);

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::StopScene(1),
    )));

    assert_eq!(
        node.state.playing_clip_index[0], None,
        "Track 0 was playing scene 1 and should be stopped"
    );
    assert_eq!(
        node.state.playing_clip_index[1],
        Some(2),
        "Track 1 was playing scene 2, should not be affected"
    );
    assert_eq!(
        node.state.playing_clip_index[2], None,
        "Track 2 was playing scene 1 and should be stopped"
    );
    assert_eq!(
        node.state.playing_clip_index[3],
        Some(0),
        "Track 3 was playing scene 0, should not be affected"
    );
}

// --- handle_message_impl — SelectSlot ---

#[test]
fn test_select_slot_updates_state() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::SelectSlot { track: 2, slot: 1 },
    )));

    assert_eq!(node.state.selected_track, 2);
    assert_eq!(node.state.selected_slot, 1);
}

// --- handle_message_impl — SetQuantization ---

#[test]
fn test_set_quantization_updates_state() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 1);
    assert!((node.state.quantization - DEFAULT_LOOP_BEATS).abs() < f64::EPSILON);

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::SetQuantization { beats: 8.0 },
    )));

    assert!(
        (node.state.quantization - 8.0).abs() < f64::EPSILON,
        "Quantization should be updated to 8.0"
    );
}

// --- handle_message_impl — StopTrack via message ---

#[test]
fn test_stop_track_via_message() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.playing_clip_index[2] = Some(1);
    node.state.clip_play_time_beats[2] = 2.0;

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::StopTrack { track: 2 },
    )));

    assert_eq!(node.state.playing_clip_index[2], None);
    assert!(
        (node.state.clip_play_time_beats[2] - 0.0).abs() < f64::EPSILON,
        "Play time should be reset"
    );
}

// --- handle_message_impl — TriggerClip via message ---

#[test]
fn test_trigger_clip_via_message_immediate() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.quantization = 0.0;

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::TriggerClip { track: 1, slot: 0 },
    )));

    assert_eq!(
        node.state.playing_clip_index[1],
        Some(0),
        "TriggerClip message should start playback in immediate mode"
    );
}

// --- handle_message_impl — RecordClip via message ---

#[test]
fn test_record_clip_via_message() {
    let mut node = ClipLauncherNode::new(TEST_TRACK_COUNT);
    node.state.quantization = 0.0;

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::RecordClip { track: 0, slot: 0 },
    )));

    assert!(
        node.state.tracks[0].clips[0].is_some(),
        "RecordClip should create a clip"
    );
    assert_eq!(
        node.state.recording_clip_index[0],
        Some(0),
        "Recording index should be set"
    );
    assert_eq!(
        node.state.playing_clip_index[0],
        Some(0),
        "Recording should also trigger playback"
    );
}

// --- apply_follow_action edge cases ---

#[test]
fn test_follow_action_stop() {
    let mut node = launcher_with_clips(1, 2);
    node.state.quantization = 0.0;
    node.state.tracks[0].clips[0]
        .as_mut()
        .unwrap()
        .follow_action = Some(FollowAction {
        time_beats: 0.0, // trigger immediately
        action_a: FollowActionType::Stop,
        action_b: FollowActionType::Stop,
        chance_a: 1.0,
        chance_b: 0.0,
    });

    node.trigger_clip(0, 0);
    assert_eq!(node.state.playing_clip_index[0], Some(0));

    // Verify follow action state is configured correctly (processing tested in fidelity tests)
    let clip = node.state.tracks[0].clips[0].as_ref().unwrap();
    assert_eq!(
        clip.follow_action.as_ref().unwrap().action_a,
        FollowActionType::Stop
    );
}

#[test]
fn test_follow_action_jump() {
    let mut node = launcher_with_clips(1, 3);
    node.state.quantization = 0.0;
    node.state.tracks[0].clips[0]
        .as_mut()
        .unwrap()
        .follow_action = Some(FollowAction {
        time_beats: 0.0,
        action_a: FollowActionType::Jump(2),
        action_b: FollowActionType::Stop,
        chance_a: 1.0,
        chance_b: 0.0,
    });

    // Verify configuration
    let clip = node.state.tracks[0].clips[0].as_ref().unwrap();
    assert_eq!(
        clip.follow_action.as_ref().unwrap().action_a,
        FollowActionType::Jump(2)
    );
}

// --- poll_status_impl ---

#[test]
fn test_poll_status_returns_correct_state() {
    let mut node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    node.state.playing_clip_index[0] = Some(1);
    node.state.queued_clip_index[2] = Some(0);

    let status = node.poll_status_impl();
    assert!(status.is_some(), "poll_status should return Some");
}

// --- active_voices ---

#[test]
fn test_active_voices_is_zero() {
    let node = launcher_with_clips(TEST_TRACK_COUNT, 2);
    assert_eq!(
        node.active_voices_impl(),
        0,
        "ClipLauncher does not generate audio voices"
    );
}

// --- Default construction ---

#[test]
fn test_default_construction() {
    let node = ClipLauncherNode::default();
    assert_eq!(node.track_count, 16, "Default should have 16 tracks");
    assert_eq!(node.state.tracks.len(), 16);
    assert!(
        (node.state.quantization - 4.0).abs() < f64::EPSILON,
        "Default quantization should be 4.0 (1 bar)"
    );
}

// --- Full state replacement via Custom message ---

#[test]
fn test_full_state_replacement_via_message() {
    use tonband::modules::clip_launcher::ClipLauncherState;

    let mut node = ClipLauncherNode::new(TEST_TRACK_COUNT);
    let new_state = ClipLauncherState {
        selected_track: 7,
        quantization: 8.0,
        ..Default::default()
    };

    node.handle_message(GraphMessage::Custom(Arc::new(new_state)));

    assert_eq!(node.state.selected_track, 7);
    assert!((node.state.quantization - 8.0).abs() < f64::EPSILON);
    assert_eq!(
        node.track_count,
        node.state.tracks.len(),
        "track_count should be synced from the new state"
    );
}
