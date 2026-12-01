use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(unix)]
use tonalang::ffi_studio_state::StudioDomainEvent;
use tonalang::{
    collab::{
        CasStore, CollabServer, CollabServerEvent, DEFAULT_INITIAL_SCRIPT, SurgicalSpanEditOp,
        atomic_write_durable,
    },
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

fn cleanup_temp_dir(path: &Path) {
    match fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => panic!("Failed to remove {}: {err}", path.display()),
    }
}

fn unique_test_dir(prefix: &str) -> PathBuf {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "tona_m0_persistence_{prefix}_{}_{seq}",
        std::process::id()
    ));
    cleanup_temp_dir(&dir);
    fs::create_dir_all(&dir).expect("Create unique test directory");
    dir
}

fn find_quarantined_corrupt_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let entries = fs::read_dir(dir).expect("Read storage directory");
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && name.starts_with("studio_state.corrupt.")
            && Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            found.push(path);
        }
    }
    found
}

#[test]
fn test_m0_12_truncated_studio_state_json_is_quarantined_and_recovers_main_vs_from_disk() {
    let temp_dir = unique_test_dir("m0_12_quarantine");
    let custom_code = "bpm: 142\nsynth acid_lead: PolySynth { waveform: #saw, cutoff: 1337.hz }\nacid_lead > out;\n#drop 4.bars {\n  acid_lead [C3 Eb3 G3 Bb3]\n}\n";

    {
        let studio =
            TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("Create studio");
        let resp = studio.execute_command(StudioBridgeRequest::LoadScript {
            code: String::from(custom_code),
            quantized: false,
        });
        assert_eq!(resp.save_state(), "saved_local");
        assert!(resp.save_error().is_none());
    }

    let state_path = temp_dir.join("studio_state.json");
    assert!(state_path.exists(), "studio_state.json must exist on disk");
    let original_bytes = fs::read(&state_path).expect("Read original studio_state.json");
    assert!(
        original_bytes.len() > 100,
        "Original studio_state.json should be > 100 bytes"
    );

    // Truncate studio_state.json to exactly 50 bytes
    let truncated_50 = &original_bytes[..50];
    fs::write(&state_path, truncated_50).expect("Truncate studio_state.json to 50 bytes");
    assert_eq!(
        fs::metadata(&state_path)
            .expect("Metadata of truncated file")
            .len(),
        50
    );

    // Reopen studio instance on the same directory
    let reopened = TonaNativeStudioInstance::new(48_000.0, temp_dir.clone())
        .expect("Reopen studio with truncated studio_state.json");
    let state_resp = reopened.execute_command(StudioBridgeRequest::GetStudioState);
    let StudioBridgeResponse::DocumentUpdated {
        code: recovered_code,
        studio_state: Some(snapshot),
        ..
    } = state_resp
    else {
        panic!("Expected DocumentUpdated from GetStudioState");
    };

    // 1. Corrupt 50-byte file must be quarantined to studio_state.corrupt.<unix_ts>.json
    let corrupt_files = find_quarantined_corrupt_files(&temp_dir);
    assert_eq!(
        corrupt_files.len(),
        1,
        "Expected exactly 1 studio_state.corrupt.*.json file, found: {corrupt_files:?}"
    );
    let quarantined_bytes = fs::read(&corrupt_files[0]).expect("Read quarantined file");
    assert_eq!(
        quarantined_bytes, truncated_50,
        "Quarantined file must preserve the exact 50 raw bytes"
    );

    // 2. Source must be recovered from workspace/main.tona, NOT reset to DEFAULT_INITIAL_SCRIPT
    assert_ne!(
        recovered_code, DEFAULT_INITIAL_SCRIPT,
        "Must not overwrite user work with starter code"
    );
    assert_eq!(recovered_code, custom_code);
    assert!(
        snapshot.active_peers.is_empty(),
        "active_peers must not contain hardcoded Sarah/Alex fake peers"
    );

    let disk_main_vs =
        fs::read_to_string(temp_dir.join("workspace").join("main.tona")).expect("Read main.tona");
    assert_eq!(disk_main_vs, custom_code);

    cleanup_temp_dir(&temp_dir);
}

