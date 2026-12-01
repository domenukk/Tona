use tona_studio_protocol::{
    command::{AgentCommand, ClientEnvelope, CollabCommand, StudioCommand, TransportCommand},
    ids::{Beat, ClientSeq, Rev},
    intent::StudioIntent,
    server::ActiveSourceSpanDto,
};

use super::*;

#[test]
fn test_transport_intents_sync_to_audio_worklet_outbox() {
    let mut worker = WasmStudioWorker::new();
    worker.drain_audio_worklet_messages();

    worker.process_envelope(&ClientEnvelope {
        client_seq: ClientSeq(1),
        base_rev: Rev(0),
        command: StudioCommand::ApplyIntent(StudioIntent::SetTempoBpm { bpm: 145.0 }),
    });
    let msgs = worker.drain_audio_worklet_messages();
    assert!(
        msgs.iter()
            .any(|m| m.contains("\"type\":\"transport\"") && m.contains("\"bpm\":145.0")),
        "SetTempoBpm must emit transport sync message, got {msgs:?}"
    );

    worker.process_envelope(&ClientEnvelope {
        client_seq: ClientSeq(2),
        base_rev: Rev(1),
        command: StudioCommand::ApplyIntent(StudioIntent::SetLoopRegion {
            start: Beat(4.0),
            end: Beat(20.0),
        }),
    });
    let msgs = worker.drain_audio_worklet_messages();
    assert!(
        msgs.iter().any(|m| m.contains("\"type\":\"transport\"")
            && m.contains("\"loop_start\":4.0")
            && m.contains("\"loop_end\":20.0")),
        "SetLoopRegion must emit transport sync message, got {msgs:?}"
    );

    worker.process_envelope(&ClientEnvelope {
        client_seq: ClientSeq(3),
        base_rev: Rev(2),
        command: StudioCommand::ApplyIntent(StudioIntent::ToggleLoop {
            enabled: Some(false),
        }),
    });
    let msgs = worker.drain_audio_worklet_messages();
    assert!(
        msgs.iter()
            .any(|m| m.contains("\"type\":\"transport\"") && m.contains("\"loop_enabled\":false")),
        "ToggleLoop must emit transport sync message, got {msgs:?}"
    );
}

#[test]
fn test_ingest_runtime_telemetry_frame_aliases_and_linear_to_db() {
    let mut worker = WasmStudioWorker::new();
    worker.core.state_mut().transport.is_playing = true;
    assert!(worker.ingest_audio_worklet_telemetry_json(
        r#"{"current_beat":3.5,"cpu_load_percent":14.25,"peak_l":0.5,"peak_r":1.0,"rms_l":0.25,"rms_r":0.5}"#
    ));
    let snap = worker.last_audio_telemetry.expect("telemetry snapshot");
    assert_eq!(snap.playhead_beat, Some(3.5));
    assert!((snap.cpu_load - 14.25).abs() < 1e-4);
    assert!((snap.peak_db - 0.0).abs() < 1e-3);
    assert!((snap.rms_db - (-6.0206)).abs() < 1e-2);
}

