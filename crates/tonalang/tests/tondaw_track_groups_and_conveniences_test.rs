//! Gate R integration tests for Tondaw <-> Tonalang 1:1 track grouping, ungrouping,
//! member removal, batch unmute-all, scoped-kit `TrackGroupLens`, and `< #base` section variations.

use tonalang::lens::{
    create_section_variation_in_source, delete_tracks_in_source, extract_document_lens,
    group_tracks_into_folder_bus_ast, mix::route_track_to_bus_in_source,
    remove_track_from_folder_bus_in_source, set_tracks_color_in_source,
    ungroup_folder_bus_in_source, unmute_all_tracks_in_source,
};

fn assert_canonical_and_error_free(code: &str, context: &str) {
    let formatted = tonalang::format_script(code);
    assert_eq!(
        formatted, code,
        "{context}: output must be tona_fmt-canonical:\n{code}"
    );
    let lens = extract_document_lens(code);
    let errors: Vec<_> = lens
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "{context}: output must compile with 0 errors, got {errors:?}\n{code}"
    );
}

#[test]
fn track_group_lens_extracts_single_line_multiline_buses_and_scoped_kits() {
    let src = r#"bpm: 124
kick = Drum(#kick)
snare = Drum(#snare)
lead = PolySynth(waveform: #saw)
pad = PolySynth(waveform: #triangle)

drums_bus = Bus(kick, snare).compress(ratio: 3.0)
synths_bus = Bus(
    lead,
    pad,
).reverb(mix: 0.2)

perc = kit {
    hat_c #hat_closed (decay: 40ms)
    clap (decay: 150ms)
}

#main 4bars {
    kick [X _ _ _]
    snare [_ X _ X]
    lead [C4 E4 G4 B4]
    pad [C3:1bar]
    perc.hat_c [x x x x]
    perc.clap [_ X _ X]
}
"#;
    let lens = extract_document_lens(src);
    assert_eq!(
        lens.track_groups.len(),
        3,
        "expected 2 folder buses + 1 scoped kit"
    );

    let drums = lens
        .track_groups
        .iter()
        .find(|g| g.bus_id == "drums_bus")
        .expect("drums_bus group");
    assert_eq!(drums.members, vec!["kick", "snare"]);
    assert!(!drums.is_scoped_kit);

    let synths = lens
        .track_groups
        .iter()
        .find(|g| g.bus_id == "synths_bus")
        .expect("multiline synths_bus group");
    assert_eq!(synths.members, vec!["lead", "pad"]);
    assert!(!synths.is_scoped_kit);

    let perc = lens
        .track_groups
        .iter()
        .find(|g| g.bus_id == "perc")
        .expect("scoped kit perc group");
    assert!(perc.is_scoped_kit);
    assert_eq!(perc.members, vec!["perc__hat_c", "perc__clap"]);
}

#[test]
fn group_tracks_into_folder_bus_colocates_mix_rows_and_dissolves_emptied_bus() {
    let seed = tonalang::format_script(
        r#"bpm: 126
kick = Drum(#kick)
bass = PolySynth(waveform: #saw)
snare = Drum(#snare)

#groove 4bars {
    kick [X _ X _]
    bass [C2 _ G2 _]
    snare [_ X _ X]
}

mix {
    kick -2db
    bass -4db
    snare -3db
}
"#,
    );

    let grouped = group_tracks_into_folder_bus_ast(&seed, "drums_bus", &["kick", "snare"])
        .expect("group kick + snare into drums_bus");
    assert_canonical_and_error_free(&grouped.new_source, "group kick + snare");

    let lens = extract_document_lens(&grouped.new_source);
    let grp = lens
        .track_groups
        .iter()
        .find(|g| g.bus_id == "drums_bus")
        .expect("drums_bus in lens");
    assert_eq!(grp.members, vec!["kick", "snare"]);

    // Verify mix { } rows co-locate drums_bus, kick, snare contiguously ahead of bass.
    let mix_targets: Vec<&str> = lens.mix_rows.iter().map(|r| r.target.as_str()).collect();
    let bus_pos = mix_targets
        .iter()
        .position(|t| *t == "drums_bus")
        .expect("drums_bus mix row");
    assert_eq!(
        &mix_targets[bus_pos..bus_pos + 3],
        &["drums_bus", "kick", "snare"]
    );

    // Regrouping both members into rhythm_bus must dissolve the emptied drums_bus automatically.
    let regrouped =
        group_tracks_into_folder_bus_ast(&grouped.new_source, "rhythm_bus", &["kick", "snare"])
            .expect("regroup kick + snare into rhythm_bus");
    assert_canonical_and_error_free(&regrouped.new_source, "regroup into rhythm_bus");
    let lens2 = extract_document_lens(&regrouped.new_source);
    assert!(
        lens2.track_groups.iter().all(|g| g.bus_id != "drums_bus"),
        "emptied drums_bus must dissolve when all members move to rhythm_bus"
    );
    assert_eq!(lens2.track_groups[0].bus_id, "rhythm_bus");
    assert_eq!(lens2.track_groups[0].members, vec!["kick", "snare"]);
}

#[test]
fn ungroup_and_remove_track_from_folder_bus_preserve_children_and_reject_scoped_kits() {
    let seed = tonalang::format_script(
        r#"bpm: 122
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)
drums_bus = Bus(
    kick,
    snare,
    hat,
).compress(ratio: 2.5)

dry = kit {
    clap (decay: 140ms)
}

#beat 4bars {
    kick [X _ _ _]
    snare [_ X _ X]
    hat [x x x x]
    dry.clap [_ _ X _]
}

mix {
    drums_bus -1db
    kick -2db
    snare -3db
    hat -6db
}
"#,
    );

    // Scoped kits must reject folder ungrouping cleanly.
    assert!(
        ungroup_folder_bus_in_source(&seed, "dry").is_err(),
        "scoped kit must not be dissolved as a folder bus"
    );

    // Remove hat from drums_bus -> drums_bus keeps kick, snare.
    let after_remove =
        remove_track_from_folder_bus_in_source(&seed, "hat").expect("remove hat from drums_bus");
    assert_canonical_and_error_free(&after_remove.new_source, "remove hat");
    let lens1 = extract_document_lens(&after_remove.new_source);
    let drums1 = lens1
        .track_groups
        .iter()
        .find(|g| g.bus_id == "drums_bus")
        .expect("drums_bus still present");
    assert_eq!(drums1.members, vec!["kick", "snare"]);
    assert!(
        lens1.instruments.iter().any(|i| i.instrument_id == "hat"),
        "removed track hat must remain intact"
    );

    // Ungroup via a child track identifier ("kick") -> dissolves drums_bus while keeping kick & snare.
    let after_ungroup = ungroup_folder_bus_in_source(&after_remove.new_source, "kick")
        .expect("ungroup drums_bus via child id");
    assert_canonical_and_error_free(&after_ungroup.new_source, "ungroup drums_bus");
    let lens2 = extract_document_lens(&after_ungroup.new_source);
    assert!(
        lens2.track_groups.iter().all(|g| g.bus_id != "drums_bus"),
        "drums_bus declaration must be dissolved"
    );
    for expected_child in ["kick", "snare", "hat"] {
        assert!(
            lens2
                .instruments
                .iter()
                .any(|i| i.instrument_id == expected_child),
            "child track {expected_child} must survive ungrouping"
        );
    }
}

#[test]
fn unmute_all_tracks_and_create_section_variation_emit_canonical_tona() {
    let seed = tonalang::format_script(
        r#"bpm: 128
kick = Drum(#kick)
bass = PolySynth(waveform: #saw)
lead = PolySynth(waveform: #square)

#verse 8bars {
    kick [X _ X _]
    bass [C2 _ G2 _]
    lead [C4 E4 G4 B4]
}

#chorus 8bars {
    kick [X X X X]
    bass [F2 _ G2 _]
    lead [F4 A4 C5 E5]
}

song {
    #verse
    #chorus
}

mix {
    kick -2db mute
    bass -4db pan: -0.2
    lead -3db mute
}
"#,
    );

    let unmuted = unmute_all_tracks_in_source(&seed).expect("unmute all tracks");
    assert_canonical_and_error_free(&unmuted.new_source, "unmute_all_tracks");
    let lens = extract_document_lens(&unmuted.new_source);
    assert!(
        lens.mix_rows.iter().all(|r| !r.is_muted()),
        "all mix rows must be unmuted, got {:?}",
        lens.mix_rows
    );
    let bass_row = lens
        .mix_rows
        .iter()
        .find(|r| r.target == "bass")
        .expect("bass row");
    assert!((bass_row.gain_db.expect("bass gain_db") - (-4.0)).abs() < 1e-4);

    let varied = create_section_variation_in_source(&unmuted.new_source, Some(0), None)
        .expect("create variation of #verse");
    assert_canonical_and_error_free(&varied.new_source, "create_section_variation");
    assert!(
        varied.new_source.contains("#verse_b 8bars < #verse"),
        "expected inherited section syntax '#verse_b 8bars < #verse', got:\n{}",
        varied.new_source
    );
    let lens_var = extract_document_lens(&varied.new_source);
    let sec_names: Vec<&str> = lens_var.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sec_names, vec!["verse", "verse_b", "chorus"]);

    let out_of_range = create_section_variation_in_source(&varied.new_source, Some(99), None)
        .expect_err("out-of-range section_idx must fail loudly instead of mutating last section");
    assert!(
        out_of_range.contains("99"),
        "expected out-of-range error to mention index 99, got: {out_of_range}"
    );
}

#[cfg(feature = "server")]
#[test]
fn native_ffi_track_group_and_section_variation_guards_fail_loudly_on_invalid_targets() {
    use tonalang::ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance};

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "tona_ffi_track_groups_{}_{nanos}",
        std::process::id()
    ));
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("create instance");

    let script = tonalang::format_script(
        r#"bpm: 124
kick = Drum(#kick)
snare = Drum(#snare)
drums_bus = Bus(kick, snare)

#verse 4bars {
    kick [X _ X _]
    snare [_ X _ X]
}

#chorus 4bars {
    kick [X X X X]
    snare [_ X _ X]
}

song {
    #verse
    #chorus
}
"#,
    );
    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: script,
        quantized: false,
    });
    assert!(!matches!(load_resp, StudioBridgeResponse::Error { .. }));

    // 1. Unknown non-numeric track_id in RemoveTrackFromFolderBus must NOT silently resolve to 'master'.
    let bad_remove: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "remove_track_from_folder_bus",
            "track_id": "ghost_track"
        }
    }))
    .expect("parse bad_remove");
    match instance.execute_command(bad_remove) {
        StudioBridgeResponse::Error { message } => {
            assert!(
                message.contains("ghost_track"),
                "expected error naming ghost_track (not master), got: {message}"
            );
        }
        other => panic!("expected Error for unknown non-numeric track_id, got: {other:?}"),
    }

    // 2. Out-of-range section_idx in CreateSectionVariation must fail loudly.
    let bad_idx: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "create_section_variation",
            "section_idx": 99
        }
    }))
    .expect("parse bad_idx");
    assert!(matches!(
        instance.execute_command(bad_idx),
        StudioBridgeResponse::Error { .. }
    ));

    // 3. Unmatched section name in CreateSectionVariation must fail loudly instead of mutating #verse.
    let bad_name: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "create_section_variation",
            "name": "nonexistent_sec"
        }
    }))
    .expect("parse bad_name");
    match instance.execute_command(bad_name) {
        StudioBridgeResponse::Error { message } => {
            assert!(
                message.contains("nonexistent_sec"),
                "expected error naming nonexistent_sec, got: {message}"
            );
        }
        other => panic!("expected Error for unmatched section name, got: {other:?}"),
    }

    // 4. Valid section name '#chorus' creates '#chorus_b' without touching '#verse'.
    let good_name: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "create_section_variation",
            "name": "#chorus"
        }
    }))
    .expect("parse good_name");
    match instance.execute_command(good_name) {
        StudioBridgeResponse::DocumentUpdated { code, .. } => {
            assert!(code.contains("#chorus_b 4bars < #chorus"));
            assert!(!code.contains("#verse_b"));
        }
        other => panic!("expected DocumentUpdated for valid section name, got: {other:?}"),
    }

    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("cleanup failed for {}: {err}", dir.display()),
    }
}

