//! Integration tests for MC.10: Per-user undo stacks, AI chat threads,
//! UI viewport session.json, and CAS sample blobs.

use std::{
    fs::{self, OpenOptions},
    io::Write,
};

use tempfile::tempdir;
use tona_project_store::{
    AgentThreadFsStore, CasStore, FsProjectStore, ProjectStore, UiSessionState, UiSessionStore,
    compute_sha256_hex, session_file_path,
};
use tona_studio_core::{
    StudioState,
    agent_threads::{AgentDiffStatus, AgentMessage, AgentRole, AgentToolCall, ToolExecutionStatus},
    user_undo::{
        SelectiveUndoPolicy, SelectiveUndoResult, UserUndoEntry, UserUndoManager, invert_intent,
        invert_intent_with_post,
    },
};
use tona_studio_protocol::{
    ids::{Beat, Db, Pan, Rev, TrackId},
    intent::StudioIntent,
    sync::OpLogRecord,
};

#[test]
fn test_per_user_undo_stack_serialization_and_selective_undo() {
    let mut undo_mgr = UserUndoManager::new();
    let state = StudioState::new();

    // Alice makes Edit 1: change track volume
    let alice_op1 = StudioIntent::SetTrackVolumeDb {
        track_id: TrackId(1),
        volume: Db(-6.0),
    };
    let alice_inv1 = invert_intent(&state, &alice_op1).expect("invert alice op1");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        tona_studio_protocol::ids::OpId(1),
        "alice",
        Rev(1),
        alice_op1,
        alice_inv1,
        1000,
        "Alice set track 1 volume",
    ));

    // Bob makes Edit 2: add track
    let bob_op1 = StudioIntent::AddTrack {
        name: String::from("Synth Lead"),
        track_type: String::from("midi"),
    };
    let bob_inv1 = invert_intent(&state, &bob_op1).expect("invert bob op1");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        tona_studio_protocol::ids::OpId(2),
        "bob",
        Rev(2),
        bob_op1,
        bob_inv1,
        2000,
        "Bob added synth track",
    ));

    // Alice makes Edit 3: change bpm
    let alice_op2 = StudioIntent::SetTempoBpm { bpm: 140.0 };
    let alice_inv2 = invert_intent(&state, &alice_op2).expect("invert alice op2");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        tona_studio_protocol::ids::OpId(3),
        "alice",
        Rev(3),
        alice_op2,
        alice_inv2,
        3000,
        "Alice changed BPM",
    ));

    assert_eq!(undo_mgr.undo_depth("alice"), 2);
    assert_eq!(undo_mgr.undo_depth("bob"), 1);

    // 1. Test JSON serialization and deserialization
    let json_str = undo_mgr.to_json().expect("to_json failed");
    let reloaded_mgr = UserUndoManager::from_json(&json_str).expect("from_json failed");
    assert_eq!(reloaded_mgr.undo_depth("alice"), 2);
    assert_eq!(reloaded_mgr.undo_depth("bob"), 1);

    // 2. Test Postcard binary serialization and deserialization
    let postcard_bytes = undo_mgr.to_postcard().expect("to_postcard failed");
    let reloaded_postcard_mgr =
        UserUndoManager::from_postcard(&postcard_bytes).expect("from_postcard failed");
    assert_eq!(reloaded_postcard_mgr.undo_depth("alice"), 2);
    assert_eq!(reloaded_postcard_mgr.undo_depth("bob"), 1);

    // 3. Test Selective Undo for Alice:
    // First undo reverts BPM (Edit 3)
    let undo_res1 = undo_mgr.selective_undo("alice", &state, &[]);
    match undo_res1 {
        SelectiveUndoResult::Ready { intent, entry } => {
            assert_eq!(intent, StudioIntent::SetTempoBpm { bpm: 120.0 });
            assert_eq!(entry.description, "Alice changed BPM");
        }
        other => panic!("Expected Ready result, got: {other:?}"),
    }
    assert_eq!(undo_mgr.undo_depth("alice"), 1);
    assert_eq!(undo_mgr.redo_depth("alice"), 1);

    // Second undo reverts Alice's volume (Edit 1)
    let undo_res2 = undo_mgr.selective_undo("alice", &state, &[]);
    match undo_res2 {
        SelectiveUndoResult::Ready { intent, entry } => {
            assert_eq!(
                intent,
                StudioIntent::SetTrackVolumeDb {
                    track_id: TrackId(1),
                    volume: Db(0.0)
                }
            );
            assert_eq!(entry.description, "Alice set track 1 volume");
        }
        other => panic!("Expected Ready result, got: {other:?}"),
    }
    assert_eq!(undo_mgr.undo_depth("alice"), 0);
    assert_eq!(undo_mgr.redo_depth("alice"), 2);

    // Bob's undo stack remains intact!
    assert_eq!(undo_mgr.undo_depth("bob"), 1);

    // Redo Alice's operations in order
    let redo_res1 = undo_mgr.redo("alice").expect("redo op 1");
    assert_eq!(
        redo_res1,
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-6.0)
        }
    );
    let redo_res2 = undo_mgr.redo("alice").expect("redo op 2");
    assert_eq!(redo_res2, StudioIntent::SetTempoBpm { bpm: 140.0 });
    assert_eq!(undo_mgr.undo_depth("alice"), 2);
    assert_eq!(undo_mgr.redo_depth("alice"), 0);

    // 4. Test Selective Undo conflict detection
    let mut conflict_mgr = UserUndoManager::new();
    conflict_mgr.policy = SelectiveUndoPolicy::RejectOnConflict;

    conflict_mgr.record_applied_op(UserUndoEntry::new(
        tona_studio_protocol::ids::OpId(10),
        "alice",
        Rev(10),
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-10.0),
        },
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(0.0),
        },
        5000,
        "Alice volume change",
    ));

    // Intervening operation by Bob on the same track volume
    let bob_intervening = OpLogRecord::new(
        tona_studio_protocol::ids::OpId(11),
        Rev(11),
        tona_studio_protocol::ids::ClientSeq(1),
        StudioIntent::SetTrackVolumeDb {
            track_id: TrackId(1),
            volume: Db(-2.0),
        },
        None,
    );

    let conflict_res = conflict_mgr.selective_undo("alice", &state, &[bob_intervening]);
    match conflict_res {
        SelectiveUndoResult::Conflicted { target_key, reason } => {
            assert_eq!(target_key, "track:1:volume");
            assert!(reason.contains("collaborator modified track volume"));
        }
        other => panic!("Expected Conflicted result, got: {other:?}"),
    }
}

