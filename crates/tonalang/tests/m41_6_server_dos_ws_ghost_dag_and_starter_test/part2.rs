use super::*;

#[test]
fn m41_6_ws_spawn_blocking_non_starvation_and_ghost_peer_eviction() {
    let dir = tempfile::tempdir().expect("tempdir");
    let storage = SessionStorageBackend::new(dir.path(), None).expect("storage");
    let manager = CollabSessionManager::new(storage).with_ws_worker_concurrency(8);
    let server =
        CollabServerHandle::spawn("127.0.0.1:0", manager.clone()).expect("spawn WS server");
    let http_addr = format!("127.0.0.1:{}", server.local_addr().port());

    // Part A: 8 concurrent WS clients (exceeding the 4 Tokio reactor threads) submit edits + pings
    // simultaneously while an HTTP GET probe verifies non-starvation on the reactor.
    let mut workers = Vec::with_capacity(8);
    for idx in 0..8_usize {
        let sess_url = server.ws_session_url(&format!("conc_ws_{idx}"));
        workers.push(thread::spawn(move || {
            let mut ws = connect_ws_client(&sess_url);
            let _init = read_ws_until(&mut ws, |ev| {
                matches!(ev, CollabServerEvent::SessionState { .. })
            });
            let peer_id = format!("peer_{idx}");
            let code = format!(
                r#"bpm: {}
lead = Saw(cutoff: 1.4khz)
#a 1bar {{
    lead [C4 E4 G4 B4]
}}
song {{
    #a
}}
"#,
                120 + idx
            );
            send_ws_msg(
                &mut ws,
                &CollabClientMessage::SurgicalEdit {
                    op: SurgicalSpanEditOp {
                        peer_id,
                        base_revision: 0,
                        start_byte: 0,
                        end_byte: DEFAULT_INITIAL_SCRIPT.len(),
                        replacement_text: code,
                        description: format!("concurrent ws edit {idx}"),
                    },
                },
            );
            let _applied = read_ws_until(&mut ws, |ev| {
                matches!(ev, CollabServerEvent::EditApplied { .. })
            });
            send_ws_msg(
                &mut ws,
                &CollabClientMessage::ClockPing {
                    t0_client_ms: 1_000 + idx as i64,
                },
            );
            let _pong = read_ws_until(&mut ws, |ev| {
                matches!(ev, CollabServerEvent::ClockPong { .. })
            });
        }));
    }

    let probe_started = Instant::now();
    let (http_status, _) = get_http(&http_addr, "/api/sessions");
    assert_eq!(http_status, 200);
    assert!(
        probe_started.elapsed() < Duration::from_secs(3),
        "HTTP reactor must stay responsive during 8 concurrent WS blocking edits"
    );
    for handle in workers {
        handle
            .join()
            .expect("concurrent WS client thread must succeed");
    }
    assert_eq!(
        manager.ws_worker_semaphore().available_permits(),
        8,
        "all 8 WS blocking worker permits must be released after frame completion"
    );

    // Part B: Multi-tab reference counting + disconnect ghost-peer eviction + PeerPresenceUpdated.
    let room_hash = "m416_ghost_room";
    let room_url = server.ws_session_url(room_hash);
    let mut ws_alice_tab1 = connect_ws_client(&room_url);
    let mut ws_alice_tab2 = connect_ws_client(&room_url);
    let mut ws_bob = connect_ws_client(&room_url);

    for ws in [&mut ws_alice_tab1, &mut ws_alice_tab2, &mut ws_bob] {
        let _init = read_ws_until(ws, |ev| {
            matches!(ev, CollabServerEvent::SessionState { .. })
        });
    }

    for ws in [&mut ws_alice_tab1, &mut ws_alice_tab2] {
        send_ws_msg(
            ws,
            &CollabClientMessage::Join {
                peer_id: String::from("alice"),
                display_name: String::from("Alice"),
                color_hex: String::from("#FF4D8D"),
                title: None,
            },
        );
        let _joined = read_ws_until(ws, |ev| {
            matches!(ev, CollabServerEvent::SessionState { .. })
        });
    }
    send_ws_msg(
        &mut ws_alice_tab1,
        &CollabClientMessage::PresenceFrame {
            frame: PeerPresenceFrame::new("alice", "Alice", "#FF4D8D", "A").with_cursor(3, 5),
        },
    );

    send_ws_msg(
        &mut ws_bob,
        &CollabClientMessage::Join {
            peer_id: String::from("bob"),
            display_name: String::from("Bob"),
            color_hex: String::from("#38BDF8"),
            title: None,
        },
    );
    let _bob_joined = read_ws_until(&mut ws_bob, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    send_ws_msg(
        &mut ws_bob,
        &CollabClientMessage::PresenceFrame {
            frame: PeerPresenceFrame::new("bob", "Bob", "#38BDF8", "B").with_cursor(4, 2),
        },
    );

    let view_both = manager
        .get_session(room_hash)
        .expect("get_session")
        .expect("room exists");
    assert_eq!(view_both.peers.len(), 2);

    // Closing Alice's Tab 1 must NOT evict Alice while Tab 2 is still connected!
    {
        let mut closing_tab1 = ws_alice_tab1;
        closing_tab1.close(None).expect("close alice tab 1");
    }
    thread::sleep(Duration::from_millis(80));

    let view_after_tab1 = manager
        .get_session(room_hash)
        .expect("get_session")
        .expect("room exists");
    assert!(
        view_after_tab1.peers.iter().any(|p| p.peer_id == "alice"),
        "Alice must remain present while her second WS tab is still connected"
    );

    // Closing Alice's Tab 2 (last connection for "alice") MUST evict Alice and broadcast
    // PeerPresenceUpdated containing only ["bob"] to Bob!
    {
        let mut closing_tab2 = ws_alice_tab2;
        closing_tab2.close(None).expect("close alice tab 2");
    }

    let updated_ev = read_ws_until(&mut ws_bob, |ev| {
        matches!(
            ev,
            CollabServerEvent::PeerPresenceUpdated { peers }
                if peers.len() == 1 && peers[0].peer_id == "bob"
        )
    });
    assert!(matches!(
        updated_ev,
        CollabServerEvent::PeerPresenceUpdated { .. }
    ));

    let (alice_in_peers, alice_in_presence) = manager
        .with_session(room_hash, |s| {
            (
                s.peers.iter().any(|p| p.peer_id == "alice"),
                s.presence_channel.peer_frame("alice").is_some(),
            )
        })
        .expect("inspect session after alice disconnect");
    assert!(
        !alice_in_peers,
        "disconnected peer must be evicted from session.peers"
    );
    assert!(
        !alice_in_presence,
        "disconnected peer must be evicted from session.presence_channel"
    );

    // Closing Bob leaves zero ghost peers in the room.
    {
        let mut closing_bob = ws_bob;
        closing_bob.close(None).expect("close bob");
    }
    for _ in 0..40 {
        let count = manager
            .with_session(room_hash, |s| {
                s.peers.len() + s.presence_channel.latest_frames().len()
            })
            .expect("inspect empty room");
        if count == 0 {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    let (final_peers, final_frames) = manager
        .with_session(room_hash, |s| {
            (s.peers.len(), s.presence_channel.latest_frames().len())
        })
        .expect("final peer check");
    assert_eq!(
        final_peers, 0,
        "zero ghost peers must remain after all WS tabs disconnect"
    );
    assert_eq!(
        final_frames, 0,
        "zero ephemeral presence frames must remain"
    );
}

#[test]
fn m41_6_bounded_revision_dag_lru_pruning_and_session_actor_multifile_recomposition() {
    // Part A: Bounded `revision_dag.nodes` (<= MAX_REVISION_HISTORY = 128) + clean parent pruning.
    let dag_dir = tempfile::tempdir().expect("dag tempdir");
    let dag_storage = SessionStorageBackend::new(dag_dir.path(), None).expect("dag storage");
    let dag_mgr = CollabSessionManager::new(dag_storage.clone());
    let init_src = r#"bpm: 120
kick = Drum(#kick)
#a 1bar {
    kick [x _ _ _]
}
song {
    #a
}
"#;
    let _created = dag_mgr
        .create_or_get_session(Some("dag_cap_sess"), Some("DAG Cap"), Some(init_src))
        .expect("create dag_cap_sess");

    let mut cur_len = init_src.len();
    let total_surgical = (MAX_REVISION_HISTORY + 32) as u64;
    for i in 1..=total_surgical {
        let next_src = format!(
            r#"bpm: {}
kick = Drum(#kick)
#a 1bar {{
    kick [x _ _ _]
}}
song {{
    #a
}}
"#,
            100 + (i % 60)
        );
        let next_len = next_src.len();
        let _ev = dag_mgr
            .apply_surgical_edit(
                "dag_cap_sess",
                SurgicalSpanEditOp {
                    peer_id: String::from("producer"),
                    base_revision: if i == 1 { 0 } else { i - 1 },
                    start_byte: 0,
                    end_byte: cur_len,
                    replacement_text: next_src,
                    description: format!("rev {i}"),
                },
            )
            .expect("apply surgical edit");
        cur_len = next_len;
    }

    let (hist_len, dag_len, has_head, dangling_parents) = dag_mgr
        .with_session("dag_cap_sess", |s| {
            let bad_parents = s
                .revision_dag
                .nodes
                .values()
                .filter(|n| {
                    n.parent_rev_id
                        .is_some_and(|pid| !s.revision_dag.nodes.contains_key(&pid))
                })
                .count();
            (
                s.history.len(),
                s.revision_dag.nodes.len(),
                s.revision_dag
                    .nodes
                    .contains_key(&s.revision_dag.head_rev_id),
                bad_parents,
            )
        })
        .expect("inspect dag_cap_sess");
    assert_eq!(hist_len, MAX_REVISION_HISTORY);
    assert!(
        dag_len <= MAX_REVISION_HISTORY,
        "revision_dag.nodes ({dag_len}) must be bounded to MAX_REVISION_HISTORY ({MAX_REVISION_HISTORY})"
    );
    assert!(has_head, "head_rev_id must remain present in bounded DAG");
    assert_eq!(
        dangling_parents, 0,
        "pruned DAG nodes must have zero dangling parent_rev_id refs"
    );

    // Also verify `apply_multi_file_edit` bounds `revision_dag.nodes` and persisted snapshot size.
    for i in 0..140_u64 {
        let cur_head = dag_mgr
            .with_session("dag_cap_sess", |s| {
                (s.revision_dag.head_rev_id, s.files["main.tona"].len())
            })
            .expect("head");
        let repl = format!("bpm: {}\n", 110 + (i % 40));
        let _res = dag_mgr
            .apply_multi_file_edit(
                "dag_cap_sess",
                MultiFileSurgicalEdit {
                    peer_id: String::from("producer"),
                    base_revision: cur_head.0,
                    relative_file_path: String::from("main.tona"),
                    start_byte: 0,
                    end_byte: cur_head.1,
                    replacement_text: repl,
                    timestamp_us: 1_000 + i,
                },
            )
            .expect("apply_multi_file_edit");
    }
    let persisted = dag_storage
        .load_session("dag_cap_sess")
        .expect("load_session")
        .expect("persisted record");
    let persisted_dag = persisted.revision_dag.expect("persisted revision_dag");
    assert!(
        persisted_dag.nodes.len() <= MAX_REVISION_HISTORY,
        "persisted revision_dag.nodes ({}) must stay <= {MAX_REVISION_HISTORY}",
        persisted_dag.nodes.len()
    );

    // Part B: `CollabLruState.last_used_seq` evicts pruned session keys.
    let lru_dir = tempfile::tempdir().expect("lru tempdir");
    let lru_storage = SessionStorageBackend::new(lru_dir.path(), None).expect("lru storage");
    let lru_mgr = CollabSessionManager::with_max_resident_sessions(lru_storage, 4);
    for idx in 0..24_usize {
        let sid = format!("transient_sess_{idx:02}");
        let _view = lru_mgr
            .create_or_get_session(Some(&sid), None, Some("bpm: 124\n"))
            .expect("create transient session");
        let _actor = lru_mgr.session_actor(&sid).expect("lookup transient actor");
    }
    assert!(lru_mgr.resident_session_count() <= 4);
    assert!(lru_mgr.resident_actor_count() <= 4);
    assert!(
        lru_mgr.tracked_lru_key_count() <= 4,
        "CollabLruState.last_used_seq ({}) must prune evicted keys to cap 4",
        lru_mgr.tracked_lru_key_count()
    );

    // Part C: `SessionActor::submit_op` multi-file `tracks/<lane>.tona` recomposition + bounded oplog
    // + diskless `to_snapshot_record`.
    let mf_dir = tempfile::tempdir().expect("mf tempdir");
    let mf_storage = SessionStorageBackend::new(mf_dir.path(), None).expect("mf storage");
    let mf_mgr = CollabSessionManager::new(mf_storage);
    let mut mf_files = BTreeMap::new();
    mf_files.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 126
root: C3
scale: #minor

use "tracks/kick.tona"
use "tracks/bass.tona"

#main 2bars { }

song {
    #main
}
"#,
        ),
    );
    mf_files.insert(
        String::from("tracks/kick.tona"),
        String::from(
            r#"kick = Drum(#kick, punch: 0.7)

#main {
    kick [x _ _ _  x _ _ _]
}
"#,
        ),
    );
    mf_files.insert(
        String::from("tracks/bass.tona"),
        String::from(
            r#"bass = PolySynth(waveform: #saw, cutoff: 320hz, gain: 0.5)

#main {
    bass [C2 _ Eb2 G2]
}
"#,
        ),
    );
    let _tree = mf_mgr
        .seed_multi_file_workspace("mf_actor_sess", mf_files.clone())
        .expect("seed multi-file workspace");

    let _chat = mf_mgr
        .post_chat_message(
            "mf_actor_sess",
            ChatMessage {
                id: String::from("chat_1"),
                session_hash: String::from("mf_actor_sess"),
                author_peer_id: String::from("alice"),
                author_name: String::from("Alice"),
                author_color: String::from("#38BDF8"),
                text: String::from("Opening bass filter"),
                timestamp_ms: 500,
                referenced_line: None,
                referenced_track_id: Some(String::from("bass")),
            },
        )
        .expect("post chat");
    let _pin = mf_mgr
        .upsert_comment_pin(
            "mf_actor_sess",
            CommentThread::new_timeline_pin(TimelinePinRequest {
                id: "pin_1",
                session_hash: "mf_actor_sess",
                author_peer_id: "alice",
                author_name: "Alice",
                author_color: "#38BDF8",
                start_beat: 0.0,
                end_beat: 4.0,
                track_id: Some(String::from("bass")),
                initial_message_markdown: "Check bass cutoff",
                timestamp_ms: 600,
            }),
        )
        .expect("upsert pin");

    let set_param_op = |op_id: &str, base_rev: u64, track: &str, param: &str, val: &str| {
        OpLogRecord::new(
            String::from(op_id),
            "@alice",
            base_rev,
            CollabIntentOp::SetDeviceParam {
                track_id: String::from(track),
                device_name: None,
                param_name: String::from(param),
                value_expr: String::from(val),
            },
        )
    };
    let mut replica = CollabClientReplica::with_files("replica_b", 1, mf_files);
    let actor_arc = mf_mgr.session_actor("mf_actor_sess").expect("actor");
    let (seeded_src, seeded_sha) = mf_mgr
        .with_session("mf_actor_sess", |s| {
            (s.source.clone(), s.sha256_hex.clone())
        })
        .expect("inspect seeded multi-file session");
    assert_eq!(seeded_src, replica.source);
    assert_eq!(seeded_sha, replica.full_source_hash);
    assert_eq!(seeded_src, actor_arc.lock().expect("lock").source());

    let env = mf_mgr
        .submit_session_op(
            "mf_actor_sess",
            set_param_op("op_bass_cutoff_640", 1, "bass", "cutoff", "640hz"),
        )
        .expect("submit bass op");
    assert!(matches!(env, SessionOpEnvelope::OpCommitted(_)));
    replica
        .apply_envelope(&env)
        .expect("replica must converge on recomposed multi-file hash");
    {
        let actor_guard = actor_arc.lock().expect("lock actor");
        assert!(
            actor_guard.source().contains("bpm: 126")
                && actor_guard.source().contains("kick = Drum(#kick")
                && actor_guard.source().contains("cutoff: 640hz"),
            "actor.source() must recompose main.tona + tracks/kick.tona + updated tracks/bass.tona:\n{}",
            actor_guard.source()
        );
        assert_eq!(
            actor_guard.full_source_hash(),
            compute_sha256_hex(actor_guard.source()),
        );
        assert_eq!(replica.full_source_hash, actor_guard.full_source_hash());
    }

    let (sess_src, sess_has_bass_640) = mf_mgr
        .with_session("mf_actor_sess", |s| {
            let has_param = s.lens.in_code_values.iter().any(|p| {
                p.owner_id == "bass"
                    && p.param_name == "cutoff"
                    && p.numeric_value.is_some_and(|v| (v - 640.0).abs() < 1e-3)
            });
            (s.source.clone(), has_param)
        })
        .expect("inspect session after bass op");
    assert!(sess_src.contains("cutoff: 640hz") && sess_src.contains("kick = Drum(#kick"));
    assert!(sess_has_bass_640);

    // Verify `CollabClientReplica::apply_server_event` on `EditApplied` for `tracks/bass.tona`
    // recomposes `replica.source`, AND `RestoreRevision` syncs resident `SessionActor` directly!
    let bass_880_src = String::from(
        r#"bass = PolySynth(waveform: #saw, cutoff: 880hz, gain: 0.5)

#main {
    bass [C2 _ Eb2 G2]
}
"#,
    );
    replica
        .apply_server_event(&CollabServerEvent::EditApplied {
            relative_path: String::from("tracks/bass.tona"),
            revision: 3,
            sha256_hex: compute_sha256_hex(&bass_880_src),
            author_peer_id: String::from("alice"),
            description: String::from("edit_applied_bass_880"),
            rebased_start_byte: 0,
            rebased_end_byte: 0,
            replacement_text: bass_880_src.clone(),
            source: bass_880_src.clone(),
            lens: Box::new(extract_document_lens(&bass_880_src)),
            jj_change_id: String::new(),
            jj_commit_id: String::new(),
            jj_unified_diff: String::new(),
        })
        .expect("apply_server_event EditApplied on tracks/bass.tona");
    assert!(
        replica.source.contains("bpm: 126")
            && replica.source.contains("kick = Drum(#kick")
            && replica.source.contains("cutoff: 880hz"),
    );
    assert_eq!(
        replica.full_source_hash,
        compute_sha256_hex(&replica.source)
    );

    let _env_880 = mf_mgr
        .submit_session_op(
            "mf_actor_sess",
            set_param_op("op_bass_cutoff_880", 2, "bass", "cutoff", "880hz"),
        )
        .expect("submit 880hz op");
    let restore_ev = mf_mgr
        .handle_client_message(
            "mf_actor_sess",
            CollabClientMessage::RestoreRevision {
                peer_id: String::from("alice"),
                target_revision: 2,
            },
        )
        .expect("RestoreRevision to multi-file rev 2");
    replica
        .apply_server_event(&restore_ev)
        .expect("replica apply RestoreRevision SessionState");
    let CollabServerEvent::SessionState { session: rest_view } = restore_ev else {
        panic!("expected SessionState after RestoreRevision, got {restore_ev:?}");
    };
    assert_eq!(rest_view.revision, 4);
    assert!(
        rest_view.source.contains("bpm: 126")
            && rest_view.source.contains("kick = Drum(#kick")
            && rest_view.source.contains("cutoff: 640hz"),
    );
    assert_eq!(rest_view.sha256_hex, compute_sha256_hex(&rest_view.source));
    assert!(
        mf_mgr
            .with_session("mf_actor_sess", |s| s.revision_dag.nodes.contains_key(&4))
            .expect("inspect DAG rev 4")
    );
    let (actor_rev_after_restore, actor_src_after_restore) = {
        let actor_after_restore = actor_arc.lock().expect("lock actor after restore");
        (
            actor_after_restore.server_rev(),
            actor_after_restore.source().to_string(),
        )
    };
    assert_eq!(actor_rev_after_restore, rest_view.revision);
    assert!(actor_src_after_restore.contains("cutoff: 640hz"));

    // Subsequent op on another file (`tracks/kick.tona`) without any manual sync workaround must
    // advance cleanly to `rest_view.revision + 1`, preserve `cutoff: 640hz`, and converge `replica`!
    let kick_env = mf_mgr
        .submit_session_op(
            "mf_actor_sess",
            set_param_op(
                "op_kick_punch_82",
                rest_view.revision,
                "kick",
                "punch",
                "0.82",
            ),
        )
        .expect("submit post-restore kick op");
    assert!(
        matches!(&kick_env, SessionOpEnvelope::OpCommitted(c) if c.rev == rest_view.revision + 1)
    );
    replica
        .apply_envelope(&kick_env)
        .expect("replica must converge on post-restore op without dropping event");
    assert_eq!(replica.rev, rest_view.revision + 1);
    assert!(replica.source.contains("cutoff: 640hz") && replica.source.contains("punch: 0.82"));

    // Bound `actor.oplog` to MAX_OPLOG_ENTRIES across >MAX_OPLOG_ENTRIES ops and verify diskless `to_snapshot_record`.
    let total_ops = (MAX_OPLOG_ENTRIES + 24) as u64;
    for step in 0..total_ops {
        let hz = format!("{}hz", 400 + (step % 50) * 10);
        let rev_now = actor_arc.lock().expect("lock").server_rev();
        let step_env = mf_mgr
            .submit_session_op(
                "mf_actor_sess",
                set_param_op(&format!("op_sweep_{step}"), rev_now, "bass", "cutoff", &hz),
            )
            .expect("submit sweep op");
        assert!(matches!(step_env, SessionOpEnvelope::OpCommitted(_)));
    }

    // Remove the on-disk `.json` + `.wal` files BEFORE calling `to_snapshot_record()` to prove
    // `to_snapshot_record()` serializes strictly from authoritative in-memory state!
    let sessions_subdir = mf_dir.path().join("sessions");
    if sessions_subdir.exists() {
        fs::remove_dir_all(&sessions_subdir).expect("remove sessions subdir");
    }
    let (oplog_len, snap) = {
        let actor_final = actor_arc.lock().expect("lock final actor");
        (actor_final.oplog().len(), actor_final.to_snapshot_record())
    };
    assert_eq!(oplog_len, MAX_OPLOG_ENTRIES);
    assert_eq!(snap.comment_threads.len(), 1);
    assert_eq!(snap.chat_messages.len(), 1);
    let snap_dag = snap.revision_dag.expect("in-memory snapshot revision_dag");
    assert!(snap_dag.nodes.len() <= MAX_REVISION_HISTORY && snap_dag.nodes.len() >= 2);
}

