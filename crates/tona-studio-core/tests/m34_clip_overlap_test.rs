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

fn setup_studio() -> (StudioCore, TrackId) {
    let mut state = StudioState::new();
    let track_id = TrackId(10);
    let track = TrackState::new(track_id, "Track 1", "audio");
    state.tracks.push(track);
    (StudioCore::with_state(state), track_id)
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

fn assert_no_overlaps(core: &StudioCore, track_id: TrackId) {
    let track = core.state().find_track(track_id).expect("track must exist");
    let clips = &track.clips;
    for (i, a) in clips.iter().enumerate() {
        let s_a = a.start.0;
        let e_a = s_a + a.duration.0;
        assert!(
            a.duration.0 > 0.0,
            "Clip {} has non-positive duration: {}",
            a.id,
            a.duration.0
        );
        for b in clips.iter().skip(i + 1) {
            let s_b = b.start.0;
            let e_b = s_b + b.duration.0;
            let overlaps = s_a < e_b - 1e-9 && s_b < e_a - 1e-9;
            assert!(
                !overlaps,
                "Clips {} [{s_a}, {e_a}) and {} [{s_b}, {e_b}) overlap on track {}",
                a.id, b.id, track_id
            );
        }
    }
}

/// a) Complete cover: dropping a 4-bar clip over a 2-bar clip removes the 2-bar clip.
#[test]
fn test_m34_complete_cover() {
    let (mut core, track_id) = setup_studio();

    // Existing clip B at bars 2..4 (duration 2.0)
    let clip_b = ClipId(20);
    add_clip(&mut core, track_id, clip_b, "Existing B", 2.0, 2.0);

    // Dropping clip A: 4-bar clip over bars 1..5 (duration 4.0)
    let clip_a = ClipId(21);
    add_clip(&mut core, track_id, clip_a, "Placed A", 10.0, 4.0);

    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id,
        clip_id: clip_a,
        new_start: Beat(1.0),
        target_track_id: None,
    });
    assert!(res.is_ok());

    let track = core.state().find_track(track_id).expect("track must exist");
    assert_eq!(track.clips.len(), 1, "Clip B must be completely removed");
    assert_eq!(track.clips[0].id, clip_a);
    assert_eq!(track.clips[0].start, Beat(1.0));
    assert_eq!(track.clips[0].duration, Beat(4.0));
    assert_no_overlaps(&core, track_id);
}

/// b) Right overlap: dropping clip over the second half of an existing clip trims the existing clip's end.
#[test]
fn test_m34_right_overlap() {
    let (mut core, track_id) = setup_studio();

    // Existing clip B at bars 0..4 (duration 4.0) with 2 notes
    let clip_b = ClipId(20);
    add_clip_with_notes(
        &mut core,
        track_id,
        clip_b,
        "Existing B",
        0.0,
        4.0,
        vec![(60, 1.0, 0.5), (62, 3.0, 0.5)],
    );

    // Clip A at bars 10..14 moved to bars 2..6 (covers second half of B)
    let clip_a = ClipId(21);
    add_clip(&mut core, track_id, clip_a, "Placed A", 10.0, 4.0);

    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id,
        clip_id: clip_a,
        new_start: Beat(2.0),
        target_track_id: None,
    });
    assert!(res.is_ok());

    let track = core.state().find_track(track_id).expect("track must exist");
    assert_eq!(track.clips.len(), 2);

    let b = track
        .clips
        .iter()
        .find(|c| c.id == clip_b)
        .expect("B exists");
    assert_eq!(b.start, Beat(0.0));
    assert_eq!(b.duration, Beat(2.0), "B end trimmed to s_A = 2.0");
    // Note at 1.0 is retained, note at 3.0 is dropped
    assert_eq!(b.notes.len(), 1);
    assert_eq!(b.notes[0].pitch, 60);

    let a = track
        .clips
        .iter()
        .find(|c| c.id == clip_a)
        .expect("A exists");
    assert_eq!(a.start, Beat(2.0));
    assert_eq!(a.duration, Beat(4.0));

    assert_no_overlaps(&core, track_id);
}

