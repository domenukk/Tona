//! Gate R SSOT verification suite for Arrangement Timeline & `song { }` `Tona` synchronization.

use tonalang::{
    compile,
    evaluator::bounce::bounce_in_place,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_clip_derivation::{derive_arrangement_slice, extract_clips_from_source_for_track},
    ffi_studio_state::StudioDomainEvent,
    formatter::format_script,
    lens::{
        add_section_in_script, delete_section_in_script, duplicate_section, extract_document_lens,
        extract_document_lens_with_compile_result, rename_section_in_script, reorder_sections,
        workspace::{
            SongClipMutation, apply_song_clip_mutation_to_source,
            consolidate_track_clips_in_source, create_empty_lane_clip_in_source,
            extract_source_beats_per_bar, upsert_marker_in_source,
            upsert_marker_with_previous_in_source, upsert_song_meter_change_in_source,
        },
    },
    presets::get_presets,
    runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const RMS_AUDIBLE_THRESHOLD: f64 = 0.005;

fn assert_canonical_and_error_free(src: &str, context: &str) -> tonalang::CompileResult {
    let formatted = format_script(src);
    assert_eq!(
        formatted, src,
        "[{context}] output must be tona_fmt-canonical (format_script(out) == out):\n--- got ---\n{src}\n--- formatted ---\n{formatted}"
    );
    let res = compile(src);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "[{context}] compiled source must have 0 SEVERITY_ERROR diagnostics:\n{src}\nerrors: {errors:?}"
    );
    res
}

fn render_rms_window(src: &str, start_sec: f64, end_sec: f64) -> f64 {
    let res = compile(src);
    let graph = res.graph.expect("compiled graph required for PCM render");
    let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(end_sec as f32);
    let start_idx = ((start_sec * f64::from(SAMPLE_RATE_HZ)) as usize).min(left.len());
    let end_idx = ((end_sec * f64::from(SAMPLE_RATE_HZ)) as usize).min(left.len());
    let frames = end_idx.saturating_sub(start_idx).max(1);
    let mut sum_sq = 0.0_f64;
    for i in start_idx..end_idx {
        let l = f64::from(left[i]);
        let r = f64::from(right[i]);
        sum_sq += f64::midpoint(l * l, r * r);
    }
    (sum_sq / (frames as f64)).sqrt()
}

#[test]
fn preset_clip_visibility_on_berghain_monolith_and_titan_protocol() {
    let presets = get_presets();
    let monolith = presets
        .iter()
        .find(|p| p.id == "berghain_monolith")
        .expect("berghain_monolith preset");
    let res_mono = compile(&monolith.code);
    let lens_mono = extract_document_lens_with_compile_result(&monolith.code, &res_mono);

    let intro_sec = lens_mono
        .sections
        .iter()
        .find(|s| s.name == "intro_basement")
        .expect("intro_basement section");
    for expected_track in [
        "kick",
        "hat_c",
        "perc",
        "sub_rumble",
        "dub_chord",
        "acid_303",
    ] {
        assert!(
            intro_sec
                .active_instruments
                .iter()
                .any(|t| t == expected_track),
            "intro_basement active_instruments {:?} missing '{expected_track}'",
            intro_sec.active_instruments
        );
        let clips = extract_clips_from_source_for_track(
            expected_track,
            &monolith.code,
            &lens_mono,
            res_mono.graph.as_ref(),
        );
        assert!(
            !clips.is_empty(),
            "berghain_monolith track '{expected_track}' must have visible timeline clips"
        );
    }
    assert!(
        !intro_sec
            .active_instruments
            .iter()
            .any(|t| t == "kick_4x4" || t == "filter_moog"),
        "pattern vars and FX parameter targets must NOT be in active_instruments: {:?}",
        intro_sec.active_instruments
    );

    let titan = presets
        .iter()
        .find(|p| p.id == "titan_protocol")
        .expect("titan_protocol preset");
    let res_titan = compile(&titan.code);
    let lens_titan = extract_document_lens_with_compile_result(&titan.code, &res_titan);
    let drop_a = lens_titan
        .sections
        .iter()
        .find(|s| s.name == "drop_a")
        .expect("drop_a section");
    for fn_track in [
        "kick",
        "clap",
        "hat_c",
        "hat_o",
        "perc_metal",
        "acid_303",
        "arp_lead",
    ] {
        assert!(
            drop_a.active_instruments.iter().any(|t| t == fn_track),
            "titan_protocol #drop_a active_instruments {:?} missing '{fn_track}' (via groove_main() or expr)",
            drop_a.active_instruments
        );
    }

    let ast = res_titan.ast.as_ref().expect("titan_protocol AST");
    let slice = derive_arrangement_slice(&titan.code, ast);
    assert!(
        !slice.clips.is_empty(),
        "derive_arrangement_slice must expand section-based song {{}} clips"
    );
    assert!(
        slice.clips.iter().all(|c| !c.is_rest),
        "derive_arrangement_slice must never emit ghost rest clips"
    );
}

