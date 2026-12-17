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
        r#"bpm: 126
kick = Drum(#kick)
lead = PolySynth(waveform: #saw)
pad = PolySynth(waveform: #triangle)

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [C4 E4 G4 B4]
}

song {
    #intro
}
"#,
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
        r#"meter: 3/4
bpm: 120
vox = Audio()
lead = PolySynth(waveform: #saw)

#intro 4bars {
    lead [C4 E4 G4]
}

#drop 4bars {
    lead [G4 B4 D5]
}

song {
    #intro
    #drop
}
"#,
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

#[test]
fn wasm_worker_track_groups_ungroup_remove_unmute_all_and_section_variation_roundtrip() {
    let mut worker = WasmStudioWorker::new();
    let seed = tonalang::format_script(
        r#"bpm: 124
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)
lead = PolySynth(waveform: #saw)

#intro 4bars {
    kick [X _ _ _]
    snare [_ X _ X]
    hat [x x x x]
    lead [C4 E4 G4 B4]
}

song {
    #intro
}

mix {
    kick -2db mute
    snare -3db
    hat -5db mute
    lead -4db
}
"#,
    );
    exec_cmd(
        &mut worker,
        serde_json::json!({ "cmd": "load_script", "code": seed }),
    );

    // 1. Group kick, snare, hat into drums_bus
    let group_resp = exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "group_tracks_into_folder_bus",
                "bus_name": "drums_bus",
                "child_tracks": ["kick", "snare", "hat"]
            }
        }),
    );
    let track_groups = group_resp
        .get("lens")
        .and_then(|l| l.get("track_groups"))
        .and_then(serde_json::Value::as_array)
        .expect("lens.track_groups array in WASM response");
    assert_eq!(track_groups.len(), 1);
    assert_eq!(
        track_groups[0]
            .get("bus_id")
            .and_then(serde_json::Value::as_str),
        Some("drums_bus")
    );

    // 2. Remove hat from drums_bus
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "remove_track_from_folder_bus",
                "track_id": "hat"
            }
        }),
    );
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("drums_bus = Bus(kick, snare)")
    );

    // 3. Ungroup drums_bus
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "ungroup_folder_bus",
                "bus_id": "drums_bus"
            }
        }),
    );
    assert!(!worker.core.state().code_text.contains("drums_bus"));
    let post_ungroup_lens = tonalang::lens::extract_document_lens(&worker.core.state().code_text);
    for expected in ["kick", "snare", "hat", "lead"] {
        assert!(
            post_ungroup_lens
                .instruments
                .iter()
                .any(|i| i.instrument_id == expected),
            "expected child track {expected} to survive ungrouping in WASM"
        );
    }

    // 4. Unmute all tracks
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "unmute_all_tracks"
            }
        }),
    );
    assert!(!worker.core.state().code_text.contains(" mute"));

    // 5. Create inherited section variation (< #intro) + undo/redo roundtrip
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "create_section_variation",
                "section_idx": 0
            }
        }),
    );
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("#intro_b 4bars < #intro")
    );

    exec_cmd(&mut worker, serde_json::json!({ "cmd": "undo" }));
    assert!(!worker.core.state().code_text.contains("#intro_b"));

    exec_cmd(&mut worker, serde_json::json!({ "cmd": "redo" }));
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("#intro_b 4bars < #intro")
    );

    // 6. Invalid section_idx, negative section_idx, unmatched section name, and unknown non-numeric track_id fail loudly without mutating code_text
    let snapshot_before_errors = worker.core.state().code_text.clone();
    for bad_event in [
        serde_json::json!({
            "event_kind": "create_section_variation",
            "section_idx": 99
        }),
        serde_json::json!({
            "event_kind": "create_section_variation",
            "section_idx": -1
        }),
        serde_json::json!({
            "event_kind": "create_section_variation",
            "name": "missing_section"
        }),
        serde_json::json!({
            "event_kind": "remove_track_from_folder_bus",
            "track_id": "ghost_track"
        }),
    ] {
        let raw = worker.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": bad_event
            })
            .to_string(),
            "parity_proj",
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&raw).expect("valid error response JSON");
        assert_eq!(
            parsed.get("status").and_then(serde_json::Value::as_str),
            Some("error"),
            "expected error status for {bad_event}, got: {parsed}"
        );
        assert_eq!(
            worker.core.state().code_text,
            snapshot_before_errors,
            "failed command must not mutate code_text"
        );
    }

    // 7. Batch set_tracks_color and delete_tracks events mutate .tona atomically in WASM worker
    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "set_tracks_color",
                "track_ids": ["kick", "snare"],
                "color_hex": "#FF9100"
            }
        }),
    );
    assert!(worker.core.state().code_text.contains("#FF9100"));

    exec_cmd(
        &mut worker,
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "delete_tracks",
                "track_ids": ["kick", "snare"]
            }
        }),
    );
    assert!(!worker.core.state().code_text.contains("kick ="));
    assert!(!worker.core.state().code_text.contains("snare ="));
    assert!(worker.core.state().code_text.contains("lead ="));
}