#[test]
fn test_m22_2_camelcase_telemetry_active_spans_session_isolation_and_worklet_forwarding() {
    let mut worker = WasmStudioWorker::for_project("#s=session_alpha");
    assert_eq!(worker.project_id, "session_alpha");
    assert_eq!(worker.opfs.project_id(), "session_alpha");
    assert_eq!(worker.idb.key_prefix(), "project:session_alpha");

    // 1. Seed session_alpha with custom broken/modified code and save
    worker.execute_bridge_command_json(
        r#"{"cmd":"load_script","code":"bpm: 144\narp = Saw(cutoff: 900hz)\n#intro 4bars {\n    arp [C4 E4 G4 B4]\n}\n"}"#,
        "#s=session_alpha",
    );
    assert!(worker.core.state().code_text.contains("bpm: 144"));

    // 2. Switch to fresh #s=session_beta -> must NOT inherit session_alpha's draft!
    let beta_state_json = worker.execute_bridge_command_json(
        r#"{"cmd":"get_studio_state"}"#,
        "http://localhost:8089/#s=session_beta&track=01",
    );
    assert_eq!(worker.project_id, "session_beta");
    assert!(
        !beta_state_json.contains("bpm: 144"),
        "Fresh #s=session_beta must never inherit #s=session_alpha draft: {beta_state_json}"
    );

    // 3. Switch back to #s=session_alpha -> restores session_alpha's saved draft!
    let alpha_restored =
        worker.execute_bridge_command_json(r#"{"cmd":"get_studio_state"}"#, "#s=session_alpha");
    assert!(
        alpha_restored.contains("bpm: 144"),
        "Returning to #s=session_alpha must restore its own snapshot"
    );

    // 4. Verify camelCase telemetry aliases + active_source_spans propagation
    worker.core.state_mut().transport.is_playing = true;
    assert!(worker.ingest_audio_worklet_telemetry_json(
        r#"{"currentBeat":1.25,"peakL":0.5,"peakR":0.5,"activeSourceSpans":[{"start_byte":10,"end_byte":22,"until_beat":2.0}]}"#
    ));
    let telem_bytes = worker.tick_telemetry_bytes();
    let telem_env: ServerEnvelope =
        serde_json::from_slice(&telem_bytes).expect("decode RealtimeTelemetry");
    let ServerEnvelope::RealtimeTelemetry {
        active_source_spans,
        peak_db,
        ..
    } = telem_env
    else {
        panic!("Expected ServerEnvelope::RealtimeTelemetry");
    };
    assert_eq!(
        active_source_spans,
        alloc::vec![ActiveSourceSpanDto::new(10, 22, 2.0)]
    );
    assert!((peak_db.0 - (-6.0206)).abs() < 0.05);

    // 5. Verify AudioWorklet forwarding for solo, metronome, seek, section jump, punch-in, test tone, audition
    worker.drain_audio_worklet_messages();
    for ev_json in [
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"toggle_track_solo","track_id":"arp","solo":true}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"toggle_metronome","enabled":true,"volume_db":-4.0}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"seek_to_beat","target_beat":8.0}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"jump_to_section","section_name":"intro"}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"trigger_punch_in_fx","fx":"tape_stop","active":true,"intensity":0.9}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"set_calibration_test_tone","enabled":true,"frequency_hz":880.0}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"audition_note","note_name":"E4","velocity":0.8}}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"audition_sample_slice","sample_name":"amen.wav","slice_index":3}}"#,
    ] {
        worker.execute_bridge_command_json(ev_json, "#s=session_alpha");
    }
    let outbox = worker.drain_audio_worklet_messages().join("\n");
    for expected_type in [
        "\"type\":\"set_track_solo\"",
        "\"type\":\"set_metronome\"",
        "\"type\":\"seek_to_beat_warm\"",
        "\"type\":\"jump_to_section\"",
        "\"type\":\"trigger_punch_in_fx\"",
        "\"type\":\"set_calibration_test_tone\"",
        "\"type\":\"play_note\"",
        "\"type\":\"play_sample_slice\"",
    ] {
        assert!(
            outbox.contains(expected_type),
            "Missing {expected_type} in AudioWorklet outbox:\n{outbox}"
        );
    }

    // 6. Verify get_module_catalog includes library, set_quantized_launch emits dotless units,
    // and consolidate_selection consolidates over [min_start, max_end) instead of 1..5
    let cat_json =
        worker.execute_bridge_command_json(r#"{"cmd":"get_module_catalog"}"#, "#s=session_alpha");
    let cat_val: serde_json::Value = serde_json::from_str(&cat_json).expect("catalog json");
    assert!(
        cat_val["library"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "get_module_catalog must include stdlib library"
    );

    worker.execute_bridge_command_json(
        r#"{"cmd":"load_script","code":"bpm: 128\nsyn = Saw()\n#part_a 4bars {\n    syn [C4 _ E4 _]\n}\n#part_b 4bars {\n    syn [G4 _ B4 _]\n}\nlive {\n    launch: 1bar\n}\nsong {\n    #part_a\n    syn 5 #part_a dur: 4bars\n    syn 9 #part_b dur: 4bars\n}\n"}"#,
        "#s=session_alpha",
    );
    let q_resp = worker.execute_bridge_command_json(
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"set_quantized_launch","quantize":"1/16"}}"#,
        "#s=session_alpha",
    );
    assert!(
        q_resp.contains("0.25beats") && !q_resp.contains("0.25.beats"),
        "set_quantized_launch must emit dotless units: {q_resp}"
    );

    let cons_resp = worker.execute_bridge_command_json(
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"consolidate_selection","track_id":"syn"}}"#,
        "#s=session_alpha",
    );
    let cons_val: serde_json::Value = serde_json::from_str(&cons_resp).expect("cons json");
    assert!(
        cons_val.get("diagnostics").is_some(),
        "diagnostics must be present"
    );
    let cons_code = cons_val["code"].as_str().unwrap_or("");
    assert!(
        cons_code.contains("syn  5") && cons_code.contains("dur: 8bars"),
        "consolidate_selection must span [5, 13) (bar 5, dur: 8bars) rather than destructively trimming to 1..5: {cons_code}"
    );
}

