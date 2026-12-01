extern crate alloc;

use tona_studio_core::{ClipState, StudioCore, StudioState, TrackState};
use tona_studio_protocol::{
    ids::{Beat, ClipId, TrackId},
    intent::StudioIntent,
};

fn setup_test_studio() -> (StudioCore, TrackId) {
    let mut state = StudioState::new();
    let track_id = TrackId(10);
    let mut track = TrackState::new(track_id, "Init Track", "instrument");
    let clip_id = ClipId(20);
    let clip = ClipState::new(clip_id, track_id, "Test Clip", Beat(0.0), Beat(4.0));
    track.clips.push(clip);
    state.tracks.push(track);
    let core = StudioCore::with_state(state);
    (core, track_id)
}

#[test]
fn test_add_track_types() {
    let (mut core, _) = setup_test_studio();

    let track_types = [
        ("Lead Synth", "Instrument"),
        ("Acoustic Drums", "Drum Kit"),
        ("Vocal Hook", "Audio"),
        ("Drum Bus", "Bus / Group"),
        ("Reverb Return", "Return"),
        ("Stage Visuals", "Visual"),
    ];

    for (name, track_type) in track_types {
        let res = core.apply_intent(StudioIntent::AddTrack {
            name: name.into(),
            track_type: track_type.into(),
        });
        assert!(res.is_ok(), "Failed to add track: {name} ({track_type})");

        let state = core.state();
        let added = state
            .tracks
            .iter()
            .find(|t| t.name == name && t.track_type == track_type)
            .expect("Track should be present in state");
        assert_eq!(added.name, name);
        assert_eq!(added.track_type, track_type);
    }
}

#[test]
fn test_rename_track() {
    let (mut core, track_id) = setup_test_studio();

    let res = core.apply_intent(StudioIntent::RenameTrack {
        track_id,
        name: "Renamed Lead".into(),
    });
    assert!(res.is_ok());
    assert_eq!(
        core.state().find_track(track_id).unwrap().name,
        "Renamed Lead"
    );

    // Reject nonexistent track
    let reject_res = core.apply_intent(StudioIntent::RenameTrack {
        track_id: TrackId(9999),
        name: "Ghost".into(),
    });
    assert!(reject_res.is_err());
}

#[test]
fn test_duplicate_track() {
    let (mut core, source_track_id) = setup_test_studio();

    // Add a second clip to source track
    {
        let state = core.state_mut();
        let track = state.find_track_mut(source_track_id).unwrap();
        let second_clip = ClipState::new(
            ClipId(21),
            source_track_id,
            "Second Clip",
            Beat(4.0),
            Beat(4.0),
        );
        track.clips.push(second_clip);
    }

    let source_clip_count = core
        .state()
        .find_track(source_track_id)
        .unwrap()
        .clips
        .len();
    assert_eq!(source_clip_count, 2);

    let res = core.apply_intent(StudioIntent::DuplicateTrack {
        track_id: source_track_id,
    });
    assert!(res.is_ok(), "DuplicateTrack intent should succeed");

    let state = core.state();
    let dup_track = state
        .tracks
        .iter()
        .find(|t| t.name == "Init Track Copy")
        .expect("Duplicated track with name 'Init Track Copy' must exist");

    assert_ne!(dup_track.id, source_track_id);
    assert_eq!(dup_track.clips.len(), 2);

    // Verify clips have fresh IDs and point to the new track ID
    for (i, clip) in dup_track.clips.iter().enumerate() {
        assert_eq!(clip.track_id, dup_track.id);
        assert_ne!(clip.id, ClipId(20));
        assert_ne!(clip.id, ClipId(21));
        if i == 0 {
            assert_eq!(clip.name, "Test Clip");
            assert_eq!(clip.start, Beat(0.0));
        } else {
            assert_eq!(clip.name, "Second Clip");
            assert_eq!(clip.start, Beat(4.0));
        }
        assert_eq!(clip.duration, Beat(4.0));
    }

    // Reject nonexistent track
    let reject_res = core.apply_intent(StudioIntent::DuplicateTrack {
        track_id: TrackId(9999),
    });
    assert!(reject_res.is_err());
}

#[test]
fn test_set_track_color() {
    let (mut core, track_id) = setup_test_studio();

    let res = core.apply_intent(StudioIntent::SetTrackColor {
        track_id,
        color_hex: "#e11d48".into(),
    });
    assert!(res.is_ok());
    assert_eq!(
        core.state().find_track(track_id).unwrap().color_hex,
        "#e11d48"
    );

    // Reject nonexistent track
    let reject_res = core.apply_intent(StudioIntent::SetTrackColor {
        track_id: TrackId(9999),
        color_hex: "#000000".into(),
    });
    assert!(reject_res.is_err());
}

#[test]
fn test_reorder_track() {
    let (mut core, _) = setup_test_studio();

    // Initial state has Master track (TrackId(1)) and Init Track (TrackId(10))
    assert_eq!(core.state().tracks.len(), 2);
    let track1 = core.state().tracks[0].id;
    let track2 = core.state().tracks[1].id;

    // Move track2 to index 0
    let res = core.apply_intent(StudioIntent::ReorderTrack {
        track_id: track2,
        new_index: 0,
    });
    assert!(res.is_ok());
    assert_eq!(core.state().tracks[0].id, track2);
    assert_eq!(core.state().tracks[1].id, track1);

    // Out of bounds new_index should reject
    let oob_res = core.apply_intent(StudioIntent::ReorderTrack {
        track_id: track2,
        new_index: 10,
    });
    assert!(oob_res.is_err());

    // Nonexistent track should reject
    let ghost_res = core.apply_intent(StudioIntent::ReorderTrack {
        track_id: TrackId(9999),
        new_index: 0,
    });
    assert!(ghost_res.is_err());
}

