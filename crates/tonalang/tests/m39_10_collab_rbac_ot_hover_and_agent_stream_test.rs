//! M39.10 Rust integration tests covering:
//! 1. Collab RBAC role enforcement & `CapabilityToken` HMAC verification (`handle_role_checked_client_message` / `handle_authenticated_client_message`).
//! 2. Client-side unacked edit Span-OT rebasing (`rebase_span_against_remote_edit`, `rebase_cursor_against_remote_edit`, `rebase_pending_local_edits_against_remote`).
//! 3. LSP `get_hover_info` (notes, chords, DSP module & parameter ranges, user declarations) and Go-to-Definition (`find_definition_span`, `find_definition_for_symbol`).
//! 4. Streaming AI Co-Producer `AgentStream` envelope broadcasting & cancellation hooks.

use tonalang::{
    agent_bootstrap::AgentStreamEvent,
    collab::{
        CapabilityToken, CollabClientMessage, CollabServerEvent, CollabServerHandle,
        CollabSessionManager, SessionRole, SessionStorageBackend, SurgicalSpanEditOp,
        current_unix_ms,
        span_ot_dag::{
            IncomingRemoteEdit, PendingLocalEdit, rebase_cursor_against_remote_edit,
            rebase_pending_local_edits_against_remote, rebase_span_against_remote_edit,
        },
    },
    completion::{find_definition_for_symbol, find_definition_span, get_hover_info},
};

fn make_temp_manager() -> (tempfile::TempDir, CollabSessionManager) {
    let dir = tempfile::tempdir().expect("tempdir creation");
    let storage = SessionStorageBackend::new(dir.path().to_path_buf(), None)
        .expect("SessionStorageBackend init");
    (dir, CollabSessionManager::new(storage))
}

#[test]
fn m39_10_collab_rbac_rejects_viewer_edits_and_validates_capability_tokens() {
    let (_dir, manager) = make_temp_manager();
    let hash = "m3910rbac01";
    let init_src = "bpm: 124\nlead = PolySynth(cutoff: 1200hz)\n";
    let created = manager
        .create_or_get_session(Some(hash), Some("RBAC Session"), Some(init_src))
        .expect("create session");
    assert_eq!(created.revision, 1);

    let now_s = current_unix_ms() / 1_000;
    let viewer_tok = manager.mint_capability_token(hash, SessionRole::ReadOnlyViewer, 600);
    let producer_tok = manager.mint_capability_token(hash, SessionRole::Producer, 600);
    let forged_tok = CapabilityToken {
        signature_hex: String::from(
            "deadbeef00000000000000000000000000000000000000000000000000000000",
        ),
        ..producer_tok.clone()
    };
    let expired_tok = CapabilityToken::mint(
        CollabSessionManager::capability_signing_secret(),
        hash,
        SessionRole::Producer,
        now_s.saturating_sub(10),
    );
    let wrong_session_tok = manager.mint_capability_token("other_room", SessionRole::Producer, 600);

    // 1. Viewer with valid ReadOnlyViewer CapabilityToken is rejected from SurgicalEdit
    let edit_msg = CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp {
            base_revision: 1,
            peer_id: String::from("peer_viewer"),
            start_byte: 5,
            end_byte: 8,
            replacement_text: String::from("136"),
            description: String::from("viewer edit attempt"),
        },
    };
    let viewer_ev = manager
        .handle_authenticated_client_message(hash, None, Some(&viewer_tok), now_s, edit_msg.clone())
        .expect("role check returns event");
    assert!(
        matches!(viewer_ev, CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer()),
        "Expected PermissionDenied for ReadOnlyViewer, got: {viewer_ev:?}"
    );

    // 2. Forged, expired, and cross-session CapabilityTokens must ALL be denied
    for bad_tok in [&forged_tok, &expired_tok, &wrong_session_tok] {
        let ev = manager
            .handle_authenticated_client_message(
                hash,
                Some(SessionRole::Owner),
                Some(bad_tok),
                now_s,
                edit_msg.clone(),
            )
            .expect("bad token returns PermissionDenied");
        assert!(
            matches!(ev, CollabServerEvent::PermissionDenied { .. }),
            "Invalid CapabilityToken must be denied, got: {ev:?}"
        );
    }

    // 3. Session source must remain untouched after all rejected attempts
    let after_denied = manager
        .create_or_get_session(Some(hash), None, None)
        .expect("fetch session");
    assert_eq!(after_denied.source, init_src);
    assert_eq!(after_denied.revision, 1);

    // 4. Registered ReadOnlyViewer peer cannot escalate even without sending a Viewer token
    manager
        .set_peer_session_role(hash, "peer_viewer", SessionRole::ReadOnlyViewer)
        .expect("register viewer role");
    let escalation_ev = manager
        .handle_authenticated_client_message(
            hash,
            Some(SessionRole::Producer),
            None,
            now_s,
            edit_msg,
        )
        .expect("escalation check");
    assert!(
        matches!(escalation_ev, CollabServerEvent::PermissionDenied { .. }),
        "Registered Viewer peer must not escalate via claimed Producer role, got: {escalation_ev:?}"
    );

    // 5. Valid Producer token + authorized peer succeeds cleanly
    let prod_edit = CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp {
            base_revision: 1,
            peer_id: String::from("peer_producer"),
            start_byte: 5,
            end_byte: 8,
            replacement_text: String::from("136"),
            description: String::from("producer tempo edit"),
        },
    };
    let ok_ev = manager
        .handle_authenticated_client_message(
            hash,
            Some(SessionRole::Producer),
            Some(&producer_tok),
            now_s,
            prod_edit,
        )
        .expect("producer edit succeeds");
    assert!(
        matches!(ok_ev, CollabServerEvent::EditApplied { revision: 2, ref source, .. } if source.contains("bpm: 136")),
        "Expected EditApplied with bpm: 136, got: {ok_ev:?}"
    );
}

