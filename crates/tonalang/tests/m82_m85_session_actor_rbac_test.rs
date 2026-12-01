//! Integration tests for `M8.2` (`SessionActor` with OT rebase over `StudioIntent`s and text spans)
//! and `M8.5` (`Producer`, `Jammer`, `Viewer` RBAC + per-track `@user` locks).

use std::env;

use tonalang::{
    collab::{
        CollabClientMessage, CollabClientReplica, CollabIntentOp, CollabServerEvent,
        CollabSessionManager, OpLogRecord, ServerEnvelope, SessionActor, SessionRejectReason,
        SessionRole, SessionStorageBackend, TextSpanPatch, ws::dispatch_collab_rest_call,
    },
    compile, format_script,
};

const INITIAL_CONCURRENT_VS: &str = "bpm: 128\nroot: C3\nscale: #minor\n\nkick = Drum(#kick, punch: 0.50, decay: 250ms)\nbass = PolySynth(waveform: #saw, cutoff: 220hz, res: 0.20)\nlead = PolySynth(waveform: #saw, cutoff: 1000hz, res: 0.40)\n\n#intro 4bars {\n    kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _]\n    bass [C2 _ C2 _ Eb2 _ G2 _]\n    lead [C4 Eb4 G4 Bb4 G4 Eb4 C4 G3]\n}\n";

