//! Integration tests for M8.3 (Ephemeral 30 Hz presence channel: peer cursors, selected clips/tracks,
//! and live knob scrub ghosts) and M8.4 (Synchronized transport: Follow Session Transport vs
//! Independent Audition with NTP-style clock offset).

use std::time::{Duration, Instant};

use tonalang::collab::{
    ActiveKnobScrub, ClockPing, ClockPong, CollabClientMessage, CollabServerEvent,
    CollabServerHandle, CollabSessionManager, NTP_CLOCK_WINDOW_SIZE, NtpClockSyncEstimator,
    PRESENCE_BROADCAST_INTERVAL_MS, PeerPresenceFrame, PeerTransportSyncController,
    SessionStorageBackend, TransportKeyframe, TransportSyncMode, TransportSyncState,
};
use tungstenite::{Message, connect};

#[test]
fn test_m83_ephemeral_30hz_presence_channel_writes_zero_wal_entries_and_updates_peers() {
    let temp_dir =
        std::env::temp_dir().join(format!("tona_m83_presence_wal0_{}", std::process::id()));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("clean temp_dir before test");
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("init SessionStorageBackend");
    let manager = CollabSessionManager::new(storage);

    let session_hash = "m83ephem0001";
    let rx_bob = manager
        .subscribe_ephemeral_session(session_hash)
        .expect("subscribe Peer Bob to ephemeral session");

    // Stream 60 frames over 2 seconds at 10 ms intervals; the 30 Hz (33 ms) throttle
    // must coalesce intermediate frames and write ZERO WAL entries.
    let mut emitted_count = 0usize;
    let base_ms = 10_000u64;
    for step in 0..60u64 {
        let now_ms = base_ms + step * 10;
        let norm_val = (step as f64) / 59.0;
        let hz = 200.0 + norm_val * 1800.0;
        let frame = PeerPresenceFrame::new("peer_alice", "Alice", "#38BDF8", "A")
            .with_cursor(14 + (step as u32 % 4), 8 + (step as u32 % 12))
            .with_selection(
                Some(String::from("lead_synth")),
                Some(String::from("clip_intro_arp")),
            )
            .with_active_knob_drag(Some(ActiveKnobScrub::new(
                "lead_synth",
                0,
                "cutoff",
                norm_val,
                format!("{hz:.0} Hz"),
            )));

        if let Some(ev) = manager
            .broadcast_presence_frame_at(session_hash, frame, now_ms)
            .expect("broadcast throttled presence frame")
        {
            assert!(matches!(
                ev,
                CollabServerEvent::PresenceFrameBroadcast { .. }
            ));
            emitted_count += 1;
        }
    }

    // Flush any remaining coalesced frame after 33 ms window matures.
    let flushed = manager
        .flush_coalesced_presence_frames(session_hash, base_ms + 60 * 10 + 40)
        .expect("flush coalesced presence frames");
    emitted_count += flushed.len();

    // At 10 ms input period with 33 ms (30 Hz) throttle over 600 ms, emitted count is bounded (~16-20 frames, never 60).
    assert!(
        (15..=22).contains(&emitted_count),
        "Expected 30 Hz throttle (~18 frames over 600 ms), got {emitted_count}"
    );

    // Drain Bob's subscriber channel and verify he received the final coalesced state within < 50 ms.
    let mut bob_received_frames = Vec::new();
    while let Ok(ev) = rx_bob.try_recv() {
        if let CollabServerEvent::PresenceFrameBroadcast { frame } = ev {
            bob_received_frames.push(frame);
        }
    }
    assert_eq!(bob_received_frames.len(), emitted_count);
    let last_frame = bob_received_frames
        .last()
        .expect("Bob must receive presence frames");
    assert_eq!(last_frame.peer_id, "peer_alice");
    assert_eq!(last_frame.display_name, "Alice");
    assert_eq!(last_frame.color_hex, "#38BDF8");
    assert_eq!(last_frame.resolved_avatar_head(), "A");
    assert_eq!(last_frame.selected_track_id.as_deref(), Some("lead_synth"));
    assert_eq!(
        last_frame.selected_clip_id.as_deref(),
        Some("clip_intro_arp")
    );
    let scrub = last_frame
        .active_knob_drag
        .as_ref()
        .expect("active_knob_drag must be present");
    assert_eq!(scrub.track_id, "lead_synth");
    assert_eq!(scrub.device_idx, 0);
    assert_eq!(scrub.param_id, "cutoff");
    assert!((scrub.normalized_value - 1.0).abs() < 1e-6);
    assert_eq!(scrub.formatted_value, "2000 Hz");

    // Verify track focus query and knob scrub query on CollabSessionManager.
    let track_peers = manager
        .peers_focusing_track(session_hash, "lead_synth")
        .expect("query peers focusing track");
    assert_eq!(track_peers.len(), 1);
    assert_eq!(track_peers[0].peer_id, "peer_alice");

    let active_scrub = manager
        .active_knob_scrub_for_param(session_hash, "lead_synth", 0, "cutoff")
        .expect("query active knob scrub")
        .expect("active scrub must exist");
    assert_eq!(active_scrub.0.peer_id, "peer_alice");
    assert!((active_scrub.1.normalized_value - 1.0).abs() < 1e-6);

    // Gate R requirement: 30 Hz PeerPresenceFrame broadcasting writes zero WAL entries (wal_len == 0).
    let wal_entries = manager
        .storage()
        .read_wal_entries(session_hash)
        .expect("read WAL entries");
    let wal_len = wal_entries.len();
    assert_eq!(
        wal_len, 0,
        "30 Hz PeerPresenceFrame broadcasting must write zero WAL entries (wal_len == 0)"
    );

    assert_eq!(PRESENCE_BROADCAST_INTERVAL_MS, 33);
    std::fs::remove_dir_all(&temp_dir).expect("clean temp_dir after test");
}