#[test]
fn m39_10_client_unacked_edit_ot_rebasing_preserves_concurrent_keystrokes() {
    // Initial document:
    // "bpm: 120\nlead = Saw()\n"
    let base = "bpm: 120\nlead = Saw()\n";
    let lead_pos = base.find("Saw").expect("Saw offset");

    // Local peer typed an unacked edit replacing "Saw" -> "PolySynth" at [lead_pos..lead_pos+3]
    let local_pending = vec![PendingLocalEdit {
        op_id: String::from("local_op_1"),
        relative_path: String::from("main.tona"),
        base_revision: 1,
        start_byte: lead_pos,
        end_byte: lead_pos + 3,
        replacement_text: String::from("PolySynth"),
    }];

    // Concurrently, remote peer inserted a header comment at byte 0 (`"// collab\n"`, 10 bytes)
    let remote_comment = "// collab\n";
    let remote_source = format!("{remote_comment}{base}");
    let (shifted_s, shifted_e) =
        rebase_span_against_remote_edit(lead_pos, lead_pos + 3, 0, 0, remote_comment.len());
    assert_eq!(shifted_s, lead_pos + remote_comment.len());
    assert_eq!(shifted_e, lead_pos + 3 + remote_comment.len());

    let rebased_cursor =
        rebase_cursor_against_remote_edit(lead_pos + 9, 0, 0, remote_comment.len());
    assert_eq!(rebased_cursor, lead_pos + 9 + remote_comment.len());

    let outcome = rebase_pending_local_edits_against_remote(
        &IncomingRemoteEdit {
            remote_source: &remote_source,
            relative_path: "main.tona",
            remote_revision: 2,
            author_peer_id: "peer_remote",
            local_peer_id: "peer_local",
            start_byte: 0,
            end_byte: 0,
            replacement_len: remote_comment.len(),
        },
        lead_pos + 9,
        &local_pending,
    );

    assert_eq!(outcome.acked_op_ids.len(), 0);
    assert_eq!(outcome.rebased_pending_edits.len(), 1);
    assert_eq!(outcome.rebased_pending_edits[0].base_revision, 2);
    assert_eq!(
        outcome.rebased_pending_edits[0].start_byte,
        lead_pos + remote_comment.len()
    );
    assert_eq!(
        outcome.composed_source,
        "// collab\nbpm: 120\nlead = PolySynth()\n"
    );

    // When the server echoes local peer's own edit back, the pending entry is retired cleanly
    let echo = rebase_pending_local_edits_against_remote(
        &IncomingRemoteEdit {
            remote_source: &outcome.composed_source,
            relative_path: "main.tona",
            remote_revision: 3,
            author_peer_id: "peer_local",
            local_peer_id: "peer_local",
            start_byte: outcome.rebased_pending_edits[0].start_byte,
            end_byte: outcome.rebased_pending_edits[0].end_byte,
            replacement_len: "PolySynth".len(),
        },
        outcome.rebased_cursor_byte,
        &outcome.rebased_pending_edits,
    );
    assert_eq!(echo.acked_op_ids, vec![String::from("local_op_1")]);
    assert_eq!(echo.rebased_pending_edits.len(), 0);
}

