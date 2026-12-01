mod extended_tests;

use alloc::string::{String, ToString};

use super::*;

#[test]
fn test_scrub_in_code_value_updates_source_and_lens() {
    let mut worker = WasmStudioWorker::new();
    let initial_code = "// bpm: 128 in comment must not be touched\nbpm: 128\nkick = Drum(#kick)\n";
    let (load_resp, mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(initial_code)),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(mutated);
    assert_eq!(load_resp["status"], "document_updated");

    let lens = tonalang::lens::extract_document_lens(initial_code);
    let bpm_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.owner_id == "global" && v.param_name.eq_ignore_ascii_case("bpm"))
        .expect("global bpm lens must exist");

    let (scrub_resp, scrub_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("scrub_in_code_value"),
            start_byte: Some(bpm_lens.span.start_byte),
            end_byte: Some(bpm_lens.span.end_byte),
            new_value: Some(140.0),
            unit: bpm_lens.unit.clone(),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(scrub_mutated);
    assert_eq!(scrub_resp["status"], "document_updated");
    let new_code = scrub_resp["code"].as_str().expect("code string");
    assert!(new_code.contains("// bpm: 128 in comment must not be touched"));
    assert!(new_code.contains("bpm: 140"));
    assert_eq!(worker.core.state().transport.bpm, 140.0);
}

