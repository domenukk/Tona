//! Integration tests for `M37.1b` native persistence:
//! 1. Honest `SaveStatus::Error` on read-only / invalid FS paths (`open_project`, `save_project`, `record_applied_intent`),
//! 2. Real `UiSessionState` (`px_per_beat: 92.5`, `scroll_start_beat: 16.0`, `open_panels`, `active_track`) round-trip across reopen,
//! 3. Non-empty `DrumPatternState::steps` snapshot save + reopen,
//! 4. Local `CollabCommand::Join` preserving unsynced offline outbox entries,
//! 5. Non-wedging `AgentCommand::Prompt` (real `timestamp_ms > 0`, `agent_is_busy == false`) and `AgentCommand::Cancel`.

use std::{fs, sync::atomic::Ordering};

use tempfile::tempdir;
use tona_studio_core::{DrumPatternState, DrumStepState, StudioCore, TrackState};
use tona_studio_native::WorkerPersistence;
use tona_studio_protocol::{
    command::{AgentCommand, CollabCommand},
    ids::{ClipId, TrackId},
    intent::StudioIntent,
    server::SaveStatus,
    sync::SyncState,
};

#[test]
fn test_m37_1b_readonly_and_blocked_fs_returns_save_status_error_never_saved_local() {
    let dir = tempdir().expect("create tempdir");

    // 1. Regular file blocking directory creation guarantees deterministic OS I/O error
    let blocker_file = dir.path().join("not_a_directory");
    fs::write(&blocker_file, b"file blocking mkdir").expect("write blocker file");
    let blocked_proj = blocker_file.join("studio_proj");
    let blocked_str = blocked_proj.to_str().expect("utf8 path");

    let mut core = StudioCore::new();
    let mut persistence = WorkerPersistence::new();

    let open_err = persistence.open_project(&mut core, blocked_str);
    assert!(
        matches!(open_err, SaveStatus::Error { .. }),
        "open_project on impossible directory path must return SaveStatus::Error, got: {open_err:?}"
    );
    assert!(persistence.last_save_error().is_some());

    let save_err = persistence.save_project(&mut core, Some(blocked_str));
    assert!(
        matches!(save_err, SaveStatus::Error { .. }),
        "save_project on impossible directory path must return SaveStatus::Error, got: {save_err:?}"
    );

    // 2. Open valid project, then make snapshots & .tona/ui read-only / blocked and verify SaveStatus::Error
    let valid_proj = dir.path().join("valid_then_readonly");
    let valid_str = valid_proj.to_str().expect("utf8 path");
    let ok_open = persistence.open_project(&mut core, valid_str);
    assert!(
        matches!(ok_open, SaveStatus::SavedLocal { .. }),
        "Initial open_project should succeed: {ok_open:?}"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let readonly_parent = dir.path().join("readonly_parent");
        fs::create_dir_all(&readonly_parent).expect("create readonly_parent");
        let mut ro_perms = fs::metadata(&readonly_parent)
            .expect("metadata")
            .permissions();
        ro_perms.set_mode(0o555);
        fs::set_permissions(&readonly_parent, ro_perms).expect("chmod 0555");

        let mut ro_core = StudioCore::new();
        let mut ro_persistence = WorkerPersistence::new();
        let ro_target = readonly_parent.join("cannot_create_proj");
        let ro_probe_blocked = match fs::create_dir(readonly_parent.join("ro_probe")) {
            Ok(()) => false,
            Err(err) => {
                eprintln!("read-only probe blocked as expected: {err}");
                true
            }
        };
        let ro_open = ro_persistence.open_project(&mut ro_core, ro_target.to_str().expect("utf8"));

        // Restore write bit before assertions so tempdir Drop cleans up cleanly
        let mut rw_perms = fs::metadata(&readonly_parent)
            .expect("metadata")
            .permissions();
        rw_perms.set_mode(0o755);
        fs::set_permissions(&readonly_parent, rw_perms).expect("chmod 0755");

        if ro_probe_blocked {
            assert!(
                matches!(ro_open, SaveStatus::Error { .. }),
                "Read-only parent directory must return SaveStatus::Error, got: {ro_open:?}"
            );
        }
    }

    // Corrupt `.tona/ui` into a regular file so UI session save fails during save_project & record_applied_intent
    let ui_dir = valid_proj.join(".tona").join("ui");
    if ui_dir.exists() {
        fs::remove_dir_all(&ui_dir).expect("remove .tona/ui dir");
    }
    fs::create_dir_all(valid_proj.join(".tona")).expect("create .vibe");
    fs::write(&ui_dir, b"file_instead_of_dir").expect("block .tona/ui with file");

    let pre = core.state().clone();
    let intent = StudioIntent::SetTempoBpm { bpm: 142.0 };
    core.apply_intent(intent.clone()).expect("apply intent");
    let post = core.state().clone();

    let intent_status = persistence.record_applied_intent(&pre, &post, &intent);
    assert!(
        matches!(intent_status, SaveStatus::Error { .. }),
        "record_applied_intent must return SaveStatus::Error when FS write fails, got: {intent_status:?}"
    );

    let broken_save = persistence.save_project(&mut core, None);
    assert!(
        matches!(broken_save, SaveStatus::Error { .. }),
        "save_project must return SaveStatus::Error when FS write fails, got: {broken_save:?}"
    );
}

