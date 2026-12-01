extern crate alloc;

use alloc::{vec, vec::Vec};

use tona_studio_core::{
    StudioCore,
    intents::reduce_intent,
    state::{ClipState, NoteState, StudioState, TrackState},
};
use tona_studio_protocol::{
    ids::{Beat, ClipId, NoteId, TrackId},
    intent::StudioIntent,
};

fn setup_studio() -> (StudioCore, TrackId, TrackId) {
    let mut state = StudioState::new();
    let track_1 = TrackId(10);
    let track_2 = TrackId(20);
    state
        .tracks
        .push(TrackState::new(track_1, "Track 1", "audio"));
    state
        .tracks
        .push(TrackState::new(track_2, "Track 2", "synth"));
    (StudioCore::with_state(state), track_1, track_2)
}

fn add_clip(
    core: &mut StudioCore,
    track_id: TrackId,
    clip_id: ClipId,
    name: &str,
    start: f64,
    duration: f64,
) {
    let clip = ClipState::new(clip_id, track_id, name, Beat(start), Beat(duration));
    let track = core
        .state_mut()
        .find_track_mut(track_id)
        .expect("track must exist");
    track.clips.push(clip);
}

fn add_clip_with_notes(
    core: &mut StudioCore,
    track_id: TrackId,
    clip_id: ClipId,
    name: &str,
    start: f64,
    duration: f64,
    notes: Vec<(u8, f64, f64)>,
) {
    let mut clip = ClipState::new(clip_id, track_id, name, Beat(start), Beat(duration));
    for (i, (pitch, n_start, n_dur)) in notes.into_iter().enumerate() {
        clip.notes.push(NoteState::new(
            NoteId(u32::try_from(i + 1).unwrap_or(1)),
            pitch,
            Beat(n_start),
            Beat(n_dur),
            100,
        ));
    }
    let track = core
        .state_mut()
        .find_track_mut(track_id)
        .expect("track must exist");
    track.clips.push(clip);
}

/// 1. `MoveClip` horizontal translation snaps or translates to exact beat positions.
#[test]
fn test_move_clip_horizontal_exact_beat() {
    let (mut core, track_1, _) = setup_studio();
    let clip_id = ClipId(100);
    add_clip(&mut core, track_1, clip_id, "Audio 1", 0.0, 4.0);

    // Exact grid move to beat 8.0
    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id,
        new_start: Beat(8.0),
        target_track_id: None,
    });
    assert!(res.is_ok());

    let clip = core
        .state()
        .find_clip(track_1, clip_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(8.0));
    assert_eq!(clip.duration, Beat(4.0));

    // Shift-drag off-grid translation to beat 17.25 (past bar 4/5)
    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id,
        new_start: Beat(17.25),
        target_track_id: None,
    });
    assert!(res.is_ok());

    let clip = core
        .state()
        .find_clip(track_1, clip_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(17.25));
    assert_eq!(clip.duration, Beat(4.0));
}