#[test]
fn test_all_surgical_ast_commands_and_domain_events_mutate_vs_code() {
    let mut worker = WasmStudioWorker::new();
    let initial_code = "\
bpm: 128
root: C3
scale: #minor
kick = Drum(#kick)
lead = PolySynth(waveform: #saw)
#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    lead [C3 _ Eb3 _]
}
";
    let (_, mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(initial_code)),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(mutated);

    // 1. update_piano_roll_step via MIDI pitch
    let (pr_resp, pr_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("update_piano_roll_step"),
            seq_index: Some(0),
            step_index: Some(1),
            pitch: Some(60), // C4
            velocity: Some(0.9),
            duration_steps: Some(1.0),
            probability: Some(1.0),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(pr_mutated);
    assert_eq!(pr_resp["status"], "document_updated");
    assert!(pr_resp["code"].as_str().unwrap().contains("C4"));

    // 2. set_drum_step
    let (ds_resp, ds_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("set_drum_step"),
            pattern_index: Some(0),
            step_index: Some(1),
            state: Some(String::from("accent")),
            velocity: Some(1.0),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(ds_mutated);
    assert_eq!(ds_resp["status"], "document_updated");
    assert!(ds_resp["code"].as_str().unwrap().contains('X'));

    // 3. set_drum_euclidean
    let (eu_resp, eu_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("set_drum_euclidean"),
            pattern_index: Some(0),
            hits: Some(5),
            steps: Some(16),
            rotation: Some(2),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(eu_mutated);
    assert_eq!(eu_resp["status"], "document_updated");
    assert!(eu_resp["code"].as_str().unwrap().contains("x(5, 16, 2)"));

    // 4. insert_effect
    let (fx_resp, fx_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("insert_effect"),
            instrument_id: Some(String::from("lead")),
            effect_module: Some(String::from("Reverb")),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(fx_mutated);
    assert_eq!(fx_resp["status"], "document_updated");
    let fx_code = fx_resp["code"].as_str().unwrap();
    assert!(fx_code.contains(".reverb(") || fx_code.contains("Reverb"));

    // 5. spawn_instrument
    let (sp_resp, sp_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("spawn_instrument"),
            var_name: Some(String::from("sub_bass")),
            module_type: Some(String::from("PolySynth")),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(sp_mutated);
    assert_eq!(sp_resp["status"], "document_updated");
    assert!(
        sp_resp["code"]
            .as_str()
            .unwrap()
            .contains("sub_bass = PolySynth")
    );

    // 6. dispatch_studio_event: set_track_mix & set_track_color
    let (mix_resp, mix_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "set_track_mix",
                "track_id": "lead",
                "volume_db": -4.5,
                "pan": 0.25,
                "muted": true,
                "color_hex": "#FF5500",
            })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(mix_mutated);
    assert_eq!(mix_resp["status"], "document_updated");
    let mix_code = mix_resp["code"].as_str().unwrap();
    assert!(mix_code.contains("mix {"));
    assert!(mix_code.contains("-4.5db") && !mix_code.contains("-4.5.db"));
    assert!(mix_code.contains("pan: 0.25"));
    assert!(mix_code.contains("mute"));
    assert!(mix_code.contains("color: #FF5500"));
    assert_ne!(mix_resp["lens"]["mix_rows"].as_array().unwrap().len(), 0);

    // 7. dispatch_studio_event: upsert_automation_point & split_arrangement_clip
    let (auto_resp, auto_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "upsert_automation_point",
                "track_id": "lead",
                "bar": 2.0,
                "normalized_value": 0.75,
                "curve_to_next": "sCurve",
            })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(auto_mutated);
    assert_eq!(auto_resp["status"], "document_updated");
    let auto_code = auto_resp["code"].as_str().unwrap();
    assert!(auto_code.contains("song {"));
    assert!(auto_code.contains("lead.gain"));
    assert!(!auto_code.contains("#s_curve"));

    let (split_resp, split_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "split_arrangement_clip",
                "track_id": "lead",
                "clip_id": "lead_intro",
                "split_bar": 2.0,
            })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(split_mutated);
    assert_eq!(split_resp["status"], "document_updated");
    assert!(
        split_resp["code"]
            .as_str()
            .unwrap()
            .contains("lead_intro_L")
    );
    assert!(
        split_resp["code"]
            .as_str()
            .unwrap()
            .contains("lead_intro_R")
    );

    // 8. Verify strict playhead loop-region [loop_start, loop_end) wrapping
    worker.core.state_mut().transport.is_playing = true;
    worker.core.state_mut().transport.loop_enabled = true;
    worker.core.state_mut().transport.loop_region = (
        tona_studio_protocol::ids::Beat(4.0),
        tona_studio_protocol::ids::Beat(8.0),
    );
    assert!(worker.ingest_audio_worklet_telemetry_json(
        r#"{"playhead_beat":9.25,"cpu_load":0.1,"peak_db":-6.0,"rms_db":-12.0}"#
    ));
    assert!((worker.core.state().transport.playhead.0 - 5.25).abs() < 1e-6);
    worker.core.state_mut().transport.playhead = tona_studio_protocol::ids::Beat(7.99);
    assert_ne!(worker.tick_telemetry_bytes(), [] as [u8; 0]);
    let wrapped = worker.core.state().transport.playhead.0;
    assert!(
        (4.0..8.0).contains(&wrapped),
        "playhead must wrap within [4.0, 8.0), got {wrapped}"
    );
}

#[test]
fn test_parity_bridge_commands_and_studio_events() {
    let mut worker = WasmStudioWorker::new();
    let initial_code = "bpm: 120\nroot: C3\nscale: #minor\nlead = PolySynth(waveform: #saw)\n";
    let (_, mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(initial_code)),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(mutated);

    let (cat_resp, cat_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("get_module_catalog"),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(!cat_mutated && cat_resp["status"] == "catalog");
    assert_ne!(cat_resp["modules"].as_array().unwrap().len(), 0);
    assert_ne!(cat_resp["scales"].as_array().unwrap().len(), 0);

    let (chop_resp, chop_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("spawn_sample_chop"),
            var_name: Some(String::from("amen")),
            sample_path: Some(String::from("drum_break_120bpm.wav")),
            slice_count: Some(8),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(chop_mutated && chop_resp["status"] == "document_updated");
    assert!(
        chop_resp["code"]
            .as_str()
            .unwrap()
            .contains("amen = Sample(")
    );

    let (scale_resp, scale_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("set_scale"),
            note_name: Some(String::from("F")),
            new_tag: Some(String::from("dorian")),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(scale_mutated);
    let scale_code = scale_resp["code"].as_str().unwrap();
    assert!(scale_code.contains("root: F") && scale_code.contains("scale: #dorian"));

    let (undo_resp, undo_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({ "event_kind": "jj_undo" })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(
        undo_mutated
            && undo_resp["code"]
                .as_str()
                .unwrap()
                .contains("scale: #minor")
    );

    let (redo_resp, redo_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({ "event_kind": "redo" })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(
        redo_mutated
            && redo_resp["code"]
                .as_str()
                .unwrap()
                .contains("scale: #dorian")
    );

    let (solo_resp, solo_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({ "event_kind": "toggle_track_solo", "track_id": "lead", "soloed": true })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(
        solo_mutated
            && worker
                .core
                .state()
                .tracks
                .iter()
                .any(|t| t.name == "lead" && t.soloed)
            && !solo_resp["code"]
                .as_str()
                .unwrap()
                .contains("lead.solo(true)")
            && solo_resp["lens"]["diagnostics"]
                .as_array()
                .unwrap()
                .is_empty()
    );

    let (arm_resp, arm_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({ "event_kind": "set_track_arm", "track_id": "lead", "armed": true })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(
        arm_mutated
            && worker
                .core
                .state()
                .tracks
                .iter()
                .any(|t| t.name == "lead" && t.armed)
            && !arm_resp["code"]
                .as_str()
                .unwrap()
                .contains("lead.arm(true)")
            && arm_resp["lens"]["diagnostics"]
                .as_array()
                .unwrap()
                .is_empty()
    );

    let mutated_src = "bpm: 135\nroot: D3\nscale: #phrygian\nlead = PolySynth(waveform: #square)\n";
    let (agent_resp, agent_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({ "event_kind": "commit_agent_mutation", "mutated_source": mutated_src })),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    let agent_code = agent_resp["code"].as_str().unwrap();
    assert!(
        agent_mutated
            && agent_code.contains("bpm: 135")
            && agent_code.contains("scale: #phrygian")
            && agent_code.contains("PolySynth(waveform: #square)")
    );
}

#[test]
fn test_typed_ast_domain_events_and_undo_redo_roundtrip() {
    let mut worker = WasmStudioWorker::new();
    let dispatch = |w: &mut WasmStudioWorker, ev: serde_json::Value| -> String {
        let (resp, mutated) = w.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(ev),
                ..BridgeCommandRequest::default()
            },
            "test_proj",
        );
        assert!(mutated);
        resp["code"].as_str().unwrap().to_string()
    };
    let base = "bpm: 120\nroot: C3\nscale: #minor\nkick = Drum(#kick)\nlead = PolySynth(waveform: #saw)\n#intro 4bars {\n    kick [x _ _ _]\n    lead [C3 _ Eb3 _]\n}\n";
    let (_load_resp, loaded) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(base)),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(loaded);

    // 1. set_bpm & single-step jj_undo / redo round-trip
    let c_bpm = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "set_bpm", "bpm": 142.0 }),
    );
    assert!(c_bpm.contains("bpm: 142"));
    let c_undo = dispatch(&mut worker, serde_json::json!({ "event_kind": "jj_undo" }));
    assert!(c_undo.contains("bpm: 120"));
    let c_redo = dispatch(&mut worker, serde_json::json!({ "event_kind": "redo" }));
    assert!(c_redo.contains("bpm: 142"));

    // 2. set_time_signature
    let c_sig = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "set_time_signature", "numerator": 3, "denominator": 4 }),
    );
    assert!(c_sig.contains("meter: 3/4"));

    // 3. update_clip_properties (fade_out, loop, warp, source_bpm)
    let c_clip = dispatch(
        &mut worker,
        serde_json::json!({
            "event_kind": "update_clip_properties",
            "track_id": "lead",
            "clip_label": "#intro",
            "start_beat": 0.0,
            "gain_db": -1.5,
            "fade_in_beats": 2.0,
            "fade_out_beats": 4.0,
            "fade_curve": "smooth",
            "loop_enabled": true,
            "warp_enabled": true,
            "source_bpm": 128.0,
        }),
    );
    assert!(c_clip.contains("fade_in: 2.0beats") || c_clip.contains("fade_in: 2beats"));
    assert!(c_clip.contains("fade_out: 4.0beats") || c_clip.contains("fade_out: 4beats"));
    assert!(c_clip.contains("loop"));
    assert!(c_clip.contains("warp:"));
    assert!(c_clip.contains("bpm: 128.0") || c_clip.contains("bpm: 128"));

    // 4. set_project_swing, set_master_limiter, set_track_role_lock
    let c_swing = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "set_project_swing", "swing_pct": 62.0 }),
    );
    assert!(c_swing.contains("swing: 0.62") || c_swing.contains("swing: 62%"));
    let c_lim = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "set_master_limiter", "ceiling_db": -0.5 }),
    );
    assert!(c_lim.contains("limiter_ceiling: -0.5db") && !c_lim.contains("-0.5.db"));
    assert!(
        dispatch(
            &mut worker,
            serde_json::json!({ "event_kind": "set_track_role_lock", "track_id": "lead", "role": "locked" })
        )
        .contains("// role_lock: lead locked")
    );

    // 5. upsert_marker & delete_marker
    let c_mk = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "upsert_marker", "position_beats": 16.0, "label": "Drop" }),
    );
    assert!(c_mk.contains("// marker: Drop at 16.0") || c_mk.contains("marker "));
    let c_del_mk = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "delete_marker", "position_beats": 16.0, "label": "Drop" }),
    );
    assert!(!c_del_mk.contains("// marker: Drop at 16.0"));

    // 6. rename_track & delete_track
    let c_ren = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "rename_track", "track_id": "lead", "new_name": "acid_lead" }),
    );
    assert!(c_ren.contains("acid_lead = PolySynth"));
    let c_del = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "delete_track", "track_id": "kick" }),
    );
    assert!(!c_del.contains("kick = DrumMachine") && !c_del.contains("kick = Drum("));

    // 7. set_sampler_bounds & set_video_shader_param
    let c_sb = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "set_sampler_bounds", "instrument_id": "amen", "loop_start": 0.1, "loop_end": 0.9, "fade_in": 0.05, "fade_out": 0.15 }),
    );
    assert!(c_sb.contains("// sampler_bounds: amen loop=0.10..0.90 fade=0.05..0.15"));
    let c_vid = dispatch(
        &mut worker,
        serde_json::json!({ "event_kind": "set_video_shader_param", "theme": "#neon", "param_index": 3, "value": 0.75 }),
    );
    assert!(
        c_vid.contains("VideoOut") && c_vid.contains("camera_shake: 0.75"),
        "Expected canonical VideoOut camera_shake: 0.75, got:\n{c_vid}"
    );
}