#[test]
fn m39_10_hover_info_and_go_to_definition_resolve_modules_params_vars_and_sections() {
    let script = concat!(
        "bpm: 128\n",
        "lead = PolySynth(cutoff: 1400hz, res: 0.35)\n",
        "my_fx = Reverb(mix: 0.25)\n",
        "\n",
        "#drop 4bars {\n",
        "    lead [C4 Eb4 G4 Bb4]\n",
        "}\n",
        "\n",
        "song {\n",
        "    #drop x2\n",
        "}\n",
    );

    // 1. Hover on DSP module `PolySynth`
    let synth_col = script
        .lines()
        .nth(1)
        .expect("line 2")
        .find("PolySynth")
        .expect("PolySynth");
    let mod_hover = get_hover_info(script, 2, synth_col + 2).expect("PolySynth hover");
    assert!(
        mod_hover
            .title
            .as_deref()
            .is_some_and(|t| t.contains("PolySynth")),
        "Unexpected module hover title: {mod_hover:?}"
    );
    assert!(mod_hover.contents.contains("Parameters:"));

    // 2. Hover on parameter `cutoff` inside `PolySynth(...)` includes range & units
    let cutoff_col = script
        .lines()
        .nth(1)
        .expect("line 2")
        .find("cutoff")
        .expect("cutoff");
    let param_hover = get_hover_info(script, 2, cutoff_col + 2).expect("cutoff param hover");
    assert!(
        param_hover
            .title
            .as_deref()
            .is_some_and(|t| t.contains("cutoff")),
        "Unexpected param hover: {param_hover:?}"
    );
    assert!(param_hover.contents.contains("Range:"));

    // 3. Hover on user variable `lead` inside `#drop` points to declaration line 2
    let lead_use_col = script
        .lines()
        .nth(5)
        .expect("line 6")
        .find("lead")
        .expect("lead use");
    let var_hover = get_hover_info(script, 6, lead_use_col + 1).expect("lead var hover");
    assert!(var_hover.contents.contains("PolySynth"));
    assert!(var_hover.contents.contains("line 2:"));

    // 4. Go-to-Definition on `lead` inside `#drop` jumps to line 2
    let lead_def = find_definition_span(script, 6, lead_use_col + 2).expect("lead definition");
    assert_eq!(lead_def.symbol, "lead");
    assert_eq!(lead_def.line, 2);
    assert_eq!(lead_def.column, 1);

    // 5. Go-to-Definition on `#drop` inside `song {}` jumps to line 5
    let drop_ref_col = script
        .lines()
        .nth(9)
        .expect("line 10")
        .find("#drop")
        .expect("#drop ref");
    let drop_def = find_definition_span(script, 10, drop_ref_col + 2).expect("#drop definition");
    assert_eq!(drop_def.symbol, "#drop");
    assert_eq!(drop_def.kind, "section");
    assert_eq!(drop_def.line, 5);

    // 6. Symbol lookup for `my_fx` jumps to line 3
    let fx_def = find_definition_for_symbol(script, "my_fx").expect("my_fx definition");
    assert_eq!(fx_def.line, 3);
    assert_eq!(fx_def.symbol, "my_fx");
}

#[test]
fn m39_10_collab_manager_broadcasts_agent_stream_delta_and_cancel_events() {
    let (_dir, manager) = make_temp_manager();
    let hash = "m3910stream1";
    let (_sub_id, _view, rx) = manager
        .subscribe_session_with_id(hash)
        .expect("subscribe session");

    let delta_ev = AgentStreamEvent::TextDelta {
        text: String::from("Sculpting warm 303 filter sweep..."),
    };
    let proto_delta = manager
        .broadcast_agent_stream(hash, "req_m39_10_1", &delta_ev)
        .expect("broadcast delta");
    assert!(format!("{proto_delta:?}").contains("req_m39_10_1"));

    let cancel_ev = AgentStreamEvent::TurnError {
        message: String::from("Cancelled by user"),
    };
    let _proto_cancel = manager
        .broadcast_agent_stream(hash, "req_m39_10_1", &cancel_ev)
        .expect("broadcast cancel");

    let first = rx.try_recv().expect("first ws event");
    assert!(
        matches!(first, CollabServerEvent::AgentStream { ref request_id, ref chunk, is_done: false, error: None }
            if request_id == "req_m39_10_1" && chunk.contains("303 filter sweep")),
        "Expected live AgentStream delta, got: {first:?}"
    );
    let second = rx.try_recv().expect("second ws event");
    assert!(
        matches!(second, CollabServerEvent::AgentStream { ref request_id, is_done: true, error: Some(ref err), .. }
            if request_id == "req_m39_10_1" && err.contains("Cancelled")),
        "Expected AgentStream cancel completion, got: {second:?}"
    );
}

