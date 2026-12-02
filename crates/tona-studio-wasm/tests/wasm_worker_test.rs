//! Unit tests for `tona_studio_wasm` Web Worker and envelope processing.

use tona_studio_core::StudioCore;
use tona_studio_protocol::{
    command::{AgentCommand, ClientEnvelope, CollabCommand, StudioCommand, TransportCommand},
    ids::{Beat, ClientSeq, Rev},
    intent::StudioIntent,
    server::{SaveStatus, ServerEnvelope},
};
use tona_studio_wasm::{
    BridgeCommandRequest, IdbRecord, IdbStore, OpfsStore, WasmStudioWorker, WorkerDispatchOutcome,
    tona_studio_wasm_dispatch_worker_message_json, tona_studio_wasm_execute_bridge_command_json,
    tona_studio_wasm_get_state_json, tona_studio_wasm_handle_envelope, tona_studio_wasm_init,
    tona_studio_wasm_load_state_json, tona_studio_wasm_save_snapshot,
    tona_studio_wasm_tick_telemetry, tona_studio_wasm_tick_telemetry_json,
};

static GLOBAL_WORKER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn test_wasm_worker_init_and_state_json() {
    let _guard = GLOBAL_WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tona_studio_wasm_init();
    let json = tona_studio_wasm_get_state_json();
    assert!(json.contains("\"revision\""));
    assert!(json.contains("\"bpm\""));

    let loaded = tona_studio_wasm_load_state_json(&json);
    assert!(loaded);
}

#[test]
fn test_handle_envelope_json_roundtrip() {
    let _guard = GLOBAL_WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tona_studio_wasm_init();

    let envelope = ClientEnvelope::new(
        ClientSeq(42),
        Rev(1),
        StudioCommand::ApplyIntent(StudioIntent::SetTempoBpm { bpm: 144.0 }),
    );
    let json_bytes = serde_json::to_vec(&envelope).expect("serialize JSON");
    let resp_bytes = tona_studio_wasm_handle_envelope(&json_bytes);

    let server_env: ServerEnvelope =
        serde_json::from_slice(&resp_bytes).expect("deserialize ServerEnvelope JSON");

    match server_env {
        ServerEnvelope::StateDelta(delta) => {
            assert_eq!(delta.last_applied_client_seq, Some(ClientSeq(42)));
        }
        other => panic!("Expected StateDelta, got: {other:?}"),
    }
}

#[test]
fn test_handle_envelope_postcard_input() {
    let _guard = GLOBAL_WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tona_studio_wasm_init();

    let envelope = ClientEnvelope::new(
        ClientSeq(99),
        Rev(1),
        StudioCommand::ApplyIntent(StudioIntent::SetTempoBpm { bpm: 128.0 }),
    );
    let postcard_bytes = postcard::to_allocvec(&envelope).expect("serialize Postcard");
    let resp_bytes = tona_studio_wasm_handle_envelope(&postcard_bytes);

    let server_env: ServerEnvelope =
        serde_json::from_slice(&resp_bytes).expect("deserialize ServerEnvelope JSON");

    match server_env {
        ServerEnvelope::StateDelta(delta) => {
            assert_eq!(delta.last_applied_client_seq, Some(ClientSeq(99)));
        }
        other => panic!("Expected StateDelta, got: {other:?}"),
    }
}

#[test]
fn test_transport_commands_and_telemetry_progression() {
    let mut worker = WasmStudioWorker::with_core(StudioCore::new());

    // 1. Play command
    let play_env = ClientEnvelope::new(
        ClientSeq(1),
        Rev(1),
        StudioCommand::Transport(TransportCommand::Play),
    );
    let resp = worker.process_envelope(&play_env);
    assert!(matches!(resp, ServerEnvelope::StateDelta(_)));
    assert!(worker.core.state().transport.is_playing);

    // 2. Telemetry tick while playing advances playhead
    let telem1_bytes = worker.tick_telemetry_bytes();
    let telem1: ServerEnvelope = serde_json::from_slice(&telem1_bytes).expect("telemetry 1 json");
    let ServerEnvelope::RealtimeTelemetry {
        playhead_beat: beat1,
        is_playing: playing1,
        ..
    } = telem1
    else {
        panic!("Expected RealtimeTelemetry");
    };
    assert!(playing1);
    assert!(beat1.0 > 0.0);

    // 3. Pause command
    let pause_env = ClientEnvelope::new(
        ClientSeq(2),
        Rev(2),
        StudioCommand::Transport(TransportCommand::Pause),
    );
    let pause_resp = worker.process_envelope(&pause_env);
    assert!(matches!(pause_resp, ServerEnvelope::StateDelta(_)));
    assert!(!worker.core.state().transport.is_playing);

    // 4. Seek command
    let seek_env = ClientEnvelope::new(
        ClientSeq(3),
        Rev(3),
        StudioCommand::Transport(TransportCommand::Seek {
            position: Beat(8.0),
        }),
    );
    let seek_resp = worker.process_envelope(&seek_env);
    assert!(matches!(seek_resp, ServerEnvelope::StateDelta(_)));
    assert_eq!(worker.core.state().transport.playhead, Beat(8.0));
}

