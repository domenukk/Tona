use super::*;

#[test]
fn test_touch_target_and_slidie_serialization() {
    let slidie = RemoteSliderSlidieState {
        peer_id: String::from("peer_alice"),
        display_name: String::from("Alice"),
        color_hex: String::from("#38BDF8"),
        target: TouchTarget::DeviceKnob {
            track_id: String::from("track_sub"),
            device_id: String::from("filter"),
            param_name: String::from("cutoff"),
        },
        param_name: String::from("cutoff"),
        value: 840.0,
        unit: String::from("hz"),
    };

    let json = serde_json::to_string(&slidie).expect("Serialize slidie");
    let parsed: RemoteSliderSlidieState = serde_json::from_str(&json).expect("Deserialize");
    assert_eq!(parsed.peer_id, "peer_alice");
    assert_eq!(parsed.value, 840.0);
    assert_eq!(parsed.formatted_value(), "840.0hz");
}

#[test]
fn test_collab_ephemeral_slidie_stream_and_single_wal_commit_on_release() {
    use crate::collab::{
        CollabServerEvent, CollabSessionManager, SessionStorageBackend, SurgicalSpanEditOp,
    };

    let temp_dir =
        std::env::temp_dir().join(alloc::format!("tona_test_slidie_{}", std::process::id()));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("remove stale slidie temp_dir");
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("Init storage");
    let manager = CollabSessionManager::new(storage);

    let initial_code = "bpm: 128\nlet bass = Synth { cutoff: 200.hz }\nbass > out;\n";
    let view = manager
        .create_or_get_session(
            Some("slidie000001"),
            Some("Slidie Test"),
            Some(initial_code),
        )
        .expect("Create session");
    assert_eq!(view.revision, 1);

    let (_sub_view, rx_peer_b) = manager
        .subscribe_session("slidie000001")
        .expect("Subscribe Peer B");

    // Stream 60 ephemeral TouchMove frames from 200.0 Hz -> 2000.0 Hz
    for frame in 1..=60 {
        let val = 200.0 + (frame as f64) * 30.0;
        let touch_state = manager
            .apply_touch_move_ephemeral(
                "slidie000001",
                "peer_alice",
                TouchTarget::DeviceKnob {
                    track_id: String::from("bass"),
                    device_id: String::from("bass"),
                    param_name: String::from("cutoff"),
                },
                "cutoff",
                val,
                "hz",
            )
            .expect("Ephemeral touch move");
        assert!(touch_state.is_dragging);
        assert!((touch_state.current_value - val).abs() < 1e-6);
    }

    // Peer B must have received all 60 ephemeral halo updates
    let mut received_halos = 0usize;
    let mut last_val = 0.0;
    while let Ok(ev) = rx_peer_b.try_recv() {
        if let CollabServerEvent::SliderSlidieUpdated { value, .. } = ev {
            received_halos += 1;
            last_val = value;
        }
    }
    assert_eq!(received_halos, 60);
    assert!((last_val - 2000.0).abs() < 1e-6);

    // Before TouchEnd release, WAL must still have only the 1 initial creation entry (zero WAL spam during drag)
    let wal_before = manager
        .storage()
        .read_wal_entries("slidie000001")
        .expect("Load WAL before release");
    assert_eq!(
        wal_before.len(),
        1,
        "60 Hz ephemeral touch moves must not append WAL entries"
    );

    // Commit TouchRelease -> writes exactly 1 new WAL entry (total 2)
    let span_start = initial_code.find("200.hz").expect("200.hz offset");
    let span_end = span_start + "200.hz".len();
    let release_ev = manager
        .commit_touch_release(
            "slidie000001",
            SurgicalSpanEditOp {
                peer_id: String::from("peer_alice"),
                base_revision: 1,
                start_byte: span_start,
                end_byte: span_end,
                replacement_text: String::from("2000.hz"),
                description: String::from("Release cutoff knob at 2000.hz"),
            },
        )
        .expect("Commit touch release");

    if let CollabServerEvent::EditApplied {
        revision, source, ..
    } = release_ev
    {
        assert_eq!(revision, 2);
        assert!(source.contains("cutoff: 2000.hz"));
    } else {
        panic!("Expected EditApplied event on touch release");
    }

    let wal_after = manager
        .storage()
        .read_wal_entries("slidie000001")
        .expect("Load WAL after release");
    assert_eq!(
        wal_after.len(),
        2,
        "TouchEnd release must commit exactly 1 new WAL revision entry"
    );
    std::fs::remove_dir_all(&temp_dir).expect("cleanup slidie temp_dir");
}