#[test]
fn top_level_pattern_only_script_materializes_editable_clip() {
    let raw = "bpm: 120\nkick = Drum(#kick)\nkick [X _ X _  X _ X _]\n";
    let res = compile(raw);
    let lens = extract_document_lens_with_compile_result(raw, &res);
    let clips = extract_clips_from_source_for_track("kick", raw, &lens, res.graph.as_ref());
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].clip_id, "kick_loop");

    let (mutated, _) = apply_song_clip_mutation_to_source(
        raw,
        "kick",
        "kick_loop",
        &SongClipMutation::Move {
            new_start_bar: 3.0,
            target_track_id: None,
        },
        &lens,
    )
    .expect("moving top-level kick_loop must materialize section + song block cleanly");
    assert_canonical_and_error_free(&mutated, "top-level move kick_loop");
}

#[test]
fn cross_track_move_rewrites_section_ref_and_plays_audible_pcm_on_dest_track() {
    let src = format_script(
        "bpm: 120\nlead = PolySynth(waveform: #saw, gain: 0.7)\npad = PolySynth(waveform: #triangle, gain: 0.7)\n\n#intro 2bars {\n    lead [C4:4 E4:4 G4:4 B4:4 | C5:4 B4:4 G4:4 E4:4]\n}\n\nsong {\n    #intro\n}\n",
    );
    let lens = extract_document_lens(&src);
    let (moved, _) = apply_song_clip_mutation_to_source(
        &src,
        "lead",
        "lead_intro",
        &SongClipMutation::Move {
            new_start_bar: 1.0,
            target_track_id: Some(String::from("pad")),
        },
        &lens,
    )
    .expect("cross-track move lead_intro -> pad");
    assert_canonical_and_error_free(&moved, "cross-track move lead_intro -> pad");

    // Rename the moved clip on `pad` so clip.name is no longer `lead_intro`, proving playback
    // does not depend on clip.name heuristic!
    let moved_lens = extract_document_lens(&moved);
    let moved_res = compile(&moved);
    let pad_clips =
        extract_clips_from_source_for_track("pad", &moved, &moved_lens, moved_res.graph.as_ref());
    assert_eq!(pad_clips.len(), 1, "pad must own the moved clip");
    let (renamed, _) = apply_song_clip_mutation_to_source(
        &moved,
        "pad",
        &pad_clips[0].clip_id,
        &SongClipMutation::Rename {
            new_name: String::from("Pad Hook"),
        },
        &moved_lens,
    )
    .expect("rename moved clip on pad");
    let compiled = assert_canonical_and_error_free(&renamed, "rename cross-track clip on pad");
    let graph = compiled.graph.expect("graph");
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.target_id == "pad" && e.event_type == "note_on"),
        "pad must receive note_on events after cross-track move + rename"
    );
    assert!(
        !graph
            .events
            .iter()
            .any(|e| e.target_id == "lead" && e.event_type == "note_on"),
        "lead must be silent after moving lead_intro away"
    );
    let rms = render_rms_window(&renamed, 0.0, 2.0);
    assert!(
        rms > RMS_AUDIBLE_THRESHOLD,
        "rendered PCM after cross-track move to pad must be audible, got rms={rms:.6}"
    );
}