#[test]
fn test_ai_agent_threads_jsonl_persistence_and_corruption_recovery() {
    let dir = tempdir().expect("temp dir failed");
    let project_root = dir.path();

    // 1. Append structured AI messages with tool calls and diff statuses
    let tool_call1 = AgentToolCall::new(
        "call_1",
        "generate_drum_pattern",
        "{\"genre\":\"house\",\"bpm\":124}",
        Some(String::from(
            "Generated 16-step house kick and snare pattern",
        )),
        ToolExecutionStatus::Success,
        Some(42),
    );

    let tool_call2 = AgentToolCall::new(
        "call_2",
        "adjust_eq",
        "{\"low_cut_hz\":35.0,\"high_boost_db\":2.5}",
        Some(String::from("Equalizer curve applied")),
        ToolExecutionStatus::Success,
        Some(18),
    );

    let msg1 = AgentMessage::new(
        "msg_1",
        "thread_beat",
        AgentRole::User,
        "Can you build a house rhythm and adjust the master EQ?",
        Vec::new(),
        AgentDiffStatus::None,
        1_700_000_000_000,
    );

    let msg2 = AgentMessage::new(
        "msg_2",
        "thread_beat",
        AgentRole::Assistant,
        "I've generated the drum pattern and applied master EQ adjustments.",
        vec![tool_call1, tool_call2],
        AgentDiffStatus::Proposed,
        1_700_000_001_000,
    );

    let msg3 = AgentMessage::new(
        "msg_3",
        "thread_beat",
        AgentRole::User,
        "Sounds great, applying diff.",
        Vec::new(),
        AgentDiffStatus::Applied,
        1_700_000_002_000,
    );

    AgentThreadFsStore::append_message(project_root, &msg1).expect("append msg1");
    AgentThreadFsStore::append_message(project_root, &msg2).expect("append msg2");
    AgentThreadFsStore::append_message(project_root, &msg3).expect("append msg3");

    // 2. Load journal and verify full fidelity
    let journal = AgentThreadFsStore::load_journal(project_root).expect("load journal");
    let thread_messages = journal.messages_for_thread("thread_beat");
    assert_eq!(thread_messages.len(), 3);
    assert_eq!(thread_messages[0].role, AgentRole::User);
    assert_eq!(thread_messages[1].role, AgentRole::Assistant);
    assert_eq!(thread_messages[1].tool_calls.len(), 2);
    assert_eq!(
        thread_messages[1].tool_calls[0].name,
        "generate_drum_pattern"
    );
    assert_eq!(thread_messages[1].diff_status, AgentDiffStatus::Proposed);
    assert_eq!(thread_messages[2].diff_status, AgentDiffStatus::Applied);

    // 3. Inject corrupted and truncated lines into the threads.jsonl file
    let threads_path = AgentThreadFsStore::file_path(project_root);
    let mut file = OpenOptions::new()
        .append(true)
        .open(&threads_path)
        .expect("open threads.jsonl for corruption");

    // Torn line
    writeln!(
        file,
        "{{\"message_id\":\"msg_torn\",\"thread_id\":\"incomplete"
    )
    .expect("write torn");
    // Invalid JSON line
    writeln!(file, "{{corrupt-not-valid-json!!").expect("write invalid json");
    // Empty lines
    writeln!(file).expect("write empty");

    // Append a 4th valid message after the corruption
    let msg4 = AgentMessage::new(
        "msg_4",
        "thread_beat",
        AgentRole::Assistant,
        "Ready for the next instructions.",
        Vec::new(),
        AgentDiffStatus::None,
        1_700_000_003_000,
    );
    let line4 = msg4.to_jsonl_line().expect("msg4 jsonl");
    file.write_all(line4.as_bytes()).expect("write msg4");
    file.sync_all().expect("sync");
    drop(file);

    // 4. Recover with load_journal: verify all 4 valid messages survive and corruption is skipped
    let recovered_journal =
        AgentThreadFsStore::load_journal(project_root).expect("load recovered journal");
    let recovered_msgs = recovered_journal.messages_for_thread("thread_beat");
    assert_eq!(
        recovered_msgs.len(),
        4,
        "All 4 valid messages must survive despite intermediate corruption"
    );
    assert_eq!(recovered_msgs[3].message_id, "msg_4");
    assert_eq!(
        recovered_msgs[3].content,
        "Ready for the next instructions."
    );
}

