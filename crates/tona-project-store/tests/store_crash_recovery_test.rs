//! Integration tests verifying WAL framing, atomic durable writes, snapshot compaction,
//! and crash recovery across 37 diverse domain operations with torn-tail quarantine.

use std::{
    fs::{self, OpenOptions},
    io::Write,
};

use tempfile::tempdir;
use tona_project_store::{
    FsProjectStore, ProjectStore, WalLog, atomic_write_durable, load_newest_snapshot, save_snapshot,
};
use tona_studio_core::StudioState;
use tona_studio_protocol::{
    ids::{Beat, Db, DeviceId, MarkerId, Pan, ParamId, Rev, TrackId},
    intent::StudioIntent,
};

#[test]
fn test_atomic_write_durable_replaces_atomically() {
    let dir = tempdir().expect("failed to create temp dir");
    let target = dir.path().join("sub").join("config.json");

    let data_v1 = b"{\"version\": 1}";
    atomic_write_durable(&target, data_v1).expect("initial atomic write failed");
    assert_eq!(
        fs::read(&target).expect("read failed"),
        data_v1,
        "written content must match v1"
    );

    // Verify no leftover .tmp files exist.
    let parent = target.parent().expect("parent dir");
    for entry in fs::read_dir(parent).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".tmp."),
            "temporary file was not cleaned up: {name}"
        );
    }

    // Overwrite with v2.
    let data_v2 = b"{\"version\": 2, \"updated\": true}";
    atomic_write_durable(&target, data_v2).expect("overwrite atomic write failed");
    assert_eq!(
        fs::read(&target).expect("read failed"),
        data_v2,
        "written content must match v2"
    );

    // Verify again no leftover .tmp files.
    for entry in fs::read_dir(parent).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".tmp."),
            "temporary file was not cleaned up after overwrite: {name}"
        );
    }
}

#[test]
fn test_snapshot_compaction_and_fallback_pruning() {
    let dir = tempdir().expect("failed to create temp dir");
    let snapshots_dir = dir.path().join("snapshots");

    let mut state = StudioState::new();
    state.code_text = String::from("// Snapshot Rev 10");
    save_snapshot(&snapshots_dir, Rev(10), &state).expect("save 10");

    state.code_text = String::from("// Snapshot Rev 20");
    save_snapshot(&snapshots_dir, Rev(20), &state).expect("save 20");

    state.code_text = String::from("// Snapshot Rev 30");
    save_snapshot(&snapshots_dir, Rev(30), &state).expect("save 30");

    state.code_text = String::from("// Snapshot Rev 40");
    save_snapshot(&snapshots_dir, Rev(40), &state).expect("save 40");

    // Verify CURRENT points at newest rev 40.
    let current_content = fs::read_to_string(snapshots_dir.join("CURRENT")).expect("read CURRENT");
    assert!(
        current_content.contains("00000000000000000040.snap"),
        "CURRENT must point at rev 40: {current_content}"
    );

    // Verify max 3 snapshots kept: rev 10 must have been pruned away.
    assert!(
        !snapshots_dir.join("00000000000000000010.snap").exists(),
        "Rev 10 should have been pruned"
    );
    assert!(
        snapshots_dir.join("00000000000000000020.snap").exists(),
        "Rev 20 should exist"
    );
    assert!(
        snapshots_dir.join("00000000000000000030.snap").exists(),
        "Rev 30 should exist"
    );
    assert!(
        snapshots_dir.join("00000000000000000040.snap").exists(),
        "Rev 40 should exist"
    );

    // Test corrupted CURRENT snapshot falls back to previous valid snapshot.
    let snap_40_path = snapshots_dir.join("00000000000000000040.snap");
    fs::write(&snap_40_path, b"GARBAGE_CORRUPTED_SNAPSHOT_BYTES").expect("corrupt 40");

    let loaded = load_newest_snapshot(&snapshots_dir)
        .expect("fallback load must succeed")
        .expect("must find a valid snapshot");
    assert_eq!(
        loaded.0,
        Rev(30),
        "should fall back to rev 30 after rev 40 corruption"
    );
    assert_eq!(loaded.1.code_text, "// Snapshot Rev 30");
}

