//! `M40.8d` regression and parity suite covering:
//! 1. `try_incremental_song_exploded_workspace` per-track automation lane retention & appended
//!    `#section` byte-for-byte parity against cold `explode_into_lane_files`.
//! 2. `PRE_SONG_CACHE` & `try_incremental_bpm_compile` BPM-dependent invalidation on `Audio()`,
//!    `Sample()`, `NoteGlide` (`F#1 -> A1`), `Expression::Sweep` with `ms`/`s`, and
//!    `.four`/`.offbeat`/`.euclid` with `humanize`/`timing`/`jitter`.
//! 3. `try_incremental_song_compile` merged `CompiledGraph.sections` and `section_time_scales`
//!    for newly appended `#section`s.
//! 4. `try_incremental_decl_invariant_lens` recomputed `SectionLens` arrangement beats and
//!    shifted modulator/route/track-modulator spans after `mix {}` + `song {}` edits.
//! 5. Client Span-OT empty-`op_id` echo matching requiring exact `(path, start, end, len)`.

use std::collections::BTreeMap;

use tonalang::{
    collab::span_ot_dag::{
        IncomingRemoteEdit, PendingLocalEdit, rebase_pending_local_edits_against_remote,
    },
    compile,
    formatter::format_script,
    lens::{
        compile_cached_arc, extract_document_lens, extract_document_lens_arc,
        extract_document_lens_with_compile_result, workspace::consolidate_track_clips_in_source,
        workspace_files_from_lane_workspace, workspace_files_from_source,
    },
    types::constants::{EVENT_NOTE_GLIDE, SEVERITY_ERROR},
    workspace::{explode_into_lane_files, join_lane_files},
};

fn strip_span_index_key(scales: &hashbrown::HashMap<String, f64>) -> BTreeMap<String, i64> {
    scales
        .iter()
        .filter(|(k, _)| !k.starts_with("__span_index"))
        .map(|(k, v)| (k.clone(), (v * 1_000_000.0).round() as i64))
        .collect()
}