#[test]
fn test_m84_ntp_clock_offset_median_estimator_and_sub_10ms_transport_sync() {
    assert_eq!(NTP_CLOCK_WINDOW_SIZE, 8);

    // Peer Alice's local clock is 120 ms behind server (T_server = T_alice + 120).
    // Peer Bob's local clock is 85 ms ahead of server (T_server = T_bob - 85).
    let mut alice_ctrl = PeerTransportSyncController::new("peer_alice", 128.0);
    let mut bob_ctrl = PeerTransportSyncController::new("peer_bob", 128.0);

    // Feed 8 ClockPing/ClockPong samples for Alice (with 1 spike outlier at sample 3 to verify median rejection).
    let alice_rtts = [16i64, 18, 14, 190, 16, 20, 14, 18];
    for (idx, &rtt) in alice_rtts.iter().enumerate() {
        let t0_alice = 1_000 + (idx as i64) * 100;
        let t1_alice = t0_alice + rtt;
        // True server time at midpoint is midpoint + 120 ms; for outlier sample 3 add asymmetric queueing delay +75 ms.
        let midpoint = i64::midpoint(t0_alice, t1_alice);
        let server_ts = if idx == 3 {
            midpoint + 120 + 75
        } else {
            midpoint + 120
        };
        let pong = ClockPong {
            t0_client_ms: t0_alice,
            server_ts_ms: server_ts,
            t1_client_ms: t1_alice,
        };
        alice_ctrl.ingest_clock_pong(pong);
    }
    assert_eq!(alice_ctrl.clock_estimator().sample_count(), 8);
    assert!(
        (alice_ctrl.clock_estimator().median_offset_ms() - 120.0).abs() <= 1.0,
        "Alice 8-sample median offset should be ~+120 ms, got {}",
        alice_ctrl.clock_estimator().median_offset_ms()
    );

    // Feed 8 ClockPing/ClockPong samples for Bob (with 1 outlier spike at sample 5).
    let bob_rtts = [12i64, 14, 16, 12, 14, 210, 12, 16];
    for (idx, &rtt) in bob_rtts.iter().enumerate() {
        let t0_bob = 2_000 + (idx as i64) * 100;
        let t1_bob = t0_bob + rtt;
        let midpoint = i64::midpoint(t0_bob, t1_bob);
        let server_ts = if idx == 5 {
            midpoint - 85 - 90
        } else {
            midpoint - 85
        };
        bob_ctrl.ingest_clock_pong(ClockPong {
            t0_client_ms: t0_bob,
            server_ts_ms: server_ts,
            t1_client_ms: t1_bob,
        });
    }
    assert_eq!(bob_ctrl.clock_estimator().sample_count(), 8);
    assert!(
        (bob_ctrl.clock_estimator().median_offset_ms() - (-85.0)).abs() <= 1.0,
        "Bob 8-sample median offset should be ~-85 ms, got {}",
        bob_ctrl.clock_estimator().median_offset_ms()
    );

    // At real-world server instant T_server = 5_000 ms, Alice (local clock 4_880 ms) presses Play at beat 4.0, 128 BPM.
    let alice_play_local_ms = 5_000 - 120;
    let keyframe = alice_ctrl
        .trigger_local_transport(
            TransportSyncState::Playing,
            4.0,
            alice_play_local_ms,
            128.0,
            Some((0.0, 16.0)),
        )
        .expect("FollowSessionTransport must emit a room TransportKeyframe");

    assert_eq!(keyframe.state, TransportSyncState::Playing);
    assert!((keyframe.anchor_beat - 4.0).abs() < 1e-6);
    assert!((keyframe.anchor_server_ms - 5_000).abs() <= 1);

    // Bob receives the TransportKeyframe 25 ms later at real-world server instant T_server = 5_025 ms
    // (which is Bob local time 5_025 + 85 = 5_110 ms).
    let bob_recv_local_ms = 5_025 + 85;
    let applied = bob_ctrl.on_room_transport_keyframe(&keyframe, bob_recv_local_ms);
    assert!(applied, "Bob in FollowSessionTransport must apply keyframe");

    // Compare Alice's and Bob's playhead beats at real-world server instant T_server = 6_500 ms:
    // Alice local clock = 6_500 - 120 = 6_380 ms
    // Bob local clock   = 6_500 + 85  = 6_585 ms
    let alice_beat = alice_ctrl.current_beat_at(6_500 - 120);
    let bob_beat = bob_ctrl.current_beat_at(6_500 + 85);
    let skew_ms = TransportKeyframe::beat_skew_ms(alice_beat, bob_beat, 128.0);
    assert!(
        skew_ms < 10.0,
        "Expected synchronized transport clock skew < 10 ms, got {skew_ms:.3} ms (alice_beat={alice_beat:.4}, bob_beat={bob_beat:.4})"
    );
}

