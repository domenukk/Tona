//! Wave 6B integration tests: 4-state `SceneSwitch`, longest-clip `QueueScene` & cancel,
//! allocation-free `ActiveSessionMidiTracker` Note-Off cleanup, `SessionCompletedClipPass`
//! capture, uncapped `> 16`-track `TripleBuffer<SessionRuntimeSnapshot>`, and preservation
//! of `FollowAction`s, `ClipPlayMode`, and Arrangement override.

use std::sync::Arc;

use tonband::{
    buffer_pool::AudioBufferPool,
    events::MidiEvent,
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport},
    modules::clip_launcher::{
        ActiveSessionMidiTracker, ClipLauncherMessage, ClipLauncherNode, ClipPlayMode, ClipSlot,
        FollowAction, FollowActionType, SceneSwitch, SessionRuntimeSnapshot, SessionTrackNoteOff,
        SessionTrackPlaybackState, TransportMode, resolve_scene_switch,
    },
};

/// Sample rate where `120 BPM` advances exactly `1/64` beat per sample (`1.0` beat per 64-frame block).
const TEST_SR: f32 = 128.0;
const TEST_BPM: f32 = 120.0;
const BLOCK_FRAMES: usize = 64;
const ONE_BAR_BEATS: f64 = 4.0;

fn run_beat_ramp(
    node: &mut ClipLauncherNode,
    pool: &mut AudioBufferPool,
    start_beat: f64,
    end_beat: f64,
) {
    let beats_per_sample = f64::from(TEST_BPM) / (60.0 * f64::from(TEST_SR));
    let total_beats = (end_beat - start_beat).max(0.0);
    let total_samples = (total_beats / beats_per_sample).ceil() as usize;
    let blocks = total_samples.div_ceil(BLOCK_FRAMES).max(1);

    for blk in 0..blocks {
        let mut pos_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        let blk_start_beat = start_beat + ((blk * BLOCK_FRAMES) as f64) * beats_per_sample;
        for f in 0..BLOCK_FRAMES {
            let beat = blk_start_beat + ((f + 1) as f64) * beats_per_sample;
            pos_buf.as_raw_mut()[f] = beat as f32;
        }
        let batch = DataBatch::new(vec![DataValue::Audio(pos_buf)]);
        let transport = Transport {
            playing: true,
            bpm: TEST_BPM,
            position: blk_start_beat,
            ..Transport::default()
        };
        let mut ctx = ProcessContext::new(TEST_SR, 1, (blk * BLOCK_FRAMES) as u64);
        ctx.transport = &transport;
        let out = node.process_buffer(batch, BLOCK_FRAMES, pool, &ctx);
        out.return_to_pool(pool);
    }
}

fn make_slot(pattern_index: usize, loop_length_beats: f64) -> ClipSlot {
    ClipSlot {
        pattern_index,
        loop_length_beats,
        ..ClipSlot::default()
    }
}

fn set_slot(node: &mut ClipLauncherNode, track: usize, slot: usize, clip: ClipSlot) {
    *node.state.ensure_slot(track, slot) = clip;
}

#[test]
fn test_scene_switch_all_four_states_play_stop_inherit_play_continue() {
    let mut node = ClipLauncherNode::new(4);
    node.state.transport_mode = TransportMode::Session;
    node.state.quantization = 0.0;

    // Scene 0: Track 0 (drums), Track 1 (bass), Track 2 (drone), Track 3 empty.
    set_slot(&mut node, 0, 0, make_slot(10, 4.0));
    set_slot(&mut node, 1, 0, make_slot(20, 4.0));
    set_slot(&mut node, 2, 0, make_slot(30, 8.0));

    // Scene 1:
    // - Track 0: populated -> SceneSwitch::Play
    // - Track 1: empty + stop_button_enabled=true -> SceneSwitch::Stop
    // - Track 2: empty + stop_button_enabled=false -> SceneSwitch::InheritPlay
    // - Track 3: empty in both scenes + stop_button_enabled=false -> SceneSwitch::Continue
    set_slot(&mut node, 0, 1, make_slot(11, 4.0));
    node.set_slot_stop_button_enabled(1, 1, true);
    node.set_slot_stop_button_enabled(2, 1, false);
    node.set_slot_stop_button_enabled(3, 0, false);
    node.set_slot_stop_button_enabled(3, 1, false);

    assert_eq!(
        resolve_scene_switch(0, 1, Some(0), &node.state),
        SceneSwitch::Play
    );
    assert_eq!(
        resolve_scene_switch(1, 1, Some(0), &node.state),
        SceneSwitch::Stop
    );
    assert_eq!(
        resolve_scene_switch(2, 1, Some(0), &node.state),
        SceneSwitch::InheritPlay
    );
    assert_eq!(
        resolve_scene_switch(3, 1, Some(0), &node.state),
        SceneSwitch::Continue
    );

    node.launch_scene_immediate(0);
    assert_eq!(node.active_scene(), Some(0));
    assert_eq!(node.state.playing_clip_index[0], Some(0));
    assert_eq!(node.state.playing_clip_index[1], Some(0));
    assert_eq!(node.state.playing_clip_index[2], Some(0));
    assert_eq!(node.state.playing_clip_index[3], None);

    node.launch_scene_immediate(1);
    assert_eq!(node.active_scene(), Some(1));
    assert_eq!(node.state.playing_clip_index[0], Some(1));
    assert_eq!(node.state.playing_clip_index[1], None);
    assert_eq!(node.state.playing_clip_index[2], Some(0));
    assert_eq!(node.state.playing_clip_index[3], None);
}