#[test]
fn m40_8d_incremental_song_exploded_workspace_preserves_automation_and_appended_section_parity() {
    let s1 = format_script(
        "\
bpm: 126
meter: 4/4
drums = Drum(#kick, decay: 220ms)
bass = Saw(cutoff: 320hz)
lead = Saw(cutoff: 1200hz).lpf(cutoff: 1800hz)

mix {
    drums: -4db
    bass: -5db
    lead: -6db
    master: 0db
}

#intro 4bars {
    drums [x _ _ _ x _ _ _]
    bass [C2 _ G1 _]
    lead [C4 E4 G4 B4]
}

#drop 4bars {
    drums [x _ x _ x _ x _]
    bass [C2 C2 Eb2 G2]
    lead [G4 Bb4 C5 D5]
}

song {
    loop 1..17
    #intro
    lead 5 #intro dur: 4bars name: \"lead_a\"
    lead 9 #drop dur: 4bars name: \"lead_b\"
    lead.cutoff 1: 400hz 9: 2400hz
    lead.lpf.cutoff 5: 1800hz 13: 600hz
    bass.cutoff 1: 220hz 9: 780hz
}
",
    );

    // Prime `EXPLODE_WORKSPACE_CACHE` via `workspace_files_from_source` (`explode_into_lane_files_for_sync`).
    let files_s1 = workspace_files_from_source(&s1);
    let cold_ws_s1 = explode_into_lane_files(&s1).expect("cold explode s1");
    assert_eq!(files_s1, workspace_files_from_lane_workspace(&cold_ws_s1));
    let lead_lane_s1 = files_s1.get("tracks/lead.tona").expect("tracks/lead.tona");
    assert!(
        lead_lane_s1.contains("lead.cutoff") && lead_lane_s1.contains("lead.lpf.cutoff"),
        "cold lane file must own per-track dotted automation rows:\n{lead_lane_s1}"
    );

    // Move clip `lead_b` on `lead`: `try_incremental_song_exploded_workspace` MUST keep `lead.cutoff`
    // and `lead.lpf.cutoff` inside `tracks/lead.tona` and match cold `explode_into_lane_files` 1:1.
    let s2 = format_script(&s1.replace("9  #drop", "13  #drop"));
    assert_ne!(s1, s2);
    let incr_files_s2 = workspace_files_from_source(&s2);
    let cold_ws_s2 = explode_into_lane_files(&s2).expect("cold explode s2");
    let cold_files_s2 = workspace_files_from_lane_workspace(&cold_ws_s2);
    let lead_lane_s2 = incr_files_s2
        .get("tracks/lead.tona")
        .expect("tracks/lead.tona after clip move");
    assert!(
        lead_lane_s2.contains("lead.cutoff") && lead_lane_s2.contains("lead.lpf.cutoff"),
        "moving clip on `lead` must never delete per-track automation rows:\n{lead_lane_s2}"
    );
    assert_eq!(
        incr_files_s2, cold_files_s2,
        "incremental song lane explosion after clip move must match cold explode byte-for-byte"
    );

    // Edit `lead.cutoff` automation directly inside `song {}` and verify incremental == cold 1:1.
    let s3 = format_script(&s2.replace("1: 400hz  9: 2.4khz", "1: 550hz  13: 3.2khz"));
    assert_ne!(s2, s3);
    let incr_files_s3 = workspace_files_from_source(&s3);
    let cold_ws_s3 = explode_into_lane_files(&s3).expect("cold explode s3");
    assert_eq!(
        incr_files_s3,
        workspace_files_from_lane_workspace(&cold_ws_s3),
        "editing per-track dotted automation row must update tracks/lead.tona byte-identically to cold explode"
    );

    // Consolidate clips on `lead` (appending `#lead_consolidated 8bars` right before `song {}`).
    let s1_lens = extract_document_lens(&s1);
    let clip_ids = vec![String::from("lead_a"), String::from("lead_b")];
    let s_cons = consolidate_track_clips_in_source(&s1, "lead", &clip_ids, None, None, &s1_lens)
        .expect("consolidate lead clips");
    assert!(
        s_cons.contains("#lead_consolidated 8bars"),
        "expected appended #lead_consolidated 8bars section:\n{s_cons}"
    );
    let incr_files_cons = workspace_files_from_source(&s_cons);
    let cold_ws_cons = explode_into_lane_files(&s_cons).expect("cold explode consolidated");
    assert_eq!(
        incr_files_cons,
        workspace_files_from_lane_workspace(&cold_ws_cons),
        "exploded workspace with appended consolidated #section must match cold explode byte-for-byte"
    );
    let main_cons = incr_files_cons.get("main.tona").expect("main.tona");
    let lead_cons = incr_files_cons
        .get("tracks/lead.tona")
        .expect("tracks/lead.tona");
    assert!(
        main_cons.contains("#lead_consolidated 8bars { }"),
        "main.tona must own the explicit section duration header:\n{main_cons}"
    );
    assert!(
        lead_cons.contains("#lead_consolidated {")
            && !lead_cons.contains("#lead_consolidated 8bars"),
        "tracks/lead.tona must emit length-less section header per SPEC §17.1:\n{lead_cons}"
    );
    let rejoined = join_lane_files(&cold_ws_cons);
    assert!(
        rejoined.contains("#lead_consolidated 8bars"),
        "join_lane_files must preserve explicit 8bars duration:\n{rejoined}"
    );
    let ws_compile = cold_ws_cons.compile();
    let ws_errors: Vec<_> = ws_compile
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert_eq!(
        ws_errors,
        Vec::<&tonalang::types::Diagnostic>::new(),
        "exploded workspace must compile with zero errors"
    );
}