/// c) Left overlap: dropping clip over the first half of an existing clip trims the existing clip's start and advances its offset.
#[test]
fn test_m34_left_overlap() {
    let (mut core, track_id) = setup_studio();

    // Existing clip B at bars 2..6 (duration 4.0) with notes
    let clip_b = ClipId(20);
    add_clip_with_notes(
        &mut core,
        track_id,
        clip_b,
        "Existing B",
        2.0,
        4.0,
        vec![(60, 1.0, 0.5), (64, 3.0, 0.5)],
    );

    // Clip A at bars 10..14 moved to bars 0..4 (covers first half of B, [2..4))
    let clip_a = ClipId(21);
    add_clip(&mut core, track_id, clip_a, "Placed A", 10.0, 4.0);

    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id,
        clip_id: clip_a,
        new_start: Beat(0.0),
        target_track_id: None,
    });
    assert!(res.is_ok());

    let track = core.state().find_track(track_id).expect("track must exist");
    assert_eq!(track.clips.len(), 2);

    let b = track
        .clips
        .iter()
        .find(|c| c.id == clip_b)
        .expect("B exists");
    assert_eq!(b.start, Beat(4.0), "B start trimmed to e_A = 4.0");
    assert_eq!(b.duration, Beat(2.0), "B duration shortened to 2.0");
    assert_eq!(
        b.slip_offset,
        Beat(2.0),
        "B slip offset advanced by e_A - s_B = 4.0 - 2.0 = 2.0"
    );
    assert_eq!(b.notes.len(), 1);
    assert_eq!(b.notes[0].pitch, 64);
    assert_eq!(b.notes[0].start, Beat(1.0));

    let a = track
        .clips
        .iter()
        .find(|c| c.id == clip_a)
        .expect("A exists");
    assert_eq!(a.start, Beat(0.0));
    assert_eq!(a.duration, Beat(4.0));

    assert_no_overlaps(&core, track_id);
}

/// d) Middle split: dropping a 2-bar clip onto bars 2–4 of a 4-bar clip (bars 1–5) splits the underlying clip into bars 1–2 and bars 4–5 with zero overlapping clips.
#[test]
fn test_m34_middle_split() {
    let (mut core, track_id) = setup_studio();

    // Existing clip B at bars 1..5 (duration 4.0) with 3 notes
    let clip_b = ClipId(20);
    add_clip_with_notes(
        &mut core,
        track_id,
        clip_b,
        "Existing B",
        1.0,
        4.0,
        vec![
            (60, 0.5, 0.4), // bar 1.5 -> in left segment
            (62, 1.5, 0.4), // bar 2.5 -> in middle (eaten by A)
            (64, 3.5, 0.4), // bar 4.5 -> in right segment
        ],
    );

    // Dropping clip A (2-bar clip) onto bars 2..4
    let clip_a = ClipId(21);
    add_clip(&mut core, track_id, clip_a, "Placed A", 10.0, 2.0);

    let res = core.apply_intent(StudioIntent::MoveClip {
        track_id,
        clip_id: clip_a,
        new_start: Beat(2.0),
        target_track_id: None,
    });
    assert!(res.is_ok());

    let track = core.state().find_track(track_id).expect("track must exist");
    assert_eq!(
        track.clips.len(),
        3,
        "Should have left segment, clip A, and right segment"
    );

    // Left segment (original B)
    let left = track
        .clips
        .iter()
        .find(|c| c.id == clip_b)
        .expect("left exists");
    assert_eq!(left.start, Beat(1.0));
    assert_eq!(left.duration, Beat(1.0), "Left segment covers bars 1..2");
    assert_eq!(left.slip_offset, Beat(0.0));
    assert_eq!(left.notes.len(), 1);
    assert_eq!(left.notes[0].pitch, 60);

    // Clip A
    let a = track
        .clips
        .iter()
        .find(|c| c.id == clip_a)
        .expect("A exists");
    assert_eq!(a.start, Beat(2.0));
    assert_eq!(a.duration, Beat(2.0));

    // Right segment
    let right = track
        .clips
        .iter()
        .find(|c| c.id != clip_b && c.id != clip_a)
        .expect("right exists");
    assert_eq!(right.start, Beat(4.0));
    assert_eq!(right.duration, Beat(1.0), "Right segment covers bars 4..5");
    assert_eq!(
        right.slip_offset,
        Beat(3.0),
        "Right segment offset advanced by e_A - s_B = 4.0 - 1.0 = 3.0"
    );
    assert_eq!(right.notes.len(), 1);
    assert_eq!(right.notes[0].pitch, 64);
    assert_eq!(right.notes[0].start, Beat(0.5));

    assert_no_overlaps(&core, track_id);
}