/// 2. `MoveClip` cross-track move to another track preserves duration, moves notes, and changes track ownership.
#[test]
fn test_move_clip_cross_track_preserves_duration_and_moves_notes() {
    let (mut core, track_1, track_2) = setup_studio();
    let clip_id = ClipId(101);

    // Clip on track 1 at 4.0..12.0 (duration 8.0) with 3 notes
    add_clip_with_notes(
        &mut core,
        track_1,
        clip_id,
        "Synth Melody",
        4.0,
        8.0,
        vec![(60, 1.0, 1.0), (64, 3.5, 2.0), (67, 6.0, 1.5)],
    );

    // Cross-track move from track 1 to track 2 at beat 16.0
    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id,
        new_start: Beat(16.0),
        target_track_id: Some(track_2),
    });
    assert!(res.is_ok());

    // Clip should no longer exist on track 1
    assert!(core.state().find_clip(track_1, clip_id).is_none());

    // Clip must exist on track 2
    let clip = core
        .state()
        .find_clip(track_2, clip_id)
        .expect("clip on track 2");
    assert_eq!(clip.track_id, track_2);
    assert_eq!(clip.start, Beat(16.0));
    assert_eq!(
        clip.duration,
        Beat(8.0),
        "Duration preserved on cross-track move"
    );

    // Notes must be intact and moved with clip
    assert_eq!(clip.notes.len(), 3);
    assert_eq!(clip.notes[0].pitch, 60);
    assert_eq!(clip.notes[0].start, Beat(1.0));
    assert_eq!(clip.notes[0].duration, Beat(1.0));

    assert_eq!(clip.notes[1].pitch, 64);
    assert_eq!(clip.notes[1].start, Beat(3.5));
    assert_eq!(clip.notes[1].duration, Beat(2.0));

    assert_eq!(clip.notes[2].pitch, 67);
    assert_eq!(clip.notes[2].start, Beat(6.0));
    assert_eq!(clip.notes[2].duration, Beat(1.5));
}

/// 3. `MoveClip` cross-track move resolves overlaps on destination track via M3.4 (right overlap, complete cover, middle split).
#[test]
fn test_move_clip_cross_track_resolves_overlaps_m34() {
    let (mut core, track_1, track_2) = setup_studio();

    // Track 2 has existing clip B at 10.0..16.0 (duration 6.0)
    let clip_b = ClipId(200);
    add_clip_with_notes(
        &mut core,
        track_2,
        clip_b,
        "Existing on Track 2",
        10.0,
        6.0,
        vec![(60, 1.0, 1.0), (62, 4.0, 1.0)],
    );

    // Track 1 has clip A at 0.0..4.0
    let clip_a = ClipId(102);
    add_clip(&mut core, track_1, clip_a, "Mover Clip A", 0.0, 4.0);

    // Move clip A to track 2 at 12.0..16.0 -> Right overlap on clip B (10.0..16.0)
    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id: clip_a,
        new_start: Beat(12.0),
        target_track_id: Some(track_2),
    });
    assert!(res.is_ok());

    let track = core.state().find_track(track_2).expect("track 2 exists");
    assert_eq!(track.clips.len(), 2);

    let b = track
        .clips
        .iter()
        .find(|c| c.id == clip_b)
        .expect("clip B exists");
    assert_eq!(b.start, Beat(10.0));
    assert_eq!(
        b.duration,
        Beat(2.0),
        "Clip B right-trimmed to start of clip A (12.0)"
    );
    assert_eq!(b.notes.len(), 1, "Only first note in [0.0, 2.0) retained");
    assert_eq!(b.notes[0].pitch, 60);

    let a = track
        .clips
        .iter()
        .find(|c| c.id == clip_a)
        .expect("clip A exists");
    assert_eq!(a.track_id, track_2);
    assert_eq!(a.start, Beat(12.0));
    assert_eq!(a.duration, Beat(4.0));

    // Next: cross-track move that splits an underlying clip (middle split)
    let clip_long = ClipId(201);
    add_clip(&mut core, track_2, clip_long, "Long Clip", 20.0, 10.0); // 20.0..30.0

    let clip_splitter = ClipId(103);
    add_clip(&mut core, track_1, clip_splitter, "Splitter", 0.0, 2.0);

    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id: clip_splitter,
        new_start: Beat(24.0),
        target_track_id: Some(track_2),
    });
    assert!(res.is_ok());

    let track = core.state().find_track(track_2).expect("track 2 exists");
    // Original clip_long at 20.0..24.0, splitter at 24.0..26.0, and right split at 26.0..30.0
    let left = track
        .clips
        .iter()
        .find(|c| c.id == clip_long)
        .expect("left segment");
    assert_eq!(left.start, Beat(20.0));
    assert_eq!(left.duration, Beat(4.0));

    let splitter = track
        .clips
        .iter()
        .find(|c| c.id == clip_splitter)
        .expect("splitter");
    assert_eq!(splitter.start, Beat(24.0));
    assert_eq!(splitter.duration, Beat(2.0));

    let right = track
        .clips
        .iter()
        .find(|c| c.id != clip_b && c.id != clip_a && c.id != clip_long && c.id != clip_splitter)
        .expect("right split segment");
    assert_eq!(right.start, Beat(26.0));
    assert_eq!(right.duration, Beat(4.0));
    assert_eq!(
        right.slip_offset,
        Beat(6.0),
        "Split offset = e_A - s_B = 26.0 - 20.0 = 6.0"
    );
}

