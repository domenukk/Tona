//! Integration tests for `M40.3` single- and multi-line AST `macro` lens derivation
//! and surgical editing (`docs/design/m40_hundred_percent_optimal_daw_closure.md` §M40.3).

use tonalang::{
    compile,
    lens::{
        devices::{
            UserMacroSpec, extract_user_macros_from_source, remove_user_macro_from_source,
            rename_user_macro_in_source, upsert_user_macro_in_source,
        },
        extract_document_lens,
        modulators::{
            AdjacentClipCrossfadeSpec, ModulatorKind, WarpMarkerPointSpec,
            attach_modulator_to_param, clip_warp_marker_state_key,
            extract_all_clip_warp_markers_ast, extract_modulators, extract_user_macros_ast,
            remove_modulation_route, remove_user_macro_ast, rename_user_macro_ast,
            set_adjacent_clip_crossfade_ast, set_modulation_depth, upsert_clip_warp_markers_ast,
            upsert_user_macro_ast,
        },
    },
    types::constants::SEVERITY_ERROR,
};

const SINGLE_LINE_AND_MULTILINE_SCRIPT: &str = r"bpm: 124
lead = PolySynth(cutoff: 1.2khz, res: 0.35).reverb(room: 0.5, mix: 0.2)
pad = PolySynth(cutoff: 800hz, attack: 40ms).delay(time: 3/16, mix: 0.25)

macro quick = 0.25 { lead.cutoff: 400hz..4khz }

macro energy = 0.65 {
    // primary filter opening
    lead.cutoff: 200hz..8khz,
    lead.reverb.mix: 0.1..0.75,
    pad.gain: -12db..0db
}

macro movement = 0.40 {
    pad.cutoff: 300hz..3.5khz
    pad.delay.mix: 0.05..0.6
}

#intro 4bars {
    lead[A3 C4 E4 G4]
    pad[A2 _ E3 _]
}
song {
    #intro
}
";

#[test]
fn document_lens_and_modulators_extract_single_and_multiline_macros() {
    let lens = extract_document_lens(SINGLE_LINE_AND_MULTILINE_SCRIPT);
    assert_eq!(lens.modulators.declarations.len(), 3);

    let names: Vec<&str> = lens
        .modulators
        .declarations
        .iter()
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(names, vec!["quick", "energy", "movement"]);
    for decl in &lens.modulators.declarations {
        assert_eq!(decl.kind, ModulatorKind::Macro);
    }

    // All routes inside multi-line blocks (both comma-separated and newline-separated)
    // must extract cleanly with exact, single-target spans and signed values (-12db..0db).
    let energy_routes: Vec<_> = lens
        .modulators
        .routes
        .iter()
        .filter(|r| r.mod_name == "energy")
        .collect();
    assert_eq!(energy_routes.len(), 3);
    assert_eq!(energy_routes[0].target_path, "lead.cutoff");
    assert_eq!(energy_routes[0].depth_text, "200hz..8khz");
    assert_eq!(energy_routes[1].target_path, "lead.reverb.mix");
    assert_eq!(energy_routes[1].depth_text, "0.1..0.75");
    assert_eq!(energy_routes[2].target_path, "pad.gain");
    assert_eq!(energy_routes[2].depth_text, "-12db..0db");

    // Comma-free multi-line block targets MUST have single-line spans (no bleed across `\n`).
    let movement_routes: Vec<_> = lens
        .modulators
        .routes
        .iter()
        .filter(|r| r.mod_name == "movement")
        .collect();
    assert_eq!(movement_routes.len(), 2);
    assert_eq!(movement_routes[0].target_path, "pad.cutoff");
    assert!(
        !movement_routes[0].raw_route.contains('\n'),
        "macro route span must not bleed across newline: {:?}",
        movement_routes[0].raw_route
    );
    assert_eq!(movement_routes[0].raw_route, "pad.cutoff: 300hz..3.5khz");
    assert_eq!(movement_routes[1].target_path, "pad.delay.mix");
    assert_eq!(movement_routes[1].raw_route, "pad.delay.mix: 0.05..0.6");

    // Track modulators projection contains per-track macro routes.
    assert!(
        lens.track_modulators
            .iter()
            .any(|tm| tm.name == "energy" && tm.target_param.as_deref() == Some("pad.gain")),
        "expected pad.gain macro route in track_modulators"
    );
}

