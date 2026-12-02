use super::*;

#[test]
fn gate_r_p0_1_non_ascii_concurrent_edit_no_panic_and_multiline_track_lock() {
    let (_dir, mgr) = temp_mgr();
    let hash = "p01utf8lock01";
    let initial = concat!(
        "// 🎵 Café — Synth — 日本語\n",
        "bpm: 128\n",
        "// role_lock: lead @alice\n",
        "drums = Drum(#kick, punch: 0.70)\n",
        "lead = PolySynth(cutoff: 1000hz)\n",
    );
    let r1 = mgr
        .create_or_get_session(Some(hash), Some("UTF-8 & Lock"), Some(initial))
        .expect("create")
        .revision;

    // 1. Peer A inserts multi-byte UTF-8 text + emoji at byte 0 advancing rev 1 -> 2.
    let ev_a = mgr
        .apply_surgical_edit(hash, edit("@alice", r1, 0, 0, "// 日本語🔥\n"))
        .expect("peer A edit");
    assert!(matches!(
        ev_a,
        CollabServerEvent::EditApplied { revision: 2, .. }
    ));

    // 2. Stale Peer B edit must rebase FIRST, clamp safely, and reject on @alice lock (no panic/poison).
    let c0 = initial.find("1000hz").expect("1000hz");
    let ev_b = mgr
        .apply_surgical_edit(hash, edit("@bob", r1, c0, c0 + 6, "2400hz"))
        .expect("stale edit must not panic");
    assert_lock_reject(&ev_b, "lead");

    // 3. Direct mid-char UTF-8 byte offset inside '🎵' clamps cleanly to valid UTF-8 boundaries.
    let cur = mgr.get_session(hash).expect("g").expect("p");
    let mpos = cur.source.find('🎵').expect("emoji");
    let ev_mid = mgr
        .apply_surgical_edit(
            hash,
            edit("@alice", cur.revision, mpos + 1, mpos + 2, "note"),
        )
        .expect("mid-char UTF-8 offset clamps cleanly");
    assert!(matches!(ev_mid, CollabServerEvent::EditApplied { .. }));

    // 4. Multi-line edit starting on UNLOCKED `drums` and spanning into LOCKED `lead` MUST reject!
    let cur2 = mgr.get_session(hash).expect("g").expect("p");
    let d0 = cur2.source.find("drums =").expect("drums");
    let repl = r#"drums = Drum(#kick, punch: 0.9)
lead = PolySynth(cutoff: 4000hz)
"#;
    let bypass = mgr
        .apply_surgical_edit(
            hash,
            edit("@bob", cur2.revision, d0, cur2.source.len(), repl),
        )
        .expect("multiline lock reject");
    assert_lock_reject(&bypass, "lead");
    let after = mgr.get_session(hash).expect("g").expect("p");
    assert!(after.source.contains("lead = PolySynth(cutoff: 1000hz)"));
}

#[test]
fn gate_r_p0_2_sample_cas_manifest_persists_across_join_and_reload() {
    let dir = tempfile::tempdir().expect("tempdir");
    let hash = "p02samplecas1";
    let logical = "audio/rec/vox_take1.wav";
    {
        let mgr = mgr_at(dir.path());
        let _c = mgr
            .create_or_get_session(Some(hash), Some("CAS"), Some("bpm: 124\n"))
            .expect("c");
        mgr.record_sample_cas_ref(hash, &format!("blobs/{SHA_TEST_A}"), SHA_TEST_A)
            .expect("register uploaded CAS blob");
        let ev = mgr
            .handle_client_message(
                hash,
                CollabClientMessage::SampleCasPublished {
                    session_id: Some(String::from(hash)),
                    logical_path: String::from(logical),
                    sha256_hex: String::from(SHA_TEST_A),
                    byte_len: 4_096,
                    peer_id: String::from("peer_alice"),
                },
            )
            .expect("publish");
        assert!(matches!(ev, CollabServerEvent::SampleCasPublished { .. }));

        let join_ev = mgr
            .handle_client_message(
                hash,
                CollabClientMessage::Join {
                    peer_id: String::from("peer_bob"),
                    display_name: String::from("Bob"),
                    color_hex: String::from("#38BDF8"),
                    title: None,
                },
            )
            .expect("join");
        match join_ev {
            CollabServerEvent::SessionState { session } => {
                assert_eq!(
                    session.sample_cas_refs.get(logical).map(String::as_str),
                    Some(SHA_TEST_A)
                );
            }
            other => panic!("Expected SessionState, got {other:?}"),
        }
    }

    let mgr2 = mgr_at(dir.path());
    let reloaded = mgr2.get_session(hash).expect("g").expect("p");
    assert_eq!(
        reloaded.sample_cas_refs.get(logical).map(String::as_str),
        Some(SHA_TEST_A)
    );
    let legacy = r#"{"session_hash":"legacy000001","title":"Legacy","revision":1,"sha256_hex":"00","source":"bpm: 120\n","updated_at_unix_ms":1,"history":[]}"#;
    let parsed: SessionSnapshotRecord = serde_json::from_str(legacy).expect("legacy");
    assert!(parsed.sample_cas_refs.is_empty());
}