#[test]
fn test_m27_2_process_envelope_full_closure_accept_diff_shortcuts_prefs_export_recording_collab_and_prompt()
 {
    let mut worker = WasmStudioWorker::for_project("m27_alpha");
    let seed_code =
        "bpm: 120\nlead = Saw(cutoff: 800hz)\n#intro 4bars {\n    lead [C4 E4 G4 B4]\n}\n";
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(1),
        Rev(1),
        StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
            new_text: String::from(seed_code),
        }),
    ));
    worker.drain_audio_worklet_messages();

    // 1. RejectDiff discards pending diff without mutating code_text; AcceptDiff applies it to code_text!
    let staged_patch = r#"{"request_id":"diff_1","path":"main.tona","proposed_code":"bpm: 136\nlead = Saw(cutoff: 1500hz)\n#intro 4bars {\n    lead [C4 E4 G4 B4]\n}\n"}"#;
    worker.core.state_mut().agent_pending_diff = Some(String::from(staged_patch));
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(2),
        Rev(2),
        StudioCommand::AgentChat(AgentCommand::RejectDiff {
            request_id: String::from("diff_1"),
        }),
    ));
    assert!(worker.core.state().agent_pending_diff.is_none());
    assert!(
        worker.core.state().code_text.contains("bpm: 120"),
        "RejectDiff must not apply staged diff"
    );

    worker.core.state_mut().agent_pending_diff = Some(String::from(staged_patch));
    let accept_resp = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(3),
        Rev(3),
        StudioCommand::AgentChat(AgentCommand::AcceptDiff {
            request_id: String::from("diff_1"),
        }),
    ));
    assert!(matches!(accept_resp, ServerEnvelope::StateDelta(_)));
    assert!(worker.core.state().agent_pending_diff.is_none());
    assert!(
        worker.core.state().code_text.contains("bpm: 136")
            && worker.core.state().code_text.contains("1500hz"),
        "AcceptDiff must apply staged diff to code_text, got:\n{}",
        worker.core.state().code_text
    );
    assert!(
        (worker.core.state().transport.bpm - 136.0).abs() < 1e-6,
        "AcceptDiff must re-sync transport BPM via StudioIntent::EditCodeText"
    );
    let accept_outbox = worker.drain_audio_worklet_messages().join("\n");
    assert!(
        accept_outbox.contains("\"type\":\"load_script\""),
        "AcceptDiff must sync updated script to AudioWorklet: {accept_outbox}"
    );

    // 2. BindShortcut updates preferences + persists snapshot
    let bind_resp = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(4),
        Rev(4),
        StudioCommand::BindShortcut {
            action: String::from("transport.toggle_play"),
            key_combination: String::from("Space"),
        },
    ));
    assert!(matches!(bind_resp, ServerEnvelope::StateDelta(_)));
    assert_eq!(
        worker
            .core
            .state()
            .preferences
            .user
            .key_bindings
            .get("transport.toggle_play")
            .map(String::as_str),
        Some("Space")
    );
    assert!(
        worker
            .core
            .state()
            .preferences_json
            .contains("transport.toggle_play")
            && worker.core.state().preferences_json.contains("Space"),
        "BindShortcut must update preferences_json: {}",
        worker.core.state().preferences_json
    );

    // 3. UpdatePreferences persists and forwards metronome + calibration test tone to AudioWorklet
    worker.drain_audio_worklet_messages();
    let prefs_resp = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(5),
        Rev(5),
        StudioCommand::UpdatePreferences {
            preferences_json: String::from(
                r#"{"metronome_enabled":true,"metronome_volume_db":-3.5,"calibration_test_tone_enabled":true,"frequency_hz":880.0,"level_db":-15.0}"#,
            ),
        },
    ));
    assert!(matches!(prefs_resp, ServerEnvelope::StateDelta(_)));
    assert!(worker.core.state().transport.metronome_enabled);
    let prefs_outbox = worker.drain_audio_worklet_messages().join("\n");
    assert!(
        prefs_outbox.contains("\"type\":\"set_metronome\"")
            && prefs_outbox.contains("\"type\":\"set_calibration_test_tone\""),
        "UpdatePreferences must forward metronome & calibration tone to AudioWorklet:\n{prefs_outbox}"
    );

    // 4. SetRecording updates state.transport.is_recording and notifies AudioWorklet
    worker.drain_audio_worklet_messages();
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(6),
        Rev(6),
        StudioCommand::Transport(TransportCommand::SetRecording { enabled: true }),
    ));
    assert!(worker.core.state().transport.is_recording);
    let rec_on_outbox = worker.drain_audio_worklet_messages().join("\n");
    assert!(
        rec_on_outbox.contains("start_take_recording"),
        "SetRecording(true) must notify AudioWorklet:\n{rec_on_outbox}"
    );
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(7),
        Rev(7),
        StudioCommand::Transport(TransportCommand::SetRecording { enabled: false }),
    ));
    assert!(!worker.core.state().transport.is_recording);

    // 5. Collab Join / Heartbeat / Leave + Agent Prompt non-stuck agent_is_busy == false
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(8),
        Rev(8),
        StudioCommand::Collab(CollabCommand::Join {
            peer_id: String::from("peer_web_1"),
            display_name: String::from("Web Producer"),
            color_hex: String::from("#00E5FF"),
        }),
    ));
    assert_eq!(worker.core.state().collab_peers.len(), 1);
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(9),
        Rev(9),
        StudioCommand::Collab(CollabCommand::Heartbeat {
            peer_id: String::from("peer_web_1"),
            cursor_byte: 24,
            active_section: Some(String::from("intro")),
            active_track: None,
        }),
    ));
    assert_eq!(worker.core.state().collab_peers[0].cursor_byte, 24);
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(10),
        Rev(10),
        StudioCommand::Collab(CollabCommand::Leave {
            peer_id: String::from("peer_web_1"),
        }),
    ));
    assert_eq!(worker.core.state().collab_peers.len(), 0);

    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(11),
        Rev(11),
        StudioCommand::AgentChat(AgentCommand::Prompt {
            prompt: String::from("Add a warm sub bass"),
            context_clip_id: None,
        }),
    ));
    assert!(
        !worker.core.state().agent_is_busy,
        "AgentCommand::Prompt in offline worker mode must clear agent_is_busy = false with diagnostic reply"
    );
    assert!(
        worker.core.state().agent_messages.len() >= 2,
        "AgentCommand::Prompt must append user message + offline diagnostic reply"
    );
    assert!(
        worker.core.state().agent_messages[0].timestamp_ms > 0,
        "AgentCommand::Prompt must record real epoch timestamp_ms > 0"
    );

    // 6. ExportFile exports WAV / MIDI / ALS / .tona v3 and rejects unsupported target path
    for (fmt, path) in [
        ("wav", "exports/master.wav"),
        ("midi", "exports/song.mid"),
        ("als", "exports/project.als"),
        ("tona_v3", "exports/bundle.vibe"),
    ] {
        let exp_env = worker.process_envelope(&ClientEnvelope::new(
            ClientSeq(12),
            Rev(12),
            StudioCommand::ExportFile {
                format: String::from(fmt),
                output_path: String::from(path),
                sample_rate: 44_100,
            },
        ));
        let ServerEnvelope::CompileDiagnostics { diagnostics, .. } = exp_env else {
            panic!("Expected CompileDiagnostics for ExportFile({fmt})");
        };
        assert!(
            diagnostics
                .iter()
                .all(|d| d.severity != tona_studio_protocol::server::DiagnosticSeverity::Error),
            "ExportFile({fmt}, {path}) must succeed with 0 error diagnostics, got {diagnostics:?}"
        );
        let blob = worker
            .opfs
            .read_named_blob(&alloc::format!("export:{path}"))
            .expect("ExportFile must persist artifact bytes in OPFS");
        assert!(
            !blob.is_empty(),
            "Exported {fmt} artifact must be non-empty"
        );
    }

    let bad_exp = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(13),
        Rev(12),
        StudioCommand::ExportFile {
            format: String::from("wav"),
            output_path: String::from("../escape/outside.wav"),
            sample_rate: 44_100,
        },
    ));
    let ServerEnvelope::CompileDiagnostics { diagnostics, .. } = bad_exp else {
        panic!("Expected CompileDiagnostics for bad ExportFile");
    };
    assert!(
        diagnostics
            .iter()
            .any(|d| d.severity == tona_studio_protocol::server::DiagnosticSeverity::Error),
        "Unsupported path traversal in ExportFile must emit DiagnosticSeverity::Error"
    );

    // 7. OpenProject switches & isolates project sessions via bind_or_switch_project
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(14),
        Rev(12),
        StudioCommand::OpenProject {
            path: String::from("m27_beta"),
        },
    ));
    assert_eq!(worker.project_id, "m27_beta");
    assert!(
        !worker.core.state().code_text.contains("bpm: 136"),
        "OpenProject to fresh project m27_beta must not inherit m27_alpha code_text"
    );

    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(15),
        Rev(13),
        StudioCommand::OpenProject {
            path: String::from("m27_alpha"),
        },
    ));
    assert_eq!(worker.project_id, "m27_alpha");
    assert!(
        worker.core.state().code_text.contains("bpm: 136"),
        "OpenProject back to m27_alpha must hydrate saved m27_alpha code_text"
    );
}
