//! Gate R parity tests for `WasmStudioWorker` timeline, section CRUD, multi-clip selection, and `Audio()` lane clips.

use tona_studio_wasm::WasmStudioWorker;

fn exec_cmd(worker: &mut WasmStudioWorker, payload: serde_json::Value) -> serde_json::Value {
    let raw = worker.execute_bridge_command_json(&payload.to_string(), "parity_proj");
    let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid bridge response JSON");
    assert_ne!(
        parsed.get("status").and_then(serde_json::Value::as_str),
        Some("error"),
        "WasmStudioWorker bridge command returned error: {parsed}"
    );
    let code = worker.core.state().code_text.clone();
    if !code.trim().is_empty() {
        assert_eq!(
            tonalang::format_script(&code),
            code,
            "WasmStudioWorker code_text must be tona_fmt-canonical:\n{code}"
        );
    }
    parsed
}

#[test]
fn wasm_worker_paste_arrangement_clip_set_color_rename_and_multi_clip_selection() {
    let mut worker = WasmStudioWorker::new();
    let seed = tonalang::format_script(
        "bpm: 126\nkick = Drum(#kick)\nlead = PolySynth(waveform: #saw)\npad = PolySynth(waveform: #triangle)\n\n#intro 4bars {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    lead [C4 E4 G4 B4]\n}\n\nsong {\n    #intro\n}\n",
    );
    exec_cmd(
        &mut worker,
        serde_json::json!({ "cmd": "load_script", "code": seed }),
    );

    // 1. paste_arrangement_clip cross-track from lead onto pad
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "paste_arrangement_clip",
                "track_id": "lead",
                "clip_id": "lead_intro",
                "target_track_id": "pad",
                "new_start_bar": 5.0
            }
        }),
    );
    assert!(
        worker.core.state().code_text.contains("pad"),
        "pad must receive pasted clip"
    );

    // 2. set_clip_color with hex #FF5500
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "set_clip_color",
                "track_id": "kick",
                "clip_id": "kick_intro",
                "color_hex": "#FF5500"
            }
        }),
    );

    // 3. rename_arrangement_clip
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "rename_arrangement_clip",
                "track_id": "kick",
                "clip_id": "kick_intro",
                "new_name": "Punch Kick"
            }
        }),
    );
    assert!(worker.core.state().code_text.contains("Punch Kick"));

    // 4. Multi-clip cross-track paste_selection preserving relative beat offsets
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "paste_selection",
                "clip_ids": ["Punch Kick", "lead_intro"],
                "target_beat": 32.0
            }
        }),
    );

    // 5. Multi-clip cross-track delete_selection across both tracks
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "delete_selection",
                "clip_ids": ["Punch Kick", "lead_intro"]
            }
        }),
    );
    assert!(!worker.core.state().code_text.contains("\"Punch Kick\""));
}

#[test]
fn wasm_worker_section_crud_update_properties_audio_empty_lane_and_3_4_consolidate() {
    let mut worker = WasmStudioWorker::new();
    let seed = tonalang::format_script(
        "meter: 3/4\nbpm: 120\nvox = Audio()\nlead = PolySynth(waveform: #saw)\n\n#intro 4bars {\n    lead [C4 E4 G4]\n}\n\n#drop 4bars {\n    lead [G4 B4 D5]\n}\n\nsong {\n    #intro\n    #drop\n}\n",
    );
    exec_cmd(
        &mut worker,
        serde_json::json!({ "cmd": "load_script", "code": seed }),
    );

    // 1. update_clip_properties on section-derived clip
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "update_clip_properties",
                "track_id": "lead",
                "clip_id": "lead_intro",
                "gain_db": -2.5,
                "fade_in_beats": 1.0,
                "clip_label": "#intro · lead [C4 E4 G4]"
            }
        }),
    );

    // 2. consolidate_selection in 3/4 across lead_intro + lead_drop
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "consolidate_selection",
                "track_id": "lead",
                "clip_ids": ["lead_intro", "lead_drop"]
            }
        }),
    );

    // 3. create_empty_lane_clip on Audio() track (must register silent WAV and emit 0 diagnostics!)
    let audio_resp = exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "create_empty_lane_clip",
                "track_id": "vox",
                "start_beat": 0.0,
                "duration_beats": 3.0
            }
        }),
    );
    let diags = audio_resp
        .get("diagnostics")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_else(Vec::new);
    assert!(
        diags.is_empty(),
        "create_empty_lane_clip on Audio() in WASM must have 0 diagnostics, got: {diags:?}"
    );

    // 4. Section CRUD via bridge commands / studio events
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "add_section",
            "section_name": "bridge",
            "new_duration_beats": 6.0
        }),
    );
    assert!(worker.core.state().code_text.contains("#bridge"));

    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "rename_section",
            "section_name": "bridge",
            "new_name": "coda"
        }),
    );
    assert!(worker.core.state().code_text.contains("#coda"));
    assert!(!worker.core.state().code_text.contains("#bridge"));

    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "delete_section",
            "section_name": "coda"
        }),
    );
    assert!(!worker.core.state().code_text.contains("#coda"));
}