#[test]
fn test_m37_1b_ui_session_drum_steps_outbox_preservation_and_non_wedging_agent_prompt() {
    let dir = tempdir().expect("create tempdir");
    let proj_path = dir.path().join("m37_1b_roundtrip_proj");
    let proj_str = proj_path.to_str().expect("utf8 path");

    let mut core = StudioCore::new();
    let mut persistence = WorkerPersistence::new();
    assert!(matches!(
        persistence.open_project(&mut core, proj_str),
        SaveStatus::SavedLocal { .. }
    ));

    // Add a drum track with non-empty DrumPatternState::steps + configure custom UiSessionState
    let mut drum_track = TrackState::new(TrackId(7), "drums", "drum");
    drum_track.soloed = true;
    let mut drum_pat = DrumPatternState::new(0);
    drum_pat.steps.insert(
        (0, 0),
        DrumStepState {
            active: true,
            velocity: 120,
        },
    );
    drum_pat.steps.insert(
        (2, 12),
        DrumStepState {
            active: true,
            velocity: 95,
        },
    );
    drum_track.drum_patterns.push(drum_pat);
    core.state_mut().tracks.push(drum_track);

    core.state_mut().px_per_beat = 92.5;
    core.state_mut().scroll_start_beat = 16.0;
    core.state_mut().open_panels = vec![
        String::from("timeline"),
        String::from("devices"),
        String::from("agent_chat"),
    ];
    core.state_mut().active_track = Some(TrackId(7));
    core.state_mut().active_pattern_clip = Some(ClipId(3));

    // Apply two offline edits so outbox has 2 unacknowledged operations
    for bpm in [128.0, 135.0] {
        let pre = core.state().clone();
        let intent = StudioIntent::SetTempoBpm { bpm };
        core.apply_intent(intent.clone()).expect("apply bpm");
        let post = core.state().clone();
        let st = persistence.record_applied_intent(&pre, &post, &intent);
        assert!(matches!(st, SaveStatus::SavedLocal { .. }));
    }
    assert_eq!(persistence.sync_engine().outbox_len(), 2);

    // AgentCommand::Prompt without an attached executor must record real timestamp_ms > 0 and NOT wedge agent_is_busy
    let diag = persistence.handle_agent_chat(
        &mut core,
        &AgentCommand::Prompt {
            prompt: String::from("Tighten the kick transient"),
            context_clip_id: Some(ClipId(3)),
        },
    );
    assert!(diag.is_some());
    assert!(
        !core.state().agent_is_busy,
        "Standalone AgentCommand::Prompt must never leave agent_is_busy wedged true"
    );
    assert_eq!(core.state().agent_messages.len(), 2);
    assert!(core.state().agent_messages[0].timestamp_ms > 0);

    // Verify AgentCommand::Cancel clears agent_is_busy even when an executor IS attached
    persistence.set_agent_executor_attached(true);
    let cancel_flag = persistence.agent_cancel_flag();
    persistence.handle_agent_chat(
        &mut core,
        &AgentCommand::Prompt {
            prompt: String::from("Long running turn"),
            context_clip_id: None,
        },
    );
    assert!(core.state().agent_is_busy);
    assert!(!cancel_flag.load(Ordering::SeqCst));
    persistence.handle_agent_chat(
        &mut core,
        &AgentCommand::Cancel {
            request_id: String::from("req_cancel_1"),
        },
    );
    assert!(!core.state().agent_is_busy);
    assert!(cancel_flag.load(Ordering::SeqCst));

    let save_st = persistence.save_project(&mut core, None);
    assert!(
        matches!(save_st, SaveStatus::SavedLocal { .. }),
        "save_project with non-empty DrumPatternState and UiSessionState must succeed: {save_st:?}"
    );
    drop(persistence);

    // Reopen in fresh StudioCore + WorkerPersistence and verify full UiSessionState + DrumPatternState + outbox restoration
    let mut reopened_core = StudioCore::new();
    let mut reopened_persistence = WorkerPersistence::new();
    let reopen_st = reopened_persistence.open_project(&mut reopened_core, proj_str);
    assert!(matches!(
        reopen_st,
        SaveStatus::SavedLocal { local_ops_count: 2 }
    ));

    assert_eq!(reopened_core.state().px_per_beat, 92.5);
    assert_eq!(reopened_core.state().scroll_start_beat, 16.0);
    assert_eq!(
        reopened_core.state().open_panels,
        vec![
            String::from("timeline"),
            String::from("devices"),
            String::from("agent_chat"),
        ]
    );
    assert_eq!(reopened_core.state().active_track, Some(TrackId(7)));
    assert_eq!(reopened_core.state().active_pattern_clip, Some(ClipId(3)));

    let restored_drum = reopened_core
        .state()
        .find_track(TrackId(7))
        .expect("drum track restored");
    assert!(restored_drum.soloed);
    assert_eq!(restored_drum.drum_patterns.len(), 1);
    assert_eq!(
        restored_drum.drum_patterns[0].steps.get(&(2, 12)),
        Some(&DrumStepState {
            active: true,
            velocity: 95,
        })
    );

    // Local CollabCommand::Join without remote server catchup/ack MUST preserve all 2 offline outbox entries!
    let join_status = reopened_persistence
        .handle_collab(
            &mut reopened_core,
            &CollabCommand::Join {
                peer_id: String::from("peer_local"),
                display_name: String::from("Producer"),
                color_hex: String::from("#10B981"),
            },
        )
        .expect("Join returns SaveStatus");
    assert_eq!(
        reopened_persistence.sync_engine().outbox_len(),
        2,
        "CollabCommand::Join without real server ACK must NEVER wipe unsynced offline outbox"
    );
    assert_eq!(
        reopened_persistence.sync_engine().state(),
        SyncState::LocalOffline
    );
    assert!(matches!(
        join_status,
        SaveStatus::SavedLocal { local_ops_count: 2 }
    ));
}