#[test]
fn test_ui_session_viewport_persistence_atomic_and_fallback() {
    let dir = tempdir().expect("temp dir failed");
    let project_root = dir.path();

    // 1. Save UI viewport session state
    let session_state = UiSessionState {
        scroll_start_beat: 32.5,
        px_per_beat: 64.0,
        open_panels: vec![
            String::from("timeline"),
            String::from("mixer"),
            String::from("fx_rack"),
        ],
        active_track: Some(2),
        soloed_tracks: vec![2, 4],
        selected_clip_id: Some(10),
        inspector_tab: Some(String::from("devices")),
        updated_at_ms: 1_700_000_000_000,
    };

    UiSessionStore::save(project_root, &session_state).expect("save ui session");

    // Verify canonical path exists
    let target_file = session_file_path(project_root);
    assert!(target_file.exists(), "session.json must exist");

    // Verify no leftover .tmp files
    let parent = target_file.parent().expect("parent dir");
    for entry in fs::read_dir(parent).expect("read_dir") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".tmp."),
            "temporary file was not cleaned up: {name}"
        );
    }

    // 2. Load and verify fidelity
    let (loaded_state, is_fallback) = UiSessionStore::load_or_default(project_root);
    assert!(!is_fallback, "Should load without fallback");
    assert_eq!(loaded_state.scroll_start_beat, 32.5);
    assert_eq!(loaded_state.px_per_beat, 64.0);
    assert_eq!(loaded_state.active_track, Some(2));
    assert_eq!(loaded_state.soloed_tracks, vec![2, 4]);
    assert_eq!(loaded_state.open_panels.len(), 3);
    assert_eq!(loaded_state.selected_clip_id, Some(10));
    assert_eq!(loaded_state.inspector_tab, Some(String::from("devices")));

    // 3. Corrupt session.json and verify fallback
    fs::write(&target_file, b"{\"corrupted_json_truncated").expect("corrupt file");
    let (fallback_state, is_fallback2) = UiSessionStore::load_or_default(project_root);
    assert!(is_fallback2, "Must flag fallback on corrupt json");
    assert_eq!(fallback_state.scroll_start_beat, 0.0);
    assert_eq!(fallback_state.px_per_beat, 64.0);
    assert_eq!(fallback_state.soloed_tracks, Vec::<u32>::new());
}