#[test]
fn ast_user_macro_crud_preserves_multiline_blocks_without_dangling_braces() {
    let extracted = extract_user_macros_ast(SINGLE_LINE_AND_MULTILINE_SCRIPT);
    assert_eq!(extracted.len(), 3);

    assert_eq!(extracted[0].name, "quick");
    assert!((extracted[0].value - 0.25).abs() < 1e-6);
    assert_eq!(extracted[0].mappings.len(), 1);

    assert_eq!(extracted[1].name, "energy");
    assert!((extracted[1].value - 0.65).abs() < 1e-6);
    assert_eq!(
        extracted[1].mappings,
        vec![
            (
                String::from("lead.cutoff"),
                String::from("200hz"),
                String::from("8khz"),
            ),
            (
                String::from("lead.reverb.mix"),
                String::from("0.1"),
                String::from("0.75"),
            ),
            (
                String::from("pad.gain"),
                String::from("-12db"),
                String::from("0db"),
            ),
        ]
    );

    assert_eq!(extracted[2].name, "movement");
    assert!((extracted[2].value - 0.40).abs() < 1e-6);
    assert_eq!(extracted[2].mappings.len(), 2);

    // Update a multi-line macro in place -> preserves multi-line layout & replaces entire brace span.
    let updated = upsert_user_macro_ast(
        SINGLE_LINE_AND_MULTILINE_SCRIPT,
        &UserMacroSpec {
            name: String::from("energy"),
            value: 0.9,
            mappings: vec![
                (
                    String::from("lead.cutoff"),
                    String::from("150hz"),
                    String::from("12khz"),
                ),
                (
                    String::from("pad.gain"),
                    String::from("-6db"),
                    String::from("0db"),
                ),
            ],
        },
    )
    .expect("upsert multi-line macro");
    assert!(
        updated.contains("macro energy = 0.90 {\n"),
        "expected preserved multiline formatting:\n{updated}"
    );
    assert!(!updated.contains("lead.reverb.mix: 0.1..0.75"));
    assert_eq!(extract_user_macros_ast(&updated).len(), 3);
    assert!(
        extract_document_lens(&updated)
            .diagnostics
            .iter()
            .all(|d| d.severity.as_str() != "error"),
        "updated script must parse without errors:\n{updated}"
    );

    // Rename a multi-line macro -> cleanly moves the full brace block with zero orphan lines.
    let renamed =
        rename_user_macro_ast(&updated, "energy", "intensity").expect("rename multi-line macro");
    assert!(!renamed.contains("macro energy"));
    assert!(renamed.contains("macro intensity = 0.90 {\n"));
    let after_rename = extract_user_macros_ast(&renamed);
    assert!(after_rename.iter().any(|m| m.name == "intensity"));

    // Remove the multi-line macro -> no dangling `}` or orphan target lines left behind!
    let removed = remove_user_macro_ast(&renamed, "intensity").expect("remove multi-line macro");
    assert!(!removed.contains("macro intensity"));
    assert!(!removed.contains("150hz..12khz"));
    assert_eq!(extract_user_macros_ast(&removed).len(), 2);
    assert!(
        extract_document_lens(&removed)
            .diagnostics
            .iter()
            .all(|d| d.severity.as_str() != "error"),
        "removed script must parse without dangling braces:\n{removed}"
    );
}

#[test]
fn surgical_macro_depth_edit_and_route_attach_on_multiline_block() {
    let edited = set_modulation_depth(
        SINGLE_LINE_AND_MULTILINE_SCRIPT,
        "movement",
        "pad.cutoff",
        "500hz..7khz",
    )
    .expect("set depth on comma-free multiline macro target");
    assert!(edited.new_source.contains("pad.cutoff: 500hz..7khz"));
    assert!(
        edited.new_source.contains("pad.delay.mix: 0.05..0.6"),
        "sibling target must be untouched:\n{}",
        edited.new_source
    );

    let attached = attach_modulator_to_param(
        &edited.new_source,
        "energy",
        "macro",
        "lead.res",
        "0.2..0.85",
    )
    .expect("attach route to multiline macro with comment");
    let mods = extract_modulators(&attached.new_source);
    assert!(
        mods.routes
            .iter()
            .any(|r| r.mod_name == "energy" && r.target_path == "lead.res")
    );
    assert!(
        mods.routes
            .iter()
            .any(|r| r.mod_name == "energy" && r.target_path == "lead.cutoff")
    );

    let trimmed = remove_modulation_route(&attached.new_source, "energy", "lead.res")
        .expect("remove single target from multiline macro");
    let mods_after = extract_modulators(&trimmed.new_source);
    assert!(
        !mods_after
            .routes
            .iter()
            .any(|r| r.mod_name == "energy" && r.target_path == "lead.res")
    );
    assert_eq!(
        mods_after
            .routes
            .iter()
            .filter(|r| r.mod_name == "energy")
            .count(),
        3
    );
}