#[test]
fn m40_8d_pre_song_cache_and_bpm_compile_recompute_audio_glide_sweep_and_humanize_on_bpm_edit() {
    // 1. NoteGlide (`F#1 -> A1`) + `Expression::Sweep` (`over 500ms`) across `bpm: 88` -> `bpm: 120`
    //    with a trailing `song {}` block so `PRE_SONG_CACHE` `stripped_prefix_key` is exercised too.
    let glide_sweep_88 = format_script(
        "\
bpm: 88
meter: 4/4
sub = Saw(cutoff: 240hz)
lead = Saw(cutoff: 900hz).lpf(cutoff: 1200hz)

#groove 2bars {
    sub [F#1 -> A1 _ _ _]
    lead [C4 _ E4 _]
    lead.lpf(cutoff: 300hz -> 3000hz over 500ms)
}

song {
    #groove
}
",
    );
    let cached_88 = compile_cached_arc(&glide_sweep_88);
    let g88 = cached_88.graph.as_ref().expect("88 bpm graph");
    assert!(
        g88.events.iter().any(|e| e.event_type == EVENT_NOTE_GLIDE),
        "expected NoteGlide event in #groove"
    );

    // Change BOTH `bpm: 88 -> bpm: 120` AND `song {}` (`#groove` -> `#groove x2`) so incremental
    // single-line BPM compile yields to `Evaluator` -> `PRE_SONG_CACHE` `lookup_pre_song_snapshot`!
    let glide_sweep_120_song_edited = glide_sweep_88
        .replacen("bpm: 88", "bpm: 120", 1)
        .replace("#groove\n}", "#groove x2\n}");
    let cached_120_song = compile_cached_arc(&glide_sweep_120_song_edited);
    let cold_120_song = compile(&glide_sweep_120_song_edited);
    let cg_song = cached_120_song.graph.as_ref().expect("cached 120 song");
    let fg_song = cold_120_song.graph.as_ref().expect("cold 120 song");
    assert_eq!(
        cg_song.events, fg_song.events,
        "PRE_SONG_CACHE must not reuse stale 88-BPM NoteGlide or 500ms Sweep events at 120 BPM"
    );

    // Also test pure scalar `bpm: 88 -> bpm: 120` (exercising `try_incremental_bpm_compile` + `PRE_SONG_CACHE`).
    let glide_sweep_120 = glide_sweep_88.replacen("bpm: 88", "bpm: 120", 1);
    let cached_120 = compile_cached_arc(&glide_sweep_120);
    let cold_120 = compile(&glide_sweep_120);
    let cg_120 = cached_120.graph.as_ref().expect("cached 120");
    let fg_120 = cold_120.graph.as_ref().expect("cold 120");
    assert_eq!(cg_120.events, fg_120.events);
    assert_ne!(
        g88.events, cg_120.events,
        "88 BPM and 120 BPM glide/sweep events must differ"
    );

    // 2. `.four(humanize: ...)`, `.offbeat(timing: ...)`, and `[x(5, 16)].humanize(jitter: ...)` across BPM edits.
    let drums_88 = format_script(
        "\
bpm: 88
kick = Drum(#kick)
hat = Drum(#hat)
perc = Drum(#snare)

#beat 2bars {
    kick.four(humanize: 0.5)
    hat.offbeat(timing: 20ms)
    perc [x(5, 16)].humanize(jitter: 0.4)
}

song {
    #beat
}
",
    );
    let drums_88_res = compile_cached_arc(&drums_88);
    assert!(
        drums_88_res.graph.is_some(),
        "drums_88 diagnostics: {:?}",
        drums_88_res.diagnostics
    );
    let drums_132 = drums_88
        .replacen("bpm: 88", "bpm: 132", 1)
        .replace("#beat\n}", "#beat x2\n}");
    let cached_drums_132 = compile_cached_arc(&drums_132);
    let cold_drums_132 = compile(&drums_132);
    assert_eq!(
        cached_drums_132
            .graph
            .as_ref()
            .expect("cached drums")
            .events,
        cold_drums_132.graph.as_ref().expect("cold drums").events,
        "humanize/timing/jitter kwargs on .four/.offbeat/.euclid must recompute at new BPM"
    );

    // 3. `Audio()` track with BPM-warped clip across `bpm: 88 -> bpm: 120` + `song {}` edit.
    let audio_88 = format_script(
        "\
bpm: 88
vox = Audio(in: 1)
pad = Saw(cutoff: 800hz)

#bed 2bars {
    pad [C3:2bars]
}

song {
    #bed
    vox 1 \"samples/loop.wav\" bpm: 88 warp: #beats dur: 2bars
}
",
    );
    assert!(compile_cached_arc(&audio_88).ast.is_some());
    let audio_120 = audio_88
        .replacen("bpm: 88", "bpm: 120", 1)
        .replace("#bed\n", "#bed x2\n");
    let cached_audio_120 = compile_cached_arc(&audio_120);
    let cold_audio_120 = compile(&audio_120);
    assert_eq!(
        cached_audio_120.graph.as_ref().map(|g| &g.events),
        cold_audio_120.graph.as_ref().map(|g| &g.events),
        "Audio() warp events must match cold compile after BPM + song edit"
    );
}

#[test]
fn m40_8d_incremental_song_compile_merges_appended_sections_and_time_scales() {
    let base = format_script(
        "\
bpm: 128
meter: 4/4
drums = Drum(#kick, decay: 200ms)
syn = Saw(cutoff: 1100hz)

#intro 4bars {
    drums [x _ _ _ x _ _ _]
    syn [C4 _ E4 _]
}

#drop 4bars {
    syn [G4 _ Bb4 _]
}

song {
    loop 1..17
    #intro
    syn 5 #intro dur: 4bars name: \"s1\"
    syn 9 #drop dur: 4bars name: \"s2\"
}
",
    );
    assert!(compile_cached_arc(&base).graph.is_some());

    // Case 1: Consolidate `s1` + `s2` -> appends `#syn_consolidated 8bars` before `song {}` and updates `syn` row.
    let base_lens = extract_document_lens(&base);
    let consolidated = consolidate_track_clips_in_source(
        &base,
        "syn",
        &[String::from("s1"), String::from("s2")],
        None,
        None,
        &base_lens,
    )
    .expect("consolidate syn");
    let inc_res = compile_cached_arc(&consolidated);
    let cold_res = compile(&consolidated);
    let inc_g = inc_res.graph.as_ref().expect("inc consolidated graph");
    let cold_g = cold_res.graph.as_ref().expect("cold consolidated graph");
    assert!(
        inc_g.sections.contains_key("syn_consolidated"),
        "CompiledGraph.sections must contain appended #syn_consolidated, got {:?}",
        inc_g.sections
    );
    assert_eq!(
        inc_g.sections, cold_g.sections,
        "incremental song compile sections map must match cold compile 1:1"
    );
    assert_eq!(
        strip_span_index_key(&inc_g.section_time_scales),
        strip_span_index_key(&cold_g.section_time_scales),
        "incremental song compile section_time_scales must match cold compile 1:1"
    );
    assert_eq!(inc_g.events, cold_g.events);

    // Case 2: Appended empty `#spacer 2bars { }` before `song {}` when `dirty_lower` is empty!
    let song_idx = base.rfind("song {").expect("song block");
    let with_empty_sec = format!(
        r#"{}#spacer 2bars {{
}}