#[test]
fn test_wal_quarantine_detects_and_truncates_torn_tail() {
    let dir = tempdir().expect("failed to create temp dir");
    let wal_path = dir.path().join("test.oplog");
    let quarantine_dir = dir.path().join("quarantine");

    let mut log = WalLog::open_or_create(&wal_path).expect("open WAL");

    // Append 3 valid records.
    for i in 1..=3u64 {
        let record = tona_project_store::OpLogRecord::new(
            tona_studio_protocol::ids::OpId(i as u128),
            Rev(i),
            None,
            StudioIntent::SetTempoBpm {
                bpm: 120.0 + (i as f64),
            },
            None,
            1_700_000_000_000u64 + i,
        );
        log.append(&record).expect("append valid record");
    }
    drop(log);

    let valid_len = fs::metadata(&wal_path).expect("metadata").len();

    // Corrupt WAL by appending trailing torn bytes.
    let mut file = OpenOptions::new()
        .append(true)
        .open(&wal_path)
        .expect("open append");
    let garbage_tail = b"VWAL\x01\x00\xff\x00\x00\x00\x12\x34\x56\x78torn_payload_partial";
    file.write_all(garbage_tail).expect("write garbage");
    file.sync_all().expect("sync");
    drop(file);

    // Recover WAL.
    let (mut recovered_log, recovery) =
        WalLog::recover_and_open(&wal_path, &quarantine_dir).expect("recover WAL");

    assert_eq!(
        recovery.records.len(),
        3,
        "Must recover all 3 valid records"
    );
    assert!(recovery.torn_tail_detected, "Must flag torn tail detection");
    assert_eq!(
        recovery.quarantined_bytes,
        garbage_tail.len(),
        "Quarantined byte count must match garbage length"
    );

    // Check truncated length.
    let truncated_len = fs::metadata(&wal_path).expect("metadata").len();
    assert_eq!(
        truncated_len, valid_len,
        "WAL file must be truncated back to valid size"
    );

    // Check quarantine directory.
    assert!(quarantine_dir.exists(), "Quarantine directory must exist");
    let mut quarantined_bins = 0;
    let mut quarantined_reasons = 0;
    for entry in fs::read_dir(&quarantine_dir).expect("read quarantine") {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "bin") {
            quarantined_bins += 1;
            let bytes = fs::read(&path).expect("read quarantined bin");
            assert_eq!(bytes, garbage_tail);
        } else if path.extension().is_some_and(|ext| ext == "reason") {
            quarantined_reasons += 1;
            let reason_text = fs::read_to_string(&path).expect("read reason");
            assert!(reason_text.contains("Quarantine Reason:"));
        }
    }
    assert_eq!(quarantined_bins, 1);
    assert_eq!(quarantined_reasons, 1);

    // Verify append works cleanly on recovered log.
    let record_4 = tona_project_store::OpLogRecord::new(
        tona_studio_protocol::ids::OpId(4),
        Rev(4),
        None,
        StudioIntent::SetTempoBpm { bpm: 135.0 },
        None,
        1_700_000_000_004,
    );
    recovered_log
        .append(&record_4)
        .expect("append to recovered log");
    drop(recovered_log);

    // Reopen without corruption.
    let (_, second_recovery) =
        WalLog::recover_and_open(&wal_path, &quarantine_dir).expect("second recover");
    assert_eq!(second_recovery.records.len(), 4);
    assert!(!second_recovery.torn_tail_detected);
}