#[test]
fn grouping_rejects_collisions_and_cycles_handles_multiline_buses_and_orders_after_members() {
    let seed = tonalang::format_script(
        r#"bpm: 124
kick = Drum(#kick)
lead = PolySynth(waveform: #saw)
space = Bus().reverb(mix: 0.35)
bus_a = Bus(
    kick,
    lead,
)
snare = Drum(#snare)

#main 2bars {
    kick [X _ X _]
    lead [C4 E4 G4 B4]
    snare [_ X _ X]
}
"#,
    );

    // 1. Non-Bus instrument collision ("lead") and 0-arg FX return Bus() collision ("space") must fail loudly.
    assert!(
        group_tracks_into_folder_bus_ast(&seed, "lead", &["kick"]).is_err(),
        "grouping into existing synth track identifier must fail"
    );
    assert!(
        group_tracks_into_folder_bus_ast(&seed, "space", &["kick"]).is_err(),
        "grouping into 0-arg return Bus() must fail"
    );
    assert!(
        route_track_to_bus_in_source(&seed, "kick", Some("space")).is_err(),
        "routing track into 0-arg return Bus() via route_track_to_bus_in_source must fail"
    );

    // 2. Adding later-declared `snare` into existing `bus_a` must relocate `bus_a` after `snare` so 0 forward-ref errors occur.
    let added_late =
        group_tracks_into_folder_bus_ast(&seed, "bus_a", &["snare"]).expect("add snare to bus_a");
    assert_canonical_and_error_free(&added_late.new_source, "relocate bus_a after snare");
    let snare_pos = added_late
        .new_source
        .find("snare = Drum(#snare)")
        .expect("snare decl");
    let bus_a_pos = added_late
        .new_source
        .find("bus_a = Bus(")
        .expect("bus_a decl");
    assert!(
        snare_pos < bus_a_pos,
        "bus_a must appear after snare declaration:\n{}",
        added_late.new_source
    );

    // 3. Cyclic folder nesting (`bus_b = Bus(bus_a)` then grouping `bus_b` into `bus_a`) must be rejected.
    let nested = group_tracks_into_folder_bus_ast(&added_late.new_source, "bus_b", &["bus_a"])
        .expect("nest bus_a inside bus_b");
    assert_canonical_and_error_free(&nested.new_source, "nest bus_a inside bus_b");
    assert!(
        group_tracks_into_folder_bus_ast(&nested.new_source, "bus_a", &["bus_b"]).is_err(),
        "cyclic folder nesting bus_a <-> bus_b must be rejected"
    );

    // 4. Multiline Bus(...) rerouting via route_track_to_bus_in_source removes from multiline Bus and dissolves 1-member bus cleanly.
    let rerouted_1 = route_track_to_bus_in_source(&seed, "kick", None)
        .expect("remove kick from multiline bus_a");
    let rerouted_2 = route_track_to_bus_in_source(&rerouted_1, "lead", None)
        .expect("remove final member lead from bus_a");
    assert!(
        !rerouted_2.contains("bus_a"),
        "emptied folder bus_a must dissolve instead of turning into 0-arg Bus():\n{rerouted_2}"
    );
}

#[test]
fn explicit_bar_song_schedule_variation_and_batch_color_and_delete_compile_cleanly() {
    let seed = tonalang::format_script(
        r#"bpm: 126
kick = Drum(#kick)
snare = Drum(#snare)
bass = PolySynth(waveform: #saw)
drums = Bus(kick, snare)

#verse 8bars {
    kick [X _ X _]
    snare [_ X _ X]
    bass [C2 _ G2 _]
}

#chorus 8bars {
    kick [X X X X]
    snare [_ X _ X]
    bass [F2 _ G2 _]
}

song {
    1 #verse
    9 #chorus
}
"#,
    );

    // 1. Variation of `1 #verse` followed by `9 #chorus` must NOT overlap bar 9 (`SectionOverlap`).
    let varied = create_section_variation_in_source(&seed, Some(0), None)
        .expect("variation on explicit-bar song block");
    assert_canonical_and_error_free(&varied.new_source, "explicit-bar song variation");
    assert!(varied.new_source.contains("#verse_b 8bars < #verse"));

    // 2. Batch set_tracks_color materializes mix {} and colors kick + snare atomically.
    let colored = set_tracks_color_in_source(&varied.new_source, &["kick", "snare"], "#FF4081")
        .expect("batch color kick + snare");
    assert_canonical_and_error_free(&colored.new_source, "set_tracks_color");
    let lens_c = extract_document_lens(&colored.new_source);
    for target in ["kick", "snare"] {
        let row = lens_c
            .mix_rows
            .iter()
            .find(|r| r.target == target)
            .expect("colored mix row");
        assert_eq!(row.color(), Some("FF4081"));
    }

    // 3. Batch delete_tracks on [kick, snare] deletes both tracks AND dissolves emptied folder `drums = Bus(kick, snare)`.
    let deleted = delete_tracks_in_source(&colored.new_source, &["kick", "snare"])
        .expect("batch delete kick + snare");
    assert_canonical_and_error_free(&deleted.new_source, "delete_tracks");
    let lens_d = extract_document_lens(&deleted.new_source);
    assert!(
        lens_d.track_groups.is_empty(),
        "emptied drums bus must dissolve"
    );
    let remaining_ids: Vec<&str> = lens_d
        .instruments
        .iter()
        .map(|i| i.instrument_id.as_str())
        .collect();
    assert_eq!(remaining_ids, vec!["bass"]);
}

#[cfg(feature = "server")]
#[test]
fn native_ffi_set_node_parameter_soloed_routes_folder_bus_and_children_hierarchically() {
    use tonalang::ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance};

    let dir = tempfile::tempdir().expect("ffi solo tempdir");
    let instance =
        TonaNativeStudioInstance::new(48_000.0, dir.path().to_path_buf()).expect("ffi instance");

    let script = tonalang::format_script(
        r#"bpm: 120
sub_a = PolySynth(waveform: #sine, attack: 0.002, sustain: 1.0, release: 0.02)
lead_b = PolySynth(waveform: #sine, attack: 0.002, sustain: 1.0, release: 0.02)
drums_folder = Bus(sub_a)

#loop_sec 4bars {
    sub_a [C3:16]
    lead_b [C5:16]
}

song {
    #loop_sec
}
"#,
    );
    let loaded = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: script,
        quantized: false,
    });
    assert!(!matches!(loaded, StudioBridgeResponse::Error { .. }));

    let step_peak = |inst: &TonaNativeStudioInstance, target: &str| -> f32 {
        // Drain the 5 ms `AmplifierNode::gain_smoother` anti-click transition before measuring steady-state peak.
        for _ in 0..6 {
            let drain = inst
                .execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 });
            assert!(
                matches!(drain, StudioBridgeResponse::Telemetry { .. }),
                "expected Telemetry response during smoother settle, got {drain:?}"
            );
        }
        let mut max_peak = 0.0_f32;
        for _ in 0..8 {
            match inst
                .execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 })
            {
                StudioBridgeResponse::Telemetry { telemetry } => {
                    if let Some(&[l, r]) = telemetry.track_peaks.get(target) {
                        max_peak = max_peak.max(l.max(r));
                    }
                }
                other => panic!("expected Telemetry response, got {other:?}"),
            }
        }
        max_peak
    };

    // 1. Solo folder `drums_folder` via SetNodeParameter("soloed", 1.0) -> child `sub_a` audible, `lead_b` silenced!
    let solo_folder = instance.execute_command(StudioBridgeRequest::SetNodeParameter {
        node_name: String::from("drums_folder"),
        param_name: String::from("soloed"),
        value: 1.0,
    });
    assert!(matches!(solo_folder, StudioBridgeResponse::Ok));
    let sub_when_folder_solo = step_peak(&instance, "sub_a");
    let lead_when_folder_solo = step_peak(&instance, "lead_b");
    assert!(
        sub_when_folder_solo > 1.0e-3,
        "child sub_a must stay audible when parent folder drums_folder is soloed (got {sub_when_folder_solo})"
    );
    assert!(
        lead_when_folder_solo < 1.0e-4,
        "unrelated track lead_b must be silenced when drums_folder is soloed (got {lead_when_folder_solo})"
    );

    // 2. Batch FFI SetTracksColor & DeleteTracks events succeed atomically.
    let batch_color: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "set_tracks_color",
            "track_ids": ["sub_a", "lead_b"],
            "color_hex": "#00E5FF"
        }
    }))
    .expect("parse set_tracks_color");
    match instance.execute_command(batch_color) {
        StudioBridgeResponse::DocumentUpdated { code, .. } => {
            assert!(code.contains("#00E5FF"));
        }
        other => panic!("expected DocumentUpdated from set_tracks_color, got {other:?}"),
    }

    let batch_del: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "delete_tracks",
            "track_ids": ["sub_a"]
        }
    }))
    .expect("parse delete_tracks");
    match instance.execute_command(batch_del) {
        StudioBridgeResponse::DocumentUpdated {
            code, studio_state, ..
        } => {
            assert!(!code.contains("sub_a"));
            assert!(!code.contains("drums_folder"));
            assert!(code.contains("lead_b"));
            let snap = studio_state.expect("DocumentUpdated studio_state snapshot");
            assert!(
                !snap
                    .metadata
                    .track_mix_states
                    .iter()
                    .any(|s| s.track_id.eq_ignore_ascii_case("drums_folder")),
                "DocumentUpdated response must immediately prune dissolved soloed folder drums_folder"
            );
        }
        other => panic!("expected DocumentUpdated from delete_tracks, got {other:?}"),
    }
    // Cold restart from persisted `dir.path()` must ALSO have zero ghost-soloed `drums_folder` on disk!
    let reloaded = TonaNativeStudioInstance::new(48_000.0, dir.path().to_path_buf())
        .expect("reload studio instance from persisted disk state");
    match reloaded.execute_command(StudioBridgeRequest::GetStudioState) {
        StudioBridgeResponse::DocumentUpdated { studio_state, .. } => {
            let state = studio_state.expect("cold-reloaded studio_state snapshot");
            assert!(
                !state
                    .metadata
                    .track_mix_states
                    .iter()
                    .any(|s| s.track_id.eq_ignore_ascii_case("drums_folder")),
                "cold-reloaded studio_state.json must not retain dissolved ghost-soloed drums_folder"
            );
        }
        other => {
            panic!("expected DocumentUpdated from GetStudioState on cold reload, got {other:?}")
        }
    }
    let seek_zero = reloaded.execute_command(StudioBridgeRequest::SeekToBeat { target_beat: 0.0 });
    assert!(!matches!(seek_zero, StudioBridgeResponse::Error { .. }));
    assert!(
        step_peak(&reloaded, "lead_b") > 1.0e-3,
        "cold-reloaded instance must render audible lead_b with zero persisted ghost solo"
    );

    // 3. Auto-dissolving the soloed `drums_folder` must prune ghost solo state so `lead_b` recovers audio!
    let lead_after_solo_folder_dissolved = step_peak(&instance, "lead_b");
    assert!(
        lead_after_solo_folder_dissolved > 1.0e-3,
        "surviving lead_b must not stay ghost-silenced after soloed drums_folder auto-dissolves (got {lead_after_solo_folder_dissolved})"
    );

    // 4. Mute `lead_b` via live SetNodeParameter("muted", 1.0), then dispatch `unmute_all_tracks` -> recovers audio!
    let mute_lead = instance.execute_command(StudioBridgeRequest::SetNodeParameter {
        node_name: String::from("lead_b"),
        param_name: String::from("muted"),
        value: 1.0,
    });
    assert!(matches!(mute_lead, StudioBridgeResponse::Ok));
    assert!(
        step_peak(&instance, "lead_b") < 1.0e-4,
        "lead_b must be silent while muted"
    );
    let unmute_all_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": { "event_kind": "unmute_all_tracks" }
    }))
    .expect("parse unmute_all_tracks");
    assert!(matches!(
        instance.execute_command(unmute_all_req),
        StudioBridgeResponse::DocumentUpdated { .. }
    ));
    let lead_after_unmute_all = step_peak(&instance, "lead_b");
    assert!(
        lead_after_unmute_all > 1.0e-3,
        "unmute_all_tracks must clear metadata.track_mix_states.muted and unmute live audio (got {lead_after_unmute_all})"
    );
}