#[test]
fn test_delete_track_and_bounds() {
    let (mut core, track_id) = setup_test_studio();

    // 2 tracks in state: Master (1) and Init Track (10)
    assert_eq!(core.state().tracks.len(), 2);

    let res = core.apply_intent(StudioIntent::DeleteTrack { track_id });
    assert!(res.is_ok());
    assert_eq!(core.state().tracks.len(), 1);
    assert!(core.state().find_track(track_id).is_none());

    // Cannot delete the only remaining track
    let last_track_id = core.state().tracks[0].id;
    let fail_delete = core.apply_intent(StudioIntent::DeleteTrack {
        track_id: last_track_id,
    });
    assert!(fail_delete.is_err());
    let err = fail_delete.unwrap_err();
    assert!(
        err.reason
            .contains("Cannot delete the only remaining track"),
        "Expected boundary rejection message, got: {}",
        err.reason
    );

    // Nonexistent track should reject
    let ghost_res = core.apply_intent(StudioIntent::DeleteTrack {
        track_id: TrackId(9999),
    });
    assert!(ghost_res.is_err());
}

#[test]
fn test_five_undoable_steps_track_lifecycle() {
    let mut core = StudioCore::new();
    assert_eq!(core.state().tracks.len(), 1);
    assert_eq!(core.state().tracks[0].name, "Master");

    // Step 1: Add Track "Saw" of type "Instrument"
    let res1 = core.apply_intent(StudioIntent::AddTrack {
        name: "Saw".into(),
        track_type: "Instrument".into(),
    });
    assert!(res1.is_ok(), "Step 1: AddTrack failed");
    assert_eq!(core.state().tracks.len(), 2);
    let saw_id = core.state().tracks[1].id;
    assert_eq!(core.state().tracks[1].name, "Saw");
    let default_color = core.state().tracks[1].color_hex.clone();

    // Step 2: Rename "Saw" -> "arp"
    let res2 = core.apply_intent(StudioIntent::RenameTrack {
        track_id: saw_id,
        name: "arp".into(),
    });
    assert!(res2.is_ok(), "Step 2: RenameTrack failed");
    assert_eq!(core.state().find_track(saw_id).unwrap().name, "arp");

    // Step 3: Change Color -> "#06b6d4" (#cyan)
    let res3 = core.apply_intent(StudioIntent::SetTrackColor {
        track_id: saw_id,
        color_hex: "#06b6d4".into(),
    });
    assert!(res3.is_ok(), "Step 3: SetTrackColor failed");
    assert_eq!(
        core.state().find_track(saw_id).unwrap().color_hex,
        "#06b6d4"
    );

    // Step 4: Reorder track to the top (index 0)
    let res4 = core.apply_intent(StudioIntent::ReorderTrack {
        track_id: saw_id,
        new_index: 0,
    });
    assert!(res4.is_ok(), "Step 4: ReorderTrack failed");
    assert_eq!(core.state().tracks[0].id, saw_id);
    assert_eq!(core.state().tracks[0].name, "arp");

    // Step 5: Delete "arp" track
    let res5 = core.apply_intent(StudioIntent::DeleteTrack { track_id: saw_id });
    assert!(res5.is_ok(), "Step 5: DeleteTrack failed");
    assert_eq!(core.state().tracks.len(), 1);
    assert!(core.state().find_track(saw_id).is_none());

    // --- 5 Undoable Steps Verification ---
    // Undo Step 5 (Delete): restores "arp" track at index 0
    assert!(core.can_undo());
    assert!(core.undo().is_some());
    assert_eq!(core.state().tracks.len(), 2);
    assert_eq!(core.state().tracks[0].id, saw_id);
    assert_eq!(core.state().tracks[0].name, "arp");

    // Undo Step 4 (Reorder): moves "arp" back to index 1 (Master back at index 0)
    assert!(core.undo().is_some());
    assert_eq!(core.state().tracks[1].id, saw_id);
    assert_eq!(core.state().tracks[0].name, "Master");

    // Undo Step 3 (Color): reverts color back to default
    assert!(core.undo().is_some());
    assert_eq!(
        core.state().find_track(saw_id).unwrap().color_hex,
        default_color
    );

    // Undo Step 2 (Rename): reverts name back to "Saw"
    assert!(core.undo().is_some());
    assert_eq!(core.state().find_track(saw_id).unwrap().name, "Saw");

    // Undo Step 1 (Add): removes "Saw" track completely
    assert!(core.undo().is_some());
    assert_eq!(core.state().tracks.len(), 1);
    assert!(core.state().find_track(saw_id).is_none());
    assert!(!core.can_undo());

    // --- 5 Redo Steps Verification ---
    // Redo Step 1: Re-adds "Saw"
    assert!(core.can_redo());
    assert!(core.redo().is_some());
    assert_eq!(core.state().tracks.len(), 2);
    assert_eq!(core.state().tracks[1].name, "Saw");

    // Redo Step 2: Renames to "arp"
    assert!(core.redo().is_some());
    assert_eq!(core.state().find_track(saw_id).unwrap().name, "arp");

    // Redo Step 3: Recolors to "#06b6d4"
    assert!(core.redo().is_some());
    assert_eq!(
        core.state().find_track(saw_id).unwrap().color_hex,
        "#06b6d4"
    );

    // Redo Step 4: Reorders to index 0
    assert!(core.redo().is_some());
    assert_eq!(core.state().tracks[0].id, saw_id);

    // Redo Step 5: Deletes "arp"
    assert!(core.redo().is_some());
    assert_eq!(core.state().tracks.len(), 1);
    assert!(core.state().find_track(saw_id).is_none());
    assert!(!core.can_redo());
}