/// 4. `TrimClipStart` advances start, shrinks duration, shifts `slip_offset` by +delta, and left-trims notes.
#[test]
fn test_trim_clip_start_advances_start_shrinks_dur_shifts_offset_and_trims_notes() {
    let (mut core, track_1, _) = setup_studio();
    let clip_id = ClipId(104);

    // Clip at 4.0..12.0 (duration 8.0, slip_offset 0.0) with 3 notes
    add_clip_with_notes(
        &mut core,
        track_1,
        clip_id,
        "Audio Loop",
        4.0,
        8.0,
        vec![
            (60, 0.5, 1.0), // Note 1: 0.5..1.5 -> before cut (delta = 2.0)
            (62, 1.5, 2.0), // Note 2: 1.5..3.5 -> spans cut boundary (1.5 < 2.0 < 3.5)
            (64, 4.0, 1.0), // Note 3: 4.0..5.0 -> after cut (4.0 >= 2.0)
        ],
    );

    // Trim start from 4.0 to 6.0 (delta = +2.0)
    let res = core.apply_intent(StudioIntent::TrimClipStart {
        track_id: track_1,
        clip_id,
        new_start: Beat(6.0),
    });
    assert!(res.is_ok());

    let clip = core
        .state()
        .find_clip(track_1, clip_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(6.0), "Start advanced to 6.0");
    assert_eq!(
        clip.duration,
        Beat(6.0),
        "Duration shrunk by 2.0 (8.0 -> 6.0)"
    );
    assert_eq!(clip.slip_offset, Beat(2.0), "Slip offset shifted by +2.0");

    // Notes validation:
    // Note 1 (0.5..1.5) was completely before delta 2.0 -> dropped
    // Note 2 (1.5..3.5) started before delta 2.0, cut = 2.0 - 1.5 = 0.5 -> start 0.0, dur 1.5
    // Note 3 (4.0..5.0) started after delta 2.0 -> start = 4.0 - 2.0 = 2.0, dur 1.0
    assert_eq!(clip.notes.len(), 2);

    assert_eq!(clip.notes[0].pitch, 62);
    assert_eq!(clip.notes[0].start, Beat(0.0));
    assert_eq!(clip.notes[0].duration, Beat(1.5));

    assert_eq!(clip.notes[1].pitch, 64);
    assert_eq!(clip.notes[1].start, Beat(2.0));
    assert_eq!(clip.notes[1].duration, Beat(1.0));
}