#[test]
fn delete_then_move_into_deleted_range_and_tona_fmt_preserve_playback() {
    let src = format_script(
        "bpm: 120\nlead = PolySynth(waveform: #saw)\n\n#intro 4bars {\n    lead [C4 _ E4 _]\n}\n\n#drop 4bars {\n    lead [G4 _ B4 _]\n}\n\nsong {\n    #intro\n    #drop\n}\n",
    );
    let lens1 = extract_document_lens(&src);
    let (after_del, _) = apply_song_clip_mutation_to_source(
        &src,
        "lead",
        "lead_intro",
        &SongClipMutation::Delete,
        &lens1,
    )
    .expect("delete lead_intro");
    assert_canonical_and_error_free(&after_del, "delete lead_intro");

    let lens2 = extract_document_lens(&after_del);
    let (after_move, _) = apply_song_clip_mutation_to_source(
        &after_del,
        "lead",
        "lead_drop",
        &SongClipMutation::Move {
            new_start_bar: 1.0,
            target_track_id: None,
        },
        &lens2,
    )
    .expect("move lead_drop into deleted bars 1..5");
    let compiled = assert_canonical_and_error_free(&after_move, "move lead_drop to bar 1");
    let lens3 = extract_document_lens_with_compile_result(&after_move, &compiled);
    let clips =
        extract_clips_from_source_for_track("lead", &after_move, &lens3, compiled.graph.as_ref());
    assert_eq!(
        clips.len(),
        1,
        "lead_drop moved to bar 1 must not be erased by trailing rest"
    );
    assert!((clips[0].start_bar - 1.0).abs() < 1e-4);
}

#[test]
fn update_properties_rename_quotes_and_hex_color_produce_valid_canonical_vs() {
    let src = format_script(
        "bpm: 124\nlead = PolySynth(waveform: #saw)\n\n#intro 4bars {\n    lead [C4 E4 G4 B4]\n}\n\nsong {\n    #intro\n}\n",
    );
    let lens = extract_document_lens(&src);
    let (updated, _) = apply_song_clip_mutation_to_source(
        &src,
        "lead",
        "lead_intro",
        &SongClipMutation::UpdateProperties {
            gain_db: Some(-3.5),
            fade_in_beats: Some(1.0),
            fade_out_beats: Some(2.0),
            fade_curve: Some(String::from("#exp")),
            loop_enabled: Some(true),
            warp_enabled: None,
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("#intro · lead [C4 E4 G4 B4]")),
        },
        &lens,
    )
    .expect("UpdateProperties on section-derived clip");
    assert_canonical_and_error_free(&updated, "UpdateProperties section clip");

    let lens2 = extract_document_lens(&updated);
    let (colored, _) = apply_song_clip_mutation_to_source(
        &updated,
        "lead",
        "lead_intro",
        &SongClipMutation::Color {
            color_tag: String::from("#FF5500"),
        },
        &lens2,
    )
    .expect("Color with #FF5500");
    assert_canonical_and_error_free(&colored, "Color #FF5500");

    let lens3 = extract_document_lens(&colored);
    let (colored2, _) = apply_song_clip_mutation_to_source(
        &colored,
        "lead",
        "lead_intro",
        &SongClipMutation::Color {
            color_tag: String::from("#sky-blue"),
        },
        &lens3,
    )
    .expect("Color with #sky-blue");
    assert_canonical_and_error_free(&colored2, "Color #sky-blue");

    let lens4 = extract_document_lens(&colored2);
    let (renamed, _) = apply_song_clip_mutation_to_source(
        &colored2,
        "lead",
        "lead_intro",
        &SongClipMutation::Rename {
            new_name: String::from("Hook \"B\""),
        },
        &lens4,
    )
    .expect("Rename with quotes");
    assert_canonical_and_error_free(&renamed, "Rename with escaped quotes");
}