#[test]
fn test_longest_clip_queue_scene_and_cancel_queued_scene() {
    let mut pool = AudioBufferPool::new();
    let mut node = ClipLauncherNode::new(3);
    node.state.transport_mode = TransportMode::Session;
    node.state.quantization = ONE_BAR_BEATS;

    // Scene 0: Track 0 has 4-beat drums, Track 1 has 8-beat pad -> scene length = 8 beats.
    set_slot(&mut node, 0, 0, make_slot(1, 4.0));
    set_slot(&mut node, 1, 0, make_slot(2, 8.0));
    // Scene 1: Track 0 plays new clip, Track 1 stops.
    set_slot(&mut node, 0, 1, make_slot(3, 4.0));
    node.set_slot_stop_button_enabled(1, 1, true);

    node.launch_scene_immediate(0);
    assert!((node.scene_length_beats(0) - 8.0).abs() < 1e-6);

    // Advance beat 0.0 -> 2.0, then queue Scene 1.
    run_beat_ramp(&mut node, &mut pool, 0.0, 2.0);
    let scheduled = node.queue_scene(1);
    assert!(
        (scheduled - 8.0).abs() < 1e-4,
        "queued scene must wait for longest clip (8.0 beats), got {scheduled}"
    );
    assert_eq!(node.queued_scene(), Some(1));
    assert_eq!(node.pending_stop_beat(1), Some(8.0));

    // Crossing beat 4.0 must NOT switch to Scene 1 yet.
    run_beat_ramp(&mut node, &mut pool, 2.0, 5.0);
    assert_eq!(node.active_scene(), Some(0));
    assert_eq!(node.state.playing_clip_index[0], Some(0));
    assert_eq!(node.state.playing_clip_index[1], Some(0));

    // Cancelling queued scene clears pending launches & stops without stopping active clips.
    assert!(node.cancel_queued_scene());
    assert_eq!(node.queued_scene(), None);
    assert_eq!(node.pending_stop_beat(1), None);
    run_beat_ramp(&mut node, &mut pool, 5.0, 9.0);
    assert_eq!(node.active_scene(), Some(0));
    assert_eq!(node.state.playing_clip_index[1], Some(0));

    // Queue Scene 1 via GraphMessage::Custom and advance past next 8-beat boundary (16.0).
    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::QueueScene { scene: 1 },
    )));
    let target2 = node.queued_scene_launch_beat().expect("queued launch beat");
    assert!(
        (target2 - 16.0).abs() < 1e-4,
        "expected next 8-beat scene boundary 16.0, got {target2}"
    );

    run_beat_ramp(&mut node, &mut pool, 9.0, 17.0);
    assert_eq!(node.active_scene(), Some(1));
    assert_eq!(node.state.playing_clip_index[0], Some(1));
    assert_eq!(node.state.playing_clip_index[1], None);
}