{}"#,
        &base[..song_idx],
        &base[song_idx..]
    );
    let inc_empty = compile_cached_arc(&with_empty_sec);
    let cold_empty = compile(&with_empty_sec);
    let ig_empty = inc_empty.graph.as_ref().expect("inc empty appended graph");
    let cg_empty = cold_empty
        .graph
        .as_ref()
        .expect("cold empty appended graph");
    assert!(
        ig_empty.sections.contains_key("spacer"),
        "early-exit guard must not skip recording newly appended empty #spacer section"
    );
    assert_eq!(ig_empty.sections, cg_empty.sections);
}

#[test]
fn m40_8d_decl_invariant_lens_recomputes_section_arrangement_beats_and_shifts_modulator_spans() {
    let s1 = "\
bpm: 120
lead = Saw(cutoff: 1200hz).lpf(cutoff: 1800hz)
bass = Saw(cutoff: 300hz)

mix {
    lead: -6db
    bass: -5db
}

lead_lfo = Lfo(rate: 1/4, shape: #sine)
lead_lfo * 800hz -> lead.lpf.cutoff

#intro 4bars {
    lead [C4 E4 G4 B4]
    bass [C2 _ G1 _]
}

#drop 4bars {
    lead [G4 Bb4 C5 D5]
    bass [C2 C2 Eb2 G2]
}