#[test]
fn test_m82_two_clients_20_concurrent_edits_each_converge_to_rev_40_zero_dropped() {
    let temp_dir = env::temp_dir().join(format!("tona_m82_actor_ot_{}", std::process::id()));
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("init storage");

    let mut actor = SessionActor::new("m82session01", INITIAL_CONCURRENT_VS, Some(storage.clone()));
    let rx_a = actor.subscribe_envelopes();
    let rx_b = actor.subscribe_envelopes();

    let mut client_a = CollabClientReplica::new("@alice", 0, INITIAL_CONCURRENT_VS);
    let mut client_b = CollabClientReplica::new("@bob", 0, INITIAL_CONCURRENT_VS);

    // 5 waves of 4 concurrent edits per client (20 edits from Client A on `kick`, 20 edits from Client B on `lead`).
    // Within each wave, both clients compute edits against their stale `base_rev` before syncing,
    // forcing `SessionActor` to rebase spans and lower intents across intervening committed ops.
    for wave in 0..5_usize {
        let stale_rev_a = client_a.rev;
        let stale_rev_b = client_b.rev;

        // Locate `kick` punch value span in Client A's snapshot at `stale_rev_a`
        let kick_line_start = client_a.source.find("kick = Drum").expect("kick decl");
        let punch_label = "punch: ";
        let punch_start = client_a.source[kick_line_start..]
            .find(punch_label)
            .map(|i| kick_line_start + i + punch_label.len())
            .expect("punch label");
        let punch_end = client_a.source[punch_start..]
            .find(',')
            .map(|i| punch_start + i)
            .expect("punch comma");

        // Locate `lead` cutoff value span in Client B's snapshot at `stale_rev_b`
        let lead_line_start = client_b.source.find("lead = PolySynth").expect("lead decl");
        let cutoff_label = "cutoff: ";
        let cutoff_start = client_b.source[lead_line_start..]
            .find(cutoff_label)
            .map(|i| lead_line_start + i + cutoff_label.len())
            .expect("cutoff label");
        let cutoff_end = client_b.source[cutoff_start..]
            .find(',')
            .map(|i| cutoff_start + i)
            .expect("cutoff comma");

        // Prepare 4 ops for Client A (`kick`) and 4 ops for Client B (`lead`) all referencing stale base_rev
        let punch_val = format!("0.{:03}", 510 + wave * 17);
        let decay_val = format!("{}ms", 260 + wave * 50);
        let step_idx = (wave * 2) % 16;

        let ops_a = [
            OpLogRecord::new(
                format!("a_w{wave}_span"),
                "@alice",
                stale_rev_a,
                CollabIntentOp::EditCodeSpan {
                    patch: TextSpanPatch::new(punch_start, punch_end, punch_val),
                    target_track_id: Some(String::from("kick")),
                },
            ),
            OpLogRecord::new(
                format!("a_w{wave}_param"),
                "@alice",
                stale_rev_a,
                CollabIntentOp::SetDeviceParam {
                    track_id: String::from("kick"),
                    device_name: None,
                    param_name: String::from("decay"),
                    value_expr: decay_val,
                },
            ),
            OpLogRecord::new(
                format!("a_w{wave}_step1"),
                "@alice",
                stale_rev_a,
                CollabIntentOp::SetStep {
                    track_id: String::from("kick"),
                    section_name: Some(String::from("intro")),
                    step_index: step_idx,
                    step_token: String::from("X"),
                },
            ),
            OpLogRecord::new(
                format!("a_w{wave}_step2"),
                "@alice",
                stale_rev_a,
                CollabIntentOp::SetStep {
                    track_id: String::from("kick"),
                    section_name: Some(String::from("intro")),
                    step_index: step_idx + 1,
                    step_token: String::from("x*2"),
                },
            ),
        ];

        let cutoff_val = format!("{}hz", 1100 + wave * 125);
        let res_val = format!("0.{:03}", 410 + wave * 23);
        let lead_pat = format!(
            "[C4 Eb4 G4 Bb4 G4 Eb4 C4 {}]",
            if wave % 2 == 0 { "D4" } else { "F4" }
        );

        let ops_b = [
            OpLogRecord::new(
                format!("b_w{wave}_span"),
                "@bob",
                stale_rev_b,
                CollabIntentOp::EditCodeSpan {
                    patch: TextSpanPatch::new(cutoff_start, cutoff_end, cutoff_val),
                    target_track_id: Some(String::from("lead")),
                },
            ),
            OpLogRecord::new(
                format!("b_w{wave}_param"),
                "@bob",
                stale_rev_b,
                CollabIntentOp::SetDeviceParam {
                    track_id: String::from("lead"),
                    device_name: None,
                    param_name: String::from("res"),
                    value_expr: res_val,
                },
            ),
            OpLogRecord::new(
                format!("b_w{wave}_clip"),
                "@bob",
                stale_rev_b,
                CollabIntentOp::EditClip {
                    track_id: String::from("lead"),
                    section_name: Some(String::from("intro")),
                    pattern_expr: lead_pat,
                },
            ),
            OpLogRecord::new(
                format!("b_w{wave}_mix"),
                "@bob",
                stale_rev_b,
                CollabIntentOp::SetMixRow {
                    track_id: String::from("lead"),
                    gain_db: Some(-1.5 - (wave as f32) * 0.5),
                    pan: Some(0.15),
                    mute: Some(false),
                },
            ),
        ];

        // Interleave submissions from Client A and Client B into SessionActor
        for (op_a, op_b) in ops_a.into_iter().zip(ops_b) {
            let env_a = actor.submit_op(op_a);
            assert!(
                matches!(env_a, ServerEnvelope::OpCommitted(_)),
                "Expected Client A op to commit cleanly, got {env_a:?}"
            );
            let env_b = actor.submit_op(op_b);
            assert!(
                matches!(env_b, ServerEnvelope::OpCommitted(_)),
                "Expected Client B op to commit cleanly, got {env_b:?}"
            );
        }

        // Both clients drain the broadcast stream at the end of the wave
        let applied_a = client_a.drain_inbox(&rx_a).expect("client_a drain");
        let applied_b = client_b.drain_inbox(&rx_b).expect("client_b drain");
        assert_eq!(applied_a, 8);
        assert_eq!(applied_b, 8);
        assert_eq!(client_a.rev, client_b.rev);
        assert_eq!(client_a.source, client_b.source);
    }

    // Final convergence assertions after all 40 concurrent edits (20 from A + 20 from B)
    assert_eq!(actor.server_rev(), 40);
    assert_eq!(actor.oplog().len(), 40);
    assert_eq!(client_a.rev, 40);
    assert_eq!(client_b.rev, 40);
    assert_eq!(client_a.applied_op_ids.len(), 40);
    assert_eq!(client_b.applied_op_ids.len(), 40);
    assert_eq!(client_a.source, actor.source());
    assert_eq!(client_b.source, actor.source());
    assert_eq!(client_a.full_source_hash, actor.full_source_hash());
    assert_eq!(client_b.full_source_hash, actor.full_source_hash());

    // Verify neither client's final edits were clobbered
    assert!(
        actor.source().contains("punch: 0.578"),
        "Final Client A kick punch edit must be preserved in converged source:\n{}",
        actor.source()
    );
    assert!(
        actor.source().contains("decay: 460ms"),
        "Final Client A kick decay edit must be preserved in converged source:\n{}",
        actor.source()
    );
    assert!(
        actor.source().contains("cutoff: 1600hz"),
        "Final Client B lead cutoff edit must be preserved in converged source:\n{}",
        actor.source()
    );
    assert!(
        actor.source().contains("res: 0.502"),
        "Final Client B lead res edit must be preserved in converged source:\n{}",
        actor.source()
    );

    // Format and compile the converged `.tona` source with zero errors
    let formatted = format_script(actor.source());
    let compiled = compile(&formatted);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Converged .tona script must compile with 0 errors, got: {errors:?}\nSource:\n{formatted}"
    );
    assert!(compiled.graph.is_some());

    // Verify durable WAL + snapshot recovery restores rev 40 and identical source
    let loaded_record = storage
        .load_session("m82session01")
        .expect("load session")
        .expect("persisted record exists");
    let restored_actor = SessionActor::from_snapshot_record(loaded_record, None);
    assert_eq!(restored_actor.server_rev(), 40);
    assert_eq!(restored_actor.source(), actor.source());
    assert_eq!(restored_actor.oplog().len(), 40);

    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}