#[test]
fn test_undo_redo_handling() {
    let mut worker = WasmStudioWorker::new();

    // No undo available initially
    let undo_env = ClientEnvelope::new(ClientSeq(1), Rev(1), StudioCommand::Undo);
    let resp1 = worker.process_envelope(&undo_env);
    assert!(matches!(resp1, ServerEnvelope::Reject { .. }));

    // Apply an intent
    let set_bpm = ClientEnvelope::new(
        ClientSeq(2),
        Rev(1),
        StudioCommand::ApplyIntent(StudioIntent::SetTempoBpm { bpm: 160.0 }),
    );
    let set_bpm_resp = worker.process_envelope(&set_bpm);
    assert!(matches!(set_bpm_resp, ServerEnvelope::StateDelta(_)));
    assert_eq!(worker.core.state().transport.bpm, 160.0);

    // Undo succeeds
    let resp2 = worker.process_envelope(&undo_env);
    assert!(matches!(resp2, ServerEnvelope::StateDelta(_)));
    assert_eq!(worker.core.state().transport.bpm, 120.0);

    // Redo succeeds
    let redo_env = ClientEnvelope::new(ClientSeq(3), Rev(2), StudioCommand::Redo);
    let resp3 = worker.process_envelope(&redo_env);
    assert!(matches!(resp3, ServerEnvelope::StateDelta(_)));
    assert_eq!(worker.core.state().transport.bpm, 160.0);
}

#[test]
fn test_save_and_open_project_commands() {
    let mut worker = WasmStudioWorker::new();

    let save_env = ClientEnvelope::new(
        ClientSeq(10),
        Rev(1),
        StudioCommand::SaveProject {
            path: None,
            force: true,
        },
    );
    let resp_save = worker.process_envelope(&save_env);
    match resp_save {
        ServerEnvelope::SaveStatusChanged { status } => {
            assert!(matches!(status, SaveStatus::SavedLocal { .. }));
        }
        other => panic!("Expected SaveStatusChanged, got: {other:?}"),
    }

    let open_env = ClientEnvelope::new(
        ClientSeq(11),
        Rev(2),
        StudioCommand::OpenProject {
            path: "song.tona".to_string(),
        },
    );
    let resp_open = worker.process_envelope(&open_env);
    match resp_open {
        ServerEnvelope::StateDelta(delta) => {
            assert_eq!(delta.last_applied_client_seq, Some(ClientSeq(11)));
            assert_ne!(delta.changed_slices.len(), 0);
        }
        other => panic!("Expected StateDelta, got: {other:?}"),
    }
}

#[test]
fn test_agent_chat_and_collab_commands() {
    let mut worker = WasmStudioWorker::new();

    let agent_env = ClientEnvelope::new(
        ClientSeq(20),
        Rev(1),
        StudioCommand::AgentChat(AgentCommand::Prompt {
            prompt: "Add a 4/4 four-on-the-floor kick".to_string(),
            context_clip_id: None,
        }),
    );
    let resp_agent = worker.process_envelope(&agent_env);
    assert!(matches!(resp_agent, ServerEnvelope::StateDelta(_)));
    assert!(!worker.core.state().agent_is_busy);
    assert_eq!(worker.core.state().agent_messages.len(), 2);
    assert!(worker.core.state().agent_messages[0].timestamp_ms > 0);

    let collab_env = ClientEnvelope::new(
        ClientSeq(21),
        Rev(2),
        StudioCommand::Collab(CollabCommand::SendChat {
            text: "Hello from peer!".to_string(),
            reply_to_id: None,
        }),
    );
    let resp_collab = worker.process_envelope(&collab_env);
    assert!(matches!(resp_collab, ServerEnvelope::StateDelta(_)));
    assert_eq!(worker.core.state().collab_chat_messages.len(), 1);
    assert!(worker.core.state().collab_chat_messages[0].timestamp_ms > 0);
}