#[test]
fn test_cas_store_blob_deduplication_and_content_addressing() {
    let dir = tempdir().expect("temp dir failed");
    let project_root = dir.path();
    let cas = CasStore::for_project_root(project_root);

    // Create a mock WAV buffer with header and PCM bytes
    let mut wav_data = Vec::new();
    wav_data.extend_from_slice(b"RIFF");
    wav_data.extend_from_slice(&100u32.to_le_bytes());
    wav_data.extend_from_slice(b"WAVEfmt ");
    wav_data.extend_from_slice(&16u32.to_le_bytes()); // Subchunk1Size
    wav_data.extend_from_slice(&1u16.to_le_bytes()); // AudioFormat (PCM)
    wav_data.extend_from_slice(&2u16.to_le_bytes()); // NumChannels (Stereo)
    wav_data.extend_from_slice(&44100u32.to_le_bytes()); // SampleRate
    wav_data.extend_from_slice(&176_400_u32.to_le_bytes()); // ByteRate
    wav_data.extend_from_slice(&4u16.to_le_bytes()); // BlockAlign
    wav_data.extend_from_slice(&16u16.to_le_bytes()); // BitsPerSample
    wav_data.extend_from_slice(b"data");
    wav_data.extend_from_slice(&64u32.to_le_bytes());
    // 64 bytes of PCM audio samples
    for i in 0..64 {
        wav_data.push((i % 256) as u8);
    }

    let expected_hash = compute_sha256_hex(&wav_data);

    // 1. Initial insert
    let insert_res1 = cas.insert_blob(&wav_data).expect("insert blob");
    assert_eq!(insert_res1.sha256_hex, expected_hash);
    assert!(!insert_res1.already_existed);
    assert_eq!(insert_res1.bytes_written, wav_data.len());
    assert!(insert_res1.path.exists());

    // Verify directory path format: .tona/samples/sha256/<xx>/<hash>.wav (compared by path
    // component so the check holds for both `/` and `\` separators).
    let prefix = &expected_hash[..2];
    let expected_tail = std::path::Path::new("sha256")
        .join(prefix)
        .join(format!("{expected_hash}.wav"));
    assert!(
        insert_res1.path.ends_with(&expected_tail),
        "Path must follow content-addressed layout: {}",
        insert_res1.path.display()
    );

    // 2. Duplicate insert: assert zero bytes written and already_existed == true
    let insert_res2 = cas.insert_blob(&wav_data).expect("duplicate insert");
    assert_eq!(insert_res2.sha256_hex, expected_hash);
    assert!(insert_res2.already_existed);
    assert_eq!(insert_res2.bytes_written, 0);

    // 3. Retrieval with content-addressed verification
    let retrieved_bytes = cas.get_blob(&expected_hash).expect("get_blob");
    assert_eq!(retrieved_bytes, wav_data);
    assert!(cas.has_blob(&expected_hash));

    // 4. List blobs
    let all_blobs = cas.list_blobs().expect("list_blobs");
    assert_eq!(all_blobs, vec![expected_hash.clone()]);

    // 5. Tamper detection: alter 1 byte on disk and assert verification fails
    fs::write(&insert_res1.path, b"TamperedContentInvalidHash").expect("tamper write");
    let tamper_err = cas.get_blob(&expected_hash);
    assert!(
        tamper_err.is_err(),
        "Tampered blob must fail cryptographic checksum verification"
    );
}