#[test]
fn test_active_session_midi_tracker_note_off_cleanup_zero_stuck_notes() {
    let mut pool = AudioBufferPool::new();
    let mut node = ClipLauncherNode::new(2);
    node.state.transport_mode = TransportMode::Session;
    node.state.quantization = 0.0;
    set_slot(&mut node, 0, 0, make_slot(1, 4.0));
    set_slot(&mut node, 0, 1, make_slot(2, 4.0));
    set_slot(&mut node, 1, 0, make_slot(3, 4.0));

    node.launch_scene_immediate(0);

    let track0_notes = [(0_u8, 60_u8), (0, 64), (1, 67), (2, 72), (15, 48)];
    for &(ch, note) in &track0_notes {
        node.record_session_note_on(0, ch, note);
    }
    node.record_session_note_on(1, 3, 55);
    node.record_session_note_on(1, 3, 59);
    assert_eq!(node.active_midi_note_count(0), 5);
    assert_eq!(node.active_midi_note_count(1), 2);

    // Scene switch flushes all 5 notes on Track 0 and stops Track 1 flushing its 2 notes.
    node.launch_scene_immediate(1);
    assert_eq!(node.active_midi_note_count(0), 0);
    assert_eq!(node.active_midi_note_count(1), 0);

    let mut drained = [SessionTrackNoteOff {
        track_idx: 0,
        event: MidiEvent::Clock,
    }; 16];
    let count = node.drain_pending_note_offs_into(&mut drained);
    assert_eq!(
        count, 7,
        "all 7 active notes must emit deterministic NoteOff"
    );
    for item in &drained[..count] {
        assert!(
            matches!(item.event, MidiEvent::NoteOff { .. }),
            "expected NoteOff, got {:?}",
            item.event
        );
    }

    // Loop wrap on Track 0 flushes active MIDI notes.
    node.record_session_note_on(0, 4, 62);
    assert_eq!(node.active_midi_note_count(0), 1);
    run_beat_ramp(&mut node, &mut pool, 0.0, 5.0);
    assert_eq!(
        node.active_midi_note_count(0),
        0,
        "loop wrap must clear active MIDI notes"
    );
    let wrap_count = node.drain_pending_note_offs_into(&mut drained);
    assert_eq!(wrap_count, 1);

    // ReturnToArrangement clears active notes across all tracks.
    node.record_session_note_on(0, 5, 70);
    node.return_to_arrangement();
    assert_eq!(node.active_midi_note_count(0), 0);
    let rta_count = node.drain_pending_note_offs_into(&mut drained);
    assert_eq!(rta_count, 1);

    assert_eq!(core::mem::size_of::<ActiveSessionMidiTracker>(), 256);
}

#[test]
fn test_session_completed_clip_pass_and_uncapped_24_track_triple_buffer_snapshot() {
    let mut pool = AudioBufferPool::new();
    let track_count = 24usize;
    let mut node = ClipLauncherNode::new(track_count);
    node.state.transport_mode = TransportMode::Session;
    node.state.quantization = 0.0;
    for t in 0..track_count {
        set_slot(&mut node, t, 0, make_slot(100 + t, 4.0));
    }

    let mut snap_rx = node.attach_runtime_snapshot_channel();
    node.launch_scene_immediate(0);

    // Advance across 2 full 4-beat cycles (beats 0.0 -> 9.0).
    run_beat_ramp(&mut node, &mut pool, 0.0, 9.0);

    assert!(
        snap_rx.refresh(),
        "snapshot triple buffer must publish updates"
    );
    let snap: &SessionRuntimeSnapshot = snap_rx.read_buffer();
    assert_eq!(snap.active_scene, Some(0));
    assert_eq!(
        snap.tracks.len(),
        track_count,
        "snapshot must cover all 24 tracks without 16-track truncation"
    );
    assert_eq!(
        snap.tracks[23].playback_state,
        SessionTrackPlaybackState::Playing
    );
    assert_eq!(snap.tracks[23].playing_slot, Some(0));

    let passes = node.drain_completed_passes();
    let track23_passes: Vec<_> = passes.iter().filter(|p| p.track_idx == 23).collect();
    assert_eq!(
        track23_passes.len(),
        2,
        "track 23 should record 2 completed 4-beat passes"
    );
    assert_eq!(track23_passes[0].clip_id, 123);
    assert_eq!(track23_passes[0].pass_count, 1);
    assert!((track23_passes[0].end_beat - track23_passes[0].start_beat - 4.0).abs() < 1e-3);
    assert_eq!(track23_passes[1].pass_count, 2);
}

#[test]
fn test_clip_launcher_preserves_follow_actions_play_mode_and_arrangement_override() {
    let mut pool = AudioBufferPool::new();
    let mut node = ClipLauncherNode::new(2);
    node.state.transport_mode = TransportMode::Session;
    node.state.quantization = 0.0;

    let mut slot0 = make_slot(10, 4.0);
    slot0.play_mode = ClipPlayMode::PingPong;
    slot0.follow_action = Some(FollowAction {
        action_a: FollowActionType::PlayNext,
        action_b: FollowActionType::PlayNext,
        chance_a: 1.0,
        chance_b: 0.0,
        time_beats: 4.0,
    });
    let slot1 = make_slot(20, 4.0);
    set_slot(&mut node, 0, 0, slot0);
    set_slot(&mut node, 0, 1, slot1);

    node.launch_scene_immediate(0);
    assert!(node.state.track_controlled[0]);

    // Crossing beat 4.0 triggers FollowAction::PlayNext -> slot 1.
    run_beat_ramp(&mut node, &mut pool, 0.0, 5.0);
    assert_eq!(node.state.playing_clip_index[0], Some(1));

    // ReturnToArrangement resets track_controlled back to false.
    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::ReturnToArrangement,
    )));
    assert!(!node.state.track_controlled[0]);
    assert_eq!(node.state.playing_clip_index[0], None);
}
