//! Wave R4B Gate-R Regression Suite:
//! C1 CAS Blob Oracle/Cross-Session/Upload Quota, C2 RBAC/AI Policy/Render `DoS`,
//! Role Locks & `SessionActor` Persistence/Eviction/WAL, Native Selective Undo Reset, & `.als` Import.

use std::collections::BTreeMap;

use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
use tonalang::{
    agent_tools::SharedRoomAgentPolicy,
    collab::{
        ChatMessage, CollabClientMessage, CollabIntentOp, CollabServerEvent, CollabServerHandle,
        CollabSessionManager, MultiFileSurgicalEdit, OpLogRecord, ServerEnvelope,
        SessionRejectReason, SessionRole, SessionStorageBackend, TextSpanPatch,
        compute_sha256_bytes_hex,
        ws::{CollabRestAuthContext, resolve_http_effective_role},
    },
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_offline_render::{
        OfflineRenderDefaults, OfflineRenderRequest, parse_ableton_als_to_source,
        render_offline_audio_window,
    },
    ffi_studio_state::StudioDomainEvent,
    lens::extract_document_lens,
    server_hardening::{
        ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES, ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES,
        ENV_TONA_SERVER_RENDER_RATE_LIMIT, STATUS_INSUFFICIENT_STORAGE, STATUS_TOO_MANY_REQUESTS,
    },
};

use super::{
    EphemeralServer, assert_lock_reject, edit, mgr_at, pin, temp_mgr, ws_next, ws_open, ws_send,
};

fn sine_wav(freq_hz: f32, frames: usize) -> (Vec<u8>, String) {
    let samples: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * freq_hz * (i as f32) / 48_000.0).sin() * 0.4)
        .collect();
    encode_wav_bytes(&samples, 1, 48_000, WavEncodingFormat::Pcm16)
}

#[test]
fn gate_r_r4b_group1_cas_existence_oracle_cross_session_claim_and_upload_quota() {
    let (wav_a, sha_a) = sine_wav(440.0, 480);
    let (wav_b, sha_b) = sine_wav(660.0, 480);
    let quota_str = (wav_a.len() + 64).to_string();
    let srv = EphemeralServer::spawn(
        &[],
        &[
            (ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES, &quota_str),
            (ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES, &quota_str),
        ],
    );

    // 1. PUT room_a blob succeeds.
    assert_eq!(
        srv.status(
            "PUT",
            &format!("/api/tona/blobs/{sha_a}?session_id=room_a&name=secret.wav"),
            Some(&wav_a),
            &[],
        ),
        200
    );

    // 2. Existence oracle closed: omitted session_id returns identical 403 for existing AND missing sha!
    let (st_omit_exist, _, body_omit_exist) =
        srv.req("GET", &format!("/api/tona/blobs/{sha_a}"), None, &[]);
    let (st_omit_miss, _, body_omit_miss) =
        srv.req("GET", &format!("/api/tona/blobs/{sha_b}"), None, &[]);
    assert_eq!(st_omit_exist, 403);
    assert_eq!(st_omit_miss, 403);
    assert_eq!(body_omit_exist, body_omit_miss);

    // 3. Existence oracle closed: wrong session_id returns identical 404 for existing AND missing sha!
    let (st_cross_exist, _, body_cross_exist) = srv.req(
        "GET",
        &format!("/api/tona/blobs/{sha_a}?session_id=room_b"),
        None,
        &[],
    );
    let (st_cross_miss, _, body_cross_miss) = srv.req(
        "GET",
        &format!("/api/tona/blobs/{sha_b}?session_id=room_b"),
        None,
        &[],
    );
    assert_eq!(st_cross_exist, 404);
    assert_eq!(st_cross_miss, 404);
    assert_eq!(body_cross_exist, body_cross_miss);

    // 4. Cross-session WS SampleCasPublished claim CANNOT steal room_a's blob into room_b!
    let mut ws_b = ws_open(
        &format!("ws://127.0.0.1:{}/ws/session/room_b", srv.port),
        &[],
    );
    ws_send(
        &mut ws_b,
        &CollabClientMessage::SampleCasPublished {
            session_id: Some(String::from("room_b")),
            logical_path: String::from("stolen.wav"),
            sha256_hex: sha_a.clone(),
            byte_len: wav_a.len(),
            peer_id: String::from("attacker"),
        },
    );
    let claim_ev = ws_next(&mut ws_b);
    assert!(
        matches!(claim_ev, CollabServerEvent::PermissionDenied { .. }),
        "Cross-session SampleCasPublished must be rejected, got {claim_ev:?}"
    );
    assert_eq!(
        srv.status(
            "GET",
            &format!("/api/tona/blobs/{sha_a}?session_id=room_b"),
            None,
            &[],
        ),
        404,
        "room_b must still NOT be able to read room_a's blob after failed claim"
    );

    // 5. Authorized room_a WS SampleCasPublished after PUT succeeds seamlessly!
    let mut ws_a = ws_open(
        &format!("ws://127.0.0.1:{}/ws/session/room_a", srv.port),
        &[],
    );
    ws_send(
        &mut ws_a,
        &CollabClientMessage::SampleCasPublished {
            session_id: Some(String::from("room_a")),
            logical_path: String::from("audio/rec/legit.wav"),
            sha256_hex: sha_a.clone(),
            byte_len: wav_a.len(),
            peer_id: String::from("alice"),
        },
    );
    let ok_ev = ws_next(&mut ws_a);
    assert!(
        matches!(
            ok_ev,
            CollabServerEvent::SampleCasPublished {
                ref logical_path,
                ref sha256_hex,
                ..
            } if logical_path == "audio/rec/legit.wav" && sha256_hex == &sha_a
        ),
        "Owning session SampleCasPublished after PUT must succeed, got {ok_ev:?}"
    );

    // 6. Pre-registration attack BEFORE any upload NEVER populates sample_cas_refs!
    let (_pre_dir, pre_mgr) = temp_mgr();
    let _created = pre_mgr
        .create_or_get_session(Some("pre_room"), Some("Pre"), Some("bpm: 120\n"))
        .expect("create pre_room");
    let _pre_ev = pre_mgr
        .handle_role_checked_client_message(
            "pre_room",
            SessionRole::Producer,
            CollabClientMessage::SampleCasPublished {
                session_id: Some(String::from("pre_room")),
                logical_path: String::from("pre.wav"),
                sha256_hex: sha_a.clone(),
                byte_len: wav_a.len(),
                peer_id: String::from("mallory"),
            },
        )
        .expect("pre-claim");
    assert!(
        !pre_mgr
            .session_has_sample_cas_sha("pre_room", &sha_a)
            .expect("check pre_room"),
        "Unuploaded SampleCasPublished must NEVER grant future blob read ownership"
    );

    // 7. POST /api/samples/upload requires session_id (400) AND enforces blob disk quota (507)!
    assert_eq!(
        srv.status(
            "POST",
            "/api/samples/upload?name=unscoped.wav",
            Some(&wav_a),
            &[]
        ),
        400,
        "/api/samples/upload without session_id must fail with 400"
    );
    let srv_q = EphemeralServer::spawn(
        &[],
        &[
            (ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES, &quota_str),
            (ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES, &quota_str),
        ],
    );
    assert_eq!(
        srv_q.status(
            "POST",
            "/api/samples/upload?name=take1.wav&session_id=room_u",
            Some(&wav_a),
            &[],
        ),
        200
    );
    assert_eq!(
        srv_q.status(
            "POST",
            "/api/samples/upload?name=take2.wav&session_id=room_u",
            Some(&wav_b),
            &[],
        ),
        STATUS_INSUFFICIENT_STORAGE,
        "Second /api/samples/upload exceeding quota must fail with 507"
    );
    assert!(
        !srv_q
            .data_dir
            .path()
            .join("studio/sessions_studio/room_u/samples/uploads/take2.wav")
            .exists(),
        "Quota-rejected upload must never be written to disk"
    );
}