#[test]
fn meter_6_8_and_3_4_consolidate_markers_duplicate_section_and_bounce_in_place() {
    let src_6_8 = format_script(
        "meter: 6/8\nbpm: 120\nlead = PolySynth(waveform: #saw)\n\n#intro 4bars {\n    lead [C4 E4 G4]\n}\n\n#drop 4bars {\n    lead [G4 B4 D5]\n}\n\nsong {\n    #intro\n    #drop\n}\n",
    );
    assert!(
        (extract_source_beats_per_bar(&src_6_8) - 3.0).abs() < 1e-6,
        "6/8 must be 3.0 quarter-note beats per bar"
    );
    let lens_6_8 = extract_document_lens(&src_6_8);
    assert!(
        (lens_6_8.sections[0].duration_beats - 12.0).abs() < 1e-4,
        "4bars in 6/8 must be 12.0 beats, got {}",
        lens_6_8.sections[0].duration_beats
    );

    let consolidated = consolidate_track_clips_in_source(
        &src_6_8,
        "lead",
        &[String::from("lead_intro"), String::from("lead_drop")],
        None,
        None,
        &lens_6_8,
    )
    .expect("consolidate lead_intro + lead_drop in 6/8");
    let comp = assert_canonical_and_error_free(&consolidated, "consolidate in 6/8");
    let graph = comp.graph.expect("graph");
    let has_d5 = graph.events.iter().any(|e| {
        e.target_id == "lead"
            && e.time_in_beats >= 12.0
            && e.params
                .get("note")
                .or_else(|| e.params.get("midi"))
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|m| (m - 74.0).abs() < 0.5)
    });
    assert!(
        has_d5,
        "consolidating #intro + #drop must preserve #drop's D5 (MIDI 74) notes in bars 5..9!"
    );

    let with_marker = upsert_marker_in_source(&src_6_8, 12.0, "Drop Cue");
    assert_canonical_and_error_free(&with_marker, "marker at beat 12 in 6/8");
    assert!(
        with_marker.contains("marker 5 \"Drop Cue\""),
        "beat 12.0 in 6/8 (3 beats/bar) must be bar 5, got:\n{with_marker}"
    );

    let dup_edit = duplicate_section(&src_6_8, 1, "drop_2").expect("duplicate_section in 6/8");
    assert_canonical_and_error_free(&dup_edit.new_source, "duplicate_section in 6/8");
    assert!(dup_edit.new_source.contains("#drop_2 4bars"));

    let reordered = reorder_sections(&src_6_8, 0, 1).expect("reorder_sections");
    assert_canonical_and_error_free(&reordered.new_source, "reorder_sections");

    let bounced = bounce_in_place(&src_6_8, "lead", 12.0, 12.0, "bounce/lead.wav")
        .expect("bounce_in_place at beat 12 in 6/8");
    assert!(
        bounced.contains("lead_audio") && bounced.contains('5') && bounced.contains("4bars"),
        "bounce_in_place at beat 12, dur 12 in 6/8 must place 4bars at bar 5:\n{bounced}"
    );
}