#[test]
fn gate_r_p0_5_p0_10_multifile_wal_restore_legacy_submit_and_actor_sync() {
    let dir = tempfile::tempdir().expect("tempdir");
    let hash = "p05multifile1";
    let main_src = r#"use "tracks/lead.tona"
bpm: 126
#main 2bars { }
song { #main }
"#;
    let lead_v1 = r#"lead = PolySynth(cutoff: 1000hz)
#main { lead [C4 E4 G4 B4] }
"#;
    let lead_v2 = r#"lead = PolySynth(cutoff: 1800hz)
#main { lead [C4 E4 G4 B4] }
"#;
    let lead_v3 = r#"lead = PolySynth(cutoff: 2600hz)
#main { lead [C4 E4 G4 B4] }
"#;
    let lane = "tracks/lead.tona";

    {
        let mgr = mgr_at(dir.path());
        let files = BTreeMap::from([
            (String::from("main.tona"), String::from(main_src)),
            (String::from(lane), String::from(lead_v1)),
        ]);
        let _t = mgr.seed_multi_file_workspace(hash, files).expect("seed");
        let e2 = mgr
            .apply_surgical_edit(
                hash,
                SurgicalSpanEditOp::for_file("@alice", 1, lane, 0, lead_v1.len(), lead_v2, "r2"),
            )
            .expect("r2");
        assert!(matches!(
            e2,
            CollabServerEvent::EditApplied { revision: 2, .. }
        ));
        let e3 = mgr
            .apply_surgical_edit(
                hash,
                SurgicalSpanEditOp::for_file("@alice", 2, lane, 0, lead_v2.len(), lead_v3, "r3"),
            )
            .expect("r3");
        assert!(matches!(
            e3,
            CollabServerEvent::EditApplied { revision: 3, .. }
        ));
        let actor_arc = mgr.session_actor(hash).expect("actor");
        let actor = actor_arc.lock().expect("lock");
        assert_eq!(actor.server_rev(), 3);
        assert_eq!(actor.files().get(lane).map(String::as_str), Some(lead_v3));
        assert_eq!(
            actor.files().get("main.tona").map(String::as_str),
            Some(main_src)
        );
    }

    // 1. WAL replay keeps main.tona intact and routes tracks/lead.tona into files!
    let mgr2 = mgr_at(dir.path());
    let replayed = mgr2.get_session(hash).expect("g").expect("p");
    assert_eq!(replayed.revision, 3);
    assert_eq!(
        replayed.files.get("main.tona").map(String::as_str),
        Some(main_src)
    );
    assert_eq!(replayed.files.get(lane).map(String::as_str), Some(lead_v3));

    // 2. RestoreRevision(2) restores tracks/lead.tona cleanly without clobbering main.tona!
    let res_ev = mgr2
        .handle_client_message(
            hash,
            CollabClientMessage::RestoreRevision {
                peer_id: String::from("@alice"),
                target_revision: 2,
            },
        )
        .expect("restore");
    match res_ev {
        CollabServerEvent::SessionState { session } => {
            assert_eq!(session.revision, 4);
            assert_eq!(
                session.files.get("main.tona").map(String::as_str),
                Some(main_src)
            );
            assert_eq!(session.files.get(lane).map(String::as_str), Some(lead_v2));
        }
        other => panic!("Expected SessionState after restore, got {other:?}"),
    }
    assert_eq!(
        mgr2.session_actor(hash)
            .expect("a")
            .lock()
            .expect("l")
            .server_rev(),
        4
    );

    // 3. Subsequent MultiFileEdit advances next_rev_id cleanly to rev 5.
    let p1800 = lead_v2.find("1800hz").expect("1800hz");
    let (mfe_rev, _) = mgr2
        .apply_multi_file_edit(
            hash,
            MultiFileSurgicalEdit {
                peer_id: String::from("@alice"),
                base_revision: 4,
                relative_file_path: String::from(lane),
                start_byte: p1800,
                end_byte: p1800 + 6,
                replacement_text: String::from("2100hz"),
                timestamp_us: 99_000,
            },
        )
        .expect("mfe");
    assert_eq!(mfe_rev, 5);

    // 4. Legacy WS `submit_edit` on `tracks/lead.tona` preserves `main.tona`.
    let mut srv = CollabServerHandle::spawn("127.0.0.1:0", mgr2.clone()).expect("ws");
    let mut ws = ws_open(&srv.ws_session_url(hash), &[]);
    let msg = r#"{"type":"submit_edit","peer_id":"@alice","base_revision":5,"relative_path":"tracks/lead.tona","new_source":"lead = PolySynth(cutoff: 3200hz)\n#main { lead [C4 E4 G4 B4] }\n","description":"legacy"}"#;
    ws.send(Message::Text(msg.into())).expect("send");
    assert!(matches!(
        ws_next(&mut ws),
        CollabServerEvent::EditApplied { ref relative_path, .. } if relative_path == lane
    ));
    let v = mgr2.get_session(hash).expect("g").expect("p");
    assert_eq!(v.files.get("main.tona").map(String::as_str), Some(main_src));
    assert!(v.files.get(lane).is_some_and(|s| s.contains("3200hz")));
    srv.stop();
}

#[test]
fn gate_r_p0_8_shared_room_proposal_only_registry_and_agent_policy() {
    let ws_sess = WorkspaceToolSessionHandle::new(StudioWorkspaceState::new(
        String::from(
            r#"bpm: 120
lead = PolySynth()
"#,
        ),
        1,
    ));
    let solo: Vec<String> = create_workspace_tool_registry_for_mode(ws_sess.clone(), false)
        .definitions()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert!(solo.iter().any(|n| n == TOOL_EDIT_WORKSPACE_FILE));
    assert!(solo.iter().any(|n| n == TOOL_PROPOSE_WORKSPACE_EDIT));

    let shared: Vec<String> = with_proposal_only_workspace_tools(true, || {
        create_workspace_tool_registry_for_session(ws_sess.clone())
            .definitions()
            .into_iter()
            .map(|d| d.name)
            .collect()
    });
    assert!(!shared.iter().any(|n| n == TOOL_EDIT_WORKSPACE_FILE));
    assert!(shared.iter().any(|n| n == TOOL_PROPOSE_WORKSPACE_EDIT));
    assert_eq!(
        SharedRoomAgentPolicy::parse_str("owner_only").expect("o"),
        SharedRoomAgentPolicy::OwnerOnly
    );
    assert_eq!(
        SharedRoomAgentPolicy::parse_str("disabled").expect("d"),
        SharedRoomAgentPolicy::Disabled
    );
    assert!(SharedRoomAgentPolicy::parse_str("bogus_mode").is_err());

    let (_dir, mgr) = temp_mgr();
    let room = "p08shared0001";
    let _v = mgr
        .create_or_get_session(Some(room), Some("Room"), Some("bpm: 120\n"))
        .expect("c");
    assert!(!mgr.is_shared_collab_room(room));
    let (_s1, _v1, _rx1) = mgr.subscribe_session_with_id(room).expect("sub1");
    let (_s2, _v2, _rx2) = mgr.subscribe_session_with_id(room).expect("sub2");
    assert!(mgr.is_shared_collab_room(room));

    let srv = EphemeralServer::spawn(&[], &[]);
    let ct = ("Content-Type", "application/json");
    let dis = br#"{"prompt":"hi","session_id":"p08http","agent_room_policy":"disabled"}"#;
    let own = br#"{"prompt":"hi","session_id":"p08http","agent_room_policy":"owner_only"}"#;
    let pln = br#"{"prompt":"hi","session_id":"p08http"}"#;
    assert_eq!(srv.status("POST", "/api/agent/chat", Some(dis), &[ct]), 403);
    assert_eq!(
        srv.status(
            "POST",
            "/api/agent/chat",
            Some(own),
            &[ct, ("X-Tona-Role", "producer")]
        ),
        403
    );
    assert_eq!(
        srv.status(
            "POST",
            "/api/agent/chat",
            Some(pln),
            &[ct, ("X-Tona-Role", "viewer")]
        ),
        403
    );
    assert_ne!(
        srv.status(
            "POST",
            "/api/agent/chat",
            Some(own),
            &[ct, ("X-Tona-Role", "owner")]
        ),
        403
    );
}

#[test]
fn gate_r_p1_1_rbac_ws_header_peer_spoofing_jammer_and_audition() {
    let (_dir, mgr) = temp_mgr();
    let hash = "p11rbacws0001";
    let src = r#"bpm: 120
lead = PolySynth(cutoff: 1000hz)
bass = Synth(cutoff: 400hz)
"#;
    let _c = mgr
        .create_or_get_session(Some(hash), Some("RBAC WS"), Some(src))
        .expect("c");

    // 1. ReadOnlyViewer and CommentOnly CAN switch to IndependentAudition.
    for role in [SessionRole::ReadOnlyViewer, SessionRole::CommentOnly] {
        let ev = mgr
            .handle_role_checked_client_message(
                hash,
                role,
                CollabClientMessage::SetTransportSyncMode {
                    peer_id: String::from("audition_peer"),
                    mode: TransportSyncMode::IndependentAudition,
                },
            )
            .expect("audition");
        assert!(matches!(
            ev,
            CollabServerEvent::TransportSyncModeUpdated {
                mode: TransportSyncMode::IndependentAudition,
                ..
            }
        ));
    }

    // 2. Jammer CAN tweak params, CANNOT delete a track or RestoreRevision.
    let c0 = src.find("1000hz").expect("1000hz");
    let tweak = mgr
        .handle_role_checked_client_message(
            hash,
            SessionRole::Jammer,
            CollabClientMessage::SurgicalEdit {
                op: edit("@jam", 1, c0, c0 + 6, "1500hz"),
            },
        )
        .expect("tweak");
    assert!(matches!(
        tweak,
        CollabServerEvent::EditApplied { revision: 2, .. }
    ));

    let cur = mgr.get_session(hash).expect("g").expect("p").source;
    let b0 = cur.find("bass =").expect("bass");
    let del = mgr
        .handle_role_checked_client_message(
            hash,
            SessionRole::Jammer,
            CollabClientMessage::SurgicalEdit {
                op: edit("@jam", 2, b0, cur.len(), ""),
            },
        )
        .expect("del");
    assert!(matches!(
        del,
        CollabServerEvent::PermissionDenied {
            role: SessionRole::Jammer,
            ..
        }
    ));

    let rst = mgr
        .handle_role_checked_client_message(
            hash,
            SessionRole::Jammer,
            CollabClientMessage::RestoreRevision {
                peer_id: String::from("@jam"),
                target_revision: 1,
            },
        )
        .expect("restore");
    assert!(matches!(
        rst,
        CollabServerEvent::PermissionDenied {
            role: SessionRole::Jammer,
            ..
        }
    ));

    // 3. Live WS: X-Tona-Role: viewer header forwarded into WS loop.
    let mut srv = CollabServerHandle::spawn("127.0.0.1:0", mgr).expect("ws");
    let mut ws_v = ws_open(&srv.ws_session_url(hash), &[("x-tona-role", "viewer")]);
    ws_send(
        &mut ws_v,
        &CollabClientMessage::SurgicalEdit {
            op: edit("hdr_v", 2, 5, 8, "140"),
        },
    );
    assert!(
        matches!(ws_next(&mut ws_v), CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer())
    );

    // 4. Live WS: bound peer_id="alice" rejects subsequent frames spoofing peer_id="bob".
    let mut ws_a = ws_open(&srv.ws_session_url(hash), &[]);
    ws_send(
        &mut ws_a,
        &CollabClientMessage::Join {
            peer_id: String::from("alice"),
            display_name: String::from("Alice"),
            color_hex: String::from("#38BDF8"),
            title: None,
        },
    );
    let saw_state =
        (0..2).any(|_| matches!(ws_next(&mut ws_a), CollabServerEvent::SessionState { .. }));
    assert!(saw_state, "Expected SessionState after Join");

    ws_send(
        &mut ws_a,
        &CollabClientMessage::UpdateCursor {
            peer_id: String::from("bob"),
            cursor_byte: 4,
            active_section: None,
            active_instrument: None,
        },
    );
    let denied = (0..3)
        .map(|_| ws_next(&mut ws_a))
        .find(|ev| matches!(ev, CollabServerEvent::PermissionDenied { .. }));
    assert!(matches!(
        denied,
        Some(CollabServerEvent::PermissionDenied { ref reason, .. }) if reason.contains("spoofing")
    ));
    // [M3] Empty/whitespace peer_id on a bound WS connection MUST also be rejected!
    ws_send(
        &mut ws_a,
        &CollabClientMessage::UpdateCursor {
            peer_id: String::from("   "),
            cursor_byte: 4,
            active_section: None,
            active_instrument: None,
        },
    );
    let empty_denied = (0..3)
        .map(|_| ws_next(&mut ws_a))
        .find(|ev| matches!(ev, CollabServerEvent::PermissionDenied { .. }));
    assert!(matches!(
        empty_denied,
        Some(CollabServerEvent::PermissionDenied { ref reason, .. }) if reason.contains("empty peer_id")
    ));
    srv.stop();
}

#[test]
fn gate_r_p1_3_p1_5_p1_6_clock_pong_lru_ephemeral_and_comment_rebasing() {
    let (_dir, mgr) = temp_mgr();

    // 1. ClockPong NTP offset accuracy (no server_ts poisoning of t1_client_ms!).
    let pong = mgr.handle_clock_ping(
        ClockPing {
            t0_client_ms: 10_000,
        },
        10_520,
    );
    assert_eq!(
        (pong.t0_client_ms, pong.server_ts_ms, pong.t1_client_ms),
        (10_000, 10_520, 10_000)
    );
    let stamped = pong.with_client_receive_ms(10_040);
    assert!((stamped.sample_offset_ms() - 500.0).abs() < 1e-6);
    assert_eq!(stamped.rtt_ms(), 40);
    let mut est = NtpClockSyncEstimator::new();
    assert!((est.record_sample_4ts(10_000, 10_520, 10_524, 10_044) - 500.0).abs() < 1e-6);
    match mgr
        .handle_client_message(
            "p13clock0001",
            CollabClientMessage::ClockPing {
                t0_client_ms: 77_000,
            },
        )
        .expect("ClockPing")
    {
        CollabServerEvent::ClockPong {
            t0_client_ms,
            server_ts_ms,
            t1_client_ms,
            t1_server_recv_ms,
            t2_server_send_ms,
        } => {
            assert_eq!((t0_client_ms, t1_client_ms), (77_000, 77_000));
            assert!(server_ts_ms > 0);
            let (r, s) = (
                t1_server_recv_ms.expect("recv"),
                t2_server_send_ms.expect("send"),
            );
            assert!(s >= r);
            assert!(
                ClockPong::ntp_offset_ms_4ts(t0_client_ms, r, s, t0_client_ms + 20).is_finite()
            );
        }
        other => panic!("Expected ClockPong, got {other:?}"),
    }

    // 2. LRU eviction past 256 sessions on default manager + hard cap when all slots subscribed!
    let lru_dir = tempfile::tempdir().expect("lru");
    let lru_mgr = mgr_at(lru_dir.path());
    assert_eq!(MAX_ACTIVE_COLLAB_SESSIONS, 256);
    for idx in 0..(MAX_ACTIVE_COLLAB_SESSIONS + 6) {
        let h = format!("lrusess{idx:05}");
        let src = format!("bpm: {}\n", 100 + (idx % 60));
        assert_eq!(
            lru_mgr
                .try_create_or_get_session(Some(&h), Some(&h), Some(&src))
                .expect("lru")
                .session_hash,
            h
        );
    }
    assert!(lru_mgr.resident_session_count() <= MAX_ACTIVE_COLLAB_SESSIONS);
    assert!(
        lru_mgr
            .get_session("lrusess00000")
            .expect("r")
            .expect("p")
            .source
            .contains("bpm: 100")
    );

    let cap_dir = tempfile::tempdir().expect("cap");
    let cap_mgr = CollabSessionManager::with_max_resident_sessions(
        SessionStorageBackend::new(cap_dir.path(), None).expect("s"),
        2,
    );
    let (_s1, _v1, _rx1) = cap_mgr
        .try_subscribe_session_with_id("activecap01")
        .expect("sub1");
    let (_s2, _v2, _rx2) = cap_mgr
        .try_subscribe_session_with_id("activecap02")
        .expect("sub2");
    assert_eq!(
        cap_mgr.try_create_or_get_session(Some("activecap03"), None, None),
        Err(CollabSessionError::SessionLimitExceeded { max_sessions: 2 })
    );

    // 3. with_ephemeral_session_mut hydrates persisted disk session instead of DEFAULT_INITIAL_SCRIPT.
    let eph_dir = tempfile::tempdir().expect("eph");
    let eph_hash = "ephemeral001";
    let custom_src = r#"bpm: 137
lead = PolySynth(cutoff: 1777hz)
"#;
    let _c = mgr_at(eph_dir.path())
        .create_or_get_session(Some(eph_hash), Some("Persisted"), Some(custom_src))
        .expect("c");
    let m2 = CollabSessionManager::with_max_resident_sessions(
        SessionStorageBackend::new(eph_dir.path(), None).expect("s2"),
        1,
    );
    let _o = m2
        .create_or_get_session(Some("evictor00001"), Some("Evict"), Some("bpm: 90\n"))
        .expect("e");
    let _pf = m2
        .broadcast_presence_frame(eph_hash, PeerPresenceFrame::new("p", "P", "#38BDF8", "P"))
        .expect("presence");
    assert_eq!(
        m2.get_session(eph_hash).expect("g").expect("p").source,
        custom_src
    );

    // 4. Comment-pin line rebasing scoped strictly to matching rel_path + byte-0 newline shift!
    let c_hash = "p16comments1";
    let main_doc = r#"bpm: 120
lead = PolySynth()
"#;
    let lane_doc = r#"lead = PolySynth(cutoff: 900hz)
#main { lead [C4 E4] }
"#;
    let files = BTreeMap::from([
        (String::from("main.tona"), String::from(main_doc)),
        (String::from("tracks/lead.tona"), String::from(lane_doc)),
    ]);
    let _t = mgr.seed_multi_file_workspace(c_hash, files).expect("seed");
    let _pm = mgr
        .upsert_comment_pin(c_hash, pin("pm", c_hash, "alice", "main.tona", 2, None))
        .expect("pm");
    let _pl = mgr
        .upsert_comment_pin(
            c_hash,
            pin("pl", c_hash, "bob", "tracks/lead.tona", 2, Some("lead")),
        )
        .expect("pl");

    let l2_b0 = main_doc.find("lead =").expect("l2");
    let _e1 = mgr
        .apply_surgical_edit(
            c_hash,
            SurgicalSpanEditOp::for_file("alice", 1, "main.tona", l2_b0, l2_b0, "// above\n", "m"),
        )
        .expect("edit main");
    assert_eq!(
        mgr.get_comment_thread(c_hash, "pm").expect("m").line,
        Some(3)
    );
    assert_eq!(
        mgr.get_comment_thread(c_hash, "pl").expect("l").line,
        Some(2)
    );
    let _e2 = mgr
        .apply_surgical_edit(
            c_hash,
            SurgicalSpanEditOp::for_file("bob", 2, "tracks/lead.tona", 0, 0, "// lane\n", "l"),
        )
        .expect("edit lane");
    assert_eq!(
        mgr.get_comment_thread(c_hash, "pl").expect("l").line,
        Some(3)
    );
    assert_eq!(
        mgr.get_comment_thread(c_hash, "pm").expect("m").line,
        Some(3)
    );
}