#[test]
fn test_lane_workspace_focus_and_apply_file_edit_wasm() {
    let mut worker = WasmStudioWorker::new();
    let initial_code = "\
bpm: 128
root: C3
scale: #minor
kick = Drum(#kick, punch: 0.85)
bass = Saw(cutoff: 800hz, decay: 220ms)
mix {
    kick -2db
    bass -3.5db pan: 0.0
}
#intro 4bars {
    kick [x _ _ _]
    bass [C2 _ G2 _]
}
";
    let (load_resp, mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(initial_code)),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(mutated);
    let ws_files = load_resp["workspace_files"]
        .as_object()
        .expect("workspace_files map");
    assert!(ws_files.contains_key("main.tona"));
    assert!(ws_files.contains_key("tracks/kick.tona"));
    assert!(ws_files.contains_key("tracks/bass.tona"));
    assert!(!ws_files.contains_key("tracks/01_drums.tona"));

    let (focus_resp, focus_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("focus_workspace_file"),
            relative_path: Some(String::from("tracks/bass.tona")),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(!focus_mutated);
    assert_eq!(focus_resp["status"], "workspace_updated");
    let bass_src = focus_resp["content"].as_str().expect("bass.vs content");
    assert!(bass_src.contains("bass = Saw"));
    assert!(!bass_src.contains("kick = Drum"));

    let edited_bass = bass_src.replace("-3.5db", "-6db");
    let (edit_resp, edit_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("apply_workspace_file_edit"),
            relative_path: Some(String::from("tracks/bass.tona")),
            content: Some(edited_bass),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(edit_mutated);
    assert_eq!(edit_resp["status"], "document_updated");
    assert!(edit_resp["code"].as_str().unwrap().contains("-6db"));
    let changed = edit_resp["changed_files"]
        .as_array()
        .expect("changed_files array");
    assert!(
        changed
            .iter()
            .any(|v| v.as_str() == Some("tracks/bass.tona"))
    );
}