#[test]
fn test_m85_rbac_roles_and_per_track_locks_enforced_by_session_actor_and_http() {
    let temp_dir = env::temp_dir().join(format!("tona_m85_rbac_locks_{}", std::process::id()));
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("init storage");
    let manager = CollabSessionManager::new(storage);

    let created = manager
        .create_or_get_session(
            Some("m85session01"),
            Some("RBAC & Track Locks"),
            Some(INITIAL_CONCURRENT_VS),
        )
        .expect("create session");
    assert_eq!(created.session_hash, "m85session01");

    let actor_arc = manager.session_actor("m85session01").expect("get actor");
    {
        let mut actor = actor_arc.lock().expect("lock actor");
        actor.register_peer_role("@producer", SessionRole::Producer);
        actor.register_peer_role("@alice", SessionRole::Jammer);
        actor.register_peer_role("@bob", SessionRole::Jammer);
        actor.register_peer_role("@viewer", SessionRole::Viewer);
    }

    // 1. Viewer attempting DeleteTrack is rejected with PermissionDenied
    let viewer_del = OpLogRecord::new(
        "op_viewer_del",
        "@viewer",
        0,
        CollabIntentOp::DeleteTrack {
            track_id: String::from("kick"),
        },
    );
    let env = manager
        .submit_session_op("m85session01", viewer_del)
        .expect("submit viewer_del");
    assert_eq!(
        env,
        ServerEnvelope::Reject {
            op_id: String::from("op_viewer_del"),
            reason: SessionRejectReason::PermissionDenied,
            message: String::from(
                "Peer '@viewer' with role Viewer is read-only and may only use local Independent Audition"
            ),
        }
    );

    // 2. Viewer attempting SetTrackSolo (Independent Audition) succeeds locally without advancing server_rev
    let viewer_solo = OpLogRecord::new(
        "op_viewer_solo",
        "@viewer",
        0,
        CollabIntentOp::SetTrackSolo {
            track_id: String::from("lead"),
            solo: true,
        },
    );
    let solo_env = manager
        .submit_session_op("m85session01", viewer_solo)
        .expect("submit viewer_solo");
    assert!(matches!(
        solo_env,
        ServerEnvelope::LocalAuditionUpdated {
            ref peer_id,
            ref track_id,
            solo: true,
            server_rev: 1,
            ..
        } if peer_id == "@viewer" && track_id == "lead"
    ));
    assert!(
        actor_arc
            .lock()
            .expect("lock")
            .is_track_soloed_locally("@viewer", "lead")
    );

    // 3. Producer locks track `bass` to `@alice`
    let lock_bass = OpLogRecord::new(
        "op_lock_bass",
        "@producer",
        0,
        CollabIntentOp::SetTrackLock {
            track_id: String::from("bass"),
            owner: Some(String::from("@alice")),
        },
    );
    let lock_env = manager
        .submit_session_op("m85session01", lock_bass)
        .expect("submit lock_bass");
    assert!(matches!(lock_env, ServerEnvelope::GovernanceUpdated { .. }));

    // 4. Jammer `@bob` attempting to edit `bass` (both via SetDeviceParam and EditCodeSpan) is rejected with TrackLockedByPeer
    let bob_bass_param = OpLogRecord::new(
        "op_bob_bass_param",
        "@bob",
        0,
        CollabIntentOp::SetDeviceParam {
            track_id: String::from("bass"),
            device_name: None,
            param_name: String::from("cutoff"),
            value_expr: String::from("900hz"),
        },
    );
    let bob_reject = manager
        .submit_session_op("m85session01", bob_bass_param)
        .expect("submit bob_bass_param");
    assert_eq!(
        bob_reject,
        ServerEnvelope::Reject {
            op_id: String::from("op_bob_bass_param"),
            reason: SessionRejectReason::TrackLockedByPeer {
                track_id: String::from("bass"),
                owner: String::from("@alice"),
            },
            message: String::from("Track 'bass' is locked by '@alice'"),
        }
    );

    let bass_offset = INITIAL_CONCURRENT_VS
        .find("bass = PolySynth")
        .expect("bass line");
    let bob_bass_span = OpLogRecord::new(
        "op_bob_bass_span",
        "@bob",
        0,
        CollabIntentOp::EditCodeSpan {
            patch: TextSpanPatch::new(bass_offset, bass_offset + 4, "bass"),
            target_track_id: None,
        },
    );
    let bob_span_reject = manager
        .submit_session_op("m85session01", bob_bass_span)
        .expect("submit bob_bass_span");
    assert!(matches!(
        bob_span_reject,
        ServerEnvelope::Reject {
            reason: SessionRejectReason::TrackLockedByPeer {
                ref track_id,
                ref owner,
            },
            ..
        } if track_id == "bass" && owner == "@alice"
    ));

    // 5. Jammer `@bob` attempting DeleteTrack is rejected with PermissionDenied
    let bob_del_track = OpLogRecord::new(
        "op_bob_del",
        "@bob",
        0,
        CollabIntentOp::DeleteTrack {
            track_id: String::from("lead"),
        },
    );
    let bob_del_env = manager
        .submit_session_op("m85session01", bob_del_track)
        .expect("submit bob_del");
    assert!(matches!(
        bob_del_env,
        ServerEnvelope::Reject {
            reason: SessionRejectReason::PermissionDenied,
            ..
        }
    ));

    // 6. Lock owner `@alice` editing `bass` succeeds (`rev == 2`)
    let alice_bass_edit = OpLogRecord::new(
        "op_alice_bass",
        "@alice",
        1,
        CollabIntentOp::SetDeviceParam {
            track_id: String::from("bass"),
            device_name: None,
            param_name: String::from("cutoff"),
            value_expr: String::from("360hz"),
        },
    );
    let alice_env = manager
        .submit_session_op("m85session01", alice_bass_edit)
        .expect("submit alice_bass");
    assert!(matches!(
        alice_env,
        ServerEnvelope::OpCommitted(ref c) if c.rev == 2 && c.op_id == "op_alice_bass"
    ));

    // 7. Jammer `@bob` editing unlocked track `lead` via HTTP `/api/tona/session/m85session01` succeeds (`rev == 3`)
    let bob_lead_edit = OpLogRecord::new(
        "op_bob_lead",
        "@bob",
        2,
        CollabIntentOp::SetDeviceParam {
            track_id: String::from("lead"),
            device_name: None,
            param_name: String::from("cutoff"),
            value_expr: String::from("1850hz"),
        },
    );
    let (status_ok, body_ok) = dispatch_collab_rest_call(
        &manager,
        "POST",
        "/api/tona/session/m85session01",
        "",
        &serde_json::to_string(&bob_lead_edit).expect("serialize op"),
    )
    .expect("route matched");
    assert_eq!(status_ok, 200);
    let parsed_ok: ServerEnvelope = serde_json::from_str(&body_ok).expect("parse envelope");
    assert!(matches!(
        parsed_ok,
        ServerEnvelope::OpCommitted(ref c) if c.rev == 3 && c.op_id == "op_bob_lead"
    ));

    // 8. Producer demotes `@bob` to `Viewer`; subsequent edit by `@bob` on unlocked `lead` returns HTTP 403 PermissionDenied
    let demote_bob = OpLogRecord::new(
        "op_demote_bob",
        "@producer",
        3,
        CollabIntentOp::SetPeerRole {
            target_peer_id: String::from("@bob"),
            role: SessionRole::Viewer,
        },
    );
    let demote_ev = manager
        .handle_client_message(
            "m85session01",
            CollabClientMessage::SubmitOp { record: demote_bob },
        )
        .expect("handle demote_bob");
    assert!(matches!(
        demote_ev,
        CollabServerEvent::GovernanceUpdated { .. }
    ));

    let bob_blocked_edit = OpLogRecord::new(
        "op_bob_after_demote",
        "@bob",
        3,
        CollabIntentOp::SetDeviceParam {
            track_id: String::from("lead"),
            device_name: None,
            param_name: String::from("cutoff"),
            value_expr: String::from("2400hz"),
        },
    );
    let (status_forbidden, body_forbidden) = dispatch_collab_rest_call(
        &manager,
        "POST",
        "/api/tona/session/m85session01",
        "",
        &serde_json::to_string(&bob_blocked_edit).expect("serialize op"),
    )
    .expect("route matched");
    assert_eq!(status_forbidden, 403);
    let parsed_forbidden: ServerEnvelope =
        serde_json::from_str(&body_forbidden).expect("parse reject envelope");
    assert!(matches!(
        parsed_forbidden,
        ServerEnvelope::Reject {
            reason: SessionRejectReason::PermissionDenied,
            ..
        }
    ));
    assert_eq!(actor_arc.lock().expect("lock").server_rev(), 3);

    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}

