extern crate alloc;

use alloc::{vec, vec::Vec};

use tona_studio_core::{
    StudioCore,
    state::{ClipState, NoteState, StudioState, TrackState},
};
use tona_studio_protocol::{
    ids::{Beat, ClipId, Db, NoteId, TrackId},
    intent::StudioIntent,
};

fn setup_studio() -> (StudioCore, TrackId) {
    let mut state = StudioState::new();
    let track_id = TrackId(10);
    let track = TrackState::new(track_id, "Audio Track 1", "audio");
    state.tracks.push(track);
    (StudioCore::with_state(state), track_id)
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
    for i in 0..clips.len() {
        let a = &clips[i];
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

/// Gate R & Core M3.5 Workflow:
/// 1. Select 2 clips (clip A: 0..4, clip B: 4..8)
/// 2. Duplicate them immediately after selection (Cmd/Ctrl+D) -> dup A: 8..12, dup B: 12..16
/// 3. Split the second copy (dup B: 12..16) at beat 14 with Cmd/Ctrl+E -> left: 12..14, right: 14..16
/// 4. Delete the right half (14..16) with Delete key -> left: 12..14 remains
/// 5. State updates cleanly, revision advances, no overlaps.
#[test]
fn test_m35_core_clip_editing_workflow() {
    let (mut core, track_id) = setup_studio();

    let clip_a = ClipId(101);
    let clip_b = ClipId(102);

    add_clip_with_notes(
        &mut core,
        track_id,
        clip_a,
        "Clip A",
        0.0,
        4.0,
        vec![(60, 0.0, 1.0), (62, 2.0, 1.0)],
    );

    add_clip_with_notes(
        &mut core,
        track_id,
        clip_b,
        "Clip B",
        4.0,
        4.0,
        vec![(64, 0.0, 1.0), (65, 2.0, 1.0)],
    );

    let rev_initial = core.state().revision;

    // Step 1: Duplicate clip A placed at beat 8.0 (immediately after selection 0..8)
    let dup_a_res = core.apply_intent(StudioIntent::DuplicateClip {
        track_id,
        clip_id: clip_a,
        target_start: Some(Beat(8.0)),
    });
    assert!(dup_a_res.is_ok(), "Duplicate Clip A failed: {dup_a_res:?}");
    let rev_after_dup_a = core.state().revision;
    assert!(rev_after_dup_a > rev_initial);

    // Step 2: Duplicate clip B placed at beat 12.0
    let dup_b_res = core.apply_intent(StudioIntent::DuplicateClip {
        track_id,
        clip_id: clip_b,
        target_start: Some(Beat(12.0)),
    });
    assert!(dup_b_res.is_ok(), "Duplicate Clip B failed: {dup_b_res:?}");
    let rev_after_dup_b = core.state().revision;
    assert!(rev_after_dup_b > rev_after_dup_a);

    // Verify track has 4 clips and identify dup B's clip id
    let dup_b_id = {
        let track = core.state().find_track(track_id).expect("track must exist");
        assert_eq!(track.clips.len(), 4);
        let dup_b = track
            .clips
            .iter()
            .find(|c| (c.start.0 - 12.0).abs() < 1e-9)
            .expect("dup B clip at beat 12.0 must exist");
        assert_eq!(dup_b.duration, Beat(4.0));
        assert_eq!(dup_b.notes.len(), 2);
        dup_b.id
    };

    // Step 3: Split the second copy (dup_b) at beat 14.0 (Cmd/Ctrl+E)
    let split_res = core.apply_intent(StudioIntent::SplitClip {
        track_id,
        clip_id: dup_b_id,
        split_at: Beat(14.0),
    });
    assert!(split_res.is_ok(), "Split dup B failed: {split_res:?}");
    let rev_after_split = core.state().revision;
    assert!(rev_after_split > rev_after_dup_b);

    // Identify the newly created right half clip
    let right_half_id = {
        let track = core.state().find_track(track_id).expect("track must exist");
        assert_eq!(track.clips.len(), 5, "Splitting must produce a 5th clip");

        let left_half = track
            .clips
            .iter()
            .find(|c| c.id == dup_b_id)
            .expect("left half keeps original id");
        assert_eq!(left_half.start, Beat(12.0));
        assert_eq!(left_half.duration, Beat(2.0));
        assert_eq!(left_half.notes.len(), 1, "note at beat 0..1 in left half");

        let right_half = track
            .clips
            .iter()
            .find(|c| (c.start.0 - 14.0).abs() < 1e-9)
            .expect("right half must start at beat 14.0");
        assert_eq!(right_half.duration, Beat(2.0));
        assert_eq!(right_half.notes.len(), 1, "note at beat 2..3 in right half");
        right_half.id
    };

    // Step 4: Delete the right half with Delete key (StudioIntent::DeleteClips)
    let del_res = core.apply_intent(StudioIntent::DeleteClips {
        track_id,
        clip_ids: vec![right_half_id],
    });
    assert!(del_res.is_ok(), "Delete right half failed: {del_res:?}");
    let rev_after_del = core.state().revision;
    assert!(rev_after_del > rev_after_split);

    // Step 5: Verify clean final state
    let track = core.state().find_track(track_id).expect("track must exist");
    assert_eq!(track.clips.len(), 4, "Right half was deleted");
    assert!(
        track.clips.iter().all(|c| c.id != right_half_id),
        "Right half must be completely removed"
    );
    assert_no_overlaps(&core, track_id);
}

/// Test M3.4 integration: duplicating a clip onto an existing clip resolves overlaps cleanly
#[test]
fn test_m35_duplicate_with_m34_overlap_resolution() {
    let (mut core, track_id) = setup_studio();

    let clip_orig = ClipId(100);
    add_clip_with_notes(
        &mut core,
        track_id,
        clip_orig,
        "Existing Clip",
        4.0,
        4.0, // 4..8
        vec![(60, 0.0, 1.0)],
    );

    let clip_source = ClipId(101);
    add_clip_with_notes(
        &mut core,
        track_id,
        clip_source,
        "Source Clip",
        0.0,
        2.0, // 0..2
        vec![(70, 0.0, 1.0)],
    );

    // Duplicate clip_source to target_start: 5.0 (inside existing 4..8 clip)
    let dup_res = core.apply_intent(StudioIntent::DuplicateClip {
        track_id,
        clip_id: clip_source,
        target_start: Some(Beat(5.0)),
    });
    assert!(dup_res.is_ok());

    // Duplicated clip occupies 5.0..7.0. Existing clip 4.0..8.0 should be split into 4..5 and 7..8!
    assert_no_overlaps(&core, track_id);
    let track = core.state().find_track(track_id).expect("track must exist");
    assert_eq!(track.clips.len(), 4); // source + dup + left segment + right segment
}

/// Test `PasteClips` intent with multiple clips onto target track
#[test]
fn test_m35_paste_clips_intent() {
    let (mut core, track_id) = setup_studio();
    let track_id_2 = TrackId(20);
    let track_2 = TrackState::new(track_id_2, "Target Track", "audio");
    core.state_mut().tracks.push(track_2);

    let clip_1 = ClipId(301);
    let clip_2 = ClipId(302);
    add_clip_with_notes(&mut core, track_id, clip_1, "Source 1", 2.0, 2.0, vec![]);
    add_clip_with_notes(&mut core, track_id, clip_2, "Source 2", 6.0, 2.0, vec![]);

    let paste_res = core.apply_intent(StudioIntent::PasteClips {
        target_track_id: track_id_2,
        paste_at: Beat(10.0),
        clip_ids: vec![clip_1, clip_2],
    });
    assert!(paste_res.is_ok());

    let track2 = core
        .state()
        .find_track(track_id_2)
        .expect("track 2 must exist");
    assert_eq!(track2.clips.len(), 2);
    assert_eq!(track2.clips[0].start, Beat(10.0));
    assert_eq!(track2.clips[1].start, Beat(14.0)); // 10.0 + (6.0 - 2.0) = 14.0
    assert_no_overlaps(&core, track_id_2);
}

/// Test `ToggleClipMute` intent
#[test]
fn test_m35_toggle_clip_mute_intent() {
    let (mut core, track_id) = setup_studio();
    let clip_id = ClipId(401);
    add_clip_with_notes(&mut core, track_id, clip_id, "Mute Test", 0.0, 4.0, vec![]);

    let initial_muted = core
        .state()
        .find_clip(track_id, clip_id)
        .expect("clip exists")
        .muted;
    assert!(!initial_muted);

    let res1 = core.apply_intent(StudioIntent::ToggleClipMute { track_id, clip_id });
    assert!(res1.is_ok());
    assert!(
        core.state()
            .find_clip(track_id, clip_id)
            .expect("clip exists")
            .muted
    );

    let res2 = core.apply_intent(StudioIntent::ToggleClipMute { track_id, clip_id });
    assert!(res2.is_ok());
    assert!(
        !core
            .state()
            .find_clip(track_id, clip_id)
            .expect("clip exists")
            .muted
    );
}

/// Test invalid inputs return appropriate Reject errors
#[test]
fn test_m35_clip_editing_rejects() {
    let (mut core, track_id) = setup_studio();
    let clip_id = ClipId(501);
    add_clip_with_notes(
        &mut core,
        track_id,
        clip_id,
        "Reject Test",
        2.0,
        4.0,
        vec![],
    );

    // Split at start boundary is invalid
    let bad_split = core.apply_intent(StudioIntent::SplitClip {
        track_id,
        clip_id,
        split_at: Beat(2.0),
    });
    assert!(bad_split.is_err());
    assert_eq!(bad_split.unwrap_err().code, 400);

    // Split at end boundary is invalid
    let bad_split_end = core.apply_intent(StudioIntent::SplitClip {
        track_id,
        clip_id,
        split_at: Beat(6.0),
    });
    assert!(bad_split_end.is_err());
    assert_eq!(bad_split_end.unwrap_err().code, 400);

    // Duplicate non-existent clip
    let bad_dup = core.apply_intent(StudioIntent::DuplicateClip {
        track_id,
        clip_id: ClipId(9999),
        target_start: None,
    });
    assert!(bad_dup.is_err());
    assert_eq!(bad_dup.unwrap_err().code, 404);

    // Delete non-existent clip
    let bad_del = core.apply_intent(StudioIntent::DeleteClips {
        track_id,
        clip_ids: vec![ClipId(9999)],
    });
    assert!(bad_del.is_err());
    assert_eq!(bad_del.unwrap_err().code, 404);
}

/// Test serde JSON round-trip for all clip editing verbs
#[test]
fn test_m35_intent_serde_roundtrip() {
    let intents = vec![
        StudioIntent::SplitClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            split_at: Beat(4.5),
        },
        StudioIntent::DuplicateClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            target_start: Some(Beat(8.0)),
        },
        StudioIntent::PasteClips {
            target_track_id: TrackId(2),
            paste_at: Beat(16.0),
            clip_ids: vec![ClipId(2), ClipId(3)],
        },
        StudioIntent::DeleteClips {
            track_id: TrackId(1),
            clip_ids: vec![ClipId(2)],
        },
        StudioIntent::ToggleClipMute {
            track_id: TrackId(1),
            clip_id: ClipId(2),
        },
        StudioIntent::SetClipGainDb {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            gain: Db(-3.0),
        },
        StudioIntent::SetClipFade {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            fade_in: Beat(0.5),
            fade_out: Beat(1.0),
        },
        StudioIntent::RenameClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            name: "New Name".into(),
        },
        StudioIntent::SetClipColor {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            color_hex: "#abcdef".into(),
        },
        StudioIntent::MoveClip {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            new_start: Beat(10.0),
            target_track_id: Some(TrackId(3)),
        },
        StudioIntent::TrimClipStart {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            new_start: Beat(2.0),
        },
        StudioIntent::TrimClipEnd {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            new_end: Beat(6.0),
        },
        StudioIntent::SlipClipContent {
            track_id: TrackId(1),
            clip_id: ClipId(2),
            offset: Beat(1.5),
        },
    ];

    for intent in intents {
        let json = serde_json::to_string(&intent).expect("must serialize");
        let deserialized: StudioIntent = serde_json::from_str(&json).expect("must deserialize");
        assert_eq!(intent, deserialized);
    }
}