#[test]
fn test_invalid_payload_returns_reject() {
    let _guard = GLOBAL_WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tona_studio_wasm_init();

    let garbage = b"not valid postcard or json";
    let resp_bytes = tona_studio_wasm_handle_envelope(garbage);

    let server_env: ServerEnvelope =
        serde_json::from_slice(&resp_bytes).expect("reject response json");
    match server_env {
        ServerEnvelope::Reject { code, .. } => {
            assert_eq!(code, 400);
        }
        other => panic!("Expected Reject, got: {other:?}"),
    }
}

#[test]
fn test_opfs_store_fallback_operations() {
    let mut opfs = OpfsStore::new("test_proj");
    assert_eq!(opfs.project_id(), "test_proj");

    let snapshot_data = b"TONA_SNAPSHOT_DATA_12345";
    let written = opfs.save_snapshot(snapshot_data).expect("save snapshot");
    assert_eq!(written, snapshot_data.len());

    let loaded = opfs.read_snapshot().expect("read snapshot");
    assert_eq!(loaded, snapshot_data);

    let wal_rec1 = b"WAL_OP_1";
    let wal_rec2 = b"WAL_OP_2";
    opfs.append_wal(wal_rec1).expect("append wal 1");
    opfs.append_wal(wal_rec2).expect("append wal 2");
    assert_eq!(opfs.read_all_fallback_wal().len(), 2);

    opfs.clear().expect("clear");
    assert_eq!(opfs.read_snapshot().expect("read cleared"), b"");
    assert_eq!(opfs.read_all_fallback_wal(), Vec::<Vec<u8>>::new());
}

#[test]
fn test_idb_store_operations() {
    let mut idb = IdbStore::new();
    assert!(idb.is_empty());

    let rec = IdbRecord::new("project_alpha", 1, b"proj_data".to_vec(), 1_700_000_000.0);
    idb.put(rec.clone());
    assert_eq!(idb.len(), 1);
    assert_eq!(idb.get("project_alpha"), Some(&rec));

    let json = idb.to_json().expect("to_json");
    let restored = IdbStore::from_json(&json).expect("from_json");
    assert_eq!(restored.get("project_alpha"), Some(&rec));

    let deleted = idb.delete("project_alpha");
    assert_eq!(deleted, Some(rec));
    assert!(idb.is_empty());
}

#[test]
fn test_tona_studio_wasm_global_snapshot_and_telemetry() {
    let _guard = GLOBAL_WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tona_studio_wasm_init();

    let snap = tona_studio_wasm_save_snapshot();
    assert_ne!(snap, b"");

    let telem_bytes = tona_studio_wasm_tick_telemetry();
    assert_ne!(telem_bytes, b"");

    let telem_json = tona_studio_wasm_tick_telemetry_json();
    assert!(telem_json.contains("realtime_telemetry"));
}