#[test]
fn bus_keyword_args_preserved_and_nested_empty_folders_cascade_dissolve() {
    let seed = tonalang::format_script(
        r#"bpm: 128
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)
lead = PolySynth(waveform: #saw)

drums_inner = Bus(kick, snare, gain: 1.48).compress(ratio: 3)
drums_outer = Bus(drums_inner)

#main 2bars {
    kick [X _ X _]
    snare [_ X _ X]
    hat [x x x x]
    lead [C4 E4 G4 B4]
}
"#,
    );

    // 1. Removing `snare` from `Bus(kick, snare, gain: 1.48)` preserves `gain: 1.48`!
    let after_rm_snare = remove_track_from_folder_bus_in_source(&seed, "snare")
        .expect("remove snare while preserving gain: 1.48");
    assert_canonical_and_error_free(&after_rm_snare.new_source, "preserve Bus gain kwarg");
    assert!(
        after_rm_snare.new_source.contains("gain: 1.48"),
        "Bus keyword argument gain: 1.48 must survive member rewrite:\n{}",
        after_rm_snare.new_source
    );

    // 2. Grouping late-declared `lead` into `drums_inner` keeps `drums_outer` AFTER `drums_inner`!
    let after_add_late_lead =
        group_tracks_into_folder_bus_ast(&after_rm_snare.new_source, "drums_inner", &["lead"])
            .expect("add late-declared lead into child bus drums_inner");
    assert_canonical_and_error_free(
        &after_add_late_lead.new_source,
        "parent folder bus stays after relocated child folder bus",
    );

    // 3. Ungrouping `drums_inner` when `drums_outer = Bus(drums_inner)` has no other members cascade-dissolves `drums_outer`!
    let after_ungroup_inner =
        ungroup_folder_bus_in_source(&after_rm_snare.new_source, "drums_inner")
            .expect("ungroup drums_inner");
    assert_canonical_and_error_free(
        &after_ungroup_inner.new_source,
        "cascade dissolve outer bus",
    );
    assert!(!after_ungroup_inner.new_source.contains("drums_inner"));
    assert!(
        !after_ungroup_inner.new_source.contains("drums_outer"),
        "emptied ancestor bus drums_outer must cascade-dissolve:\n{}",
        after_ungroup_inner.new_source
    );
}