#[test]
fn single_line_comment_inside_macro_does_not_confuse_target_lookup() {
    let script = r"bpm: 120
lead = PolySynth(cutoff: 1khz)
macro sweep = 0.5 {
    // lead.cutoff: 100hz..200hz (commented out example)
    lead.cutoff: 300hz..5khz // live range
}
";
    let mods = extract_modulators(script);
    let route = mods
        .routes
        .iter()
        .find(|r| r.mod_name == "sweep" && r.target_path == "lead.cutoff")
        .expect("sweep lead.cutoff route");
    assert_eq!(route.raw_route, "lead.cutoff: 300hz..5khz");
    assert!(!route.raw_route.contains("live range"));
    assert!(!route.raw_route.contains("commented out"));
}

#[test]
fn production_devices_macro_helpers_delegate_to_ast_without_dangling_braces() {
    let extracted = extract_user_macros_from_source(SINGLE_LINE_AND_MULTILINE_SCRIPT);
    assert_eq!(extracted.len(), 3);
    assert_eq!(extracted[1].name, "energy");
    assert_eq!(extracted[1].mappings.len(), 3);

    let updated = upsert_user_macro_in_source(
        SINGLE_LINE_AND_MULTILINE_SCRIPT,
        &UserMacroSpec {
            name: String::from("energy"),
            value: 0.85,
            mappings: extracted[1].mappings.clone(),
        },
    )
    .expect("upsert multi-line macro via production devices helper");
    assert!(updated.contains("macro energy = 0.85 {\n"));
    let renamed = rename_user_macro_in_source(&updated, "energy", "drive_macro")
        .expect("rename multi-line macro via production devices helper");
    assert!(renamed.contains("macro drive_macro = 0.85 {\n"));
    assert!(!renamed.contains("macro energy"));
    let removed = remove_user_macro_from_source(&renamed, "drive_macro")
        .expect("remove multi-line macro via production devices helper");
    assert!(!removed.contains("drive_macro"));
    assert_eq!(extract_user_macros_from_source(&removed).len(), 2);
    let comp = compile(&removed);
    assert!(
        comp.diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "removed multi-line macro must compile cleanly: {:?}",
        comp.diagnostics
    );
}