#[test]
fn test_store_crash_recovery_37_operations() {
    let dir = tempdir().expect("failed to create temp dir");
    let project_root = dir.path().join("my_tona_project");

    let (mut store, maybe_report) =
        FsProjectStore::open_or_create(&project_root, "proj-1234", "Masterpiece Track")
            .expect("create project");
    assert!(
        maybe_report.is_none(),
        "Creation should have no recovery report"
    );

    // Define 37 distinct operations across code text, tracks, mixer, transport, and markers.
    let operations: [StudioIntent; 37] = [
        // 1. Initial code text edit.
        StudioIntent::EditCodeText {
            new_text: String::from(
                r#"// Initial project draft
fn main() { return; }
"#,
            ),
        },
        // 2. Set tempo.
        StudioIntent::SetTempoBpm { bpm: 128.0 },
        // 3. Set time signature.
        StudioIntent::SetTimeSignature {
            numerator: 4,
            denominator: 4,
        },
        // 4. Set loop region.
        StudioIntent::SetLoopRegion {
            start: Beat(0.0),
            end: Beat(16.0),
        },
        // 5. Enable loop.
        StudioIntent::ToggleLoop {
            enabled: Some(true),
        },
        // 6. Add synth track.
        StudioIntent::AddTrack {
            name: String::from("Acid Synth"),
            track_type: String::from("synth"),
        },
        // 7. Add bass track.
        StudioIntent::AddTrack {
            name: String::from("Sub Bass"),
            track_type: String::from("synth"),
        },
        // 8. Add drum track.
        StudioIntent::AddTrack {
            name: String::from("Drum Machine"),
            track_type: String::from("audio"),
        },
        // 9. Add vocal track.
        StudioIntent::AddTrack {
            name: String::from("Vocal Chop"),
            track_type: String::from("audio"),
        },
        // 10. Rename track 11.
        StudioIntent::RenameTrack {
            track_id: TrackId(11),
            name: String::from("303 Acid Lead"),
        },
        // 11. Adjust track 11 volume.
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(11),
            volume: Db(-3.5),
        },
        // 12. Adjust track 11 pan.
        StudioIntent::SetTrackPan {
            track_id: TrackId(11),
            pan: Pan(-0.25),
        },
        // 13. Set track 11 color.
        StudioIntent::SetTrackColor {
            track_id: TrackId(11),
            color_hex: String::from("#ff0077"),
        },
        // 14. Solo track 11.
        StudioIntent::ToggleTrackSolo {
            track_id: TrackId(11),
        },
        // 15. Unsolo track 11.
        StudioIntent::ToggleTrackSolo {
            track_id: TrackId(11),
        },
        // 16. Arm track 11.
        StudioIntent::ToggleTrackArm {
            track_id: TrackId(11),
        },
        // 17. Adjust track 12 volume.
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(12),
            volume: Db(-1.0),
        },
        // 18. Adjust track 12 pan.
        StudioIntent::SetTrackPan {
            track_id: TrackId(12),
            pan: Pan(0.15),
        },
        // 19. Insert device into track 11.
        StudioIntent::InsertDevice {
            track_id: TrackId(11),
            device_id: Some(DeviceId(101)),
            device_type: String::from("filter"),
            slot_index: 0,
        },
        // 20. Set device parameter on track 11.
        StudioIntent::SetDeviceParam {
            track_id: TrackId(11),
            device_id: DeviceId(101),
            param_id: ParamId(1),
            value: 0.82,
        },
        // 21. Take intermediate snapshot at op 20.
        // 21. Insert second device into track 11.
        StudioIntent::InsertDevice {
            track_id: TrackId(11),
            device_id: Some(DeviceId(102)),
            device_type: String::from("reverb"),
            slot_index: 1,
        },
        // 22. Toggle device bypass.
        StudioIntent::ToggleDeviceBypass {
            track_id: TrackId(11),
            device_id: DeviceId(102),
        },
        // 23. Add arrangement marker 1.
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(1)),
            position: Beat(0.0),
            label: String::from("Intro"),
            color_hex: Some(String::from("#ffffff")),
        },
        // 24. Add arrangement marker 2.
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(2)),
            position: Beat(16.0),
            label: String::from("Build Up"),
            color_hex: Some(String::from("#ffaa00")),
        },
        // 25. Add arrangement marker 3.
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(3)),
            position: Beat(32.0),
            label: String::from("Main Drop"),
            color_hex: Some(String::from("#ff0000")),
        },
        // 26. Add arrangement marker 4.
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(4)),
            position: Beat(64.0),
            label: String::from("Temporary Outro"),
            color_hex: Some(String::from("#777777")),
        },
        // 27. Delete temporary marker 4.
        StudioIntent::DeleteMarker {
            marker_id: MarkerId(4),
        },
        // 28. Edit code text with arrangement logic.
        StudioIntent::EditCodeText {
            new_text: String::from(
                r#"// Tona Arranger
fn main() {
  intro();
  drop();
}
"#,
            ),
        },
        // 29. Change tempo for drop.
        StudioIntent::SetTempoBpm { bpm: 142.0 },
        // 30. Adjust track 13 volume.
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(13),
            volume: Db(-2.5),
        },
        // 31. Mute track 13.
        StudioIntent::ToggleTrackMute {
            track_id: TrackId(13),
        },
        // 32. Unmute track 13.
        StudioIntent::ToggleTrackMute {
            track_id: TrackId(13),
        },
        // 33. Add ambient pad track.
        StudioIntent::AddTrack {
            name: String::from("Pad Ambience"),
            track_type: String::from("synth"),
        },
        // 34. Color pad track.
        StudioIntent::SetTrackColor {
            track_id: TrackId(15),
            color_hex: String::from("#00ffee"),
        },
        // 35. Set pad volume.
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(15),
            volume: Db(-6.0),
        },
        // 36. Set pad pan.
        StudioIntent::SetTrackPan {
            track_id: TrackId(15),
            pan: Pan(-0.6),
        },
        // 37. Final production code text.
        StudioIntent::EditCodeText {
            new_text: String::from(
                r#"// Cyberpunk Anthem 2026
// Author: AI & Producer
fn main() {
  play_stems();
}
"#,
            ),
        },
    ];

    // Commit all 37 operations through FsProjectStore.
    for (i, intent) in operations.into_iter().enumerate() {
        let op_num = i + 1;
        let record = store
            .commit_intent(intent)
            .unwrap_or_else(|err| panic!("Operation {op_num} failed: {err}"));
        assert_eq!(
            record.op_id.0, op_num as u128,
            "Monotonic op_id sequence mismatch"
        );

        // Take a snapshot at op 20 to test snapshot + subsequent replay together!
        if op_num == 20 {
            store.save_snapshot().expect("save intermediate snapshot");
        }
    }

    // Verify state after 37 operations.
    let expected_state = store.state().clone();
    let expected_rev = expected_state.revision;
    let expected_op_seq = expected_state.op_seq;
    let expected_code = expected_state.code_text.clone();

    assert_eq!(expected_state.transport.bpm, 142.0);
    assert_eq!(expected_state.tracks.len(), 6);
    assert_eq!(expected_state.markers.len(), 3);
    assert_eq!(
        expected_code,
        r#"// Cyberpunk Anthem 2026
// Author: AI & Producer
fn main() {
  play_stems();
}
"#
    );

    // Verify workspace/main.tona mirror matches code_text.
    let main_vs_content = fs::read_to_string(project_root.join("workspace").join("main.tona"))
        .expect("read main.tona");
    assert_eq!(main_vs_content, expected_code);

    // Close the store by dropping it, releasing the file lock.
    drop(store);

    // Simulate crash / torn tail: append corrupt garbage trailing bytes to the active .oplog file.
    let active_oplog = project_root.join("log").join("00000000000000000001.oplog");
    let valid_file_len = fs::metadata(&active_oplog).expect("metadata").len();

    let mut file = OpenOptions::new()
        .append(true)
        .open(&active_oplog)
        .expect("open oplog for append");
    let corrupt_trailing_bytes =
        b"VWAL\x01\x00\xaa\xbb\xcc\xdd\xee\xff\x00\x11partial_torn_frame_during_simulated_sigkill";
    file.write_all(corrupt_trailing_bytes)
        .expect("write corrupt trailing bytes");
    file.sync_all().expect("sync corrupt bytes");
    drop(file);

    let corrupt_file_len = fs::metadata(&active_oplog).expect("metadata").len();
    assert_eq!(
        corrupt_file_len,
        valid_file_len + corrupt_trailing_bytes.len() as u64
    );

    // Now reopen the project, which will execute recovery:
    // 1. Load newest valid snapshot (rev 20).
    // 2. Replay remaining records (21..=37).
    // 3. Detect and truncate the torn tail into quarantine/.
    let (mut recovered_store, recovery_report) =
        FsProjectStore::open(&project_root).expect("reopening project and recovery must succeed");

    assert!(
        recovery_report.torn_tail_detected,
        "Recovery must detect torn tail"
    );
    assert_eq!(
        recovery_report.quarantined_bytes,
        corrupt_trailing_bytes.len(),
        "Quarantined bytes count must match corrupt tail length"
    );
    assert!(
        recovery_report.quarantine_reason.is_some(),
        "Quarantine explanation must be populated"
    );
    assert_eq!(
        recovery_report.snapshot_rev,
        Some(Rev(21)),
        "Snapshot loaded should be at rev 21"
    );
    assert_eq!(
        recovery_report.final_rev, expected_rev,
        "Final revision must match expected post-37 state"
    );

    // Verify oplog was truncated back to clean valid boundary.
    let cleaned_file_len = fs::metadata(&active_oplog).expect("metadata").len();
    assert_eq!(
        cleaned_file_len, valid_file_len,
        "Oplog file must be cleanly truncated back to valid length"
    );

    // Verify quarantine artifacts exist.
    let quarantine_dir = project_root.join("quarantine");
    assert!(quarantine_dir.exists());
    let mut bin_found = false;
    let mut reason_found = false;
    for entry in fs::read_dir(&quarantine_dir).expect("read quarantine") {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "bin") {
            bin_found = true;
            let bytes = fs::read(&path).expect("read bin");
            assert_eq!(bytes, corrupt_trailing_bytes);
        } else if path.extension().is_some_and(|ext| ext == "reason") {
            reason_found = true;
            let text = fs::read_to_string(&path).expect("read reason");
            assert!(text.contains("Quarantine Reason:"));
        }
    }
    assert!(bin_found, "Quarantined .bin file must exist");
    assert!(reason_found, "Quarantined .reason file must exist");

    // Verify recovered in-memory state is byte-for-byte identical to the state before the crash.
    assert_eq!(recovered_store.state(), &expected_state);
    assert_eq!(recovered_store.state().revision, expected_rev);
    assert_eq!(recovered_store.state().op_seq, expected_op_seq);
    assert_eq!(recovered_store.state().tracks.len(), 6);
    assert_eq!(recovered_store.state().markers.len(), 3);
    assert_eq!(recovered_store.state().transport.bpm, 142.0);

    // Verify workspace mirrors were updated during recovery.
    let recovered_main_vs = fs::read_to_string(project_root.join("workspace").join("main.tona"))
        .expect("read main.tona");
    assert_eq!(recovered_main_vs, expected_code);

    // Verify we can continue committing operations to the cleanly recovered store (Op 38).
    let op_38 = StudioIntent::SetTempoBpm { bpm: 120.0 };
    let rec_38 = recovered_store
        .commit_intent(op_38)
        .expect("committing 38th op on recovered store must succeed");
    assert_eq!(rec_38.op_id.0, 38);
    assert_eq!(recovered_store.state().transport.bpm, 120.0);

    // Reopen again and ensure it is completely clean.
    drop(recovered_store);
    let (reopened_store, report2) =
        FsProjectStore::open(&project_root).expect("subsequent open must succeed");
    assert!(
        report2.is_clean(),
        "Second open should have zero corruption"
    );
    assert_eq!(reopened_store.state().transport.bpm, 120.0);
}