#[test]
fn gate_r_r4b_group2_owner_spoof_dup_policy_probe_jammer_cancel_and_render_dos() {
    // 1. Registered non-owner peer CANNOT escalate via X-Tona-Role: owner; bare header on shared/registered room capped!
    let (_dir, mgr) = temp_mgr();
    let room = "r4bownerroom";
    let _v = mgr
        .create_or_get_session(Some(room), Some("Owner Room"), Some("bpm: 120\n"))
        .expect("create");
    mgr.set_peer_session_role(room, "alice", SessionRole::Owner)
        .expect("set alice");
    mgr.set_peer_session_role(room, "bob", SessionRole::Producer)
        .expect("set bob");
    mgr.set_peer_session_role(room, "jam", SessionRole::Jammer)
        .expect("set jam");
    mgr.set_peer_session_role(room, "view", SessionRole::ReadOnlyViewer)
        .expect("set view");

    let owner_hdr = CollabRestAuthContext {
        role_headers: vec![String::from("owner")],
        ..CollabRestAuthContext::default()
    };
    assert_eq!(
        resolve_http_effective_role(&mgr, room, "", r#"{"peer_id":"bob"}"#, &owner_hdr)
            .expect("bob role"),
        Some(SessionRole::Producer)
    );
    assert_eq!(
        resolve_http_effective_role(&mgr, room, "", r#"{"peer_id":"jam"}"#, &owner_hdr)
            .expect("jam role"),
        Some(SessionRole::Jammer)
    );
    assert_eq!(
        resolve_http_effective_role(&mgr, room, "", r#"{"peer_id":"view"}"#, &owner_hdr)
            .expect("view role"),
        Some(SessionRole::ReadOnlyViewer)
    );
    // Unknown caller with bare X-Tona-Role: owner on registered room CANNOT claim Owner!
    assert_eq!(
        resolve_http_effective_role(&mgr, room, "", r#"{"prompt":"hi"}"#, &owner_hdr)
            .expect("anon owner spoof"),
        Some(SessionRole::Producer)
    );
    // Registered Owner peer_id -> Owner!
    assert_eq!(
        resolve_http_effective_role(&mgr, room, "", r#"{"peer_id":"alice"}"#, &owner_hdr)
            .expect("alice owner"),
        Some(SessionRole::Owner)
    );
    // Valid signed Owner CapabilityToken -> Owner!
    let owner_cap = mgr.mint_capability_token(room, SessionRole::Owner, 300);
    let cap_auth = CollabRestAuthContext {
        capability_headers: vec![serde_json::to_string(&owner_cap).expect("ser cap")],
        ..CollabRestAuthContext::default()
    };
    assert_eq!(
        resolve_http_effective_role(&mgr, room, "", r#"{"prompt":"hi"}"#, &cap_auth)
            .expect("cap owner"),
        Some(SessionRole::Owner)
    );

    // 2. Live HTTP tests: duplicate X-Tona-Agent-Room-Policy, poisoned CommandSessionProbe, Jammer bans, /api/agent/cancel RBAC, Render DoS!
    let srv = EphemeralServer::spawn(&[], &[(ENV_TONA_SERVER_RENDER_RATE_LIMIT, "2")]);
    let ct = ("Content-Type", "application/json");

    // Duplicate X-Tona-Agent-Room-Policy headers: everyone + disabled -> 403!
    let chat_body = br#"{"prompt":"hi","session_id":"r4bdup01"}"#;
    assert_eq!(
        srv.status(
            "POST",
            "/api/agent/chat",
            Some(chat_body),
            &[
                ct,
                ("X-Tona-Agent-Room-Policy", "everyone"),
                ("X-Tona-Agent-Room-Policy", "disabled"),
            ],
        ),
        403
    );
    // Type-poisoned `"s": 123` MUST NOT drop `"agent_room_policy": "disabled"` in CommandSessionProbe!
    let poisoned_cmd =
        br#"{"cmd":"run_co_producer_agent","prompt":"hi","s":123,"agent_room_policy":"disabled"}"#;
    assert_eq!(
        srv.status(
            "POST",
            "/api/tona/command?session_id=r4bdup01",
            Some(poisoned_cmd),
            &[ct]
        ),
        403
    );
    // Duplicate body keys `agent_room_policy: disabled` + `everyone` MUST fail closed (403)!
    let dup_body_cmd = br#"{"cmd":"run_co_producer_agent","prompt":"hi","agent_room_policy":"disabled","agent_room_policy":"everyone"}"#;
    assert_eq!(
        srv.status(
            "POST",
            "/api/tona/command?session_id=r4bdup01",
            Some(dup_body_cmd),
            &[ct]
        ),
        403
    );

    // Seed session for Jammer destructive-edit tests.
    let seed_cmd = br#"{"cmd":"load_script","code":"bpm: 124\nbass = Saw(cutoff: 400hz)\nlead = PolySynth(cutoff: 1000hz)\n","quantized":false}"#;
    assert_eq!(
        srv.status(
            "POST",
            "/api/tona/command?session_id=r4bjam01",
            Some(seed_cmd),
            &[ct]
        ),
        200
    );
    let jam_hdrs = [ct, ("X-Tona-Role", "jammer")];
    for forbidden_jammer_cmd in [
        r#"{"cmd":"jj_checkout_revision","target_rev":"rev1"}"#,
        r#"{"cmd":"import_tona_file","code":"bpm: 120\n"}"#,
        r#"{"cmd":"import_seekable_tona_bundle_v3","bundle_bytes":[1,2,3]}"#,
        r#"{"cmd":"import_als_xml","als_xml":"<Ableton/>"}"#,
        r#"{"cmd":"import_midi_bytes","midi_bytes":[77,84,104,100]}"#,
        r#"{"cmd":"switch_project","project_id":"other"}"#,
        r#"{"cmd":"create_project","title":"other"}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"jj_undo"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"jj_redo"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"delete_track","track_id":"bass"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"reset_project_to_starter"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"apply_workspace_file_edit","relative_path":"main.tona","content":"bpm: 124\nlead = PolySynth(cutoff: 1000hz)\n"}}"#,
        r#"{"cmd":"collab_surgical_edit","session_hash":"r4bjam01","op":{"peer_id":"@jam","base_revision":1,"start_byte":0,"end_byte":72,"replacement_text":"","description":"wipe"}}"#,
    ] {
        assert_eq!(
            srv.status(
                "POST",
                "/api/tona/command?session_id=r4bjam01",
                Some(forbidden_jammer_cmd.as_bytes()),
                &jam_hdrs,
            ),
            403,
            "Jammer must be blocked from {forbidden_jammer_cmd}"
        );
    }

    // POST /api/agent/cancel RBAC: ReadOnlyViewer & CommentOnly -> 403; Producer -> 200!
    let cancel_body = br#"{"session_id":"r4bjam01","request_id":"turn_1"}"#;
    for role in ["viewer", "comment_only"] {
        assert_eq!(
            srv.status(
                "POST",
                "/api/agent/cancel",
                Some(cancel_body),
                &[ct, ("X-Tona-Role", role)],
            ),
            403,
            "Role {role} must be denied /api/agent/cancel"
        );
    }
    assert_eq!(
        srv.status(
            "POST",
            "/api/agent/cancel",
            Some(cancel_body),
            &[ct, ("X-Tona-Role", "producer")],
        ),
        200
    );

    // Render DoS bounds: ALL render/export commands reject excessive duration / beat windows / frames (400)!
    let srv_bounds = EphemeralServer::spawn(&[], &[(ENV_TONA_SERVER_RENDER_RATE_LIMIT, "20")]);
    for bad_render in [
        r#"{"cmd":"render_offline_audio","start_beat":0,"end_beat":99999}"#,
        r#"{"cmd":"render_mastered_offline_audio","duration_seconds":999.0}"#,
        r#"{"cmd":"export_flac_audio","duration_seconds":999.0}"#,
        r#"{"cmd":"export_stems_zip","duration_seconds":999.0}"#,
        r#"{"cmd":"export_video","start_beat":0,"end_beat":99999}"#,
        r#"{"cmd":"step_audio_and_capture_telemetry","frames":99999999}"#,
    ] {
        assert_eq!(
            srv_bounds.status(
                "POST",
                "/api/tona/command?session_id=r4bjam01",
                Some(bad_render.as_bytes()),
                &[ct],
            ),
            400,
            "Unbounded render command must fail with 400: {bad_render}"
        );
    }

    // Rate-limited render commands include StepAudio, GetMipmap, RenderVideoStageFrame, and DispatchStudioEvent bounce/freeze/consolidate/comp!
    for rate_limited_json in [
        r#"{"cmd":"step_audio_and_capture_telemetry","frames":256}"#,
        r#"{"cmd":"get_mipmap_waveform_pyramid","track_id":"bass","duration_beats":4.0}"#,
        r#"{"cmd":"render_video_stage_frame","width":64,"height":64}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"bounce_in_place","track_id":"bass"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"freeze_track","track_id":"bass"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"consolidate_selection"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"render_comp_takes","track_id":"bass"}}"#,
    ] {
        let req: StudioBridgeRequest =
            serde_json::from_str(rate_limited_json).expect("parse render cmd");
        assert!(
            req.is_server_rate_limited_render_command(),
            "Expected rate-limited render flag for {rate_limited_json}"
        );
    }
    let step_small = br#"{"cmd":"step_audio_and_capture_telemetry","frames":128}"#;
    let _s1 = srv.status(
        "POST",
        "/api/tona/command?session_id=r4bjam01",
        Some(step_small),
        &[ct],
    );
    let _s2 = srv.status(
        "POST",
        "/api/tona/command?session_id=r4bjam01",
        Some(step_small),
        &[ct],
    );
    assert_eq!(
        srv.status(
            "POST",
            "/api/tona/command?session_id=r4bjam01",
            Some(step_small),
            &[ct]
        ),
        STATUS_TOO_MANY_REQUESTS,
        "Exhausting render window via StepAudioAndCaptureTelemetry must return 429"
    );

    // Hard cap inside ffi_offline_render clamps extreme beat windows safely without OOM!
    let tiny_src = r#"bpm: 120
bass = Saw(cutoff: 400hz)
#main 1bar { bass [C2 _ _ _] }
"#;
    let lens = extract_document_lens(tiny_src);
    let empty_bank = BTreeMap::new();
    let payload = render_offline_audio_window(
        tiny_src,
        &lens,
        &empty_bank,
        OfflineRenderDefaults {
            sample_rate: 8_000.0,
            bpm: 120.0,
        },
        OfflineRenderRequest {
            duration_seconds: Some(0.1),
            sample_rate: Some(u32::MAX),
            start_beat: Some(1.0e9),
            end_beat: Some(2.0e9),
            ..OfflineRenderRequest::default()
        },
    );
    assert!(payload.sample_rate <= 192_000);
    assert!(payload.duration_seconds <= 120.0);
}

#[test]
fn gate_r_r4b_group3_role_locks_stale_ot_brace_nested_mix_empty_peer_and_persistence() {
    let (_dir, mgr) = temp_mgr();
    let hash = "r4blocks0001";
    let src = concat!(
        "bpm: 124\n",
        "// role_lock: bass @alice\n",
        "// role_lock: pad locked\n",
        "// role_lock: ghost @\n",
        "bass = Saw {\n",
        "    cutoff: lfo(\n",
        "        rate: 2hz\n",
        "    )\n",
        "}\n",
        "pad = PolySynth(cutoff: 900hz)\n",
        "ghost = Saw(cutoff: 300hz)\n",
        "lead = PolySynth(cutoff: 1200hz)\n",
        "mix {\n",
        "    bass reverb: -12db\n",
        "    bass color: #amber\n",
        "}\n",
    );
    let _view = mgr
        .create_or_get_session(Some(hash), Some("Locks"), Some(src))
        .expect("create");
    mgr.set_peer_session_role(hash, "@owner", SessionRole::Owner)
        .expect("owner");
    mgr.set_peer_session_role(hash, "@bob", SessionRole::Producer)
        .expect("bob");
    mgr.set_peer_session_role(hash, "@jam", SessionRole::Jammer)
        .expect("jam");

    // 1. Appending `// role_lock: bass @bob` bypass rejected on BOTH SurgicalEdit AND SessionActor!
    let hijack_se = mgr
        .apply_surgical_edit_with_role(
            hash,
            edit("@bob", 1, src.len(), src.len(), "// role_lock: bass @bob\n"),
            Some(SessionRole::Producer),
        )
        .expect("hijack se");
    assert_lock_reject(&hijack_se, "bass");
    let hijack_op = mgr
        .submit_session_op_with_role(
            hash,
            OpLogRecord::new_span_patch(
                "op_hijack_rl",
                "@bob",
                1,
                TextSpanPatch::new(src.len(), src.len(), "// role_lock: bass @bob\n"),
            ),
            Some(SessionRole::Producer),
        )
        .expect("hijack op");
    assert!(matches!(
        hijack_op,
        ServerEnvelope::Reject {
            reason: SessionRejectReason::TrackLockedByPeer { ref track_id, .. },
            ..
        } if track_id == "bass"
    ));

    // 2. Non-owner CANNOT mutate `// role_lock: pad locked`, while Owner CAN!
    let pad_rl = "// role_lock: pad locked";
    let pad_pos = src.find(pad_rl).expect("pad locked");
    let non_owner_pad = mgr
        .apply_surgical_edit_with_role(
            hash,
            edit(
                "@bob",
                1,
                pad_pos,
                pad_pos + pad_rl.len(),
                "// role_lock: pad anyone",
            ),
            Some(SessionRole::Producer),
        )
        .expect("non-owner locked");
    assert_lock_reject(&non_owner_pad, "pad");

    // 3. Brace-syntax, nested multiline `cutoff: lfo(\n rate: 2hz)`, AND `mix {}` `reverb:` / `color:` ALL reject for @bob!
    for needle in ["rate: 2hz", "reverb: -12db", "color: #amber"] {
        let pos = src.find(needle).expect(needle);
        let rej_op = mgr
            .submit_session_op_with_role(
                hash,
                OpLogRecord::new_span_patch(
                    format!("op_nest_{needle}"),
                    "@bob",
                    1,
                    TextSpanPatch::new(pos, pos + needle.len(), "rate: 9hz"),
                ),
                Some(SessionRole::Producer),
            )
            .expect("nested lock check");
        assert!(
            matches!(
                rej_op,
                ServerEnvelope::Reject {
                    reason: SessionRejectReason::TrackLockedByPeer { ref track_id, .. },
                    ..
                } if track_id == "bass"
            ),
            "Expected TrackLockedByPeer(bass) for '{needle}', got {rej_op:?}"
        );
    }

    // 4. Empty / "@" peer_id NEVER matches `// role_lock: ghost @` AND SetTrackLock(Some("")) rejects!
    let ghost_pos = src.find("300hz").expect("300hz");
    for empty_peer in ["", "@", "   "] {
        let rej = mgr
            .apply_surgical_edit(hash, edit(empty_peer, 1, ghost_pos, ghost_pos + 5, "999hz"))
            .expect("empty peer lock check");
        assert_lock_reject(&rej, "ghost");
    }
    let bad_lock = mgr
        .submit_session_op_with_role(
            hash,
            OpLogRecord::new_intent(
                "op_empty_owner",
                "@owner",
                1,
                CollabIntentOp::SetTrackLock {
                    track_id: String::from("lead"),
                    owner: Some(String::from("@")),
                },
            ),
            Some(SessionRole::Owner),
        )
        .expect("empty lock owner");
    assert!(matches!(
        bad_lock,
        ServerEnvelope::Reject {
            reason: SessionRejectReason::InvalidOperation { .. },
            ..
        }
    ));

    // 5. Stale base_revision OT bypass on MultiFileEdit (lock) AND SurgicalEdit (Jammer)!
    let (_ot_dir, ot_mgr) = temp_mgr();
    let ot_hash = "r4botbypass1";
    let ot_src = r#"bpm: 120
// role_lock: bass @alice
lead = Saw(cutoff: 500hz)
bass = Saw(cutoff: 400hz)
"#;
    let _ot_tree = ot_mgr
        .seed_multi_file_workspace(
            ot_hash,
            BTreeMap::from([(String::from("main.tona"), String::from(ot_src))]),
        )
        .expect("seed ot");
    // Rev 1 -> 2: insert comment at byte 0 shifting `lead` and `bass` forward by 30 bytes!
    let shift_prefix = "// 01234567890123456789012345\n";
    let _r2 = ot_mgr
        .apply_surgical_edit(ot_hash, edit("@alice", 1, 0, 0, shift_prefix))
        .expect("shift edit");
    let bass_v1_pos = ot_src.find("400hz").expect("400hz");
    // Stale base_revision: 1 targeting bass's rev-1 offset (which in rev-2 raw bytes points at unlocked `lead`!)
    let stale_err = ot_mgr
        .apply_multi_file_edit(
            ot_hash,
            MultiFileSurgicalEdit {
                peer_id: String::from("@bob"),
                base_revision: 1,
                relative_file_path: String::from("main.tona"),
                start_byte: bass_v1_pos,
                end_byte: bass_v1_pos + 5,
                replacement_text: String::from("999hz"),
                timestamp_us: 500_000,
            },
        )
        .expect_err("Stale base_revision MultiFileEdit shifting into locked bass must reject");
    assert!(stale_err.contains("locked"), "got {stale_err}");
    // Stale base_revision Jammer SurgicalEdit shifting onto `lead = Saw(...)` declaration to delete it!
    let lead_v1_start = ot_src.find("lead = Saw").expect("lead decl");
    let lead_v1_end = ot_src[lead_v1_start..]
        .find('\n')
        .map_or(ot_src.len(), |i| lead_v1_start + i);
    let stale_jam = ot_mgr
        .handle_role_checked_client_message(
            ot_hash,
            SessionRole::Jammer,
            CollabClientMessage::SurgicalEdit {
                op: edit("@jam", 1, lead_v1_start, lead_v1_end, ""),
            },
        )
        .expect("stale jam");
    assert!(
        matches!(
            stale_jam,
            CollabServerEvent::PermissionDenied {
                role: SessionRole::Jammer,
                ..
            }
        ),
        "Stale base_revision Jammer destructive edit must return PermissionDenied, got {stale_jam:?}"
    );

    // 6. RestoreRevision & checkout_dag_revision enforce track locks!
    let (_rst_dir, rst_mgr) = temp_mgr();
    let rst_hash = "r4brestore01";
    let rst_v1 = r#"bpm: 120
// role_lock: bass @alice
bass = Saw(cutoff: 400hz)
lead = Saw(cutoff: 800hz)
"#;
    let _r1 = rst_mgr
        .create_or_get_session(Some(rst_hash), Some("Restore"), Some(rst_v1))
        .expect("create rst");
    let b400 = rst_v1.find("400hz").expect("400hz");
    let _r2 = rst_mgr
        .apply_surgical_edit(rst_hash, edit("@alice", 1, b400, b400 + 5, "650hz"))
        .expect("alice edits bass");
    let bob_restore = rst_mgr
        .handle_role_checked_client_message(
            rst_hash,
            SessionRole::Producer,
            CollabClientMessage::RestoreRevision {
                peer_id: String::from("@bob"),
                target_revision: 1,
            },
        )
        .expect("bob restore");
    assert_lock_reject(&bob_restore, "bass");
    let bob_checkout_err = rst_mgr
        .checkout_dag_revision_as_peer(rst_hash, 1, "@bob", Some(SessionRole::Producer))
        .expect_err("Non-lock-holder checkout_dag_revision modifying locked bass must fail");
    assert!(
        bob_checkout_err.contains("locked"),
        "got {bob_checkout_err}"
    );

    // 7. Unbound WS connection rejects empty/whitespace/"@" peer_id!
    let mut ws_srv = CollabServerHandle::spawn("127.0.0.1:0", rst_mgr).expect("ws srv");
    for bad_peer in ["", "   ", "@"] {
        let mut ws = ws_open(&ws_srv.ws_session_url(rst_hash), &[]);
        ws_send(
            &mut ws,
            &CollabClientMessage::UpdateCursor {
                peer_id: String::from(bad_peer),
                cursor_byte: 2,
                active_section: None,
                active_instrument: None,
            },
        );
        let ev = ws_next(&mut ws);
        assert!(
            matches!(ev, CollabServerEvent::PermissionDenied { ref reason, .. } if reason.contains("empty peer_id")),
            "Unbound WS frame with peer_id='{bad_peer}' must be rejected, got {ev:?}"
        );
    }
    ws_srv.stop();

    // 8. HTTP ApplySurgicalEdit / LoadScript / ApplyWorkspaceSurgicalEdit enforce track locks!
    let http_srv = EphemeralServer::spawn(&[], &[]);
    let ct = ("Content-Type", "application/json");
    let seed_lock = br#"{"cmd":"load_script","code":"bpm: 120\n// role_lock: bass @alice\nbass = Saw(cutoff: 400hz)\n","quantized":false}"#;
    assert_eq!(
        http_srv.status(
            "POST",
            "/api/tona/command?session_id=httplock01",
            Some(seed_lock),
            &[ct]
        ),
        200
    );
    let bob_http_edit = br#"{"cmd":"apply_surgical_edit","start_byte":54,"end_byte":59,"replacement_text":"999hz"}"#;
    assert_eq!(
        http_srv.status(
            "POST",
            "/api/tona/command?session_id=httplock01",
            Some(bob_http_edit),
            &[ct, ("X-Tona-Peer-Id", "@bob")],
        ),
        403,
        "HTTP ApplySurgicalEdit by @bob on @alice-locked bass must fail with 403"
    );
    let bob_http_load = br#"{"cmd":"load_script","code":"bpm: 120\n// role_lock: bass @alice\nbass = Saw(cutoff: 999hz)\n","quantized":false}"#;
    assert_eq!(
        http_srv.status(
            "POST",
            "/api/tona/command?session_id=httplock01",
            Some(bob_http_load),
            &[ct, ("X-Tona-Peer-Id", "@bob")],
        ),
        403,
        "HTTP LoadScript by @bob modifying @alice-locked bass must fail with 403"
    );
    assert_eq!(
        http_srv.status(
            "POST",
            "/api/tona/command?session_id=httplock01",
            Some(bob_http_load),
            &[ct, ("X-Tona-Peer-Id", "@alice")],
        ),
        200,
        "HTTP LoadScript by lock owner @alice must succeed"
    );

    // 9. SessionActor persistence: agent_room_policy, newer chat/comments, rev-1 init, MultiFileEdit WAL+OT, & deleted track file!
    let persist_dir = tempfile::tempdir().expect("persist dir");
    let p_hash = "r4bpersist01";
    {
        let pmgr = mgr_at(persist_dir.path());
        let v = pmgr
            .create_or_get_session(
                Some(p_hash),
                Some("Persist"),
                Some(
                    r#"bpm: 120
bass = Saw(cutoff: 400hz)
"#,
                ),
            )
            .expect("create p");
        assert_eq!(v.revision, 1);
        assert_eq!(
            pmgr.session_actor(p_hash)
                .expect("actor")
                .lock()
                .expect("lock")
                .server_rev(),
            1,
            "Fresh SessionActor must initialize at rev 1 matching ActiveCollabSession"
        );
        pmgr.set_session_agent_room_policy(p_hash, SharedRoomAgentPolicy::Disabled)
            .expect("set policy");
        let _chat = pmgr
            .post_chat_message(
                p_hash,
                ChatMessage {
                    id: String::from("msg_new_1"),
                    session_hash: String::from(p_hash),
                    author_peer_id: String::from("@alice"),
                    author_name: String::from("Alice"),
                    author_color: String::from("#38BDF8"),
                    text: String::from("Don't lose this message"),
                    timestamp_ms: 500,
                    referenced_line: None,
                    referenced_track_id: None,
                },
            )
            .expect("post chat");
        let mut thread = pin("t1", p_hash, "@alice", "main.tona", 1, Some("bass"));
        thread.add_reply("r1", "@bob", "Bob", "Looks good", 600);
        thread.resolve();
        let _saved_t = pmgr.upsert_comment_pin(p_hash, thread).expect("pin");
        // Trigger a SessionActor save via submit_session_op -> MUST preserve agent_room_policy, chat, and resolved comment!
        let _op_res = pmgr
            .submit_session_op(
                p_hash,
                OpLogRecord::new_span_patch("op_p1", "@alice", 1, TextSpanPatch::new(5, 8, "128")),
            )
            .expect("submit op");
    }
    let pmgr2 = mgr_at(persist_dir.path());
    assert_eq!(
        pmgr2.session_agent_room_policy(p_hash),
        SharedRoomAgentPolicy::Disabled,
        "agent_room_policy must persist across restart (never fail open to Everyone)"
    );
    let reloaded_p = pmgr2.get_session(p_hash).expect("g").expect("exists");
    assert!(
        reloaded_p.chat_messages.iter().any(|m| m.id == "msg_new_1"),
        "SessionActor save must never erase newer chat messages"
    );
    assert!(
        reloaded_p
            .comment_threads
            .iter()
            .any(|t| t.id == "t1" && t.messages.len() >= 2),
        "SessionActor save must never regress comment thread replies"
    );

    // MultiFileEdit WAL + OpLogRecord OT sync!
    let mfe_dir = tempfile::tempdir().expect("mfe dir");
    let mfe_hash = "r4bmfewal001";
    {
        let mmgr = mgr_at(mfe_dir.path());
        let _t = mmgr
            .seed_multi_file_workspace(
                mfe_hash,
                BTreeMap::from([(
                    String::from("main.tona"),
                    String::from(
                        r#"bpm: 120
lead = Saw(cutoff: 500hz)
"#,
                    ),
                )]),
            )
            .expect("seed mfe");
        let (rev2, _) = mmgr
            .apply_multi_file_edit(
                mfe_hash,
                MultiFileSurgicalEdit {
                    peer_id: String::from("@alice"),
                    base_revision: 1,
                    relative_file_path: String::from("main.tona"),
                    start_byte: 0,
                    end_byte: 0,
                    replacement_text: String::from("// header\n"),
                    timestamp_us: 1000,
                },
            )
            .expect("mfe insert");
        assert_eq!(rev2, 2);
        let wal = mmgr.storage().read_wal_entries(mfe_hash).expect("read wal");
        assert!(
            wal.iter().any(|e| e.revision == 2),
            "MultiFileEdit must append a durable WAL entry"
        );
        // Stale base_rev=1 SessionActor edit targeting "500hz" MUST rebase across MultiFileEdit's 10-byte prefix!
        let pos500 = r#"bpm: 120
lead = Saw(cutoff: 500hz)
"#
        .find("500hz")
        .expect("500hz");
        let rebased_env = mmgr
            .submit_session_op(
                mfe_hash,
                OpLogRecord::new_span_patch(
                    "op_after_mfe",
                    "@bob",
                    1,
                    TextSpanPatch::new(pos500, pos500 + 5, "900hz"),
                ),
            )
            .expect("rebased op");
        assert!(matches!(rebased_env, ServerEnvelope::OpCommitted(_)));
        let final_src = mmgr.get_session(mfe_hash).expect("g").expect("p").source;
        assert!(final_src.contains("// header\n") && final_src.contains("900hz"));
    }

    // Deleted track file MUST NOT resurrect after restart at non-checkpoint revision!
    let del_dir = tempfile::tempdir().expect("del dir");
    let del_hash = "r4bdeltrack1";
    {
        let dmgr = mgr_at(del_dir.path());
        let _t = dmgr
            .seed_multi_file_workspace(
                del_hash,
                BTreeMap::from([
                    (String::from("main.tona"), String::from("bpm: 120\n")),
                    (
                        String::from("tracks/bass.tona"),
                        String::from("bass = Saw()\n"),
                    ),
                ]),
            )
            .expect("seed del");
        let only_main = BTreeMap::from([(String::from("main.tona"), String::from("bpm: 120\n"))]);
        dmgr.try_sync_authoritative_workspace_files(
            del_hash,
            "bpm: 120\n",
            &only_main,
            "Delete bass track",
        )
        .expect("delete track sync");
    }
    let dmgr2 = mgr_at(del_dir.path());
    let after_del = dmgr2.get_session(del_hash).expect("g").expect("p");
    assert!(
        !after_del.files.contains_key("tracks/bass.tona"),
        "Deleted track file must never resurrect after restart: {:?}",
        after_del.files.keys().collect::<Vec<_>>()
    );

    // Eviction while actor holds an active reference skips evicting the in-flight session!
    let ev_dir = tempfile::tempdir().expect("ev dir");
    let ev_mgr = CollabSessionManager::with_max_resident_sessions(
        SessionStorageBackend::new(ev_dir.path(), None).expect("s"),
        1,
    );
    let _e1 = ev_mgr
        .try_create_or_get_session(Some("ev_inflight"), Some("Inflight"), Some("bpm: 120\n"))
        .expect("e1");
    {
        let _held_actor = ev_mgr.session_actor("ev_inflight").expect("hold actor");
        let evict_err = ev_mgr
            .try_create_or_get_session(Some("ev_other"), Some("Other"), Some("bpm: 130\n"))
            .expect_err(
                "Eviction must skip a session whose SessionActor is actively held in-flight",
            );
        assert!(evict_err.to_string().contains("limit exceeded"));
    }
    let _evict_after_drop = ev_mgr
        .try_create_or_get_session(Some("ev_other"), Some("Other"), Some("bpm: 130\n"))
        .expect("evict after actor released");
}

#[test]
fn gate_r_r4b_group4_native_ffi_selective_undo_resets_on_collab_and_jj_checkout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let inst = TonaNativeStudioInstance::new(44_100.0, dir.path().to_path_buf()).expect("studio");
    let base = r#"bpm: 120
bass = Saw(cutoff: 400hz)
lead = PolySynth(cutoff: 1000hz)
"#;
    let local_edit = r#"bpm: 120
bass = Saw(cutoff: 700hz)
lead = PolySynth(cutoff: 1000hz)
"#;
    let remote_edit = r#"bpm: 120
bass = Saw(cutoff: 700hz)
lead = PolySynth(cutoff: 1500hz)
"#;

    let _r0 = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(base),
        quantized: false,
    });
    let _r1 = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(local_edit),
        quantized: false,
    });
    let _r2 = inst.execute_command(StudioBridgeRequest::LoadRemoteScript {
        code: String::from(remote_edit),
        quantized: false,
    });

    // Switch/join a collaborative room -> MUST clear NativeSelectiveUndoHistory so subsequent
    // remote sync + JjUndo never replays stale old-room spans!
    let _join = inst.execute_command(StudioBridgeRequest::CollabCreateOrJoin {
        session_hash: Some(String::from("r4b_room_switch")),
        title: Some(String::from("Room B")),
        peer_id: String::from("@alice"),
        display_name: String::from("Alice"),
        color_hex: String::from("#38BDF8"),
    });
    let room_b_remote = r#"bpm: 120
bass = Saw(cutoff: 700hz)
lead = PolySynth(cutoff: 1600hz)
"#;
    let _rb_sync = inst.execute_command(StudioBridgeRequest::LoadRemoteScript {
        code: String::from(room_b_remote),
        quantized: false,
    });
    let after_undo = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    match after_undo {
        StudioBridgeResponse::DocumentUpdated { code, .. } => {
            assert!(
                code.contains("cutoff: 700hz") && code.contains("cutoff: 1600hz"),
                "CollabCreateOrJoin must clear stale selective undo entries from prior room, got:\n{code}"
            );
        }
        other => panic!("Expected DocumentUpdated, got {other:?}"),
    }

    // Now test JjCheckoutRevision clearing selective undo!
    let _l0 = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(base),
        quantized: false,
    });
    let _l1 = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(local_edit),
        quantized: false,
    });
    let _l2 = inst.execute_command(StudioBridgeRequest::LoadRemoteScript {
        code: String::from(remote_edit),
        quantized: false,
    });
    let _chk = inst.execute_command(StudioBridgeRequest::JjCheckoutRevision {
        target_rev: Some(String::from("nonexistent_or_head")),
    });
    let _r3 = inst.execute_command(StudioBridgeRequest::LoadRemoteScript {
        code: String::from(room_b_remote),
        quantized: false,
    });
    let after_chk = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    match after_chk {
        StudioBridgeResponse::DocumentUpdated { code, .. } => {
            assert!(
                code.contains("cutoff: 700hz") && code.contains("cutoff: 1600hz"),
                "JjCheckoutRevision must clear stale selective undo spans, got:\n{code}"
            );
        }
        other => panic!("Expected DocumentUpdated, got {other:?}"),
    }

    // And CollabRestoreRevision clearing selective undo!
    let _c0 = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(base),
        quantized: false,
    });
    let _c1 = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(local_edit),
        quantized: false,
    });
    let _c2 = inst.execute_command(StudioBridgeRequest::LoadRemoteScript {
        code: String::from(remote_edit),
        quantized: false,
    });
    let _crst = inst.execute_command(StudioBridgeRequest::CollabRestoreRevision {
        session_hash: String::from("r4b_room_switch"),
        peer_id: String::from("@alice"),
        target_revision: 1,
    });
    let _r4 = inst.execute_command(StudioBridgeRequest::LoadRemoteScript {
        code: String::from(room_b_remote),
        quantized: false,
    });
    let after_crst = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    match after_crst {
        StudioBridgeResponse::DocumentUpdated { code, .. } => {
            assert!(
                code.contains("cutoff: 700hz") && code.contains("cutoff: 1600hz"),
                "CollabRestoreRevision must clear stale selective undo spans, got:\n{code}"
            );
        }
        other => panic!("Expected DocumentUpdated, got {other:?}"),
    }
}

