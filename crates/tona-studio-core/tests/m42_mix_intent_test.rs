//! Integration tests for M4.2 `StudioIntent` mixer handling in `tona_studio_core`.
//!
//! Tests:
//! - `StudioIntent::SetTrackVolumeDb`
//! - `StudioIntent::SetTrackPan`
//! - `StudioIntent::ToggleTrackMute`
//! - `StudioIntent::ToggleTrackSolo`
//! - `StudioIntent::SetTrackSendLevel`
//!
//! Verifies:
//! - State deltas emitted properly with `affected_domain` == `Some(DomainKind::Mixer)`
//! - `TrackState` updated properly (volume, pan, muted, soloed, sends)
//! - Solo is tracked in live state without modifying `code_text`.

extern crate alloc;

use tona_studio_core::{StudioCore, StudioState, TrackState, intents::DomainKind};
use tona_studio_protocol::{
    ids::{Db, Pan, TrackId},
    intent::StudioIntent,
};

fn setup_studio_with_script(script: &str) -> (StudioCore, TrackId) {
    let mut state = StudioState::new();
    state.code_text = script.to_string();

    let track_id = TrackId(10);
    let track = TrackState::new(track_id, "kick", "drum");
    state.tracks.push(track);

    (StudioCore::with_state(state), track_id)
}

#[test]
fn test_set_track_volume_emits_delta_and_updates_track_state() {
    let (mut core, track_id) = setup_studio_with_script(
        r#"bpm: 120
kick = Drum(#kick)
"#,
    );

    let delta = core
        .apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id,
            volume: Db(-6.0),
        })
        .expect("SetTrackVolumeDb succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Mixer));
    assert!(
        delta
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("volume to -6")
    );

    let track = core.state().find_track(track_id).expect("Track exists");
    assert_eq!(track.volume, Db(-6.0));
}

#[test]
fn test_set_track_pan_emits_delta_and_updates_track_state() {
    let (mut core, track_id) = setup_studio_with_script(
        r#"bpm: 120
kick = Drum(#kick)
"#,
    );

    let delta = core
        .apply_intent(StudioIntent::SetTrackPan {
            track_id,
            pan: Pan(0.3),
        })
        .expect("SetTrackPan succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Mixer));
    assert!(
        delta
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("pan to 0.3")
    );

    let track = core.state().find_track(track_id).expect("Track exists");
    assert_eq!(track.pan, Pan(0.3));
}

#[test]
fn test_toggle_track_mute_emits_delta_and_updates_track_state() {
    let (mut core, track_id) = setup_studio_with_script(
        r#"bpm: 120
kick = Drum(#kick)
"#,
    );

    // Initially unmuted
    assert!(!core.state().find_track(track_id).unwrap().muted);

    // 1. Toggle mute ON
    let delta = core
        .apply_intent(StudioIntent::ToggleTrackMute { track_id })
        .expect("ToggleTrackMute succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Mixer));
    assert!(
        delta
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("muted: true")
    );
    assert!(core.state().find_track(track_id).unwrap().muted);

    // 2. Toggle mute OFF
    let delta_off = core
        .apply_intent(StudioIntent::ToggleTrackMute { track_id })
        .expect("ToggleTrackMute off succeeds");

    assert_eq!(delta_off.affected_domain, Some(DomainKind::Mixer));
    assert!(
        delta_off
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("muted: false")
    );
    assert!(!core.state().find_track(track_id).unwrap().muted);
}

#[test]
fn test_toggle_track_solo_updates_live_state_without_modifying_source_text() {
    let initial_code = r#"bpm: 120
kick = Drum(#kick)

mix {
    kick  0.0db
}
"#;
    let (mut core, track_id) = setup_studio_with_script(initial_code);

    // Initially un-soloed
    assert!(!core.state().find_track(track_id).unwrap().soloed);

    // 1. Toggle solo ON
    let delta = core
        .apply_intent(StudioIntent::ToggleTrackSolo { track_id })
        .expect("ToggleTrackSolo succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Mixer));
    assert!(
        delta
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("soloed: true")
    );

    let track = core.state().find_track(track_id).expect("Track exists");
    assert!(track.soloed, "TrackState must have soloed == true");

    assert_eq!(
        core.state().code_text,
        initial_code,
        "ToggleTrackSolo is live monitoring state and must not modify source code_text"
    );

    // 2. Toggle solo OFF
    let delta_off = core
        .apply_intent(StudioIntent::ToggleTrackSolo { track_id })
        .expect("ToggleTrackSolo off succeeds");

    assert_eq!(delta_off.affected_domain, Some(DomainKind::Mixer));
    assert!(
        delta_off
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("soloed: false")
    );
    assert!(!core.state().find_track(track_id).unwrap().soloed);

    assert_eq!(
        core.state().code_text,
        initial_code,
        "Source code_text must remain unchanged when solo is toggled off"
    );
}

#[test]
fn test_set_track_send_level_emits_delta_and_updates_track_state() {
    let (mut core, track_id) = setup_studio_with_script(
        r#"bpm: 120
kick = Drum(#kick)
"#,
    );

    let delta = core
        .apply_intent(StudioIntent::SetTrackSendLevel {
            track_id,
            send_index: 0,
            level_db: Db(-12.0),
        })
        .expect("SetTrackSendLevel succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Mixer));
    let desc = delta
        .description
        .as_deref()
        .expect("StateDelta must carry description");
    assert!(desc.contains("send 0 level"));
    assert!(desc.contains("-12"));

    let track = core.state().find_track(track_id).expect("Track exists");
    assert_eq!(track.sends.first().copied(), Some(Db(-12.0)));
}