#[test]
fn m41_6_starter_script_parity_macros_zero_listen_warnings_and_studio_grade() {
    let dart_path = repo_root().join("tona/lib/src/core/constants/app_constants.dart");
    let dart_src = fs::read_to_string(&dart_path).expect("read app_constants.dart");
    let dart_starter = extract_dart_default_starter_script(&dart_src);
    assert_eq!(
        dart_starter, DEFAULT_INITIAL_SCRIPT,
        "AppConstants.defaultStarterScript must match DEFAULT_INITIAL_SCRIPT byte-for-byte"
    );
    assert_eq!(
        format_script(DEFAULT_INITIAL_SCRIPT),
        DEFAULT_INITIAL_SCRIPT,
        "DEFAULT_INITIAL_SCRIPT must be tona-fmt idempotent"
    );
    assert!(DEFAULT_INITIAL_SCRIPT.contains("// Neon Arcade 1994"));
    assert!(DEFAULT_INITIAL_SCRIPT.contains("kick -> music_sc.sidechain"));

    let macros = extract_user_macros_ast(DEFAULT_INITIAL_SCRIPT);
    let macro_names: Vec<&str> = macros.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(
        macro_names,
        vec!["filter", "space", "drive", "pump"],
        "DEFAULT_INITIAL_SCRIPT must declare the 4 live performance macros"
    );

    let compiled = compile(DEFAULT_INITIAL_SCRIPT);
    assert!(
        compiled.diagnostics.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must compile with 0 diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled starter graph");
    assert!((graph.loop_length_beats - 136.0).abs() < 1e-6);

    let gen_tracks: Vec<String> = classify_generator_tracks(&graph)
        .into_iter()
        .map(|t| t.track_id)
        .collect();
    assert_eq!(
        gen_tracks,
        vec![
            String::from("climax_strings"),
            String::from("crash"),
            String::from("dream_bell"),
            String::from("hat_c"),
            String::from("hat_o"),
            String::from("keys"),
            String::from("kick"),
            String::from("lead"),
            String::from("pad"),
            String::from("ride"),
            String::from("rim"),
            String::from("riser"),
            String::from("snare"),
            String::from("tom_fill"),
            String::from("vinyl"),
            String::from("warm_bass"),
        ]
    );

    let sr = 48_000.0_f32;
    let analyzer = AudioAnalyzer::new(sr);
    let lint_findings = analyzer.lint_graph(&graph);
    assert!(
        lint_findings.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must emit 0 W008-W015 mix lint findings: {lint_findings:?}"
    );
    let limiter_load_db = AudioAnalyzer::measure_limiter_load_db(&graph, 32.0, sr);
    assert!(
        limiter_load_db < 3.0,
        "DEFAULT_INITIAL_SCRIPT limiter load ({limiter_load_db:.2} dB) must stay < 3.0 dB"
    );

    let mut runtime = AudioRuntime::new(sr);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(15.0);
    let report = analyzer.analyze(&left, &right, graph.bpm);
    let unexpected_diags: Vec<&String> = report
        .diagnostics
        .iter()
        .filter(|d| {
            !d.starts_with("PASS:")
                && !d.starts_with("TONAL: dull")
                && !d.starts_with("TONAL: no_air")
        })
        .collect();
    assert!(
        report.verdict().starts_with("PASSED") && unexpected_diags.is_empty(),
        "DEFAULT_INITIAL_SCRIPT 15.0s render must pass all technical quality checks (only intentional VHS low-fi tonal slope permitted), verdict='{}', unexpected: {:?}, all: {:?}",
        report.verdict(),
        unexpected_diags,
        report.diagnostics
    );
    assert_eq!(report.clipping_samples_count, 0);
    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
    assert!(report.true_peak_db_l <= -1.0 && report.true_peak_db_r <= -1.0);
    assert!(report.stereo_width >= 0.25);

    let listen_dir = tempfile::tempdir().expect("listen tempdir");
    let listen_outcome = run_listening_session(&ListenRequest {
        graph: &graph,
        title: "DEFAULT_INITIAL_SCRIPT",
        sample_rate: sr,
        window: Some((8.0, 24.0, 4.0)),
        out_dir: listen_dir.path(),
    })
    .expect("run_listening_session on DEFAULT_INITIAL_SCRIPT");
    assert!(
        !listen_outcome.report.sections.is_empty()
            && !listen_outcome.report.parts.is_empty()
            && listen_outcome.report.loudness_lufs.is_finite()
            && listen_outcome.report.loudness_lufs > -24.0
            && listen_outcome.report.loudness_lufs < -6.0,
        "DEFAULT_INITIAL_SCRIPT listening session must produce balanced loudness and section arc, got lufs={:.2}, sections={}",
        listen_outcome.report.loudness_lufs,
        listen_outcome.report.sections.len()
    );
}