#[test]
fn gate_r_r4b_group5_adversarial_als_import_bounds_tempo_self_closing_attrs_entities() {
    // 1. Extreme Time/Duration/Locator values NEVER panic or OOM!
    let extreme_xml = concat!(
        r#"<Ableton><LiveSet><Tracks><MidiTrack Id="0"><Name><EffectiveName Value="CrashTest" /></Name>"#,
        r#"<MainSequencer><ClipTimeable><ArrangerAutomation><Events>"#,
        r#"<MidiClip Time="0"><Notes><KeyTracks><KeyTrack><MidiKey Value="60" /><Notes>"#,
        r#"<MidiNoteEvent Time="1e12" Duration="1e30" Velocity="100" />"#,
        r#"<MidiNoteEvent Time="1e30" Duration="1e30" Velocity="100" />"#,
        r#"<MidiNoteEvent Time="NaN" Duration="0.5" Velocity="100" />"#,
        r#"<MidiNoteEvent Time="-5" Duration="0.5" Velocity="100" />"#,
        r#"<MidiNoteEvent Time="0" Duration="0.5" Velocity="110" />"#,
        r#"</Notes></KeyTrack></KeyTracks></Notes></MidiClip>"#,
        r#"</Events></ArrangerAutomation></ClipTimeable></MainSequencer></MidiTrack></Tracks>"#,
        r#"<MasterTrack><DeviceChain><Mixer><Tempo><Manual Value="-50" /></Tempo></Mixer></DeviceChain></MasterTrack>"#,
        r#"<Locators><Locators><Locator Time="1e20" Name="Far" /></Locators></Locators>"#,
        r#"</LiveSet></Ableton>"#,
    );
    let parsed_extreme = parse_ableton_als_to_source(Some(String::from(extreme_xml)), None)
        .expect("adversarial extreme ALS must not panic or OOM");
    assert!(
        parsed_extreme.contains("bpm: 120"),
        "Negative Tempo must fall back to 120:\n{parsed_extreme}"
    );

    // 2. Tempo clamping: 9999 -> 300, 5 -> 20, self-closing <Tempo Value='128'/> -> 128 without swallowing tracks!
    for (tempo_tag, expected_bpm) in [
        (r#"<Tempo><Manual Value="9999" /></Tempo>"#, "bpm: 300"),
        (r#"<Tempo><Manual Value="5" /></Tempo>"#, "bpm: 20"),
        (r#"<Tempo DefaultValue="0" Value='128' />"#, "bpm: 128"),
    ] {
        let xml = format!(
            r#"<Ableton><LiveSet>{tempo_tag}<Tracks><MidiTrack><Name><EffectiveName Value="Synth"/></Name></MidiTrack></Tracks></LiveSet></Ableton>"#
        );
        let out = parse_ableton_als_to_source(Some(xml), None).expect("tempo clamp parse");
        assert!(
            out.contains(expected_bpm),
            "Expected '{expected_bpm}' for {tempo_tag}, got:\n{out}"
        );
    }

    // 3. Self-closing <MidiClip .../> & <AudioClip .../> do NOT swallow adjacent clips,
    //    attr prefix collision (`StartTime=` vs `Time=`, `UserName=` vs `Name=`) & single quotes work,
    //    and unescaped `&` before `&amp;` decodes cleanly (`"A & B &amp; C"` -> `"A & B & C"`)!
    let complex_xml = concat!(
        r#"<Ableton><LiveSet><Tracks>"#,
        r#"<AudioTrack Id="0"><Name><EffectiveName Value="Vox" /></Name>"#,
        r#"<DeviceChain><MainSequencer><Sample><ArrangerAutomation><Events>"#,
        r#"<AudioClip Id="1" Time="0" />"#,
        r#"<AudioClip Id="2" StartTime="99" Time='4'><CurrentStart Value='4' /><CurrentEnd Value='8' />"#,
        r#"<SampleRef><FileRef><RelativePath Value='Samples/lead_take.wav' /></FileRef></SampleRef></AudioClip>"#,
        r#"</Events></ArrangerAutomation></Sample></MainSequencer></DeviceChain></AudioTrack>"#,
        r#"<MidiTrack Id="1"><Name><EffectiveName Value="Lead" /></Name>"#,
        r#"<MainSequencer><ClipTimeable><ArrangerAutomation><Events>"#,
        r#"<MidiClip Id="10" Time="0" />"#,
        r#"<MidiClip Id="11" StartTime="80" Time='4'><Notes><KeyTracks>"#,
        r#"<KeyTrack><MidiKey Value='60' /><Notes><MidiNoteEvent StartTime="99" Time='0' Duration='1' Velocity='100' /></Notes></KeyTrack>"#,
        r#"</KeyTracks></Notes></MidiClip>"#,
        r#"</Events></ArrangerAutomation></ClipTimeable></MainSequencer></MidiTrack>"#,
        r#"</Tracks>"#,
        r#"<Locators><Locators><Locator UserName="Wrong" Name="A & B &amp; C" StartTime="99" Time='4' /></Locators></Locators>"#,
        r#"</LiveSet></Ableton>"#,
    );
    let parsed_complex = parse_ableton_als_to_source(Some(String::from(complex_xml)), None)
        .expect("complex ALS must parse");
    assert!(
        parsed_complex.contains("\"Samples/lead_take.wav\""),
        "Self-closing AudioClip must not swallow following AudioClip:\n{parsed_complex}"
    );
    let vox_bar_2 = parsed_complex.lines().any(|line| {
        let toks: Vec<&str> = line.split_whitespace().collect();
        toks.len() >= 3
            && toks[0] == "vox"
            && toks[1] == "2"
            && toks[2] == "\"Samples/lead_take.wav\""
    });
    assert!(
        vox_bar_2,
        "StartTime='99' must not shadow Time='4' on AudioClip:\n{parsed_complex}"
    );
    assert!(
        parsed_complex.contains("marker 2 \"A & B & C\""),
        "Expected unescaped 'A & B & C' at bar 2 (ignoring UserName & StartTime), got:\n{parsed_complex}"
    );
    assert!(
        parsed_complex.contains("lead ["),
        "Self-closing MidiClip must not swallow following MidiClip:\n{parsed_complex}"
    );
    assert!(
        !parsed_complex.contains("Wrong"),
        "UserName attribute must not shadow Name attribute:\n{parsed_complex}"
    );
    assert_eq!(
        compute_sha256_bytes_hex(b"ok").len(),
        64,
        "sanity check sha helper"
    );
}
