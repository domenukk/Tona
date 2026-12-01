//! M39.6 Timeline & Track Ergonomics Rust integration tests:
//! instrument swapper, full-fidelity duplicate track, track reorder, folder buses,
//! non-destructive freeze/unfreeze roundtrip, mid-song meter changes, persisted
//! empty-lane clip creation, and track-targeted Consolidate.

use tonalang::{
    compile,
    lens::{
        arrangement_and_fx::chain_mutations::{
            duplicate_track_in_source, freeze_track_in_source,
            group_tracks_into_folder_bus_in_source, is_track_frozen_in_source,
            reorder_track_in_source, swap_track_instrument_in_source, unfreeze_track_in_source,
        },
        extract_document_lens,
        workspace::{
            consolidate_track_clips_in_source, create_empty_lane_clip_in_source,
            delete_song_meter_change_in_source, extract_song_meter_changes,
            upsert_song_meter_change_in_source,
        },
    },
    types::constants::SEVERITY_ERROR,
};

fn assert_compiles_cleanly(source: &str, label: &str) {
    let res = compile(source);
    let errors: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| format!("{}:{}: {}", d.line, d.column, d.message))
        .collect();
    assert!(
        errors.is_empty(),
        "{label} must compile with 0 errors, got {errors:?}\n--- SOURCE ---\n{source}"
    );
    assert!(
        res.graph.is_some(),
        "{label} must produce a compiled audio graph\n--- SOURCE ---\n{source}"
    );
}

const SAMPLE_MULTI_TRACK_SONG: &str = "\
bpm: 124
meter: 4/4

kick = Drum(#kick, punch: 0.85)
lead = PolySynth(waveform: #saw, cutoff: 1400hz)
    .eq(low: 2db, high: -1db)
    .compress(ratio: 4, thresh: -14db)
    .reverb(mix: 0.25)
pad = Sine(attack: 120ms, release: 400ms)
    .chorus(mix: 0.3)

mix {
    kick 0db
    lead -3db pan: 0.15
    pad -6db pan: -0.2
}

#intro 4bars {
    kick [x _ _ _ x _ _ _]
    lead [C4 _ E4 _ G4 _ B4 _]
    pad [C3 _ _ _ G3 _ _ _]
}

#drop 4bars {
    kick [x _ x _ x _ x _]
    lead [G4 _ F4 _ E4 _ D4 _]
}

song {
    #intro
    #drop
}
";

#[test]
fn test_swap_track_instrument_preserves_fx_chain_mix_and_song() {
    assert_compiles_cleanly(SAMPLE_MULTI_TRACK_SONG, "baseline");

    let swapped_fm =
        swap_track_instrument_in_source(SAMPLE_MULTI_TRACK_SONG, "lead", "Fm(algo: 3, index: 2.4)")
            .expect("swap lead to Fm");
    assert!(
        swapped_fm
            .new_source
            .contains("lead = Fm(algo: 3, index: 2.4)"),
        "generator must be replaced: {}",
        swapped_fm.new_source
    );
    assert!(
        swapped_fm.new_source.contains(".eq(low: 2db, high: -1db)"),
        "eq FX must be preserved"
    );
    assert!(
        swapped_fm
            .new_source
            .contains(".compress(ratio: 4, thresh: -14db)"),
        "compress FX must be preserved"
    );
    assert!(
        swapped_fm.new_source.contains(".reverb(mix: 0.25)"),
        "reverb FX must be preserved"
    );
    assert!(
        swapped_fm.new_source.contains("lead -3db pan: 0.15"),
        "mix row must be preserved"
    );
    assert!(
        swapped_fm.new_source.contains("#intro") && swapped_fm.new_source.contains("#drop"),
        "song rows must be preserved"
    );
    assert_compiles_cleanly(&swapped_fm.new_source, "swapped to Fm");

    let swapped_preset =
        swap_track_instrument_in_source(&swapped_fm.new_source, "lead", "std.WarmPad()")
            .expect("swap lead to std preset");
    assert!(
        swapped_preset.new_source.contains("lead = WarmPad()"),
        "std.WarmPad() should normalize to WarmPad(): {}",
        swapped_preset.new_source
    );
    assert!(
        swapped_preset
            .new_source
            .contains(".eq(low: 2db, high: -1db)"),
        "FX chain must remain intact across sequential swaps"
    );
    assert_compiles_cleanly(&swapped_preset.new_source, "swapped to WarmPad");

    let swapped_modal =
        swap_track_instrument_in_source(&swapped_preset.new_source, "lead", "ModalSynth")
            .expect("swap lead from preset to ModalSynth");
    assert!(
        swapped_modal.new_source.contains("lead = ModalSynth()"),
        "swapping away from a preset must work: {}",
        swapped_modal.new_source
    );
    assert_compiles_cleanly(&swapped_modal.new_source, "swapped to ModalSynth");
}