song {
    #intro
    #drop
}
";
    let lens_s1 = extract_document_lens_arc(s1);
    assert_eq!(lens_s1.sections.len(), 2);
    assert_eq!(lens_s1.sections[0].duration_beats, 16.0);
    assert_eq!(lens_s1.sections[1].start_beat, 16.0);
    assert_eq!(lens_s1.modulators.declarations.len(), 1);
    assert_eq!(lens_s1.modulation_routes.len(), 1);
    assert_eq!(lens_s1.track_modulators.len(), 1);

    // Edit BOTH `mix {}` (adding a pan property + extra line/bytes) AND `song {}` (`#intro` -> `#intro x2`).
    let s2 = s1
        .replace(
            "    lead: -6db",
            "    lead: -9.5db pan: -0.25\n    master: -1db",
        )
        .replace(
            r#"    #intro
    #drop"#,
            r#"    #intro x2
    #drop"#,
        );
    assert_ne!(s1, s2);

    let inc_lens_s2 = extract_document_lens_arc(&s2);
    let cold_lens_s2 = extract_document_lens_with_compile_result(&s2, &compile(&s2));

    assert_eq!(
        inc_lens_s2.sections, cold_lens_s2.sections,
        "decl-invariant incremental lens must recompute SectionLens via extract_sections_and_routing_with_ast"
    );
    assert_eq!(*inc_lens_s2, cold_lens_s2);

    let mod_decl = &inc_lens_s2.modulators.declarations[0];
    assert_eq!(
        &s2[mod_decl.span.start_byte..mod_decl.span.end_byte],
        "lead_lfo = Lfo(rate: 1/4, shape: #sine)"
    );
    assert_eq!(inc_lens_s2.modulators, cold_lens_s2.modulators);
    assert_eq!(
        inc_lens_s2.modulation_routes, cold_lens_s2.modulation_routes,
        "modulation_routes spans after mix {{}} must shift by mix_byte_delta & mix_line_delta"
    );
    assert_eq!(
        inc_lens_s2.track_modulators, cold_lens_s2.track_modulators,
        "track_modulators spans after mix {{}} must shift by mix_byte_delta & mix_line_delta"
    );
}

#[test]
fn m40_8d_client_ot_empty_op_id_requires_exact_span_match_before_retiring_pending_edit() {
    let base_doc = r#"lead = Saw(cutoff: 1200hz)
#intro {
    lead [C4 E4 G4 B4]
}
"#;
    let cutoff_offset = base_doc.find("1200hz").expect("1200hz offset");
    let pending = vec![PendingLocalEdit {
        op_id: String::from("op_local_cutoff"),
        relative_path: String::from("tracks/lead.tona"),
        base_revision: 5,
        start_byte: cutoff_offset,
        end_byte: cutoff_offset + "1200hz".len(),
        replacement_text: String::from("2400hz"),
    }];

    // Another tab/session sharing `local_peer_id` inserts `"// header\n"` at byte 0 with empty `op_id`.
    // Must NOT retire `op_local_cutoff` via path-only fallback!
    let prepended = format!("// header\n{base_doc}");
    let remote_other_edit = IncomingRemoteEdit {
        remote_source: &prepended,
        relative_path: "tracks/lead.tona",
        remote_revision: 6,
        author_peer_id: "peer_alpha",
        local_peer_id: "peer_alpha",
        start_byte: 0,
        end_byte: 0,
        replacement_len: "// header\n".len(),
    };
    let rebased =
        rebase_pending_local_edits_against_remote(&remote_other_edit, cutoff_offset + 2, &pending);
    assert_eq!(
        rebased.acked_op_ids,
        Vec::<String>::new(),
        "empty op_id with non-matching span must NOT retire unacknowledged local edit"
    );
    assert_eq!(rebased.rebased_pending_edits.len(), 1);
    let shifted = &rebased.rebased_pending_edits[0];
    assert_eq!(shifted.start_byte, cutoff_offset + "// header\n".len());
    assert_eq!(
        shifted.end_byte,
        cutoff_offset + "// header\n".len() + "1200hz".len()
    );
    assert!(
        rebased.composed_source.contains("cutoff: 2400hz"),
        "composed_source must retain unacknowledged local edit:\n{}",
        rebased.composed_source
    );

    // Now the actual echo arrives with empty `op_id` and exact `(path, start, end, replacement_len)`.
    let echoed_doc = prepended.replacen("1200hz", "2400hz", 1);
    let remote_exact_echo = IncomingRemoteEdit {
        remote_source: &echoed_doc,
        relative_path: "tracks/lead.tona",
        remote_revision: 7,
        author_peer_id: "peer_alpha",
        local_peer_id: "peer_alpha",
        start_byte: shifted.start_byte,
        end_byte: shifted.end_byte,
        replacement_len: shifted.replacement_text.len(),
    };
    let acked = rebase_pending_local_edits_against_remote(
        &remote_exact_echo,
        rebased.rebased_cursor_byte,
        &rebased.rebased_pending_edits,
    );
    assert_eq!(acked.acked_op_ids, vec![String::from("op_local_cutoff")]);
    assert_eq!(acked.rebased_pending_edits, Vec::<PendingLocalEdit>::new());
    assert_eq!(acked.composed_source, echoed_doc);
}