#[test]
fn test_m0_14_cas_store_corrupted_byte_returns_invalid_data_and_atomic_write_durable() {
    let temp_dir = unique_test_dir("m0_14_cas");
    let cas = CasStore::new(temp_dir.join("cas"));

    let payload = b"RIFF_TONA_DURABLE_CAS_AUDIO_SAMPLE_PAYLOAD_V1";
    let sha256_hex = cas.put_blob(payload).expect("put_blob must succeed");

    // Verify clean read passes SHA-256 verification
    let read_back = cas
        .get_blob(&sha256_hex)
        .expect("get_blob on uncorrupted blob must succeed");
    assert_eq!(read_back.as_slice(), payload);

    // Corrupt a single byte in the on-disk CAS blob file
    let blob_path = cas.blob_path(&sha256_hex);
    let mut raw_on_disk = fs::read(&blob_path).expect("Read raw blob file");
    raw_on_disk[4] ^= 0xFF;
    atomic_write_durable(&blob_path, &raw_on_disk).expect("Write corrupted byte to blob file");

    // Verify get_blob detects SHA-256 mismatch and returns InvalidData
    let err = cas
        .get_blob(&sha256_hex)
        .expect_err("Corrupted CAS blob must fail SHA-256 verification");
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert!(
        err.to_string().contains("SHA-256 mismatch"),
        "Unexpected error message: {err}"
    );

    cleanup_temp_dir(&temp_dir);
}

#[test]
fn test_m0_16_collab_server_wal_replay_under_5_edit_snapshot_threshold() {
    let temp_dir = unique_test_dir("m0_16_wal_replay");
    let session_hash = "walreplay001";

    let step1_src = "bpm: 128\nsynth lead: PolySynth { cutoff: 400.hz }\nlead > out;\n";
    let step2_src = "bpm: 135\nsynth lead: PolySynth { cutoff: 400.hz }\nlead > out;\n";
    let step3_src = "bpm: 135\nsynth lead: PolySynth { cutoff: 1850.hz }\nlead > out;\n";

    {
        let server = CollabServer::with_storage(&temp_dir).expect("Init CollabServer");

        // Edit 1 (rev 1)
        let ev1 = server
            .apply_surgical_edit(
                session_hash,
                SurgicalSpanEditOp {
                    peer_id: String::from("peer_a"),
                    base_revision: 0,
                    start_byte: 0,
                    end_byte: 0,
                    replacement_text: String::from(step1_src),
                    description: String::from("Initial script"),
                },
            )
            .expect("Apply edit 1");
        assert!(matches!(
            ev1,
            CollabServerEvent::EditApplied { revision: 1, .. }
        ));

        // Edit 2 (rev 2): 128 -> 135
        let bpm_pos = step1_src.find("128").expect("find 128");
        let ev2 = server
            .apply_surgical_edit(
                session_hash,
                SurgicalSpanEditOp {
                    peer_id: String::from("peer_a"),
                    base_revision: 1,
                    start_byte: bpm_pos,
                    end_byte: bpm_pos + 3,
                    replacement_text: String::from("135"),
                    description: String::from("Bump BPM to 135"),
                },
            )
            .expect("Apply edit 2");
        assert!(matches!(
            ev2,
            CollabServerEvent::EditApplied { revision: 2, .. }
        ));

        // Edit 3 (rev 3): 400.hz -> 1850.hz
        let cutoff_pos = step2_src.find("400.hz").expect("find 400.hz");
        let ev3 = server
            .apply_surgical_edit(
                session_hash,
                SurgicalSpanEditOp {
                    peer_id: String::from("peer_b"),
                    base_revision: 2,
                    start_byte: cutoff_pos,
                    end_byte: cutoff_pos + "400.hz".len(),
                    replacement_text: String::from("1850.hz"),
                    description: String::from("Open cutoff to 1850.hz"),
                },
            )
            .expect("Apply edit 3");
        assert!(matches!(
            ev3,
            CollabServerEvent::EditApplied { revision: 3, .. }
        ));

        // Verify that fewer than 5 edits have not written a .json snapshot yet, only the .wal.jsonl
        let json_snap_path = temp_dir.join("sessions").join("walreplay001.json");
        let wal_path = temp_dir.join("sessions").join("walreplay001.wal.jsonl");
        assert!(wal_path.exists(), "WAL file must exist after 3 edits");
        assert!(
            !json_snap_path.exists(),
            "Snapshot .json must not be written before the 5-edit threshold"
        );
    }

    // Drop server and construct a brand-new CollabServer::with_storage(&temp_dir)
    let restarted =
        CollabServer::with_storage(&temp_dir).expect("Restart CollabServer from storage");
    let view = restarted
        .create_or_get_session(Some(session_hash), None, None)
        .expect("Recover session from WAL");

    assert_eq!(
        view.revision, 3,
        "Restarted CollabServer must replay WAL to revision 3"
    );
    assert_eq!(view.source, step3_src);

    cleanup_temp_dir(&temp_dir);
}