#[test]
fn test_duplicate_track_full_fidelity_clones_fx_mix_sections_and_song_rows() {
    let with_song_row = "\
bpm: 120
kick = Drum(#kick)
lead = Saw(cutoff: 1200hz, res: 0.35)
    .eq(low: 3db)
    .reverb(mix: 0.2)

mix {
    kick 0db
    lead -4db pan: 0.25
}

#main 4bars {
    kick [x _ _ _ x _ _ _]
    lead [C4 _ E4 _ G4 _ B4 _]
}

song {
    #main
    lead 5 #main dur: 4bars name: \"lead_hook\"
}
";
    assert_compiles_cleanly(with_song_row, "duplicate baseline");

    let dup = duplicate_track_in_source(with_song_row, "lead").expect("duplicate lead");
    assert!(
        dup.new_source
            .contains("lead_2 = Saw(cutoff: 1200hz, res: 0.35)"),
        "duplicate must clone full generator & args: {}",
        dup.new_source
    );
    assert!(
        dup.new_source.matches(".eq(low: 3db)").count() == 2,
        "duplicate must clone .eq FX: {}",
        dup.new_source
    );
    assert!(
        dup.new_source.matches(".reverb(mix: 0.2)").count() == 2,
        "duplicate must clone .reverb FX: {}",
        dup.new_source
    );
    assert!(
        dup.new_source.contains("lead_2 -4db pan: 0.25"),
        "duplicate must clone mix row: {}",
        dup.new_source
    );
    assert!(
        dup.new_source.contains("lead_2 [C4 _ E4 _ G4 _ B4 _]"),
        "duplicate must clone section pattern row: {}",
        dup.new_source
    );
    assert!(
        dup.new_source.contains("lead_2 5 #main dur: 4bars"),
        "duplicate must clone song clip row: {}",
        dup.new_source
    );
    assert_compiles_cleanly(&dup.new_source, "duplicated track full fidelity");
}

#[test]
fn test_reorder_track_updates_declarations_and_mix_order() {
    let reordered =
        reorder_track_in_source(SAMPLE_MULTI_TRACK_SONG, "pad", 0).expect("reorder pad to 0");
    let pad_pos = reordered.new_source.find("pad = Sine").expect("pad decl");
    let kick_pos = reordered.new_source.find("kick = Drum").expect("kick decl");
    let lead_pos = reordered
        .new_source
        .find("lead = PolySynth")
        .expect("lead decl");
    assert!(
        pad_pos < kick_pos && kick_pos < lead_pos,
        "declaration order must be pad, kick, lead: {}",
        reordered.new_source
    );

    let mix_start = reordered.new_source.find("mix {").expect("mix block");
    let mix_slice = &reordered.new_source[mix_start..];
    let mix_pad = mix_slice.find("pad -6db").expect("pad mix");
    let mix_kick = mix_slice.find("kick 0db").expect("kick mix");
    let mix_lead = mix_slice.find("lead -3db").expect("lead mix");
    assert!(
        mix_pad < mix_kick && mix_kick < mix_lead,
        "mix row order must mirror pad, kick, lead:\n{mix_slice}"
    );
    assert_compiles_cleanly(&reordered.new_source, "reordered track");
}

