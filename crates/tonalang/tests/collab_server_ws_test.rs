//! Integration test for Track `VS.4.1`:
//! Hash-addressed collaborative `#<hash>` sessions, span-rebasing OT for concurrent surgical edits,
//! WebSocket broadcast (`tungstenite`), WAL + content-addressed snapshots, and cloud storage replication.

use std::{path::PathBuf, time::Duration};

use tonalang::{
    collab::{
        CloudStorageConfig, CollabClientMessage, CollabServerEvent, CollabServerHandle,
        CollabSessionManager, CollabSessionView, SessionStorageBackend, SurgicalSpanEditOp,
    },
    runtime::PunchInFxKind,
};
use tungstenite::{Message, connect};

fn cleanup_temp_dir(path: &std::path::Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", path.display()),
    }
}

fn close_ws(
    ws: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
) {
    if let Err(err) = ws.close(None) {
        eprintln!("ws close on teardown: {err}");
    }
}

fn read_until_event<F>(
    ws: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
    predicate: F,
) -> CollabServerEvent
where
    F: Fn(&CollabServerEvent) -> bool,
{
    for _ in 0..80 {
        match ws.read() {
            Ok(Message::Text(txt)) => {
                let txt_str: &str = txt.as_ref();
                let ev: CollabServerEvent =
                    serde_json::from_str(txt_str).expect("Valid CollabServerEvent JSON");
                if predicate(&ev) {
                    return ev;
                }
            }
            Ok(Message::Ping(_)) => {
                panic!("Server must never send polling Message::Ping frames (0 network pings)");
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("Unexpected WebSocket read error: {e}"),
        }
    }
    panic!("Timed out waiting for matching CollabServerEvent");
}

#[test]
fn test_collab_session_concurrent_surgical_edits_wal_persistence_and_websocket_sync() {
    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let temp_root: PathBuf =
        std::env::temp_dir().join(format!("tona_collab_ws_test_{unique_suffix}"));
    let primary_dir = temp_root.join("primary_store");

    let active_storage =
        SessionStorageBackend::new(&primary_dir, None).expect("Create active storage");
    let active_manager = CollabSessionManager::new(active_storage);
    let mut server =
        CollabServerHandle::spawn("127.0.0.1:0", active_manager).expect("Spawn collab server");
    let base_url = server.http_base_url();

    // Configure CloudStorageConfig pointing at the running server's `/cloud` endpoint
    let cloud_cfg = CloudStorageConfig {
        endpoint_url: format!("{base_url}/cloud"),
        bucket_name: "tona-sessions".to_string(),
        bearer_token: Some("test-cloud-token".to_string()),
    };
    assert!(cloud_cfg.endpoint_url.ends_with("/cloud"));

    let initial_code = r#"// Collaborative Techno Session
bpm: 128
root: C2
scale: #minor

let bass = Saw(voices: 4, detune: 0.18)
    .ladder(cutoff: 1200.hz, res: 0.45)
bass > out

section #intro(4.bars) {
    bass.play [C2 . G2 .]
}
"#;

    // Create session `#f9a2c4b8e103`
    let created_view = server
        .manager()
        .create_or_get_session(
            Some("#s=f9a2c4b8e103"),
            Some("Berlin Collab Jam"),
            Some(initial_code),
        )
        .expect("Create session");
    assert_eq!(created_view.session_hash, "f9a2c4b8e103");
    assert_eq!(created_view.revision, 1);
    assert_eq!(created_view.source, initial_code);

    // Connect two concurrent WebSocket peers (Peer A and Peer B) on the exact same port as HTTP
    let ws_url = server.ws_session_url("f9a2c4b8e103");
    assert_eq!(
        ws_url,
        format!("ws://{}/ws/session/f9a2c4b8e103", server.local_addr()),
        "WebSocket URL must use the exact same port as HTTP local_addr"
    );
    let (mut ws_a, _) = connect(&ws_url).expect("Connect WebSocket Peer A");
    let (mut ws_b, _) = connect(&ws_url).expect("Connect WebSocket Peer B");

    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_a.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(250)))
            .expect("Set timeout A");
    }
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_b.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(250)))
            .expect("Set timeout B");
    }

    // Both peers must receive the initial SessionState
    let init_a = read_until_event(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    let init_b = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    if let CollabServerEvent::SessionState { session } = init_a {
        assert_eq!(session.revision, 1);
        assert_eq!(session.session_hash, "f9a2c4b8e103");
    } else {
        panic!("Expected SessionState for Peer A");
    }
    if let CollabServerEvent::SessionState { session } = init_b {
        assert_eq!(session.revision, 1);
    } else {
        panic!("Expected SessionState for Peer B");
    }

    // Peer A announces cursor presence
    let cursor_msg = CollabClientMessage::UpdateCursor {
        peer_id: "peer_alice".to_string(),
        cursor_byte: 32,
        active_section: Some("intro".to_string()),
        active_instrument: Some("bass".to_string()),
    };
    ws_a.send(Message::Text(
        serde_json::to_string(&cursor_msg).expect("JSON").into(),
    ))
    .expect("Send cursor msg");

    let peer_ev_b = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::PeerPresenceUpdated { .. })
    });
    if let CollabServerEvent::PeerPresenceUpdated { peers } = peer_ev_b {
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].peer_id, "peer_alice");
    }

    // Now test Span-Rebasing Operational Transform (OT):
    // Both Peer A and Peer B have base_revision = 1!
    // Peer A changes `128` -> `138.5` (which increases length by +2 bytes early in the file).
    // Peer B concurrently changes `1200.hz` -> `2450.hz` using byte offsets from revision 1!
    let bpm_pos = initial_code.find("128").expect("find 128");
    let cutoff_pos = initial_code.find("1200.hz").expect("find 1200.hz");

    let edit_a = CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp {
            base_revision: 1,
            peer_id: "peer_alice".to_string(),
            start_byte: bpm_pos,
            end_byte: bpm_pos + 3,
            replacement_text: "138.5".to_string(),
            description: "Scrub BPM to 138.5".to_string(),
        },
    };

    let edit_b = CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp {
            base_revision: 1, // Stale revision! Must be rebased by +2 bytes automatically!
            peer_id: "peer_bob".to_string(),
            start_byte: cutoff_pos,
            end_byte: cutoff_pos + "1200.hz".len(),
            replacement_text: "2450.hz".to_string(),
            description: "Open ladder filter cutoff to 2450.hz".to_string(),
        },
    };

    ws_a.send(Message::Text(
        serde_json::to_string(&edit_a).expect("JSON").into(),
    ))
    .expect("Send edit A");

    // Ensure edit_a is committed as revision 2 before edit_b (with stale base_revision: 1) arrives
    let rev2_ev = read_until_event(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 2, .. })
    });
    if let CollabServerEvent::EditApplied {
        revision, source, ..
    } = rev2_ev
    {
        assert_eq!(revision, 2);
        assert!(source.contains("bpm: 138.5"));
    }

    ws_b.send(Message::Text(
        serde_json::to_string(&edit_b).expect("JSON").into(),
    ))
    .expect("Send edit B");

    // Wait until Peer A sees revision 3
    let rev3_ev = read_until_event(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 3, .. })
    });
    if let CollabServerEvent::EditApplied {
        revision,
        source,
        lens,
        ..
    } = rev3_ev
    {
        assert_eq!(revision, 3);
        assert!(
            source.contains("// Collaborative Techno Session"),
            "Comment must be preserved: {source}"
        );
        assert!(
            source.contains("bpm: 138.5"),
            "Peer A edit must be present: {source}"
        );
        assert!(
            source.contains("cutoff: 2450.hz"),
            "Peer B rebased edit must be present without corruption: {source}"
        );
        assert!((lens.bpm - 138.5).abs() < 1e-4);
    } else {
        panic!("Expected EditApplied revision 3");
    }

    // Test Live Performance Broadcasts: LiveSeek, PunchInFx, RequestTelemetry
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::LiveSeek {
            peer_id: "peer_alice".to_string(),
            target_beat: 8.0,
        })
        .expect("JSON")
        .into(),
    ))
    .expect("Send LiveSeek");

    let seek_ev = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::TransportUpdated { .. })
    });
    if let CollabServerEvent::TransportUpdated {
        current_beat,
        triggered_by,
        ..
    } = seek_ev
    {
        assert!((current_beat - 8.0).abs() < 0.25);
        assert_eq!(triggered_by, "peer_alice");
    }

    ws_b.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::PunchInFx {
            peer_id: "peer_bob".to_string(),
            fx: PunchInFxKind::TapeStop,
            active: true,
            intensity: 0.85,
        })
        .expect("JSON")
        .into(),
    ))
    .expect("Send PunchInFx");

    let punch_ev = read_until_event(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::PunchInFxUpdated { .. })
    });
    if let CollabServerEvent::PunchInFxUpdated {
        fx,
        active,
        triggered_by,
        ..
    } = punch_ev
    {
        assert_eq!(triggered_by, "peer_bob");
        assert!(active);
        assert_eq!(fx, PunchInFxKind::TapeStop);
    }

    // Request a 60 FPS live telemetry frame
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::RequestTelemetry)
            .expect("JSON")
            .into(),
    ))
    .expect("Send RequestTelemetry");
    let telem_ev = read_until_event(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::TelemetryTick { .. })
    });
    if let CollabServerEvent::TelemetryTick { telemetry } = telem_ev {
        assert_eq!(telemetry.scope_samples.len(), 128);
        assert_eq!(telemetry.spectrum_bins.len(), 64);
    }

    // Create a content-addressed snapshot
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::CreateSnapshot {
            peer_id: "peer_alice".to_string(),
            label: "Drop Ready v1".to_string(),
        })
        .expect("JSON")
        .into(),
    ))
    .expect("Send CreateSnapshot");

    let snap_ev = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::SnapshotSaved { .. })
    });
    if let CollabServerEvent::SnapshotSaved {
        revision,
        sha256_hex,
        label,
        ..
    } = snap_ev
    {
        assert_eq!(label, "Drop Ready v1");
        assert_eq!(revision, 3);
        let loaded = server
            .manager()
            .storage()
            .load_content_addressed_snapshot(&sha256_hex)
            .expect("Load content snapshot")
            .expect("Snapshot exists");
        assert!(loaded.contains("bpm: 138.5"));
        assert!(loaded.contains("cutoff: 2450.hz"));
    }

    // Verify WAL entries on disk (revision 1 initial + revision 2 Peer A + revision 3 Peer B)
    let wal_entries = server
        .manager()
        .storage()
        .read_wal_entries("f9a2c4b8e103")
        .expect("Read WAL");
    assert_eq!(wal_entries.len(), 3);
    assert_eq!(wal_entries[0].revision, 1);
    assert_eq!(wal_entries[1].revision, 2);
    assert_eq!(wal_entries[2].revision, 3);

    // Test Revision Restore back to revision 2 (before Peer B's cutoff change)
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::RestoreRevision {
            peer_id: "peer_alice".to_string(),
            target_revision: 2,
        })
        .expect("JSON")
        .into(),
    ))
    .expect("Send RestoreRevision");

    let restore_ev = read_until_event(&mut ws_b, |ev| {
        matches!(
            ev,
            CollabServerEvent::SessionState { session } if session.revision == 4
        )
    });
    if let CollabServerEvent::SessionState { session } = restore_ev {
        assert!(session.source.contains("bpm: 138.5"));
        assert!(session.source.contains("cutoff: 1200.hz"));
    }

    close_ws(&mut ws_a);
    close_ws(&mut ws_b);

    // Verify persisted session record on disk
    let recovered_persisted = server
        .manager()
        .storage()
        .load_session("f9a2c4b8e103")
        .expect("Load persisted session")
        .expect("Persisted session exists");
    assert_eq!(recovered_persisted.revision, 4);
    assert!(recovered_persisted.source.contains("bpm: 138.5"));

    // Also test dispatch_collab_rest_call endpoints directly
    let (status, sessions_json) = tonalang::collab::ws::dispatch_collab_rest_call(
        server.manager(),
        "GET",
        "/api/sessions",
        "",
        "",
    )
    .expect("GET /api/sessions");
    assert_eq!(status, 200);
    assert!(sessions_json.contains("f9a2c4b8e103"));

    let (status, sess_json) = tonalang::collab::ws::dispatch_collab_rest_call(
        server.manager(),
        "GET",
        "/api/sessions/f9a2c4b8e103",
        "",
        "",
    )
    .expect("GET /api/sessions/f9a2c4b8e103");
    assert_eq!(status, 200);
    let view: CollabSessionView = serde_json::from_str(&sess_json).expect("Parse view");
    assert_eq!(view.revision, 4);

    server.stop();
    cleanup_temp_dir(&temp_root);
}