/// 5. `TrimClipEnd` adjusts duration with no 32-beat clamp (extending to 64 beats or past bar 17) and right-trims notes when shortened.
#[test]
fn test_trim_clip_end_unclamped_and_trims_notes() {
    let (mut core, track_1, _) = setup_studio();
    let clip_id = ClipId(105);

    // Clip at 2.0..6.0 (start 2.0, duration 4.0)
    add_clip(&mut core, track_1, clip_id, "Extendable Clip", 2.0, 4.0);

    // Extend clip past bar 17 / 32 beats: extend end to 66.0 (duration = 64 beats)
    let res = core.apply_intent(StudioIntent::TrimClipEnd {
        track_id: track_1,
        clip_id,
        new_end: Beat(66.0),
    });
    assert!(res.is_ok());

    let clip = core
        .state()
        .find_clip(track_1, clip_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(2.0));
    assert_eq!(
        clip.duration,
        Beat(64.0),
        "No 32-beat clamp: duration extended to 64 beats"
    );

    // Now test shortening clip and right-trimming notes
    let clip_notes_id = ClipId(106);
    add_clip_with_notes(
        &mut core,
        track_1,
        clip_notes_id,
        "Shortenable Clip",
        0.0,
        12.0,
        vec![
            (60, 1.0, 1.0), // Note 1: 1.0..2.0 (retained)
            (62, 3.0, 3.0), // Note 2: 3.0..6.0 (ends at 6.0 > 4.0, trimmed)
            (64, 5.0, 1.0), // Note 3: 5.0..6.0 (start >= 4.0, dropped)
            (65, 8.0, 2.0), // Note 4: 8.0..10.0 (start >= 4.0, dropped)
        ],
    );

    // Shorten end from 12.0 to 4.0
    let res = core.apply_intent(StudioIntent::TrimClipEnd {
        track_id: track_1,
        clip_id: clip_notes_id,
        new_end: Beat(4.0),
    });
    assert!(res.is_ok());

    let clip = core
        .state()
        .find_clip(track_1, clip_notes_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(0.0));
    assert_eq!(clip.duration, Beat(4.0));

    // Note 1 is fully inside
    // Note 2 (3.0..6.0) has duration trimmed to 4.0 - 3.0 = 1.0
    // Notes 3 and 4 are dropped
    assert_eq!(clip.notes.len(), 2);

    assert_eq!(clip.notes[0].pitch, 60);
    assert_eq!(clip.notes[0].start, Beat(1.0));
    assert_eq!(clip.notes[0].duration, Beat(1.0));

    assert_eq!(clip.notes[1].pitch, 62);
    assert_eq!(clip.notes[1].start, Beat(3.0));
    assert_eq!(clip.notes[1].duration, Beat(1.0));
}

/// 6. `SlipClipContent` shifts `slip_offset` without changing clip start or duration.
#[test]
fn test_slip_clip_content_shifts_slip_offset_without_changing_bounds() {
    let (mut core, track_1, _) = setup_studio();
    let clip_id = ClipId(107);

    add_clip_with_notes(
        &mut core,
        track_1,
        clip_id,
        "Vocal Chop",
        8.0,
        16.0,
        vec![(60, 2.0, 1.0)],
    );

    // Initial state: slip_offset is 0.0
    let clip = core
        .state()
        .find_clip(track_1, clip_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(8.0));
    assert_eq!(clip.duration, Beat(16.0));
    assert_eq!(clip.slip_offset, Beat(0.0));

    // Slip content by 3.5 beats
    let res = core.apply_intent(StudioIntent::SlipClipContent {
        track_id: track_1,
        clip_id,
        offset: Beat(3.5),
    });
    assert!(res.is_ok());

    let clip = core
        .state()
        .find_clip(track_1, clip_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(8.0), "Start position unchanged");
    assert_eq!(clip.duration, Beat(16.0), "Duration unchanged");
    assert_eq!(clip.slip_offset, Beat(3.5), "Slip offset updated to 3.5");
    assert_eq!(clip.notes.len(), 1, "Notes unchanged");

    // Slip content to another offset 7.0
    let res = core.apply_intent(StudioIntent::SlipClipContent {
        track_id: track_1,
        clip_id,
        offset: Beat(7.0),
    });
    assert!(res.is_ok());

    let clip = core
        .state()
        .find_clip(track_1, clip_id)
        .expect("clip exists");
    assert_eq!(clip.start, Beat(8.0));
    assert_eq!(clip.duration, Beat(16.0));
    assert_eq!(clip.slip_offset, Beat(7.0));
}