#[test]
fn m39_10_live_ws_server_enforces_viewer_rbac_and_capability_token_validation() {
    let (_dir, manager) = make_temp_manager();
    let hash = "m3910wsrbac";
    let init_src = "bpm: 120\nlead = PolySynth()\n";
    let _created = manager
        .create_or_get_session(Some(hash), Some("Live WS RBAC"), Some(init_src))
        .expect("create ws session");

    let mut server = CollabServerHandle::spawn("127.0.0.1:0", manager.clone())
        .expect("spawn CollabServerHandle");

    // 1. Connect WebSocket client with `?role=viewer`
    let viewer_ws_url = format!("{}?role=viewer", server.ws_session_url(hash));
    let (mut viewer_ws, _resp) =
        tungstenite::connect(&viewer_ws_url).expect("connect viewer websocket");
    let init_msg = viewer_ws.read().expect("initial SessionState frame");
    assert!(init_msg.is_text());

    // Viewer attempts a SurgicalEdit over live WS -> must receive PermissionDenied!
    let viewer_edit_json = serde_json::json!({
        "type": "surgical_edit",
        "role": "producer",
        "op": {
            "base_revision": 1,
            "peer_id": "ws_viewer",
            "relative_path": "main.tona",
            "start_byte": 5,
            "end_byte": 8,
            "replacement_text": "140",
            "description": "unauthorized ws edit"
        }
    })
    .to_string();
    viewer_ws
        .send(tungstenite::Message::Text(viewer_edit_json.into()))
        .expect("send viewer surgical_edit");
    let reply_frame = viewer_ws
        .read()
        .expect("read viewer permission_denied reply");
    let reply_text = reply_frame.into_text().expect("text frame");
    let parsed_reply: CollabServerEvent =
        serde_json::from_str(&reply_text).expect("parse CollabServerEvent");
    assert!(
        matches!(parsed_reply, CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer()),
        "Expected live WS PermissionDenied for viewer, got: {parsed_reply:?}"
    );

    // 2. Connect Producer WS client and try forged CapabilityToken -> must receive PermissionDenied!
    let prod_ws_url = server.ws_session_url(hash);
    let (mut prod_ws, _resp2) =
        tungstenite::connect(&prod_ws_url).expect("connect producer websocket");
    let _init2 = prod_ws.read().expect("initial SessionState frame 2");
    let valid_token = manager.mint_capability_token(hash, SessionRole::Producer, 300);
    let forged_token = CapabilityToken {
        signature_hex: String::from(
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
        ..valid_token.clone()
    };
    let forged_json = serde_json::json!({
        "type": "surgical_edit",
        "capability_token": forged_token,
        "op": {
            "base_revision": 1,
            "peer_id": "ws_producer",
            "relative_path": "main.tona",
            "start_byte": 5,
            "end_byte": 8,
            "replacement_text": "140",
            "description": "forged token edit"
        }
    })
    .to_string();
    prod_ws
        .send(tungstenite::Message::Text(forged_json.into()))
        .expect("send forged token edit");
    let forged_reply_text = prod_ws
        .read()
        .expect("read forged token rejection")
        .into_text()
        .expect("forged text");
    let forged_ev: CollabServerEvent =
        serde_json::from_str(&forged_reply_text).expect("parse forged rejection");
    assert!(
        matches!(forged_ev, CollabServerEvent::PermissionDenied { .. }),
        "Expected PermissionDenied for forged CapabilityToken over WS, got: {forged_ev:?}"
    );

    // Verify source is still untouched at rev 1
    let unchanged = manager
        .create_or_get_session(Some(hash), None, None)
        .expect("inspect session");
    assert_eq!(unchanged.revision, 1);
    assert_eq!(unchanged.source, init_src);

    // 3. Producer with valid signed CapabilityToken succeeds over live WS!
    let valid_json = serde_json::json!({
        "type": "surgical_edit",
        "capability_token": valid_token,
        "op": {
            "base_revision": 1,
            "peer_id": "ws_producer",
            "relative_path": "main.tona",
            "start_byte": 5,
            "end_byte": 8,
            "replacement_text": "134",
            "description": "authorized ws edit"
        }
    })
    .to_string();
    prod_ws
        .send(tungstenite::Message::Text(valid_json.into()))
        .expect("send valid token edit");
    let ok_text = prod_ws
        .read()
        .expect("read EditApplied broadcast")
        .into_text()
        .expect("ok text");
    let ok_ev: CollabServerEvent = serde_json::from_str(&ok_text).expect("parse EditApplied");
    assert!(
        matches!(ok_ev, CollabServerEvent::EditApplied { revision: 2, ref source, .. } if source.contains("bpm: 134")),
        "Expected live WS EditApplied with bpm: 134, got: {ok_ev:?}"
    );

    assert!(viewer_ws.close(None).is_ok());
    assert!(prod_ws.close(None).is_ok());
    server.stop();
}

#[test]
fn m39_10_live_ws_server_blocks_peerless_and_comment_rbac_bypass_for_registered_viewer() {
    let (_dir, manager) = make_temp_manager();
    let hash = "m3910peerless";
    let init_src = "bpm: 120\nlead = PolySynth()\n";
    let _created = manager
        .create_or_get_session(Some(hash), Some("Peerless RBAC"), Some(init_src))
        .expect("create ws session");
    manager
        .set_peer_session_role(hash, "registered_viewer", SessionRole::ReadOnlyViewer)
        .expect("register viewer role");

    let mut server =
        CollabServerHandle::spawn("127.0.0.1:0", manager).expect("spawn CollabServerHandle");

    // 1. Registered ReadOnlyViewer connects WITHOUT `?role=viewer` and sends CreateCommentPin directly
    let ws_url = server.ws_session_url(hash);
    let (mut direct_ws, _resp1) = tungstenite::connect(&ws_url).expect("connect direct viewer ws");
    let _init1 = direct_ws.read().expect("initial SessionState frame");

    let make_comment_pin_frame = |id: &str, author_peer_id: &str, line: u32| -> String {
        serde_json::to_string(&CollabClientMessage::CreateCommentPin {
            thread: Box::new(tonalang::collab::CommentThread {
                id: String::from(id),
                session_hash: String::from(hash),
                author_peer_id: String::from(author_peer_id),
                author_name: String::from("Viewer"),
                author_color: String::from("#38BDF8"),
                created_at_ms: 1_700_000_000_000_u64,
                anchor: tonalang::collab::CommentAnchor::CodeSpan {
                    relative_file_path: String::from("main.tona"),
                    start_line: line,
                    end_line: line,
                },
                anchor_beat: 0.0,
                audio_preview_id: None,
                preview_sha256: None,
                preview_pcm: Vec::new(),
                file_path: Some(String::from("main.tona")),
                line: Some(line),
                track_id: None,
                bar_beat: None,
                element_kind: None,
                element_id: None,
                device_id: None,
                status: tonalang::collab::CommentStatus::Open,
                messages: Vec::new(),
                awaiting_producer_agent_approval: false,
                agent_invocation_count: 0,
            }),
        })
        .expect("serialize CreateCommentPin")
    };

    let comment_pin_frame = make_comment_pin_frame("pin_bypass_1", "registered_viewer", 1);
    direct_ws
        .send(tungstenite::Message::Text(comment_pin_frame.into()))
        .expect("send create_comment_pin");
    let pin_reply: CollabServerEvent = serde_json::from_str(
        direct_ws
            .read()
            .expect("read create_comment_pin reply")
            .into_text()
            .expect("pin reply text")
            .as_str(),
    )
    .expect("parse pin reply");
    assert!(
        matches!(pin_reply, CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer()),
        "Expected PermissionDenied for CreateCommentPin by registered ReadOnlyViewer without ?role=viewer, got: {pin_reply:?}"
    );

    // 2. Registered ReadOnlyViewer joins without `?role=viewer` or frame `"role"`, then sends peerless frames:
    //    ResolveCommentThread, RemoteVstCommand, and spoofed-author CreateCommentPin -> ALL must be PermissionDenied!
    let (mut joined_ws, _resp2) = tungstenite::connect(&ws_url).expect("connect joined viewer ws");
    let _init2 = joined_ws.read().expect("initial SessionState frame 2");

    let read_next_non_presence_event = |ws: &mut tungstenite::WebSocket<
        tungstenite::stream::MaybeTlsStream<std::net::TcpStream>,
    >|
     -> CollabServerEvent {
        for _ in 0..8 {
            let txt = ws
                .read()
                .expect("read ws reply")
                .into_text()
                .expect("reply text");
            let ev: CollabServerEvent = serde_json::from_str(txt.as_str()).expect("parse reply");
            if !matches!(ev, CollabServerEvent::PeerPresenceUpdated { .. }) {
                return ev;
            }
        }
        panic!("Did not receive non-presence CollabServerEvent within 8 frames");
    };

    let join_frame = serde_json::json!({
        "type": "join",
        "peer_id": "registered_viewer",
        "display_name": "Read Only Guest",
        "color_hex": "#94A3B8"
    })
    .to_string();
    joined_ws
        .send(tungstenite::Message::Text(join_frame.into()))
        .expect("send join");
    let _join_reply = read_next_non_presence_event(&mut joined_ws);

    let resolve_frame = serde_json::json!({
        "type": "resolve_comment_thread",
        "thread_id": "pin_bypass_1"
    })
    .to_string();
    joined_ws
        .send(tungstenite::Message::Text(resolve_frame.into()))
        .expect("send resolve_comment_thread");
    let resolve_reply = read_next_non_presence_event(&mut joined_ws);
    assert!(
        matches!(resolve_reply, CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer()),
        "Expected PermissionDenied for peerless ResolveCommentThread, got: {resolve_reply:?}"
    );

    let vst_frame = serde_json::json!({
        "type": "remote_vst_command",
        "plugin_id": "vst_synth_1",
        "command_json": "{\"param\":0,\"value\":0.9}"
    })
    .to_string();
    joined_ws
        .send(tungstenite::Message::Text(vst_frame.into()))
        .expect("send remote_vst_command");
    let vst_reply = read_next_non_presence_event(&mut joined_ws);
    assert!(
        matches!(vst_reply, CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer()),
        "Expected PermissionDenied for peerless RemoteVstCommand, got: {vst_reply:?}"
    );

    let spoofed_pin_frame = make_comment_pin_frame("pin_spoofed_2", "spoofed_producer", 2);
    joined_ws
        .send(tungstenite::Message::Text(spoofed_pin_frame.into()))
        .expect("send spoofed create_comment_pin");
    let spoofed_reply = read_next_non_presence_event(&mut joined_ws);
    assert!(
        matches!(spoofed_reply, CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer()),
        "Expected PermissionDenied for spoofed-author CreateCommentPin after viewer Join, got: {spoofed_reply:?}"
    );

    assert!(direct_ws.close(None).is_ok());
    assert!(joined_ws.close(None).is_ok());
    server.stop();
}

#[test]
fn m39_9_and_m39_10_native_ffi_durable_projects_flac_stems_zip_hover_def_and_ot() {
    use tonalang::{
        ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
        workspace::export_and_bundle::{
            FLAC_STREAM_MAGIC, ZIP_LOCAL_HEADER_MAGIC, read_stems_zip_entries,
        },
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let storage = dir.path().to_path_buf();

    // 1. Create Native studio instance, exercise all 7 durable Multi-Project CRUD ops + disk persistence
    let inst1 = TonaNativeStudioInstance::new(44_100.0, storage.clone()).expect("init studio 1");
    let song_a =
        "bpm: 126\nlead = PolySynth(cutoff: 1400hz)\n\n#drop 2bars {\n  lead [C4 E4 G4 B4]\n}\n";
    let load_resp = inst1.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(song_a),
        quantized: false,
    });
    assert!(matches!(
        load_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let list_req: StudioBridgeRequest =
        serde_json::from_value(serde_json::json!({ "cmd": "list_projects" })).expect("list req");
    let list_resp = inst1.execute_command(list_req);
    assert!(matches!(list_resp, StudioBridgeResponse::ProjectsListed(_)));
    assert!(storage.join("projects_catalog.json").exists());
    assert!(storage.join("default_project.tona").exists());

    let song_b = "bpm: 138\nbass = Saw(cutoff: 420hz)\n\n#main 2bars {\n  bass [C2 ~ G1 ~]\n}\n";
    let create_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "create_project",
        "new_name": "Warehouse Bass",
        "code": song_b
    }))
    .expect("create req");
    let pid_b = match inst1.execute_command(create_req) {
        StudioBridgeResponse::ProjectCreated(payload) => {
            assert!(payload.code.contains("bpm: 138"));
            assert!(
                storage
                    .join(format!("{}.tona", payload.active_project_id))
                    .exists()
            );
            payload.active_project_id
        }
        other => panic!("Expected ProjectCreated, got {other:?}"),
    };

    let save_as_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "save_project_as",
        "new_name": "Warehouse Dub",
        "code": song_b
    }))
    .expect("save_as req");
    let pid_dub = match inst1.execute_command(save_as_req) {
        StudioBridgeResponse::ProjectSavedAs(payload) => payload.active_project_id,
        other => panic!("Expected ProjectSavedAs, got {other:?}"),
    };

    let rename_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "rename_project",
        "target_id": pid_dub,
        "new_name": "Warehouse Dub VIP"
    }))
    .expect("rename req");
    assert!(matches!(
        inst1.execute_command(rename_req),
        StudioBridgeResponse::ProjectRenamed(p) if p.project.as_ref().is_some_and(|m| m.title == "Warehouse Dub VIP")
    ));

    let import_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "import_tona_file",
        "file_path": "sunset_arp.tona",
        "code": "bpm: 112\narp = PolySynth(cutoff: 2600hz)\n#main 1bar {\n  arp [A3 C4 E4 G4]\n}\n",
        "open_as_new_project": true
    }))
    .expect("import req");
    let pid_import = match inst1.execute_command(import_req) {
        StudioBridgeResponse::TonaImported(p) => {
            assert_eq!(
                p.project.as_ref().map(|m| m.title.as_str()),
                Some("sunset arp")
            );
            p.active_project_id
        }
        other => panic!("Expected TonaImported, got {other:?}"),
    };

    // Delete `pid_import` and verify `<pid_import>.tona` removed from disk
    let delete_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "delete_project",
        "target_id": pid_import
    }))
    .expect("delete req");
    assert!(matches!(
        inst1.execute_command(delete_req),
        StudioBridgeResponse::ProjectDeleted(p) if p.deleted_project_id.as_deref() == Some(pid_import.as_str())
    ));
    assert!(!storage.join(format!("{pid_import}.tona")).exists());
    drop(inst1);

    // 2. Cold restart: brand-new TonaNativeStudioInstance reads durable projects_catalog.json + <id>.tona!
    let inst2 = TonaNativeStudioInstance::new(44_100.0, storage).expect("init studio 2");
    let switch_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "switch_project",
        "target_id": "default_project"
    }))
    .expect("switch req");
    match inst2.execute_command(switch_req) {
        StudioBridgeResponse::ProjectSwitched(p) => {
            assert!(p.code.contains("bpm: 126"));
            assert!(p.projects.iter().any(|item| item.project_id == pid_b));
            assert!(
                p.projects
                    .iter()
                    .any(|item| item.title == "Warehouse Dub VIP")
            );
        }
        other => panic!("Expected ProjectSwitched on cold restart, got {other:?}"),
    }

    // 3. Native FFI FLAC & Stems ZIP exports with mastering options (`sample_rate`, `dither`, `normalize`)
    let flac_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "export_flac_audio",
        "duration_seconds": 0.25,
        "sample_rate": 48000,
        "bit_depth": 16,
        "event": { "dither": "tpdf", "normalize": "peak_minus_1" }
    }))
    .expect("flac req");
    match inst2.execute_command(flac_req) {
        StudioBridgeResponse::FlacAudioExported {
            flac_bytes,
            sample_rate,
            dither,
            normalize,
            ..
        } => {
            assert_eq!(&flac_bytes[..4], &FLAC_STREAM_MAGIC);
            assert_eq!(sample_rate, 48_000);
            assert_eq!(dither, "tpdf");
            assert_eq!(normalize, "peak_minus_1");
        }
        other => panic!("Expected FlacAudioExported, got {other:?}"),
    }

    let zip_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "export_stems_zip",
        "duration_seconds": 0.2,
        "sample_rate": 44100,
        "bit_depth": 16,
        "format": "flac",
        "mode": "peak_minus_1"
    }))
    .expect("zip req");
    match inst2.execute_command(zip_req) {
        StudioBridgeResponse::StemsZipExported {
            zip_bytes,
            entry_names,
            ..
        } => {
            assert_eq!(&zip_bytes[..4], &ZIP_LOCAL_HEADER_MAGIC);
            let entries = read_stems_zip_entries(&zip_bytes).expect("valid zip");
            assert!(
                entries.contains_key("master.flac"),
                "entries={entry_names:?}"
            );
            assert!(entries.contains_key("lead.flac"), "entries={entry_names:?}");
        }
        other => panic!("Expected StemsZipExported, got {other:?}"),
    }

    // 4. Native FFI Rust SSOT get_hover_info, get_definition_span, and rebase_client_pending_edits
    let hover_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "get_hover_info",
            "line": 2,
            "column": 20,
            "source": song_a
        }
    }))
    .expect("hover req");
    match inst2.execute_command(hover_req) {
        StudioBridgeResponse::HoverInfo {
            found, contents, ..
        } => {
            assert!(found);
            assert!(contents.contains("Range:"));
        }
        other => panic!("Expected HoverInfo, got {other:?}"),
    }

    let def_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "get_definition_span",
            "symbol": "#drop",
            "source": song_a
        }
    }))
    .expect("def req");
    match inst2.execute_command(def_req) {
        StudioBridgeResponse::DefinitionSpan { found, definition } => {
            assert!(found);
            assert_eq!(definition.expect("def").line, 4);
        }
        other => panic!("Expected DefinitionSpan, got {other:?}"),
    }

    let base_ot = "bpm: 120\nlead = Saw()\n";
    let saw_pos = base_ot.find("Saw").expect("Saw");
    let ot_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "rebase_client_pending_edits",
            "remote_source": format!("// header\n{base_ot}"),
            "relative_path": "main.tona",
            "remote_revision": 2,
            "remote_author_peer_id": "peer_remote",
            "local_peer_id": "peer_local",
            "remote_start_byte": 0,
            "remote_end_byte": 0,
            "remote_replacement_len": 10,
            "local_cursor_byte": saw_pos + 9,
            "pending_edits": [{
                "op_id": "op_1",
                "relative_path": "main.tona",
                "base_revision": 1,
                "start_byte": saw_pos,
                "end_byte": saw_pos + 3,
                "replacement_text": "PolySynth"
            }]
        }
    }))
    .expect("ot req");
    match inst2.execute_command(ot_req) {
        StudioBridgeResponse::RebasedClientEdits { outcome } => {
            assert_eq!(
                outcome.composed_source,
                "// header\nbpm: 120\nlead = PolySynth()\n"
            );
            assert_eq!(outcome.rebased_pending_edits[0].start_byte, saw_pos + 10);
        }
        other => panic!("Expected RebasedClientEdits, got {other:?}"),
    }
}