fn build_37_operations() -> [StudioIntent; 37] {
    [
        StudioIntent::EditCodeText {
            new_text: String::from(
                r#"// Initial project draft
fn main() { return; }
"#,
            ),
        },
        StudioIntent::SetTempoBpm { bpm: 128.0 },
        StudioIntent::SetTimeSignature {
            numerator: 4,
            denominator: 4,
        },
        StudioIntent::SetLoopRegion {
            start: Beat(0.0),
            end: Beat(16.0),
        },
        StudioIntent::ToggleLoop {
            enabled: Some(true),
        },
        StudioIntent::AddTrack {
            name: String::from("Acid Synth"),
            track_type: String::from("synth"),
        },
        StudioIntent::AddTrack {
            name: String::from("Sub Bass"),
            track_type: String::from("synth"),
        },
        StudioIntent::AddTrack {
            name: String::from("Drum Machine"),
            track_type: String::from("audio"),
        },
        StudioIntent::AddTrack {
            name: String::from("Vocal Chop"),
            track_type: String::from("audio"),
        },
        StudioIntent::RenameTrack {
            track_id: TrackId(11),
            name: String::from("303 Acid Lead"),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(11),
            volume: Db(-3.5),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(11),
            pan: Pan(-0.25),
        },
        StudioIntent::SetTrackColor {
            track_id: TrackId(11),
            color_hex: String::from("#ff0077"),
        },
        StudioIntent::ToggleTrackSolo {
            track_id: TrackId(11),
        },
        StudioIntent::ToggleTrackSolo {
            track_id: TrackId(11),
        },
        StudioIntent::ToggleTrackArm {
            track_id: TrackId(11),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(12),
            volume: Db(-1.0),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(12),
            pan: Pan(0.15),
        },
        StudioIntent::InsertDevice {
            track_id: TrackId(11),
            device_id: Some(DeviceId(101)),
            device_type: String::from("filter"),
            slot_index: 0,
        },
        StudioIntent::SetDeviceParam {
            track_id: TrackId(11),
            device_id: DeviceId(101),
            param_id: ParamId(1),
            value: 0.82,
        },
        StudioIntent::InsertDevice {
            track_id: TrackId(11),
            device_id: Some(DeviceId(102)),
            device_type: String::from("reverb"),
            slot_index: 1,
        },
        StudioIntent::ToggleDeviceBypass {
            track_id: TrackId(11),
            device_id: DeviceId(102),
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(1)),
            position: Beat(0.0),
            label: String::from("Intro"),
            color_hex: Some(String::from("#ffffff")),
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(2)),
            position: Beat(16.0),
            label: String::from("Build Up"),
            color_hex: Some(String::from("#ffaa00")),
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(3)),
            position: Beat(32.0),
            label: String::from("Main Drop"),
            color_hex: Some(String::from("#ff0000")),
        },
        StudioIntent::UpsertMarker {
            marker_id: Some(MarkerId(4)),
            position: Beat(64.0),
            label: String::from("Temporary Outro"),
            color_hex: Some(String::from("#777777")),
        },
        StudioIntent::DeleteMarker {
            marker_id: MarkerId(4),
        },
        StudioIntent::EditCodeText {
            new_text: String::from(
                r#"// Tona Arranger
fn main() {
  intro();
  drop();
}
"#,
            ),
        },
        StudioIntent::SetTempoBpm { bpm: 142.0 },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(13),
            volume: Db(-2.5),
        },
        StudioIntent::ToggleTrackMute {
            track_id: TrackId(13),
        },
        StudioIntent::ToggleTrackMute {
            track_id: TrackId(13),
        },
        StudioIntent::AddTrack {
            name: String::from("Pad Ambience"),
            track_type: String::from("synth"),
        },
        StudioIntent::SetTrackColor {
            track_id: TrackId(15),
            color_hex: String::from("#00ffee"),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(15),
            volume: Db(-6.0),
        },
        StudioIntent::SetTrackPan {
            track_id: TrackId(15),
            pan: Pan(-0.6),
        },
        StudioIntent::EditCodeText {
            new_text: String::from(
                r#"// Cyberpunk Anthem 2026
// Author: AI & Producer
fn main() {
  play_stems();
}
"#,
            ),
        },
    ]
}