/// 7. Verify `reduce_intent` compatibility for all M3.3 gesture intents.
#[test]
fn test_m33_reduce_intent_compatibility() {
    let (mut core, track_1, track_2) = setup_studio();
    let clip_id = ClipId(108);
    add_clip(&mut core, track_1, clip_id, "Test Clip", 4.0, 8.0);

    // 1. MoveClip via reduce_intent
    let delta = reduce_intent(
        core.state_mut(),
        StudioIntent::MoveClip {
            track_id: track_1,
            clip_id,
            new_start: Beat(6.0),
            target_track_id: Some(track_2),
        },
    );
    assert!(delta.is_ok());
    let clip = core
        .state()
        .find_clip(track_2, clip_id)
        .expect("moved to track 2");
    assert_eq!(clip.start, Beat(6.0));

    // 2. TrimClipStart via reduce_intent
    let delta = reduce_intent(
        core.state_mut(),
        StudioIntent::TrimClipStart {
            track_id: track_2,
            clip_id,
            new_start: Beat(8.0),
        },
    );
    assert!(delta.is_ok());
    let clip = core
        .state()
        .find_clip(track_2, clip_id)
        .expect("trimmed start");
    assert_eq!(clip.start, Beat(8.0));
    assert_eq!(clip.duration, Beat(6.0));
    assert_eq!(clip.slip_offset, Beat(2.0));

    // 3. TrimClipEnd via reduce_intent
    let delta = reduce_intent(
        core.state_mut(),
        StudioIntent::TrimClipEnd {
            track_id: track_2,
            clip_id,
            new_end: Beat(20.0),
        },
    );
    assert!(delta.is_ok());
    let clip = core
        .state()
        .find_clip(track_2, clip_id)
        .expect("trimmed end");
    assert_eq!(clip.duration, Beat(12.0));

    // 4. SlipClipContent via reduce_intent
    let delta = reduce_intent(
        core.state_mut(),
        StudioIntent::SlipClipContent {
            track_id: track_2,
            clip_id,
            offset: Beat(4.25),
        },
    );
    assert!(delta.is_ok());
    let clip = core.state().find_clip(track_2, clip_id).expect("slipped");
    assert_eq!(clip.slip_offset, Beat(4.25));
}

/// 8. Rejection of invalid clip gesture intents.
#[test]
fn test_m33_reject_invalid_gesture_intents() {
    let (mut core, track_1, _) = setup_studio();
    let clip_id = ClipId(109);
    add_clip(&mut core, track_1, clip_id, "Bounds Clip", 4.0, 4.0); // 4.0..8.0

    // Negative start in MoveClip
    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id,
        new_start: Beat(-1.0),
        target_track_id: None,
    });
    assert!(res.is_err());

    // Target track not found
    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id,
        new_start: Beat(0.0),
        target_track_id: Some(TrackId(9999)),
    });
    assert!(res.is_err());

    // Non-existent clip in MoveClip
    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id: track_1,
        clip_id: ClipId(999),
        new_start: Beat(0.0),
        target_track_id: None,
    });
    assert!(res.is_err());

    // TrimClipStart >= clip end
    let res = core.apply_intent(StudioIntent::TrimClipStart {
        track_id: track_1,
        clip_id,
        new_start: Beat(8.0),
    });
    assert!(res.is_err());

    // TrimClipStart negative
    let res = core.apply_intent(StudioIntent::TrimClipStart {
        track_id: track_1,
        clip_id,
        new_start: Beat(-0.5),
    });
    assert!(res.is_err());

    // TrimClipEnd <= clip start
    let res = core.apply_intent(StudioIntent::TrimClipEnd {
        track_id: track_1,
        clip_id,
        new_end: Beat(4.0),
    });
    assert!(res.is_err());

    // TrimClipEnd < clip start
    let res = core.apply_intent(StudioIntent::TrimClipEnd {
        track_id: track_1,
        clip_id,
        new_end: Beat(2.0),
    });
    assert!(res.is_err());

    // SlipClipContent on non-existent track/clip
    let res = core.apply_intent(StudioIntent::SlipClipContent {
        track_id: TrackId(9999),
        clip_id,
        offset: Beat(1.0),
    });
    assert!(res.is_err());
}