#[test]
fn test_group_tracks_into_folder_bus_creates_canonical_bus() {
    let grouped = group_tracks_into_folder_bus_in_source(
        SAMPLE_MULTI_TRACK_SONG,
        "synth_bus",
        &["lead", "pad"],
    )
    .expect("group folder bus");
    assert!(
        grouped.new_source.contains("synth_bus = Bus(lead, pad)"),
        "folder bus must declare canonical Bus(lead, pad): {}",
        grouped.new_source
    );
    assert_compiles_cleanly(&grouped.new_source, "folder bus group");
}

#[test]
fn test_non_destructive_freeze_and_unfreeze_roundtrip() {
    assert!(!is_track_frozen_in_source(SAMPLE_MULTI_TRACK_SONG, "lead"));

    let frozen =
        freeze_track_in_source(SAMPLE_MULTI_TRACK_SONG, "lead", None).expect("freeze lead track");
    assert!(
        is_track_frozen_in_source(&frozen.new_source, "lead"),
        "track must report frozen state"
    );
    assert!(
        frozen.new_source.contains("lead = Audio()"),
        "frozen track must swap to Audio(): {}",
        frozen.new_source
    );
    assert!(
        frozen.new_source.contains("\"audio/freeze/lead.wav\""),
        "frozen track must reference audio/freeze/lead.wav in song {{ }}: {}",
        frozen.new_source
    );
    assert_compiles_cleanly(&frozen.new_source, "frozen track");

    let unfrozen =
        unfreeze_track_in_source(&frozen.new_source, "lead").expect("unfreeze lead track");
    assert!(!is_track_frozen_in_source(&unfrozen.new_source, "lead"));
    assert_eq!(
        unfrozen.new_source, SAMPLE_MULTI_TRACK_SONG,
        "unfreeze must restore the exact original source losslessly"
    );
    assert_compiles_cleanly(&unfrozen.new_source, "unfrozen roundtrip");
}

#[test]
fn test_mid_song_meter_changes_upsert_extract_and_delete() {
    let lens0 = extract_document_lens(SAMPLE_MULTI_TRACK_SONG);
    let with_3_4 = upsert_song_meter_change_in_source(SAMPLE_MULTI_TRACK_SONG, 5, 3, 4, &lens0)
        .expect("upsert 3/4 at bar 5");
    assert!(
        with_3_4.contains("meter  5: 3/4"),
        "must write canonical meter lane: {with_3_4}"
    );
    assert_compiles_cleanly(&with_3_4, "meter 3/4 at bar 5");

    let lens1 = extract_document_lens(&with_3_4);
    let with_7_8 =
        upsert_song_meter_change_in_source(&with_3_4, 9, 7, 8, &lens1).expect("upsert 7/8 bar 9");
    assert_eq!(
        extract_song_meter_changes(&with_7_8),
        vec![(5, 3, 4), (9, 7, 8)]
    );
    assert_compiles_cleanly(&with_7_8, "meter 3/4 and 7/8");

    let lens2 = extract_document_lens(&with_7_8);
    let after_del =
        delete_song_meter_change_in_source(&with_7_8, 5, &lens2).expect("delete bar 5 meter");
    assert_eq!(extract_song_meter_changes(&after_del), vec![(9, 7, 8)]);
    assert_compiles_cleanly(&after_del, "after deleting bar 5 meter");

    let lens3 = extract_document_lens(&after_del);
    let empty_meter =
        delete_song_meter_change_in_source(&after_del, 9, &lens3).expect("delete bar 9 meter");
    assert_eq!(extract_song_meter_changes(&empty_meter), Vec::new());
    assert!(!empty_meter.contains("meter 9:"));
    assert_compiles_cleanly(&empty_meter, "after deleting all meter changes");
}