#[test]
fn test_mc4_real_tonalang_compiler_diagnostics_accepts_symbol_literals_and_comments() {
    let mut core = StudioCore::new();
    let valid_script = r#"// Valid Tona header
bpm: 140
scale: #dorian
lead = PolySynth(waveform: #saw)
"#;
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(valid_script),
    })
    .expect("apply valid script");
    let diags = tona_studio_native::collect_workspace_diagnostics(&core);
    assert!(
        diags.is_empty(),
        "Expected 0 diagnostics for valid Tona with #symbols and // comments, got: {diags:?}"
    );

    let invalid_script = r#"bpm: 1500
synth lead: PolySynth { waveform: #saw
"#;
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(invalid_script),
    })
    .expect("apply invalid script");
    let err_diags = tona_studio_native::collect_workspace_diagnostics(&core);
    assert!(err_diags.len() >= 2);
    assert!(
        err_diags
            .iter()
            .any(|d| { d.severity == tona_studio_protocol::server::DiagnosticSeverity::Error })
    );
}

#[test]
fn test_open_project_same_root_reopen_succeeds_while_second_instance_rejects_lock() {
    let dir = tempdir().expect("create tempdir");
    let proj_dir = dir.path().join("default");
    let proj_str = proj_dir.to_str().expect("utf8 path");

    let mut core = StudioCore::new();
    let mut persistence = WorkerPersistence::new();

    let first = persistence.open_project(&mut core, proj_str);
    assert!(
        matches!(first, SaveStatus::SavedLocal { .. }),
        "Initial open_project must succeed, got: {first:?}"
    );

    // Duplicate startup OpenProject on the same WorkerPersistence must release its own LOCK fd first.
    let second = persistence.open_project(&mut core, proj_str);
    assert!(
        matches!(second, SaveStatus::SavedLocal { .. }),
        "Reopening the already-open project root on the same WorkerPersistence must succeed, got: {second:?}"
    );
    assert!(persistence.last_save_error().is_none());

    // Genuine cross-instance contention must still fail loudly with Lock error.
    let mut rival_core = StudioCore::new();
    let mut rival_persistence = WorkerPersistence::new();
    let contested = rival_persistence.open_project(&mut rival_core, proj_str);
    match contested {
        SaveStatus::Error { message } => {
            assert!(
                message.contains("Lock error"),
                "Expected Lock error for rival instance, got: {message}"
            );
        }
        other => panic!("Expected SaveStatus::Error for rival instance, got: {other:?}"),
    }
}