#[test]
fn test_m84_independent_audition_isolates_local_transport_and_rejoins_session() {
    let temp_dir =
        std::env::temp_dir().join(format!("tona_m84_ind_audition_{}", std::process::id()));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("clean temp_dir before test");
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("init SessionStorageBackend");
    let manager = CollabSessionManager::new(storage);
    let session_hash = "m84audition01";

    let rx_alice = manager
        .subscribe_ephemeral_session(session_hash)
        .expect("subscribe Alice");

    let mut alice_ctrl = PeerTransportSyncController::new("peer_alice", 124.0);
    let mut bob_ctrl = PeerTransportSyncController::new("peer_bob", 124.0);

    // Bob enables Independent Audition both locally and on the room server.
    bob_ctrl.set_mode(TransportSyncMode::IndependentAudition, 1_000);
    assert!(bob_ctrl.is_independent_audition());

    let mode_ev = manager
        .set_peer_transport_sync_mode(
            session_hash,
            "peer_bob",
            TransportSyncMode::IndependentAudition,
        )
        .expect("set Bob mode to IndependentAudition");
    assert_eq!(
        mode_ev,
        CollabServerEvent::TransportSyncModeUpdated {
            peer_id: String::from("peer_bob"),
            mode: TransportSyncMode::IndependentAudition,
        }
    );

    // Bob presses Play & seeks to beat 32.0 and solos "acid_bass" in Independent Audition.
    bob_ctrl.set_local_audition_solo("acid_bass", true);
    assert!(bob_ctrl.local_solo_tracks().contains("acid_bass"));
    let maybe_kf = bob_ctrl.trigger_local_transport(
        TransportSyncState::Playing,
        32.0,
        1_100,
        124.0,
        Some((32.0, 40.0)),
    );
    assert!(
        maybe_kf.is_none(),
        "Independent Audition must NOT emit a room TransportKeyframe from PeerTransportSyncController"
    );

    // Even if a client sends BroadcastTransportKeyframe while marked IndependentAudition on the server,
    // the server must suppress broadcasting a TransportKeyframeBroadcast to the room.
    let suppressed = manager
        .submit_peer_transport_action(
            session_hash,
            TransportKeyframe {
                state: TransportSyncState::Playing,
                anchor_beat: 32.0,
                anchor_server_ms: 1_100,
                bpm: 124.0,
                loop_region: Some((32.0, 40.0)),
                initiated_by: String::from("peer_bob"),
            },
        )
        .expect("submit Bob transport action");
    assert!(
        suppressed.is_none(),
        "Server must not broadcast TransportKeyframe from a peer in IndependentAudition mode"
    );

    // Meanwhile, Alice (in FollowSessionTransport) presses Play at beat 8.0.
    let alice_kf = alice_ctrl
        .trigger_local_transport(TransportSyncState::Playing, 8.0, 2_000, 124.0, None)
        .expect("Alice in FollowSessionTransport emits keyframe");
    let broadcast_ev = manager
        .submit_peer_transport_action(session_hash, alice_kf.clone())
        .expect("submit Alice transport action")
        .expect("Alice transport action must broadcast");
    assert!(matches!(
        broadcast_ev,
        CollabServerEvent::TransportKeyframeBroadcast { .. }
    ));

    // Bob receives Alice's room keyframe while still in IndependentAudition:
    // his local audition playback at beat ~32+ must NOT be overridden!
    let applied_to_bob = bob_ctrl.on_room_transport_keyframe(&alice_kf, 2_000);
    assert!(
        !applied_to_bob,
        "Incoming room TransportKeyframe must not override IndependentAudition peer"
    );
    let bob_audition_beat = bob_ctrl.current_beat_at(2_000);
    assert!(
        bob_audition_beat >= 32.0,
        "Bob must remain in his local audition loop >= 32.0, got {bob_audition_beat}"
    );

    // Now Bob clicks the toggle pill to return to FollowSessionTransport at t = 2_500 ms:
    // he immediately locks onto Alice's room transport!
    bob_ctrl.set_mode(TransportSyncMode::FollowSessionTransport, 2_500);
    assert!(!bob_ctrl.is_independent_audition());
    assert!(bob_ctrl.local_solo_tracks().is_empty());

    let alice_beat_at_2500 = alice_ctrl.current_beat_at(2_500);
    let bob_beat_at_2500 = bob_ctrl.current_beat_at(2_500);
    let skew_ms = TransportKeyframe::beat_skew_ms(alice_beat_at_2500, bob_beat_at_2500, 124.0);
    assert!(
        skew_ms < 10.0,
        "Upon returning to FollowSessionTransport, Bob must lock to Alice within < 10 ms skew (got {skew_ms:.3} ms)"
    );

    // Drain Alice's channel to confirm zero TransportKeyframeBroadcast from Bob's audition actions.
    while let Ok(ev) = rx_alice.try_recv() {
        if let CollabServerEvent::TransportKeyframeBroadcast { keyframe } = ev {
            assert_ne!(
                keyframe.initiated_by, "peer_bob",
                "Bob's IndependentAudition actions must never broadcast to Alice"
            );
        }
    }

    std::fs::remove_dir_all(&temp_dir).expect("clean temp_dir after test");
}