#[test]
fn test_persisted_empty_lane_clip_creation_and_track_targeted_consolidate() {
    let bare_track_src = "\
bpm: 120
kick = Drum(#kick)
lead = Saw(cutoff: 1000hz)
";
    let lens0 = extract_document_lens(bare_track_src);
    let (created_src, clip_name) =
        create_empty_lane_clip_in_source(bare_track_src, "lead", 4.0, 4.0, &lens0)
            .expect("create empty-lane clip on track without existing section");
    assert!(
        created_src.contains("#lead_clip") && created_src.contains(&clip_name),
        "must create starter section and song row: {created_src}"
    );
    assert_compiles_cleanly(&created_src, "persisted empty-lane clip");
    let compiled = compile(&created_src);
    assert!(
        compiled
            .graph
            .as_ref()
            .expect("compiled graph")
            .events
            .iter()
            .any(|ev| ev.target_id == "lead"),
        "persisted empty-lane clip must schedule real audio events for lead"
    );

    let two_clips_on_track2 = "\
bpm: 120
kick = Drum(#kick)
lead = Saw(cutoff: 1000hz)

#main 2bars {
    kick [x _ _ _]
    lead [C4 _ E4 _]
}

song {
    kick 1 #main dur: 4bars name: \"kick_base\"
    lead 1 #main dur: 2bars name: \"lead_a\"
    lead 3 #main dur: 2bars name: \"lead_b\"
}
";
    assert_compiles_cleanly(two_clips_on_track2, "pre-consolidate baseline");
    let lens_c = extract_document_lens(two_clips_on_track2);
    let consolidated = consolidate_track_clips_in_source(
        two_clips_on_track2,
        "lead",
        &[String::from("lead_a"), String::from("lead_b")],
        Some(0.0),
        Some(16.0),
        &lens_c,
    )
    .expect("consolidate lead clips");
    assert!(
        consolidated.contains("kick  1  #main  dur: 4bars  name: \"kick_base\""),
        "consolidating track 2 (lead) must NEVER touch track 1 (kick): {consolidated}"
    );
    assert!(
        consolidated.contains("lead  1  #main  dur: 4bars"),
        "consolidated lead clip must span 4bars: {consolidated}"
    );
    assert!(
        !consolidated.contains("lead_b"),
        "merged second clip must be removed: {consolidated}"
    );
    assert_compiles_cleanly(&consolidated, "track-targeted consolidate");
}

#[cfg(feature = "server")]
fn exec_ffi_raw(
    handle: *mut tonalang::ffi::TonaNativeStudioInstance,
    raw_json: &str,
) -> tonalang::ffi::StudioBridgeResponse {
    use std::ffi::{CStr, CString};

    use tonalang::ffi::{
        StudioBridgeResponse, tona_studio_execute_command_json, tona_studio_free_string,
    };

    let req_cstr = CString::new(raw_json).expect("CString::new");
    // SAFETY: `handle` is valid and `req_cstr` is NUL-terminated.
    let resp_ptr = unsafe { tona_studio_execute_command_json(handle, req_cstr.as_ptr()) };
    assert!(!resp_ptr.is_null(), "FFI returned null for {raw_json}");
    // SAFETY: `resp_ptr` is a NUL-terminated string allocated by `tona_studio_execute_command_json`.
    let resp_str = unsafe { CStr::from_ptr(resp_ptr).to_string_lossy().into_owned() };
    // SAFETY: `resp_ptr` is freed once here.
    unsafe {
        tona_studio_free_string(resp_ptr);
    }
    serde_json::from_str::<StudioBridgeResponse>(&resp_str)
        .unwrap_or_else(|e| panic!("Parse StudioBridgeResponse failed for '{resp_str}': {e}"))
}

#[cfg(feature = "server")]
fn expect_doc_code(resp: tonalang::ffi::StudioBridgeResponse, label: &str) -> String {
    match resp {
        tonalang::ffi::StudioBridgeResponse::DocumentUpdated { code, .. } => code,
        other => panic!("{label}: expected DocumentUpdated, got {other:?}"),
    }
}

#[cfg(feature = "server")]
#[test]
fn test_native_ffi_all_m39_5_and_m39_6_commands_roundtrip() {
    use std::ffi::CString;

    use tonalang::ffi::{
        StudioBridgeRequest, StudioBridgeResponse, tona_studio_create, tona_studio_destroy,
    };

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let storage_dir = std::env::temp_dir().join(format!("tona_m39_5_6_ffi_{unique}"));
    let dir_cstr = CString::new(storage_dir.to_string_lossy().into_owned()).expect("CString dir");

    // SAFETY: `dir_cstr` is valid NUL-terminated.
    let handle = unsafe { tona_studio_create(44_100.0, dir_cstr.as_ptr()) };
    assert!(!handle.is_null(), "tona_studio_create returned null");

    let load_req = serde_json::to_string(&StudioBridgeRequest::LoadScript {
        code: String::from(SAMPLE_MULTI_TRACK_SONG),
        quantized: false,
    })
    .expect("serialize LoadScript");
    let loaded = expect_doc_code(exec_ffi_raw(handle, &load_req), "load_script");
    assert!(loaded.contains("lead ="), "load_script");

    // --- ALL 10 M39.5 COMMANDS ---
    let c1 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"route_track_to_bus","track_id":"lead","new_name":"synth_bus"}"#,
        ),
        "route_track_to_bus",
    );
    assert!(c1.contains("synth_bus"), "route_track_to_bus: {c1}");

    let c2 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"set_track_stereo_width","track_id":"lead","new_value":1.4}"#,
        ),
        "set_track_stereo_width",
    );
    assert!(
        c2.contains(".width(width: 1.4)") || c2.contains("StereoImager"),
        "set_track_stereo_width: {c2}"
    );

    let c3 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"set_track_phase_invert","track_id":"lead","event":{"inverted":true}}"#,
        ),
        "set_track_phase_invert",
    );
    assert!(c3.contains("invert_phase"), "set_track_phase_invert: {c3}");

    let c4 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"set_track_send_pre_fader","track_id":"lead","target_id":"send_1","event":{"send_bus":"send_1","pre_fader":true}}"#,
        ),
        "set_track_send_pre_fader",
    );
    assert!(
        c4.contains("send_pre_fader") || c4.contains("pre_fader"),
        "set_track_send_pre_fader: {c4}"
    );

    match exec_ffi_raw(
        handle,
        r#"{"cmd":"save_user_device_preset","preset":"Warm Lead","module_type":"LowPass","args_code":"cutoff: 1200hz"}"#,
    ) {
        StudioBridgeResponse::UserDevicePresets { presets, saved } => {
            assert!(saved);
            assert!(presets.iter().any(|p| p.name == "Warm Lead"));
        }
        other => panic!("save_user_device_preset: got {other:?}"),
    }

    match exec_ffi_raw(handle, r#"{"cmd":"list_user_device_presets"}"#) {
        StudioBridgeResponse::UserDevicePresets { presets, .. } => {
            assert!(presets.iter().any(|p| p.name == "Warm Lead"));
        }
        other => panic!("list_user_device_presets: got {other:?}"),
    }

    match exec_ffi_raw(
        handle,
        r#"{"cmd":"delete_user_device_preset","preset":"Warm Lead","module_type":"LowPass"}"#,
    ) {
        StudioBridgeResponse::UserDevicePresets { presets, saved } => {
            assert!(saved);
            assert!(presets.iter().all(|p| p.name != "Warm Lead"));
        }
        other => panic!("delete_user_device_preset: got {other:?}"),
    }

    let c8 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"upsert_user_macro","var_name":"energy","new_value":0.6,"event":{"name":"energy","value":0.6,"mappings":[{"target":"lead.cutoff","min":"200hz","max":"8000hz"}]}}"#,
        ),
        "upsert_user_macro",
    );
    assert!(c8.contains("macro energy"), "upsert_user_macro: {c8}");

    let c9 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"rename_user_macro","var_name":"energy","new_name":"spark","event":{"old_name":"energy","new_name":"spark"}}"#,
        ),
        "rename_user_macro",
    );
    assert!(
        c9.contains("macro spark") && !c9.contains("macro energy"),
        "rename_user_macro: {c9}"
    );

    let c10 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"remove_user_macro","var_name":"spark","event":{"name":"spark"}}"#,
        ),
        "remove_user_macro",
    );
    assert!(!c10.contains("macro spark"), "remove_user_macro: {c10}");

    // --- ALL 9 M39.6 COMMANDS ---
    let reloaded = expect_doc_code(exec_ffi_raw(handle, &load_req), "reload clean song");
    assert!(reloaded.contains("lead ="), "reload clean song");

    let e1 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"create_empty_lane_clip","track_id":"lead","start_beat":16.0,"duration_beats":4.0}}"#,
        ),
        "create_empty_lane_clip",
    );
    assert!(
        e1.contains("lead_bar5") && e1.contains("dur: 4beats"),
        "create_empty_lane_clip: {e1}"
    );

    let e2 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"swap_track_instrument","track_id":"lead","instrument_expr":"FmSynth(ratio: 2.0)"}}"#,
        ),
        "swap_track_instrument",
    );
    assert!(
        e2.contains("FmSynth(ratio: 2)") && e2.contains(".reverb("),
        "swap_track_instrument must preserve FX chain: {e2}"
    );

    let e3 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"duplicate_track","track_id":"lead"}}"#,
        ),
        "duplicate_track",
    );
    assert!(
        e3.contains("lead_2 =") && e3.contains("lead_2 ["),
        "duplicate_track full fidelity: {e3}"
    );

    let e4 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"reorder_track","track_id":"pad","new_index":0}}"#,
        ),
        "reorder_track",
    );
    let pad_pos = e4.find("pad =").expect("pad decl");
    let kick_pos = e4.find("kick =").expect("kick decl");
    assert!(
        pad_pos < kick_pos,
        "reorder_track must move pad first: {e4}"
    );

    let e5 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"group_tracks_into_folder_bus","bus_name":"rhythm_bus","child_tracks":["kick","pad"]}}"#,
        ),
        "group_tracks_into_folder_bus",
    );
    assert!(
        e5.contains("rhythm_bus = Bus(") && e5.contains("kick") && e5.contains("pad"),
        "group_tracks_into_folder_bus: {e5}"
    );

    let e6 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"freeze_track","track_id":"lead","freeze_wav_path":"audio/freeze/lead.wav"}}"#,
        ),
        "freeze_track",
    );
    assert!(
        e6.contains("// @freeze_decl lead:") && e6.contains("Audio()"),
        "freeze_track: {e6}"
    );

    let e7 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"unfreeze_track","track_id":"lead"}}"#,
        ),
        "unfreeze_track",
    );
    assert!(
        !e7.contains("// @freeze_decl lead:") && e7.contains("FmSynth(ratio: 2)"),
        "unfreeze_track must losslessly restore FmSynth: {e7}"
    );

    let e8 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"upsert_meter_change","bar":5,"numerator":3,"denominator":4,"time_signature":"3/4"}}"#,
        ),
        "upsert_meter_change",
    );
    assert_eq!(
        extract_song_meter_changes(&e8),
        vec![(5, 3, 4)],
        "upsert_meter_change: {e8}"
    );

    let e9 = expect_doc_code(
        exec_ffi_raw(
            handle,
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"delete_meter_change","bar":5}}"#,
        ),
        "delete_meter_change",
    );
    assert!(
        extract_song_meter_changes(&e9).is_empty(),
        "delete_meter_change: {e9}"
    );

    // SAFETY: `handle` was created by `tona_studio_create` and is destroyed once here.
    unsafe {
        tona_studio_destroy(handle);
    }
    if let Err(err) = std::fs::remove_dir_all(&storage_dir)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        panic!("cleanup temp dir failed: {err}");
    }
}