#[test]
fn test_m82_session_op_envelope_bridges_to_protocol_server_envelope_and_isolates_sessions() {
    use tona_studio_protocol::ids::{ClientSeq, OpId};
    use tonalang::{
        agent_bootstrap::AgentStreamEvent,
        collab::{ProtocolServerEnvelope, SessionOpEnvelope, op_id_from_client_str},
    };

    assert_eq!(op_id_from_client_str("42"), OpId::new(42));
    assert_eq!(
        op_id_from_client_str("550e8400-e29b-41d4-a716-446655440000"),
        OpId::new(0x550e_8400_e29b_41d4_a716_4466_5544_0000)
    );
    assert_eq!(
        op_id_from_client_str("550e8400e29b41d4a716446655440000"),
        OpId::new(0x550e_8400_e29b_41d4_a716_4466_5544_0000)
    );
    assert_eq!(
        op_id_from_client_str("0x550e8400e29b41d4a716446655440000"),
        OpId::new(0x550e_8400_e29b_41d4_a716_4466_5544_0000)
    );
    assert_ne!(
        op_id_from_client_str("op_alpha_1"),
        op_id_from_client_str("op_beta_1"),
        "Distinct string operation IDs must map to distinct 128-bit OpIds"
    );

    let temp_dir = env::temp_dir().join(format!("tona_m82_proto_env_{}", std::process::id()));
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("init storage");
    let manager = CollabSessionManager::new(storage);

    let alpha_view = manager
        .create_or_get_session(
            Some("session_alpha"),
            Some("Alpha"),
            Some(INITIAL_CONCURRENT_VS),
        )
        .expect("create alpha");
    assert_eq!(alpha_view.session_hash, "session_alpha");
    let beta_view = manager
        .create_or_get_session(
            Some("session_beta"),
            Some("Beta"),
            Some(INITIAL_CONCURRENT_VS),
        )
        .expect("create beta");
    assert_eq!(beta_view.session_hash, "session_beta");

    let op_alpha = OpLogRecord::new(
        "op_alpha_1",
        "@alice",
        1,
        CollabIntentOp::SetDeviceParam {
            track_id: String::from("kick"),
            device_name: None,
            param_name: String::from("punch"),
            value_expr: String::from("0.92"),
        },
    );
    let env_alpha: SessionOpEnvelope = manager
        .submit_session_op("session_alpha", op_alpha)
        .expect("submit alpha");
    assert!(matches!(env_alpha, SessionOpEnvelope::OpCommitted(_)));

    let expected_alpha_op_id = op_id_from_client_str("op_alpha_1");
    let proto_delta = env_alpha.to_protocol_server_envelope();
    assert!(matches!(
        proto_delta,
        ProtocolServerEnvelope::Delta {
            rev,
            op_id,
            client_seq: Some(ClientSeq(1)),
            ref patch,
            ..
        } if rev.get() == 2 && op_id == expected_alpha_op_id && op_id != OpId::new(1) && patch.contains("0.92")
    ));

    let alpha_actor = manager.session_actor("session_alpha").expect("alpha actor");
    let beta_actor = manager.session_actor("session_beta").expect("beta actor");
    assert_eq!(alpha_actor.lock().expect("lock").server_rev(), 2);
    assert_eq!(beta_actor.lock().expect("lock").server_rev(), 1);
    assert!(
        alpha_actor
            .lock()
            .expect("lock")
            .source()
            .contains("punch: 0.92")
    );
    assert!(
        beta_actor
            .lock()
            .expect("lock")
            .source()
            .contains("punch: 0.50")
    );

    let (_, rx_alpha) = manager
        .subscribe_session("session_alpha")
        .expect("subscribe alpha");
    let (_, rx_beta) = manager
        .subscribe_session("session_beta")
        .expect("subscribe beta");

    let stream_env = manager
        .broadcast_agent_stream(
            "session_alpha",
            "req-alpha-01",
            &AgentStreamEvent::TextDelta {
                text: String::from("Synthesizing alpha bassline"),
            },
        )
        .expect("broadcast stream to alpha");
    assert!(matches!(
        stream_env,
        ProtocolServerEnvelope::AgentStream {
            ref request_id,
            is_done: false,
            ..
        } if request_id == "req-alpha-01"
    ));
    assert!(rx_alpha.try_recv().is_ok());
    assert!(
        rx_beta.try_recv().is_err(),
        "Beta session must not receive Alpha's AgentStream broadcast"
    );

    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}