#[test]
fn surgical_ast_warp_markers_and_adjacent_clip_crossfade_roundtrip() {
    let base_script = r#"bpm: 120
vox = Audio()

song {
    vox 1 "samples/amen.wav" dur: 1bar warp: #beats name: "vox_a"
    vox 2 "samples/amen.wav" dur: 1bar warp: #beats name: "vox_b"
}
"#;
    let with_markers = upsert_clip_warp_markers_ast(
        base_script,
        "vox",
        "vox_a",
        Some(0.0),
        Some(4.0),
        &[
            WarpMarkerPointSpec {
                source_beat: 0.0,
                target_beat: 0.0,
            },
            WarpMarkerPointSpec {
                source_beat: 2.0,
                target_beat: 2.65,
            },
            WarpMarkerPointSpec {
                source_beat: 4.0,
                target_beat: 4.0,
            },
        ],
    )
    .expect("upsert warp markers on vox_a");
    assert!(
        with_markers.contains("warp_markers: \"0->0, 2->2.65, 4->4\""),
        "expected canonical warp_markers property:\n{with_markers}"
    );
    let extracted = extract_all_clip_warp_markers_ast(&with_markers);
    assert_eq!(extracted.len(), 1);
    assert_eq!(extracted[0].track_id, "vox");
    assert_eq!(extracted[0].clip_name.as_deref(), Some("vox_a"));
    assert!((extracted[0].markers[1].target_beat - 2.65).abs() < 1e-6);

    let lens = extract_document_lens(&with_markers);
    let with_xfade = set_adjacent_clip_crossfade_ast(
        &with_markers,
        &lens,
        &AdjacentClipCrossfadeSpec {
            track_id: "vox",
            outgoing_clip_id: "vox_a",
            outgoing_start_beat: Some(0.0),
            outgoing_fade_in_beats: 0.0,
            incoming_clip_id: "vox_b",
            incoming_start_beat: Some(4.0),
            incoming_fade_out_beats: 0.0,
            crossfade_beats: 1.0,
            curve_tag: Some("#equal_power"),
        },
    )
    .expect("apply crossfade across vox_a and vox_b");
    assert!(
        with_xfade.contains("warp_markers: \"0->0, 2->2.65, 4->4\""),
        "crossfade mutation must preserve warp_markers on vox_a:\n{with_xfade}"
    );
    assert!(
        with_xfade.contains("fade_out: 1beat")
            && with_xfade.contains("fade_in: 1beat")
            && with_xfade.contains("crossfade: #equal_power"),
        "expected fade_out/fade_in/crossfade on adjacent clips:\n{with_xfade}"
    );
    let comp = compile(&with_xfade);
    assert!(
        comp.diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "crossfade + warp_markers script must compile with 0 errors: {:?}",
        comp.diagnostics
    );
}

