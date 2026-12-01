use alloc::string::String;

use crate::{BridgeCommandRequest, WasmStudioWorker};

#[test]
fn test_m35_1_wasm_set_quantized_launch_normalizes_dotless_grid_and_live_block() {
    let mut worker = WasmStudioWorker::new();
    let init_code = "bpm: 128\nlead = Saw()\n#intro 4bars {\n    lead [C4 _ E4 _]\n}\n";
    let (_, loaded) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(init_code)),
            ..BridgeCommandRequest::default()
        },
        "quant_proj",
    );
    assert!(loaded);

    for (input, expected_grid, expected_dur) in [
        ("1.bar", "1bar", "1bar"),
        ("2.bars", "2bars", "2bars"),
        ("0.beats", "0beats", "0beats"),
        ("1bar", "1bar", "1bar"),
        ("2bars", "2bars", "2bars"),
        ("0beats", "0beats", "0beats"),
        ("1/16", "1/16", "0.25beats"),
    ] {
        let (resp, _mutated) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "set_quantized_launch",
                    "quantization": input,
                })),
                ..BridgeCommandRequest::default()
            },
            "quant_proj",
        );
        assert_eq!(
            worker
                .core
                .state()
                .preferences
                .project
                .default_quantize_grid,
            expected_grid,
            "default_quantize_grid must normalize '{input}' -> '{expected_grid}'"
        );
        let code = resp["code"]
            .as_str()
            .unwrap_or_else(|| &worker.core.state().code_text);
        assert!(
            code.contains(&alloc::format!("launch: {expected_dur}")),
            "expected launch: {expected_dur} for '{input}', got:\n{code}"
        );
        assert!(
            !code.contains(".bar") && !code.contains(".beat"),
            "emitted live block must contain zero dot-qualified units:\n{code}"
        );
        assert!(
            tonalang::compile(code).diagnostics.is_empty(),
            "emitted code must compile with 0 diagnostics:\n{code}"
        );
    }
}

#[test]
fn gate_r_c4_h4_gui_intents_record_selective_undo_and_project_switch_clears_remote_flag() {
    let mut worker = WasmStudioWorker::for_project("proj_alpha");
    let init_code = "bpm: 120\nmeter: 4/4\nlead = Saw()\n#main 2bars {\n    lead [C4 _ E4 _]\n}\nsong {\n    #main\n}\n";
    let (_, loaded) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(init_code)),
            ..BridgeCommandRequest::default()
        },
        "proj_alpha",
    );
    assert!(loaded);

    // 1. GUI set_bpm + set_bpm stacked overlapping edits via apply_intent MUST record selective undo!
    for next_bpm in [124.0_f64, 128.0_f64] {
        let (_, mutated) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "set_bpm",
                    "bpm": next_bpm,
                })),
                ..BridgeCommandRequest::default()
            },
            "proj_alpha",
        );
        assert!(mutated);
    }
    assert!(worker.core.state().code_text.contains("bpm: 128"));

    // 2. Remote peer edit arrives via apply_remote_code_sync_verbatim.
    let remote_code = alloc::format!("// remote_peer_note\n{}", worker.core.state().code_text);
    let (_, synced) = worker.apply_remote_code_sync_verbatim(remote_code);
    assert!(synced);
    assert!(worker.selective_undo.has_remote_edits());

    // 3. Undo #1 reverts 128 -> 124 while preserving remote_peer_note!
    let (_, u1) = worker.execute_undo_or_redo(false);
    assert!(u1);
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("// remote_peer_note")
    );
    assert!(worker.core.state().code_text.contains("bpm: 124"));

    // 4. Undo #2 via StudioCommand::Undo reverts 124 -> 120 while preserving remote_peer_note!
    let env_undo = worker.process_envelope(&tona_studio_protocol::command::ClientEnvelope {
        client_seq: tona_studio_protocol::ids::ClientSeq(1),
        base_rev: worker.core.state().revision,
        command: tona_studio_protocol::command::StudioCommand::Undo,
    });
    assert!(matches!(
        env_undo,
        tona_studio_protocol::server::ServerEnvelope::StateDelta(_)
    ));
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("// remote_peer_note")
    );
    assert!(worker.core.state().code_text.contains("bpm: 120"));

    // 5. Switching projects via bind_or_switch_project MUST clear selective_undo.has_remote_edits()!
    worker.bind_or_switch_project("proj_beta");
    assert!(
        !worker.selective_undo.has_remote_edits(),
        "Project switch must clear selective_undo remote mode"
    );
}