#[test]
fn test_ws_ephemeral_slidie_stream_and_single_wal_commit_on_release() {
    use crate::collab::{
        CollabClientMessage, CollabServerEvent, CollabSessionManager, SessionStorageBackend,
        SurgicalSpanEditOp,
    };

    let temp_dir =
        std::env::temp_dir().join(alloc::format!("tona_test_ws_slidie_{}", std::process::id()));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("remove stale ws_slidie temp_dir");
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("Init storage");
    let manager = CollabSessionManager::new(storage);

    let initial_code = "bpm: 128\nlet bass = Synth { cutoff: 200.hz }\nbass > out;\n";
    let init_view = manager
        .create_or_get_session(Some("wsslidie0001"), Some("WS Slidie"), Some(initial_code))
        .expect("Create session");
    assert_eq!(init_view.revision, 1);
    let (_sub_view, rx_peer_b) = manager
        .subscribe_session("wsslidie0001")
        .expect("Subscribe Peer B");

    let target = TouchTarget::DeviceKnob {
        track_id: String::from("bass"),
        device_id: String::from("bass"),
        param_name: String::from("cutoff"),
    };

    let start_ev = manager
        .handle_client_message(
            "wsslidie0001",
            CollabClientMessage::TouchStart {
                peer_id: String::from("peer_alice"),
                target: target.clone(),
                param_name: String::from("cutoff"),
                value: 200.0,
                unit: String::from("hz"),
            },
        )
        .expect("Dispatch TouchStart");
    assert!(matches!(start_ev, CollabServerEvent::PeerTouchHalo { .. }));

    for frame in 1..=60 {
        let val = 200.0 + (frame as f64) * 30.0;
        let move_ev = manager
            .handle_client_message(
                "wsslidie0001",
                CollabClientMessage::TouchMove {
                    peer_id: String::from("peer_alice"),
                    target: target.clone(),
                    param_name: String::from("cutoff"),
                    value: val,
                    unit: String::from("hz"),
                },
            )
            .expect("Dispatch TouchMove");
        assert!(matches!(move_ev, CollabServerEvent::PeerTouchHalo { .. }));
    }

    let mut received_halos = 0usize;
    while let Ok(ev) = rx_peer_b.try_recv() {
        if matches!(ev, CollabServerEvent::PeerTouchHalo { .. }) {
            received_halos += 1;
        }
    }
    assert_eq!(received_halos, 61);

    let wal_before = manager
        .storage()
        .read_wal_entries("wsslidie0001")
        .expect("Load WAL before TouchEnd");
    assert_eq!(wal_before.len(), 1);

    let span_start = initial_code.find("200.hz").expect("200.hz offset");
    let span_end = span_start + "200.hz".len();
    let end_ev = manager
        .handle_client_message(
            "wsslidie0001",
            CollabClientMessage::TouchEnd {
                op: SurgicalSpanEditOp {
                    peer_id: String::from("peer_alice"),
                    base_revision: 1,
                    start_byte: span_start,
                    end_byte: span_end,
                    replacement_text: String::from("2000.hz"),
                    description: String::from("Release cutoff knob at 2000.hz"),
                },
            },
        )
        .expect("Dispatch TouchEnd");
    assert!(matches!(
        end_ev,
        CollabServerEvent::EditApplied { revision: 2, .. }
    ));

    let wal_after = manager
        .storage()
        .read_wal_entries("wsslidie0001")
        .expect("Load WAL after TouchEnd");
    assert_eq!(wal_after.len(), 2);
    std::fs::remove_dir_all(&temp_dir).expect("cleanup ws_slidie temp_dir");
}