#[test]
fn test_end_to_end_restart_simulation() {
    let dir = tempdir().expect("temp dir failed");
    let project_root = dir.path();

    // 1. Initialize fresh project store
    let (mut store, _) =
        FsProjectStore::open_or_create(project_root, "proj-mc10", "MC10 Comprehensive DAW Project")
            .expect("create project store");

    // Step A: Import custom recorded WAV
    let cas = CasStore::for_project_root(project_root);
    let mut custom_sample_pcm = Vec::new();
    custom_sample_pcm.extend_from_slice(b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00");
    custom_sample_pcm.extend_from_slice(b"data\x00\x00\x00\x00");
    for i in 0..128 {
        custom_sample_pcm.push((i * 3 % 255) as u8);
    }
    let sample_insert = cas
        .insert_blob(&custom_sample_pcm)
        .expect("insert sample blob");
    let sample_sha256 = sample_insert.sha256_hex;

    // Step B: Chat with AI Co-Producer agent
    let tool_call = AgentToolCall::new(
        "tc_mix_1",
        "compress_bass",
        "{\"threshold_db\":-18.0,\"ratio\":4.0}",
        Some(String::from("Bass compression active")),
        ToolExecutionStatus::Success,
        Some(25),
    );
    let chat1 = AgentMessage::new(
        "chat_1",
        "main_session",
        AgentRole::User,
        "Please tune the bass track and apply compression.",
        Vec::new(),
        AgentDiffStatus::None,
        1_700_000_010_000,
    );
    let chat2 = AgentMessage::new(
        "chat_2",
        "main_session",
        AgentRole::Assistant,
        "Configured compressor and set bass volume.",
        vec![tool_call],
        AgentDiffStatus::Applied,
        1_700_000_015_000,
    );
    AgentThreadFsStore::append_message(project_root, &chat1).expect("append chat1");
    AgentThreadFsStore::append_message(project_root, &chat2).expect("append chat2");

    // Step D: Apply 5 distinct edits and record per-user undo entries
    let user_id = "user_producer";
    let mut undo_mgr = UserUndoManager::new();

    // Edit 1: Add Track (bass)
    let pre1 = store.state().clone();
    let edit1 = StudioIntent::AddTrack {
        name: String::from("bass"),
        track_type: String::from("audio"),
    };
    let rec1 = store.commit_intent(edit1.clone()).expect("commit edit1");
    let bass_track_id = store
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "bass")
        .map(|t| t.id)
        .expect("bass track must exist");
    let inv1 = invert_intent_with_post(&pre1, store.state(), &edit1).expect("invert edit1");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        rec1.op_id,
        user_id,
        rec1.rev,
        edit1,
        inv1,
        1000,
        "Add bass track",
    ));

    // Step C: Set UI viewport zoom and solo state
    let mut ui_state = UiSessionState::new(
        16.0,
        64.0, // 64 px/beat zoom
        vec![String::from("timeline"), String::from("mixer")],
        Some(bass_track_id.0),
        vec![bass_track_id.0], // soloed bass track
    );
    ui_state.selected_clip_id = Some(101);
    UiSessionStore::save(project_root, &ui_state).expect("save ui state");

    // Edit 2: Set bass volume to -3.5 dB
    let pre2 = store.state().clone();
    let edit2 = StudioIntent::SetTrackVolumeDb {
        track_id: bass_track_id,
        volume: Db(-3.5),
    };
    let rec2 = store.commit_intent(edit2.clone()).expect("commit edit2");
    let inv2 = invert_intent(&pre2, &edit2).expect("invert edit2");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        rec2.op_id,
        user_id,
        rec2.rev,
        edit2,
        inv2,
        2000,
        "Set bass volume",
    ));

    // Edit 3: Change BPM to 126.0
    let pre3 = store.state().clone();
    let edit3 = StudioIntent::SetTempoBpm { bpm: 126.0 };
    let rec3 = store.commit_intent(edit3.clone()).expect("commit edit3");
    let inv3 = invert_intent(&pre3, &edit3).expect("invert edit3");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        rec3.op_id,
        user_id,
        rec3.rev,
        edit3,
        inv3,
        3000,
        "Set BPM to 126",
    ));

    // Edit 4: Set bass pan to +0.15
    let pre4 = store.state().clone();
    let edit4 = StudioIntent::SetTrackPan {
        track_id: bass_track_id,
        pan: Pan(0.15),
    };
    let rec4 = store.commit_intent(edit4.clone()).expect("commit edit4");
    let inv4 = invert_intent(&pre4, &edit4).expect("invert edit4");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        rec4.op_id,
        user_id,
        rec4.rev,
        edit4,
        inv4,
        4000,
        "Pan bass track",
    ));

    // Edit 5: Add section marker "Drop"
    let pre5 = store.state().clone();
    let edit5 = StudioIntent::UpsertMarker {
        marker_id: None,
        position: Beat(16.0),
        label: String::from("Drop"),
        color_hex: Some(String::from("#ff0044")),
    };
    let rec5 = store.commit_intent(edit5.clone()).expect("commit edit5");
    let inv5 = invert_intent_with_post(&pre5, store.state(), &edit5).expect("invert edit5");
    undo_mgr.record_applied_op(UserUndoEntry::new(
        rec5.op_id,
        user_id,
        rec5.rev,
        edit5,
        inv5,
        5000,
        "Add Drop marker",
    ));

    assert_eq!(undo_mgr.undo_depth(user_id), 5);

    // Durably persist undo stack to .tona/undo_stacks.json
    let undo_json = undo_mgr.to_json().expect("serialize undo mgr");
    let undo_file_path = project_root.join(".tona").join("undo_stacks.json");
    if let Some(parent) = undo_file_path.parent() {
        fs::create_dir_all(parent).expect("create_dir_all for undo stack");
    }
    fs::write(&undo_file_path, undo_json).expect("write undo stack");

    // Also persist snapshot
    store.save_snapshot().expect("save snapshot");

    // Step E: Simulate complete application crash / restart
    drop(store);
    drop(cas);

    // Reopen project store from disk
    let (mut reloaded_store, report) = FsProjectStore::open(project_root).expect("reopen project");
    assert!(report.final_rev.0 >= 5);

    // 1. Assert sample blob restored
    let reloaded_cas = CasStore::for_project_root(project_root);
    assert!(reloaded_cas.has_blob(&sample_sha256));
    let recovered_sample = reloaded_cas
        .get_blob(&sample_sha256)
        .expect("get_blob after restart");
    assert_eq!(recovered_sample, custom_sample_pcm);

    // 2. Assert full AI chat transcript restored
    let reloaded_journal =
        AgentThreadFsStore::load_journal(project_root).expect("load reloaded journal");
    let reloaded_chat = reloaded_journal.messages_for_thread("main_session");
    assert_eq!(reloaded_chat.len(), 2);
    assert_eq!(
        reloaded_chat[0].content,
        "Please tune the bass track and apply compression."
    );
    assert_eq!(reloaded_chat[1].diff_status, AgentDiffStatus::Applied);
    assert_eq!(reloaded_chat[1].tool_calls.len(), 1);
    assert_eq!(reloaded_chat[1].tool_calls[0].name, "compress_bass");

    // 3. Assert UI zoom and solo state restored
    let (reloaded_ui, is_fallback) = UiSessionStore::load_or_default(project_root);
    assert!(!is_fallback);
    assert_eq!(
        reloaded_ui.px_per_beat, 64.0,
        "Timeline zoom must be 64 px/beat"
    );
    assert_eq!(
        reloaded_ui.soloed_tracks,
        vec![bass_track_id.0],
        "Bass track must remain soloed"
    );
    assert_eq!(reloaded_ui.scroll_start_beat, 16.0);

    // 4. Assert 5-step undo stack restored and fully unwinds
    let reloaded_undo_bytes = fs::read(&undo_file_path).expect("read reloaded undo file");
    let reloaded_undo_str = String::from_utf8_lossy(&reloaded_undo_bytes);
    let mut reloaded_undo_mgr =
        UserUndoManager::from_json(&reloaded_undo_str).expect("deserialize reloaded undo mgr");

    assert_eq!(
        reloaded_undo_mgr.undo_depth(user_id),
        5,
        "Must restore full 5-step undo stack"
    );

    // Execute 5 consecutive undos to assert reversal of all operations
    // Undo 5: Revert Drop marker
    let u5 = reloaded_undo_mgr.selective_undo(user_id, reloaded_store.state(), &[]);
    match u5 {
        SelectiveUndoResult::Ready { intent, .. } => {
            reloaded_store.commit_intent(intent).expect("commit u5");
            assert_eq!(reloaded_store.state().markers.len(), 0);
        }
        other => panic!("Unexpected u5: {other:?}"),
    }

    // Undo 4: Revert pan to 0.0
    let u4 = reloaded_undo_mgr.selective_undo(user_id, reloaded_store.state(), &[]);
    match u4 {
        SelectiveUndoResult::Ready { intent, .. } => {
            reloaded_store.commit_intent(intent).expect("commit u4");
            let track = reloaded_store
                .state()
                .find_track(bass_track_id)
                .expect("bass track");
            assert_eq!(track.pan, Pan(0.0));
        }
        other => panic!("Unexpected u4: {other:?}"),
    }

    // Undo 3: Revert BPM to 120.0
    let u3 = reloaded_undo_mgr.selective_undo(user_id, reloaded_store.state(), &[]);
    match u3 {
        SelectiveUndoResult::Ready { intent, .. } => {
            reloaded_store.commit_intent(intent).expect("commit u3");
            assert_eq!(reloaded_store.state().transport.bpm, 120.0);
        }
        other => panic!("Unexpected u3: {other:?}"),
    }

    // Undo 2: Revert volume to 0.0 dB
    let u2 = reloaded_undo_mgr.selective_undo(user_id, reloaded_store.state(), &[]);
    match u2 {
        SelectiveUndoResult::Ready { intent, .. } => {
            reloaded_store.commit_intent(intent).expect("commit u2");
            let track = reloaded_store
                .state()
                .find_track(bass_track_id)
                .expect("bass track");
            assert_eq!(track.volume, Db(0.0));
        }
        other => panic!("Unexpected u2: {other:?}"),
    }

    // Undo 1: Delete bass track
    let u1 = reloaded_undo_mgr.selective_undo(user_id, reloaded_store.state(), &[]);
    match u1 {
        SelectiveUndoResult::Ready { intent, .. } => {
            reloaded_store.commit_intent(intent).expect("commit u1");
            assert!(reloaded_store.state().find_track(bass_track_id).is_none());
        }
        other => panic!("Unexpected u1: {other:?}"),
    }

    assert_eq!(reloaded_undo_mgr.undo_depth(user_id), 0);
    assert_eq!(reloaded_undo_mgr.redo_depth(user_id), 5);
}