#[test]
fn test_mc5_child_process_sigkill_crash_recovery_37_ops_3_vs_files() {
    const CHILD_ENV: &str = "TONA_MC5_CRASH_CHILD_ROOT";
    let torn_frame_38 =
        b"VWAL\x01\x00\x99\x00\x00\x00\xde\xad\xbe\xefpartial_38th_wal_frame_before_sigkill";

    match std::env::var(CHILD_ENV) {
        Ok(child_root_str) => {
            let project_root = std::path::PathBuf::from(child_root_str);
            let (mut store, _) = tona_project_store::NativeFsStore::open_or_create(
                &project_root,
                "proj-mc5",
                "MC5 Child SIGKILL Recovery",
            )
            .expect("child open_or_create failed");

            for (i, intent) in build_37_operations().into_iter().enumerate() {
                let op_num = i + 1;
                store
                    .commit_intent(intent)
                    .expect("child commit_intent failed");
                if op_num == 20 {
                    store.save_snapshot().expect("child save_snapshot failed");
                }
            }

            // Write partial 38th WAL frame right before SIGKILL
            let active_oplog = project_root.join("log").join("00000000000000000001.oplog");
            let mut oplog_file = OpenOptions::new()
                .append(true)
                .open(&active_oplog)
                .expect("child open oplog for 38th torn write");
            oplog_file
                .write_all(torn_frame_38)
                .expect("child write partial 38th frame");
            oplog_file.sync_all().expect("child sync torn frame");

            // Signal parent that 37 ops + 3 .tona files + partial 38th frame are on disk
            let ready_marker = project_root.join(".ready_for_sigkill");
            fs::write(&ready_marker, b"ready").expect("write ready marker");

            // Hold process alive with open handles until parent sends SIGKILL
            loop {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(err) => panic!("invalid {CHILD_ENV} environment variable: {err}"),
    }

    let dir = tempdir().expect("create tempdir");
    let project_root = dir.path().join("mc5_sigkill_project");
    let ready_marker = project_root.join(".ready_for_sigkill");

    let mut child = std::process::Command::new(std::env::current_exe().expect("current_exe"))
        .arg("--exact")
        .arg("test_mc5_child_process_sigkill_crash_recovery_37_ops_3_vs_files")
        .arg("--nocapture")
        .env(CHILD_ENV, &project_root)
        .spawn()
        .expect("failed to spawn child process");

    let start = std::time::Instant::now();
    while !ready_marker.exists() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "timed out waiting for child process to write 37 ops"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Terminate child process mid-write via SIGKILL
    child.kill().expect("failed to send SIGKILL to child");
    let exit_status = child.wait().expect("failed to wait on killed child");
    assert!(
        !exit_status.success(),
        "killed child process must not exit with success"
    );
    fs::remove_file(&ready_marker).expect("remove ready marker after child exit");

    // Capture expected 3 .tona files written before crash
    let main_vs = project_root.join("workspace").join("main.tona");
    let drums_vs = project_root
        .join("workspace")
        .join("tracks")
        .join("drums.tona");
    let bass_vs = project_root
        .join("workspace")
        .join("tracks")
        .join("bass.tona");
    assert!(main_vs.exists(), "workspace/main.tona must exist");
    assert!(drums_vs.exists(), "workspace/tracks/drums.tona must exist");
    assert!(bass_vs.exists(), "workspace/tracks/bass.tona must exist");

    // Reopen NativeFsStore and verify 37 committed ops + 3 .tona files + torn tail backup
    let (recovered_store, report) =
        tona_project_store::NativeFsStore::open(&project_root).expect("reopen after SIGKILL");
    assert!(report.torn_tail_detected);
    assert_eq!(report.quarantined_bytes, torn_frame_38.len());
    assert_eq!(report.snapshot_rev, Some(Rev(21)));
    assert_eq!(report.final_rev, Rev(38));
    assert_eq!(recovered_store.state().transport.bpm, 142.0);
    assert_eq!(recovered_store.state().tracks.len(), 6);
    assert_eq!(recovered_store.state().markers.len(), 3);

    assert_eq!(
        fs::read_to_string(&main_vs).expect("read main.tona"),
        r#"// Cyberpunk Anthem 2026
// Author: AI & Producer
fn main() {
  play_stems();
}
"#
    );
    assert!(
        fs::read_to_string(&drums_vs)
            .expect("read drums.tona")
            .contains("Drum Machine")
    );
    assert!(
        fs::read_to_string(&bass_vs)
            .expect("read bass.tona")
            .contains("Sub Bass")
    );

    // Verify torn tail was backed up to both quarantine/ and .tona/corrupt/
    for dir_path in [
        project_root.join("quarantine"),
        project_root.join(".tona").join("corrupt"),
    ] {
        assert!(
            dir_path.exists(),
            "corrupt backup dir must exist: {}",
            dir_path.display()
        );
        let has_bin = fs::read_dir(&dir_path)
            .expect("read corrupt dir")
            .any(|entry_res| {
                let entry = entry_res.expect("read corrupt dir entry");
                entry.path().extension().is_some_and(|ext| ext == "bin")
                    && fs::read(entry.path()).expect("read corrupt .bin backup") == torn_frame_38
            });
        assert!(
            has_bin,
            "torn tail .bin backup must exist in {}",
            dir_path.display()
        );
    }
}

#[test]
fn test_mc5_libafl_wal_fuzzer_10000_mutated_streams_zero_panics() {
    use std::num::NonZeroUsize;

    use libafl::inputs::{BytesInput, HasMutatorBytes, ResizableMutator};
    use libafl_bolts::rands::{Rand, StdRand};

    let nz = |n: usize| NonZeroUsize::new(n).expect("non-zero bound");

    let dir = tempdir().expect("create tempdir");
    let seed_wal_path = dir.path().join("seed.oplog");
    let quarantine_dir = dir.path().join("quarantine");

    let mut seed_log = WalLog::open_or_create(&seed_wal_path).expect("open seed WAL");
    for i in 1..=5u64 {
        let rec = tona_project_store::OpLogRecord::new(
            tona_studio_protocol::ids::OpId(i as u128),
            Rev(i),
            None,
            StudioIntent::SetTempoBpm {
                bpm: 110.0 + (i as f64) * 4.0,
            },
            None,
            1_700_000_000_000 + i,
        );
        seed_log.append(&rec).expect("append seed record");
    }
    drop(seed_log);

    let seed_bytes = fs::read(&seed_wal_path).expect("read seed WAL");
    let mut rand = StdRand::with_seed(0x5156_4942_455f_4d43);

    for iter in 0..10_000usize {
        let mut input = BytesInput::new(seed_bytes.clone());
        let bytes = input.mutator_bytes_mut();
        if !bytes.is_empty() {
            let mutations = 1 + rand.below(nz(6));
            for _ in 0..mutations {
                let kind = rand.below(nz(5));
                let len = nz(bytes.len());
                match kind {
                    0 => {
                        // Flip random bit
                        let idx = rand.below(len);
                        let bit = 1u8 << (rand.below(nz(8)) as u8);
                        bytes[idx] ^= bit;
                    }
                    1 => {
                        // Overwrite random byte
                        let idx = rand.below(len);
                        bytes[idx] = rand.below(nz(256)) as u8;
                    }
                    2 => {
                        // Corrupt length field in header or mid-stream
                        let idx = rand.below(len);
                        bytes[idx] = 0xff;
                    }
                    3 => {
                        // Truncate stream at random offset
                        let new_len = rand.below(len);
                        input.resize(new_len, 0);
                        break;
                    }
                    _ => {
                        // Append random garbage tail
                        let extra_len = 1 + rand.below(nz(24));
                        let old_len = input.mutator_bytes().len();
                        input.resize(old_len + extra_len, 0xaa);
                        break;
                    }
                }
            }
        }

        let (records, valid_offset, _reason) =
            tona_project_store::parse_wal_frames(input.mutator_bytes());
        assert!(valid_offset <= input.mutator_bytes().len());
        assert!(records.len() <= 5);

        // Exercise full filesystem recover_wal_file truncation/quarantine on sampled iterations
        if iter % 200 == 0 {
            let fuzz_wal_path = dir.path().join(format!("fuzz_{iter}.oplog"));
            fs::write(&fuzz_wal_path, input.mutator_bytes()).expect("write fuzz WAL");
            let recovery = tona_project_store::recover_wal_file(&fuzz_wal_path, &quarantine_dir)
                .expect("recover_wal_file must not error on mutated WAL bytes");
            assert!(recovery.records.len() <= 5);
        }
    }
}