#[test]
fn test_rust_bridge_commands_load_format_state_catalog_completions_lens() {
    let mut worker = WasmStudioWorker::new();

    // 1. load_script updates StudioCore and returns extracted lens
    let script = r#"bpm 132
kick = Drum(#kick)
kick [x _ x _]
"#;
    let (load_resp, load_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(script)),
            revision: Some(5),
            ..BridgeCommandRequest::default()
        },
        "proj_test",
    );
    assert!(load_mutated);
    assert_eq!(load_resp["status"], "document_updated");
    assert_eq!(load_resp["code"], script);
    assert_eq!(load_resp["revision"], 5);
    assert_eq!(load_resp["lens"]["bpm"], 132.0);

    // 2. get_studio_state returns persisted code, revision, studio_state, and lens
    let (state_resp, state_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("get_studio_state"),
            ..BridgeCommandRequest::default()
        },
        "proj_test",
    );
    assert!(!state_mutated);
    assert_eq!(state_resp["status"], "document_updated");
    assert_eq!(state_resp["code"], script);
    assert_eq!(state_resp["source"], script);
    assert_eq!(state_resp["revision"], 5);
    assert_eq!(state_resp["studio_state"]["source"], script);

    // 3. get_module_catalog returns real Rust DSP catalog
    let (cat_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("get_module_catalog"),
            ..BridgeCommandRequest::default()
        },
        "proj_test",
    );
    assert_eq!(cat_resp["status"], "catalog");
    assert!(
        cat_resp["modules"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty())
    );
    assert!(
        cat_resp["library"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty())
    );

    // 4. get_workspace_lens returns extracted TonaDocumentLens and synthesized track_sources
    let (lens_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("get_workspace_lens"),
            ..BridgeCommandRequest::default()
        },
        "proj_test",
    );
    assert_eq!(lens_resp["status"], "workspace_updated");
    assert_eq!(lens_resp["lens"]["bpm"], 132.0);
    assert!(lens_resp["track_sources"].is_object());

    // 5. get_touch_completions returns completions from Rust
    let (comp_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("get_touch_completions"),
            cursor_byte: Some(0),
            ..BridgeCommandRequest::default()
        },
        "proj_test",
    );
    assert_eq!(comp_resp["status"], "touch_completions_loaded");
    assert!(comp_resp["completions"].is_array());

    // 6. format_script formats active code when no explicit code is provided
    let (fmt_resp, fmt_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("format_script"),
            revision: Some(6),
            ..BridgeCommandRequest::default()
        },
        "proj_test",
    );
    assert!(fmt_mutated);
    assert_eq!(fmt_resp["status"], "document_updated");
    assert_eq!(fmt_resp["revision"], 6);
}

#[test]
fn test_rust_worker_message_dispatch_json_and_envelopes() {
    let _guard = GLOBAL_WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tona_studio_wasm_init();

    // 1. bridge_command via tona_studio_wasm_dispatch_worker_message_json
    let bridge_msg = serde_json::json!({
        "type": "bridge_command",
        "requestId": "req_101",
        "request": {
            "cmd": "load_script",
            "code": r#"bpm 140
lead = PolySynth { cutoff: 900.hz }
"#,
            "revision": 9
        }
    });
    let outcome_str =
        tona_studio_wasm_dispatch_worker_message_json(&bridge_msg.to_string(), "proj_1");
    let outcome: WorkerDispatchOutcome =
        serde_json::from_str(&outcome_str).expect("parse bridge_command outcome");
    assert!(outcome.should_persist);
    assert!(outcome.persisted_state_json.is_some());
    let resp = outcome.response.expect("bridge_response");
    assert_eq!(resp["type"], "bridge_response");
    assert_eq!(resp["requestId"], "req_101");
    assert_eq!(resp["response"]["status"], "document_updated");
    assert_eq!(resp["response"]["revision"], 9);

    // 2. Direct execute_bridge_command_json for get_studio_state
    let get_state_req = serde_json::json!({ "cmd": "get_studio_state" });
    let get_state_str =
        tona_studio_wasm_execute_bridge_command_json(&get_state_req.to_string(), "proj_1");
    let get_state_val: serde_json::Value =
        serde_json::from_str(&get_state_str).expect("parse get_studio_state");
    assert_eq!(get_state_val["revision"], 9);
    assert!(
        get_state_val["code"]
            .as_str()
            .is_some_and(|c| c.contains("900.hz"))
    );

    // 3. client_envelope via tona_studio_wasm_dispatch_worker_message_json
    let client_env = ClientEnvelope::new(
        ClientSeq(77),
        Rev(9),
        StudioCommand::Transport(TransportCommand::SetBpm { bpm: 150.0 }),
    );
    let env_msg = serde_json::json!({
        "type": "client_envelope",
        "requestId": "req_102",
        "payload": client_env,
    });
    let env_outcome_str =
        tona_studio_wasm_dispatch_worker_message_json(&env_msg.to_string(), "proj_1");
    let env_outcome: WorkerDispatchOutcome =
        serde_json::from_str(&env_outcome_str).expect("parse client_envelope outcome");
    assert!(env_outcome.should_persist);
    assert!(env_outcome.broadcast_envelope.is_some());
    let env_resp = env_outcome.response.expect("server_envelope response");
    assert_eq!(env_resp["type"], "server_envelope");
    assert_eq!(env_resp["requestId"], "req_102");
    assert!(env_resp["envelope"]["state_delta"].is_object());
}