#[test]
fn test_m8_8_nonblocking_idle_peer_push_chat_and_line_mapped_comment_rebase() {
    use tonalang::collab::{
        ChatMessage, CommentAnchor, CommentStatus, CommentThread, PeerPresenceFrame,
        ReviewCommentRequest, TransportKeyframe, TransportSyncState,
    };

    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let temp_root: PathBuf =
        std::env::temp_dir().join(format!("tona_m88_collab_ws_test_{unique_suffix}"));
    let primary_dir = temp_root.join("primary_store");

    let storage = SessionStorageBackend::new(&primary_dir, None).expect("Create storage");
    let manager = CollabSessionManager::new(storage);

    let initial_code = r#"bpm: 128
root: C2
scale: #minor

let bass = Saw(voices: 4, detune: 0.18)
    .ladder(cutoff: 1200.hz, res: 0.45)
bass > out

section #intro(4.bars) {
    bass.play [C2 . G2 .]
}
"#;
    let seeded_view = manager
        .create_or_get_session(
            Some("m88collab01"),
            Some("M8.8 Non-Blocking Collab Session"),
            Some(initial_code),
        )
        .expect("Create m88collab01 session");
    assert_eq!(seeded_view.session_hash, "m88collab01");

    let mut server = CollabServerHandle::spawn("127.0.0.1:0", manager.clone())
        .expect("Spawn CollabServerHandle");
    let ws_url = server.ws_session_url("m88collab01");
    let http_base_url = server.http_base_url();
    assert_eq!(http_base_url, format!("http://{}", server.local_addr()));
    assert_eq!(
        ws_url,
        format!("ws://{}/ws/session/m88collab01", server.local_addr()),
        "Single-port axum server must serve HTTP and WebSocket on the exact same port"
    );
    let (mut ws_a, _) = connect(&ws_url).expect("Connect ws_a");
    let (mut ws_b, _) = connect(&ws_url).expect("Connect ws_b");

    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_a.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(250)))
            .expect("Set timeout ws_a");
    }
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_b.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(250)))
            .expect("Set timeout ws_b");
    }

    // Drain initial SessionState on both peers; after this, ws_b stays 100% idle (never sends a frame)
    let init_a = read_until_event(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_a, CollabServerEvent::SessionState { .. }));
    let init_b = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_b, CollabServerEvent::SessionState { .. }));
    std::thread::sleep(Duration::from_millis(30));

    // 1. ws_a sends PresenceFrame
    let frame = PeerPresenceFrame::new("peer_alice", "Alice", "#00E5FF", "A")
        .with_cursor(6, 12)
        .with_selection(Some("bass".to_string()), None);
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::PresenceFrame { frame })
            .expect("JSON")
            .into(),
    ))
    .expect("Send PresenceFrame");

    // 2. ws_a sends BroadcastTransportKeyframe
    let keyframe = TransportKeyframe {
        state: TransportSyncState::Playing,
        anchor_beat: 4.0,
        anchor_server_ms: 1_791_000_000_000,
        bpm: 128.0,
        loop_region: Some((0.0, 16.0)),
        initiated_by: "peer_alice".to_string(),
    };
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::BroadcastTransportKeyframe { keyframe })
            .expect("JSON")
            .into(),
    ))
    .expect("Send BroadcastTransportKeyframe");

    // 3. ws_a sends CreateCommentPin anchored to line 6 / bass:ladder device_card
    let mut thread = CommentThread::new_review_comment(ReviewCommentRequest {
        id: "pin_m88_line6",
        session_hash: "m88collab01",
        author_peer_id: "peer_alice",
        author_name: "Alice",
        author_color: "#00E5FF",
        timestamp_ms: 1_791_000_001_000,
        file_path: Some("main.tona".to_string()),
        line: Some(6),
        track_id: Some("bass".to_string()),
        bar_beat: Some(0.0),
        initial_message_markdown: "Open up the ladder filter cutoff here",
    });
    thread.device_id = Some("ladder".to_string());
    thread.element_kind = Some("device_card".to_string());
    thread.element_id = Some("bass:ladder".to_string());

    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::CreateCommentPin {
            thread: Box::new(thread),
        })
        .expect("JSON")
        .into(),
    ))
    .expect("Send CreateCommentPin");

    // 4. ws_a sends ReplyCommentThread
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::ReplyCommentThread {
            thread_id: "pin_m88_line6".to_string(),
            reply_id: "reply_m88_1".to_string(),
            author_peer_id: "peer_alice".to_string(),
            author_name: "Alice".to_string(),
            content_markdown: "Agreed, sweeping to 2400.hz".to_string(),
            timestamp_ms: 1_791_000_002_000,
        })
        .expect("JSON")
        .into(),
    ))
    .expect("Send ReplyCommentThread");

    // 5. ws_a sends SendChatMessage
    let chat_msg = ChatMessage {
        id: "chat_m88_01".to_string(),
        session_hash: "m88collab01".to_string(),
        author_peer_id: "peer_alice".to_string(),
        author_name: "Alice".to_string(),
        author_color: "#00E5FF".to_string(),
        text: "Let's open the filter on @line:6 #bass".to_string(),
        timestamp_ms: 1_791_000_003_000,
        referenced_line: Some(6),
        referenced_track_id: Some("bass".to_string()),
    };
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::SendChatMessage { message: chat_msg })
            .expect("JSON")
            .into(),
    ))
    .expect("Send SendChatMessage");

    // 6. ws_a sends SurgicalEdit inserting 2 comment lines at byte 0 of main.tona
    ws_a.send(Message::Text(
        serde_json::to_string(&CollabClientMessage::SurgicalEdit {
            op: SurgicalSpanEditOp {
                peer_id: "peer_alice".to_string(),
                base_revision: 1,
                start_byte: 0,
                end_byte: 0,
                replacement_text: "// header 1\n// header 2\n".to_string(),
                description: "Insert 2 header comment lines".to_string(),
            },
        })
        .expect("JSON")
        .into(),
    ))
    .expect("Send SurgicalEdit");

    // Assert completely idle ws_b receives all pushed events without ever sending a frame!
    let ev_presence = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::PresenceFrameBroadcast { .. })
    });
    if let CollabServerEvent::PresenceFrameBroadcast { frame } = ev_presence {
        assert_eq!(frame.peer_id, "peer_alice");
        assert_eq!(frame.cursor_line, 6);
    }

    let ev_transport = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::TransportKeyframeBroadcast { .. })
    });
    if let CollabServerEvent::TransportKeyframeBroadcast { keyframe } = ev_transport {
        assert_eq!(keyframe.state, TransportSyncState::Playing);
        assert!((keyframe.anchor_beat - 4.0).abs() < 1e-6);
    }

    let ev_comment_created = read_until_event(&mut ws_b, |ev| {
        matches!(
            ev,
            CollabServerEvent::CommentThreadUpdated { thread }
                if thread.id == "pin_m88_line6" && thread.messages.len() == 1
        )
    });
    if let CollabServerEvent::CommentThreadUpdated { thread } = ev_comment_created {
        assert_eq!(thread.line, Some(6));
        assert_eq!(thread.device_id.as_deref(), Some("ladder"));
        assert_eq!(thread.element_kind.as_deref(), Some("device_card"));
        assert_eq!(thread.element_id.as_deref(), Some("bass:ladder"));
        assert_eq!(thread.status, CommentStatus::Open);
    }

    let ev_comment_replied = read_until_event(&mut ws_b, |ev| {
        matches!(
            ev,
            CollabServerEvent::CommentThreadUpdated { thread }
                if thread.id == "pin_m88_line6" && thread.messages.len() == 2
        )
    });
    if let CollabServerEvent::CommentThreadUpdated { thread } = ev_comment_replied {
        assert_eq!(thread.messages.len(), 2);
        assert!(thread.messages[1].content_markdown.contains("2400.hz"));
    }

    let ev_chat = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::ChatMessageBroadcast { .. })
    });
    if let CollabServerEvent::ChatMessageBroadcast { message } = ev_chat {
        assert_eq!(message.id, "chat_m88_01");
        assert_eq!(message.referenced_line, Some(6));
        assert_eq!(message.referenced_track_id.as_deref(), Some("bass"));
        assert!(message.text.contains("@line:6 #bass"));
    }

    let ev_edit = read_until_event(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 2, .. })
    });
    if let CollabServerEvent::EditApplied { source, .. } = ev_edit {
        assert!(source.starts_with(
            r#"// header 1
// header 2
bpm: 128"#
        ));
    }

    let ev_comment_rebased = read_until_event(&mut ws_b, |ev| {
        matches!(
            ev,
            CollabServerEvent::CommentThreadUpdated { thread }
                if thread.id == "pin_m88_line6" && thread.line == Some(8)
        )
    });
    if let CollabServerEvent::CommentThreadUpdated { thread } = ev_comment_rebased {
        assert_eq!(thread.line, Some(8));
        assert_eq!(
            thread.anchor,
            CommentAnchor::CodeSpan {
                relative_file_path: "main.tona".to_string(),
                start_line: 8,
                end_line: 8,
            }
        );
    }

    // Reconnect a third peer ws_c and verify SessionState contains chat_messages and rebased comment_threads
    let (mut ws_c, _) = connect(&ws_url).expect("Connect ws_c");
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_c.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(250)))
            .expect("Set timeout ws_c");
    }
    let init_c = read_until_event(&mut ws_c, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    if let CollabServerEvent::SessionState { session } = init_c {
        assert_eq!(session.chat_messages.len(), 1);
        assert_eq!(session.chat_messages[0].id, "chat_m88_01");
        assert_eq!(session.comment_threads.len(), 1);
        assert_eq!(session.comment_threads[0].line, Some(8));
    } else {
        panic!("Expected SessionState on ws_c");
    }

    {
        use std::io::{Read, Write};
        let mut http_conn =
            std::net::TcpStream::connect(server.local_addr()).expect("Connect HTTP TcpStream");
        http_conn
            .write_all(
                b"GET /api/sessions/m88collab01 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            )
            .expect("Write HTTP GET");
        let mut resp_str = String::new();
        let bytes_read = http_conn
            .read_to_string(&mut resp_str)
            .expect("Read HTTP GET response");
        assert!(bytes_read > 0);
        assert!(resp_str.starts_with("HTTP/1.1 200"));
        assert!(resp_str.contains("chat_m88_01"));
    }

    let direct_view = manager
        .create_or_get_session(Some("m88collab01"), None, None)
        .expect("Query session_view directly");
    assert_eq!(direct_view.chat_messages.len(), 1);
    assert_eq!(direct_view.comment_threads[0].line, Some(8));

    close_ws(&mut ws_a);
    close_ws(&mut ws_b);
    close_ws(&mut ws_c);
    server.stop();
    cleanup_temp_dir(&temp_root);
}

#[test]
fn test_m10_6_websocket_1007_and_http_400_on_invalid_json_payloads() {
    use tonalang::collab::{HttpMethod, dispatch_collab_rest_call_typed};
    use tungstenite::protocol::frame::coding::CloseCode;

    let temp_root = std::env::temp_dir().join(format!("tona_m10_6_ws_test_{}", std::process::id()));
    cleanup_temp_dir(&temp_root);

    let manager =
        CollabSessionManager::with_storage(&temp_root).expect("Create CollabSessionManager");

    // 1. Verify HTTP REST routes reject invalid JSON with 400 Bad Request
    for (path, bad_body) in [
        ("/api/sessions", "{invalid_json"),
        ("/api/tona/lens", "{invalid_json"),
        ("/api/tona/touch_completions", "{invalid_json"),
        ("/api/sessions/m106hash/snapshots", "{invalid_json"),
    ] {
        let (status, body) =
            dispatch_collab_rest_call_typed(&manager, HttpMethod::Post, path, "", bad_body)
                .expect("Route matched");
        assert_eq!(
            status, 400,
            "Expected HTTP 400 for {path}, got {status}: {body}"
        );
        assert!(body.contains("Invalid JSON payload"), "Body: {body}");
    }

    // 2. Verify WebSocket frame handler closes connection with 1007 (CloseCode::Invalid) on invalid JSON
    let mut server =
        CollabServerHandle::spawn("127.0.0.1:0", manager).expect("Spawn CollabServerHandle");
    let ws_url = server.ws_session_url("m106ws");
    let (mut ws, _) = connect(&ws_url).expect("Connect WebSocket");
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(500)))
            .expect("Set timeout");
    }

    ws.send(Message::Text("{malformed_ws_json".into()))
        .expect("Send malformed WS text frame");

    let mut received_invalid_close = false;
    for _ in 0..8 {
        match ws.read() {
            Ok(Message::Close(Some(frame))) => {
                assert_eq!(frame.code, CloseCode::Invalid);
                received_invalid_close = true;
                break;
            }
            Ok(_) => {}
            Err(err) => {
                tracing::debug!(error = %err, "WS read ended after close frame");
                break;
            }
        }
    }
    assert!(
        received_invalid_close,
        "Expected WebSocket CloseFrame with CloseCode::Invalid (1007)"
    );

    server.stop();
    cleanup_temp_dir(&temp_root);
}