#[test]
fn m40_9_collab_ws_sample_cas_published_broadcasts_and_enforces_rbac() {
    let (_dir, manager) = make_temp_manager();
    let hash = "m409casws01";
    let (_sub_id, _view, rx) = manager
        .subscribe_session_with_id(hash)
        .expect("subscribe session");
    let valid_sha = "a".repeat(64);
    let raw_json = serde_json::json!({
        "type": "sample_cas_published",
        "session_id": hash,
        "logical_path": "audio/custom_drop_loop.wav",
        "sha256_hex": valid_sha,
        "byte_len": 4096,
        "peer_id": "peer_a"
    });
    let parsed: CollabClientMessage =
        serde_json::from_value(raw_json).expect("deserialize sample_cas_published");

    let denied = manager
        .handle_role_checked_client_message(hash, SessionRole::ReadOnlyViewer, parsed.clone())
        .expect("viewer rbac check");
    assert!(
        matches!(denied, CollabServerEvent::PermissionDenied { .. }),
        "ReadOnlyViewer must be denied sample_cas_published, got {denied:?}"
    );
    assert!(rx.try_recv().is_err(), "denied event must not broadcast");

    let allowed = manager
        .handle_role_checked_client_message(hash, SessionRole::Producer, parsed)
        .expect("producer sample_cas_published");
    assert!(
        matches!(
            allowed,
            CollabServerEvent::SampleCasPublished {
                ref session_id,
                ref logical_path,
                ref sha256_hex,
                byte_len: 4096,
                ref peer_id,
            } if session_id == hash
                && logical_path == "audio/custom_drop_loop.wav"
                && sha256_hex == &valid_sha
                && peer_id == "peer_a"
        ),
        "Expected SampleCasPublished reply, got {allowed:?}"
    );
    let broadcast = rx.try_recv().expect("peer broadcast event");
    assert_eq!(broadcast, allowed);

    let bad_sha = CollabClientMessage::SampleCasPublished {
        session_id: Some(String::from(hash)),
        logical_path: String::from("audio/bad.wav"),
        sha256_hex: String::from("not-a-sha256"),
        byte_len: 128,
        peer_id: String::from("peer_a"),
    };
    let err_ev = manager
        .handle_role_checked_client_message(hash, SessionRole::Producer, bad_sha)
        .expect("invalid sha must return structured Error event");
    assert!(
        matches!(err_ev, CollabServerEvent::Error { .. }),
        "Expected structured Error event on invalid sha256_hex, got {err_ev:?}"
    );
}