#[test]
fn native_ffi_empty_lane_audio_clip_and_multi_clip_selection() {
    let dir = std::env::temp_dir().join(format!("tona_ssot_audio_lane_{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }
    let inst = TonaNativeStudioInstance::new(SAMPLE_RATE_HZ, dir.clone()).expect("studio");
    let seed = format_script(
        "bpm: 120\nvox = Audio()\nkick = Drum(#kick)\n\n#intro 4bars {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n\nsong {\n    #intro\n}\n",
    );
    let load_resp = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: seed,
        quantized: false,
    });
    assert!(!matches!(load_resp, StudioBridgeResponse::Error { .. }));

    let create_resp = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::CreateEmptyLaneClip {
            track_id: String::from("vox"),
            start_beat: 0.0,
            duration_beats: 4.0,
        },
    });
    assert!(
        !matches!(create_resp, StudioBridgeResponse::Error { .. }),
        "CreateEmptyLaneClip on Audio() track must succeed without MissingSampleFile: {create_resp:?}"
    );
    let StudioBridgeResponse::DocumentUpdated { code, .. } =
        inst.execute_command(StudioBridgeRequest::GetLens)
    else {
        panic!("Expected DocumentUpdated from GetLens");
    };
    assert_eq!(format_script(&code), code);

    let synth_seed = format_script("bpm: 120\nlead = PolySynth(waveform: #saw)\n");
    let synth_lens = extract_document_lens(&synth_seed);
    let (synth_created, synth_clip_name) =
        create_empty_lane_clip_in_source(&synth_seed, "lead", 4.0, 4.0, &synth_lens)
            .expect("create_empty_lane_clip_in_source on synth");
    assert_ne!(synth_clip_name, "");
    assert_canonical_and_error_free(&synth_created, "create_empty_lane_clip_in_source synth");

    // Verify Split, Duplicate, cross-track Paste, paste_arrangement_clip, Section CRUD, and mid-song meter markers
    let base_song = format_script(
        "bpm: 120\nlead = PolySynth(waveform: #saw)\npad = PolySynth(waveform: #triangle)\n\n#intro 4bars {\n    lead [C4:4 E4:4 G4:4 B4:4]\n}\n\nsong {\n    #intro\n}\n\nlive {\n    #intro then stop\n}\n",
    );
    let base_lens = extract_document_lens(&base_song);
    let (split_src, _) = apply_song_clip_mutation_to_source(
        &base_song,
        "lead",
        "lead_intro",
        &SongClipMutation::Split { split_bar: 3.0 },
        &base_lens,
    )
    .expect("Split lead_intro");
    assert_canonical_and_error_free(&split_src, "Split lead_intro");

    let split_lens = extract_document_lens(&split_src);
    let (dup_src, _) = apply_song_clip_mutation_to_source(
        &split_src,
        "lead",
        "lead_intro_L",
        &SongClipMutation::Duplicate,
        &split_lens,
    )
    .expect("Duplicate lead_intro_L");
    assert_canonical_and_error_free(&dup_src, "Duplicate lead_intro_L");

    let dup_lens = extract_document_lens(&dup_src);
    let (pasted_src, _) = apply_song_clip_mutation_to_source(
        &dup_src,
        "lead",
        "lead_intro_R",
        &SongClipMutation::Paste {
            new_start_bar: Some(5.0),
            target_track_id: Some(String::from("pad")),
        },
        &dup_lens,
    )
    .expect("Cross-track Paste lead_intro_R -> pad");
    assert_canonical_and_error_free(&pasted_src, "Cross-track Paste");

    // Section CRUD: add_section_in_script, rename_section_in_script, delete_section_in_script
    let added_sec = add_section_in_script(&base_song, "outro", 1.0)
        .expect("add_section_in_script 1bar")
        .new_source;
    assert!(added_sec.contains("#outro 1bar") && added_sec.contains("    #outro"));
    assert_canonical_and_error_free(&added_sec, "add_section_in_script");

    let renamed_sec = rename_section_in_script(&added_sec, "outro", "finale")
        .expect("rename_section_in_script")
        .new_source;
    assert!(renamed_sec.contains("#finale 1bar") && renamed_sec.contains("    #finale"));
    assert!(!renamed_sec.contains("#outro"));
    assert_canonical_and_error_free(&renamed_sec, "rename_section_in_script");

    let deleted_sec = delete_section_in_script(&renamed_sec, "finale")
        .expect("delete_section_in_script")
        .new_source;
    assert!(!deleted_sec.contains("#finale"));
    assert_canonical_and_error_free(&deleted_sec, "delete_section_in_script");

    // Mid-song meter `meter 1: 4/4  5: 3/4` marker move/rename
    let meter_l1 = extract_document_lens(&base_song);
    let with_m1 =
        upsert_song_meter_change_in_source(&base_song, 1, 4, 4, &meter_l1).expect("meter bar 1");
    let meter_l2 = extract_document_lens(&with_m1);
    let with_m5 =
        upsert_song_meter_change_in_source(&with_m1, 5, 3, 4, &meter_l2).expect("meter bar 5");
    // Bars 1..5 = 4 * 4 = 16 beats; Bar 5..6 = 3 beats -> beat 19.0 = Bar 6 in 3/4!
    let marker_added = upsert_marker_in_source(&with_m5, 16.0, "Waltz Switch");
    assert_canonical_and_error_free(&marker_added, "marker at beat 16 in piecewise meter");
    assert!(marker_added.contains("marker 5 \"Waltz Switch\""));
    let marker_moved = upsert_marker_with_previous_in_source(
        &marker_added,
        19.0,
        "Waltz Bar 6",
        Some(16.0),
        Some("Waltz Switch"),
    );
    assert_canonical_and_error_free(&marker_moved, "moved+renamed marker in piecewise meter");
    assert!(
        marker_moved.contains("marker 6 \"Waltz Bar 6\"") && !marker_moved.contains("Waltz Switch"),
        "moved+renamed marker must replace in place at bar 6:\n{marker_moved}"
    );

    // Native FFI paste_arrangement_clip
    let paste_resp = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::PasteArrangementClip(
            tonalang::ffi_studio_events::PasteArrangementClipInput {
                track_id: String::from("kick"),
                clip_id: String::from("kick_intro"),
                new_start_bar: Some(5.0),
                target_track_id: None,
            },
        ),
    });
    assert!(
        !matches!(paste_resp, StudioBridgeResponse::Error { .. }),
        "Native FFI paste_arrangement_clip must succeed: {paste_resp:?}"
    );

    std::fs::remove_dir_all(&dir).expect("cleanup temp dir");
}