/// e) Invariant test: verify that after any move/trim/duplicate/paste sequence, no two clips on the same track share overlapping time intervals.
#[test]
fn test_m34_invariant_after_editing_operations() {
    let (mut core, track_id) = setup_studio();

    // Place initial clips
    let c1 = ClipId(101);
    let c2 = ClipId(102);
    let c3 = ClipId(103);
    add_clip(&mut core, track_id, c1, "C1", 0.0, 4.0);
    add_clip(&mut core, track_id, c2, "C2", 4.0, 4.0);
    add_clip(&mut core, track_id, c3, "C3", 8.0, 4.0);
    assert_no_overlaps(&core, track_id);

    // 1. Move clip across tracks and within track
    let track2_id = TrackId(11);
    core.state_mut()
        .tracks
        .push(TrackState::new(track2_id, "Track 2", "audio"));

    // Move c3 over c2
    assert!(
        core.apply_intent(StudioIntent::MoveClip {
            track_id,
            clip_id: c3,
            new_start: Beat(3.0),
            target_track_id: None,
        })
        .is_ok()
    );
    assert_no_overlaps(&core, track_id);

    // 2. Trim clip start expanding left
    assert!(
        core.apply_intent(StudioIntent::TrimClipStart {
            track_id,
            clip_id: c3,
            new_start: Beat(1.0),
        })
        .is_ok()
    );
    assert_no_overlaps(&core, track_id);

    // 3. Trim clip end expanding right
    assert!(
        core.apply_intent(StudioIntent::TrimClipEnd {
            track_id,
            clip_id: c3,
            new_end: Beat(10.0),
        })
        .is_ok()
    );
    assert_no_overlaps(&core, track_id);

    // 4. Duplicate clip onto existing clip space
    assert!(
        core.apply_intent(StudioIntent::DuplicateClip {
            track_id,
            clip_id: c3,
            target_start: Some(Beat(5.0)),
        })
        .is_ok()
    );
    assert_no_overlaps(&core, track_id);

    // 5. Paste clips onto track
    assert!(
        core.apply_intent(StudioIntent::PasteClips {
            target_track_id: track_id,
            paste_at: Beat(2.0),
            clip_ids: vec![c3],
        })
        .is_ok()
    );
    assert_no_overlaps(&core, track_id);

    // 6. Cross-track move onto occupied space
    let c_tr2 = ClipId(201);
    add_clip(&mut core, track2_id, c_tr2, "T2 Clip", 0.0, 8.0);
    assert!(
        core.apply_intent(StudioIntent::MoveClip {
            track_id: track2_id,
            clip_id: c_tr2,
            new_start: Beat(0.0),
            target_track_id: Some(track_id),
        })
        .is_ok()
    );
    assert_no_overlaps(&core, track_id);
    assert_no_overlaps(&core, track2_id);
}

#[test]
fn test_m34_reduce_intent_compatibility() {
    let track_id = TrackId(1);
    let mut state = StudioState::new();
    state
        .tracks
        .push(TrackState::new(track_id, "Drums", "audio"));

    let clip1 = ClipState::new(ClipId(1), track_id, "LongClip", Beat(0.0), Beat(16.0));
    state.find_track_mut(track_id).unwrap().clips.push(clip1);

    let clip2 = ClipState::new(ClipId(2), track_id, "InsertedClip", Beat(20.0), Beat(8.0));
    state.find_track_mut(track_id).unwrap().clips.push(clip2);

    let intent = StudioIntent::MoveClip {
        track_id,
        clip_id: ClipId(2),
        new_start: Beat(4.0),
        target_track_id: None,
    };

    let delta = reduce_intent(&mut state, intent).expect("MoveClip must succeed");
    assert!(
        delta
            .description
            .as_deref()
            .is_some_and(|d| d.contains("Moved clip"))
    );

    let track = state.find_track(track_id).unwrap();
    assert_eq!(track.clips.len(), 3, "Expected 3 non-overlapping clips");

    let left = track.clips.iter().find(|c| c.id == ClipId(1)).unwrap();
    assert_eq!(left.start.0, 0.0);
    assert_eq!(left.duration.0, 4.0);

    let middle = track.clips.iter().find(|c| c.id == ClipId(2)).unwrap();
    assert_eq!(middle.start.0, 4.0);
    assert_eq!(middle.duration.0, 8.0);

    let right = track
        .clips
        .iter()
        .find(|c| c.id != ClipId(1) && c.id != ClipId(2))
        .unwrap();
    assert_eq!(right.start.0, 12.0);
    assert_eq!(right.duration.0, 4.0);
    assert_eq!(right.slip_offset.0, 12.0);
}