#[test]
fn test_m0_15_400_sequential_studio_commands_keep_studio_state_json_under_512_kb() {
    let temp_dir = unique_test_dir("m0_15_400_cmds");
    let studio =
        TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("Create studio instance");

    for i in 1..=400 {
        let bpm = 110.0 + (f64::from(i % 40) * 0.5);
        let cutoff = 250 + (i * 5) % 2400;
        let script = format!(
            "bpm: {bpm:.1}\nsynth sub: PolySynth {{ waveform: #saw, cutoff: {cutoff}.hz }}\nsub > out;\n#main 4.bars {{\n  sub [C2 Eb2 G2 Bb2]\n}}\n"
        );
        let resp = studio.execute_command(StudioBridgeRequest::LoadScript {
            code: script,
            quantized: true,
        });
        assert_eq!(resp.save_state(), "saved_local");
    }

    let state_path = temp_dir.join("studio_state.json");
    let size_bytes = fs::metadata(&state_path)
        .expect("studio_state.json metadata")
        .len();
    assert!(
        size_bytes < 512 * 1024,
        "studio_state.json after 400 commands must be < 512 KB, was {size_bytes} bytes"
    );

    cleanup_temp_dir(&temp_dir);
}

#[test]
#[cfg(unix)]
fn test_m0_13_readonly_storage_directory_surfaces_save_error_in_studio_bridge_response() {
    use std::os::unix::fs::PermissionsExt;

    let temp_dir = unique_test_dir("m0_13_readonly");
    let studio =
        TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("Create studio instance");

    // Make the storage directory and workspace directory read-only (0555)
    let ws_dir = temp_dir.join("workspace");
    let tracks_dir = ws_dir.join("tracks");
    fs::set_permissions(&tracks_dir, fs::Permissions::from_mode(0o555))
        .expect("chmod 0555 tracks_dir");
    fs::set_permissions(&ws_dir, fs::Permissions::from_mode(0o555)).expect("chmod 0555 ws_dir");
    fs::set_permissions(&temp_dir, fs::Permissions::from_mode(0o555)).expect("chmod 0555 temp_dir");

    let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::UpsertTempoNode {
            bar: 2.0,
            bpm: 145.0,
            curve_to_next: String::from("linear"),
            time_signature: String::from("4/4"),
        },
    });

    // Restore permissions before assertions so cleanup always succeeds
    fs::set_permissions(&temp_dir, fs::Permissions::from_mode(0o755))
        .expect("restore temp_dir permissions");
    fs::set_permissions(&ws_dir, fs::Permissions::from_mode(0o755))
        .expect("restore ws_dir permissions");
    if tracks_dir.exists() {
        fs::set_permissions(&tracks_dir, fs::Permissions::from_mode(0o755))
            .expect("restore tracks_dir permissions");
    }

    assert_eq!(
        resp.save_state(),
        "error",
        "Read-only storage directory must set save_state to 'error'"
    );
    let err_msg = resp
        .save_error()
        .expect("Read-only storage directory must populate save_error in StudioBridgeResponse");
    assert!(
        err_msg.contains("read-only")
            || err_msg.contains("Permission denied")
            || err_msg.contains("Failed to persist"),
        "save_error should describe persistence failure, got: {err_msg}"
    );

    if let StudioBridgeResponse::DocumentUpdated {
        save_state,
        save_error,
        studio_state: Some(st),
        ..
    } = resp
    {
        assert_eq!(save_state, "error");
        assert!(save_error.is_some());
        assert_eq!(st.save_state, "error");
        assert!(st.save_error.is_some());
    } else {
        panic!("Expected DocumentUpdated response");
    }

    cleanup_temp_dir(&temp_dir);
}