#[cfg(feature = "server")]
#[test]
fn native_ffi_multiline_macros_warp_markers_and_crossfade_roundtrip() {
    use std::ffi::{CStr, CString};

    use tonalang::ffi::{
        StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance, tona_studio_create,
        tona_studio_destroy, tona_studio_execute_command_json, tona_studio_free_string,
    };

    fn exec_ffi(handle: *mut TonaNativeStudioInstance, raw_json: &str) -> StudioBridgeResponse {
        let req_cstr = CString::new(raw_json).expect("CString::new");
        // SAFETY: `handle` is valid and `req_cstr` is NUL-terminated.
        let resp_ptr = unsafe { tona_studio_execute_command_json(handle, req_cstr.as_ptr()) };
        assert!(!resp_ptr.is_null(), "FFI returned null for {raw_json}");
        // SAFETY: `resp_ptr` is NUL-terminated and freed once below.
        let resp_str = unsafe { CStr::from_ptr(resp_ptr).to_string_lossy().into_owned() };
        // SAFETY: `resp_ptr` was allocated by `tona_studio_execute_command_json`.
        unsafe {
            tona_studio_free_string(resp_ptr);
        }
        serde_json::from_str::<StudioBridgeResponse>(&resp_str)
            .unwrap_or_else(|e| panic!("Failed parsing FFI response '{resp_str}': {e}"))
    }

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let storage_dir = std::env::temp_dir().join(format!("tona_m40_3_ffi_{unique}"));
    let dir_cstr = CString::new(storage_dir.to_string_lossy().into_owned()).expect("CString dir");
    // SAFETY: `dir_cstr` is a valid NUL-terminated path.
    let handle = unsafe { tona_studio_create(48_000.0, dir_cstr.as_ptr()) };
    assert!(!handle.is_null(), "tona_studio_create returned null");

    // 1. Multi-line macro upsert / rename / delete over real Native FFI
    let load_macro_req = serde_json::to_string(&StudioBridgeRequest::LoadScript {
        code: String::from(SINGLE_LINE_AND_MULTILINE_SCRIPT),
        quantized: false,
    })
    .expect("serialize LoadScript");
    assert!(matches!(
        exec_ffi(handle, &load_macro_req),
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let after_upsert = match exec_ffi(
        handle,
        r#"{"cmd":"upsert_user_macro","var_name":"energy","new_value":0.82,"event":{"name":"energy","value":0.82,"mappings":[{"target":"lead.cutoff","min":"250hz","max":"9khz"},{"target":"pad.gain","min":"-9db","max":"0db"}]}}"#,
    ) {
        StudioBridgeResponse::DocumentUpdated {
            code, diagnostics, ..
        } => {
            assert!(
                diagnostics.is_empty(),
                "0 diagnostics after multi-line upsert: {diagnostics:?}"
            );
            code
        }
        other => panic!("unexpected upsert_user_macro response: {other:?}"),
    };
    assert!(after_upsert.contains("macro energy = 0.82"));

    let after_remove = match exec_ffi(
        handle,
        r#"{"cmd":"remove_user_macro","var_name":"energy","event":{"name":"energy"}}"#,
    ) {
        StudioBridgeResponse::DocumentUpdated {
            code, diagnostics, ..
        } => {
            assert!(
                diagnostics.is_empty(),
                "0 diagnostics after multi-line remove: {diagnostics:?}"
            );
            code
        }
        other => panic!("unexpected remove_user_macro response: {other:?}"),
    };
    assert!(!after_remove.contains("macro energy"));

    // 2. Warp markers + crossfade over real Native FFI (with simulated sample_bank registration via silence clip)
    let audio_script = "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"audio/silence_clip.wav\" dur: 1bar warp: #beats name: \"vox_a\"\n    vox 2 \"audio/silence_clip.wav\" dur: 1bar warp: #beats name: \"vox_b\"\n}\n";
    let silence_bytes = tonalang::lens::workspace::encode_silent_clip_wav_bytes(48_000, 120.0, 4.0);
    let audio_dir = storage_dir.join("audio");
    std::fs::create_dir_all(&audio_dir).expect("create audio dir");
    std::fs::write(audio_dir.join("silence_clip.wav"), &silence_bytes).expect("write silence wav");

    let load_audio_req = serde_json::to_string(&StudioBridgeRequest::LoadScript {
        code: String::from(audio_script),
        quantized: false,
    })
    .expect("serialize audio LoadScript");
    assert!(matches!(
        exec_ffi(handle, &load_audio_req),
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let (after_move_code, wm_map) = match exec_ffi(
        handle,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"move_warp_marker","track_id":"vox","clip_id":"vox_a","clip_start_beat":0.0,"clip_duration_beats":4.0,"marker_id":"wm_2","beat":2.5,"warp_markers":[{"id":"wm_1","source_beat":0.0,"beat":0.0},{"id":"wm_2","source_beat":2.0,"beat":2.5},{"id":"wm_3","source_beat":4.0,"beat":4.0}]}}"#,
    ) {
        StudioBridgeResponse::DocumentUpdated {
            code,
            diagnostics,
            studio_state,
            ..
        } => {
            assert!(
                diagnostics.is_empty(),
                "0 diagnostics after move_warp_marker: {diagnostics:?}"
            );
            let st = studio_state.expect("studio_state present");
            (code, st.clip_warp_markers)
        }
        other => panic!("unexpected move_warp_marker response: {other:?}"),
    };
    assert!(
        after_move_code.contains("warp_markers: \"0->0, 2->2.5, 4->4\""),
        "move_warp_marker must persist warp_markers in .tona:\n{after_move_code}"
    );
    let key = clip_warp_marker_state_key("vox", 0.0);
    assert_eq!(wm_map.get(&key).map(Vec::len), Some(3));

    let after_xfade_code = match exec_ffi(
        handle,
        r##"{"cmd":"dispatch_studio_event","event":{"event_kind":"set_clip_crossfade","track_id":"vox","outgoing_clip_id":"vox_a","outgoing_start_beat":0.0,"incoming_clip_id":"vox_b","incoming_start_beat":4.0,"crossfade_beats":0.75,"curve":"#equal_power"}}"##,
    ) {
        StudioBridgeResponse::DocumentUpdated {
            code, diagnostics, ..
        } => {
            assert!(
                diagnostics.is_empty(),
                "0 diagnostics after set_clip_crossfade: {diagnostics:?}"
            );
            code
        }
        other => panic!("unexpected set_clip_crossfade response: {other:?}"),
    };
    assert!(after_xfade_code.contains("fade_out: 0.75beats"));
    assert!(after_xfade_code.contains("fade_in: 0.75beats"));
    assert!(after_xfade_code.contains("crossfade: #equal_power"));
    assert!(after_xfade_code.contains("warp_markers: \"0->0, 2->2.5, 4->4\""));

    // SAFETY: `handle` is destroyed once at test teardown.
    unsafe {
        tona_studio_destroy(handle);
    }
    std::fs::remove_dir_all(&storage_dir).expect("cleanup temp dir");
}
