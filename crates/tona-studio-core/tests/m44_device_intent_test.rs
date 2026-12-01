//! Integration tests for M4.4 `StudioIntent` device chain mutations in `tona_studio_core`.
//!
//! Tests:
//! - `StudioIntent::InsertDevice`
//! - `StudioIntent::RemoveDevice`
//! - `StudioIntent::ReorderDevice`
//! - `StudioIntent::ToggleDeviceBypass`
//!
//! Verifies:
//! - State deltas emitted properly with `affected_domain` == `Some(DomainKind::Devices)`
//! - Device lifecycle mutations reflect accurately in `TrackState`
//! - Zero orphan state and correct ordering

extern crate alloc;

use tona_studio_core::{StudioCore, StudioState, TrackState, intents::DomainKind};
use tona_studio_protocol::{
    ids::{DeviceId, TrackId},
    intent::StudioIntent,
};

fn setup_studio_with_track(track_name: &str) -> (StudioCore, TrackId) {
    let mut state = StudioState::new();
    let track_id = TrackId(1);
    let track = TrackState::new(track_id, track_name, "synth");
    state.tracks.push(track);
    (StudioCore::with_state(state), track_id)
}

#[test]
fn test_insert_device_intent_adds_device_and_emits_delta() {
    let (mut core, track_id) = setup_studio_with_track("lead");
    let device_id = DeviceId(101);

    let delta = core
        .apply_intent(StudioIntent::InsertDevice {
            track_id,
            device_id: Some(device_id),
            device_type: "LPF".to_string(),
            slot_index: 0,
        })
        .expect("InsertDevice succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Devices));
    assert!(
        delta
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("Inserted device 101 'LPF' at slot 0")
    );

    let track = core.state().find_track(track_id).expect("Track exists");
    assert_eq!(track.devices.len(), 1);
    assert_eq!(track.devices[0].id, device_id);
    assert_eq!(track.devices[0].device_type, "LPF");
    assert_eq!(track.devices[0].slot_index, 0);
}

#[test]
fn test_toggle_device_bypass_intent_flips_bypassed_state() {
    let (mut core, track_id) = setup_studio_with_track("lead");
    let device_id = DeviceId(202);

    core.apply_intent(StudioIntent::InsertDevice {
        track_id,
        device_id: Some(device_id),
        device_type: "Delay".to_string(),
        slot_index: 0,
    })
    .expect("Insert device succeeds");

    let initial_track = core.state().find_track(track_id).expect("Track exists");
    assert!(!initial_track.devices[0].bypassed);

    // Toggle bypass ON
    let delta = core
        .apply_intent(StudioIntent::ToggleDeviceBypass {
            track_id,
            device_id,
        })
        .expect("ToggleDeviceBypass succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Devices));
    assert!(
        delta
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("bypassed: true")
    );

    let track = core.state().find_track(track_id).expect("Track exists");
    assert!(track.devices[0].bypassed);

    // Toggle bypass OFF
    let delta_off = core
        .apply_intent(StudioIntent::ToggleDeviceBypass {
            track_id,
            device_id,
        })
        .expect("ToggleDeviceBypass off succeeds");

    assert!(
        delta_off
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("bypassed: false")
    );

    let track_unbypassed = core.state().find_track(track_id).expect("Track exists");
    assert!(!track_unbypassed.devices[0].bypassed);
}

#[test]
fn test_reorder_device_intent_updates_slot_index_and_sorts() {
    let (mut core, track_id) = setup_studio_with_track("lead");
    let dev1 = DeviceId(1);
    let dev2 = DeviceId(2);
    let dev3 = DeviceId(3);

    core.apply_intent(StudioIntent::InsertDevice {
        track_id,
        device_id: Some(dev1),
        device_type: "LPF".to_string(),
        slot_index: 0,
    })
    .expect("Insert dev1");

    core.apply_intent(StudioIntent::InsertDevice {
        track_id,
        device_id: Some(dev2),
        device_type: "Delay".to_string(),
        slot_index: 1,
    })
    .expect("Insert dev2");

    core.apply_intent(StudioIntent::InsertDevice {
        track_id,
        device_id: Some(dev3),
        device_type: "Reverb".to_string(),
        slot_index: 2,
    })
    .expect("Insert dev3");

    // Move dev2 to slot 3 (after Reverb)
    let delta = core
        .apply_intent(StudioIntent::ReorderDevice {
            track_id,
            device_id: dev2,
            new_slot_index: 3,
        })
        .expect("ReorderDevice succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Devices));

    let track = core.state().find_track(track_id).expect("Track exists");
    assert_eq!(track.devices.len(), 3);
    assert_eq!(track.devices[0].id, dev1);
    assert_eq!(track.devices[1].id, dev3);
    assert_eq!(track.devices[2].id, dev2);
}

#[test]
fn test_remove_device_intent_removes_device_cleanly() {
    let (mut core, track_id) = setup_studio_with_track("lead");
    let dev1 = DeviceId(1);
    let dev2 = DeviceId(2);

    core.apply_intent(StudioIntent::InsertDevice {
        track_id,
        device_id: Some(dev1),
        device_type: "LPF".to_string(),
        slot_index: 0,
    })
    .expect("Insert dev1");

    core.apply_intent(StudioIntent::InsertDevice {
        track_id,
        device_id: Some(dev2),
        device_type: "Delay".to_string(),
        slot_index: 1,
    })
    .expect("Insert dev2");

    let delta = core
        .apply_intent(StudioIntent::RemoveDevice {
            track_id,
            device_id: dev1,
        })
        .expect("RemoveDevice succeeds");

    assert_eq!(delta.affected_domain, Some(DomainKind::Devices));
    assert!(
        delta
            .description
            .as_deref()
            .expect("StateDelta must carry description")
            .contains("Removed device 1 'LPF'")
    );

    let track = core.state().find_track(track_id).expect("Track exists");
    assert_eq!(track.devices.len(), 1);
    assert_eq!(track.devices[0].id, dev2);
}