#[test]
fn test_m83_m84_websocket_roundtrip_presence_clock_pong_and_transport() {
    let temp_dir = std::env::temp_dir().join(format!("tona_m83_m84_ws_{}", std::process::id()));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("clean temp_dir before test");
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("init storage");
    let manager = CollabSessionManager::new(storage);
    let mut server =
        CollabServerHandle::spawn("127.0.0.1:0", manager.clone()).expect("spawn WS server");

    let ws_url = server.ws_session_url("wsm83m840001");
    let (mut ws_alice, _) = connect(&ws_url).expect("connect Alice WS");
    let (mut ws_bob, _) = connect(&ws_url).expect("connect Bob WS");

    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_alice.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(2_500)))
            .expect("set Alice read timeout");
    }
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_bob.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(2_500)))
            .expect("set Bob read timeout");
    }

    // Read initial SessionState on both sockets.
    let alice_init = ws_alice.read().expect("Alice initial SessionState");
    assert!(matches!(alice_init, Message::Text(_)));
    let bob_init = ws_bob.read().expect("Bob initial SessionState");
    assert!(matches!(bob_init, Message::Text(_)));

    let wal_before = manager
        .storage()
        .read_wal_entries("wsm83m840001")
        .expect("read initial WAL")
        .len();

    // 1. Alice sends ClockPing over WS and receives ClockPong.
    let ping_msg = CollabClientMessage::ClockPing {
        t0_client_ms: 123_456,
    };
    ws_alice
        .send(Message::Text(
            serde_json::to_string(&ping_msg)
                .expect("serialize ClockPing")
                .into(),
        ))
        .expect("send ClockPing");

    let pong_text = ws_alice
        .read()
        .expect("read ClockPong")
        .into_text()
        .expect("text");
    let pong_ev: CollabServerEvent = serde_json::from_str(&pong_text).expect("parse ClockPong");
    match pong_ev {
        CollabServerEvent::ClockPong {
            t0_client_ms,
            server_ts_ms,
            ..
        } => {
            assert_eq!(t0_client_ms, 123_456);
            assert!(server_ts_ms > 0);
        }
        other => panic!("Expected ClockPong, got {other:?}"),
    }

    // 2. Alice sends a 30 Hz PeerPresenceFrame with selected_track_id and ActiveKnobScrub;
    //    verify Bob receives it within < 50 ms and zero WAL entries are added.
    let send_start = Instant::now();
    let presence_msg = CollabClientMessage::PresenceFrame {
        frame: PeerPresenceFrame::new("peer_alice", "Alice", "#F43F5E", "A")
            .with_cursor(7, 3)
            .with_selection(Some(String::from("sub_bass")), None)
            .with_active_knob_drag(Some(ActiveKnobScrub::new(
                "sub_bass", 1, "drive", 0.72, "72%",
            ))),
    };
    ws_alice
        .send(Message::Text(
            serde_json::to_string(&presence_msg)
                .expect("serialize PresenceFrame")
                .into(),
        ))
        .expect("send PresenceFrame");

    let bob_msg_text = ws_bob
        .read()
        .expect("Bob read PresenceFrameBroadcast")
        .into_text()
        .expect("text");
    let latency = send_start.elapsed();
    assert!(
        latency < Duration::from_millis(50),
        "Expected PresenceFrameBroadcast delivery < 50 ms, took {latency:?}"
    );
    let bob_ev: CollabServerEvent =
        serde_json::from_str(&bob_msg_text).expect("parse PresenceFrameBroadcast");
    match bob_ev {
        CollabServerEvent::PresenceFrameBroadcast { frame } => {
            assert_eq!(frame.peer_id, "peer_alice");
            assert_eq!(frame.selected_track_id.as_deref(), Some("sub_bass"));
            let scrub = frame.active_knob_drag.expect("knob scrub present");
            assert_eq!(scrub.param_id, "drive");
            assert!((scrub.normalized_value - 0.72).abs() < 1e-6);
        }
        other => panic!("Expected PresenceFrameBroadcast, got {other:?}"),
    }

    let wal_after = manager
        .storage()
        .read_wal_entries("wsm83m840001")
        .expect("read WAL after presence")
        .len();
    assert_eq!(
        wal_after - wal_before,
        0,
        "WS PresenceFrame must write zero WAL entries"
    );

    let mut est = NtpClockSyncEstimator::new();
    let offset = est.ingest_pong(
        ClockPong {
            t0_client_ms: 1_000,
            server_ts_ms: 1_050,
            t1_client_ms: 1_020,
        }
        .with_client_receive_ms(1_020),
    );
    assert!((offset - 40.0).abs() < 1e-6);
    assert_eq!(
        ClockPing {
            t0_client_ms: 1_000
        }
        .t0_client_ms,
        1_000
    );

    server.stop();
    std::fs::remove_dir_all(&temp_dir).expect("clean temp_dir after test");
}
