//! Comprehensive integration & round-trip tests for M13.1 and M13.2:
//! - Multi-file lane workspace (`main.tona` + `tracks/<track>.tona`) compilation and audio parity
//!   against single-file joined source (`M13.1`).
//! - `DiagnosticCode::{SongRowOutsideOwningFile, SongStructureOutsideMain, DuplicateMixRow}`
//!   with exact `(file, line, col)` attribution (`M13.1`).
//! - `OwnershipMap` span resolution across `Track`, `Device`, `Section`, `SectionPart`,
//!   `SongRow`, `LanePoint`, `MixRow`, `Marker`, and `Loop` (`M13.1`).
//! - `explode_into_lane_files` -> `join_lane_files` round-trip and rendered PCM parity across
//!   all `SPEC.md` Part III examples (`M13.2`).
//! - `add_lane`, `rename_lane`, `reorder_lanes`, and `delete_lane` canonical invariants (`M13.2`).

use tonalang::{
    compile,
    formatter::format_script,
    lexer::Lexer,
    parser::Parser,
    runtime::AudioRuntime,
    types::{DiagnosticCode, Expression, Statement, constants::SEVERITY_ERROR},
    workspace::{
        LaneFile, LaneWorkspace, LaneWorkspaceError, OwnedElement, SongPosition, TonaWorkspace,
        add_lane, delete_lane, explode_into_lane_files, join_lane_files, owning_file_for_track,
        rename_lane, reorder_lanes,
    },
};

const SAMPLE_RATE: f32 = 44_100.0;
const RENDER_SECONDS: f32 = 2.0;
const RMS_TOLERANCE: f32 = 1e-4;

fn section_names(src: &str) -> Vec<String> {
    let tokens = Lexer::new(src).tokenize().expect("lex");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(parser.diagnostics.is_empty(), "{:?}", parser.diagnostics);
    program
        .body
        .iter()
        .map(|stmt| match stmt {
            Statement::ExpressionStatement {
                expression: Expression::FunctionCall { args, .. },
                ..
            } => match args.first() {
                Some(Expression::StringLiteral { value, .. }) => value.clone(),
                other => panic!("unexpected first arg {other:?}"),
            },
            other => panic!("unexpected statement {other:?}"),
        })
        .collect()
}

fn render_rms_and_peak(graph: tonalang::types::CompiledGraph, duration_secs: f32) -> (f32, f32) {
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(duration_secs);
    assert_eq!(left.len(), right.len());
    assert!(!left.is_empty(), "expected non-empty");
    let mut sum_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    for (&l, &r) in left.iter().zip(&right) {
        let mono = f32::midpoint(l, r);
        sum_sq += f64::from(mono) * f64::from(mono);
        let abs = l.abs().max(r.abs());
        if abs > peak {
            peak = abs;
        }
    }
    let rms = (sum_sq / left.len() as f64).sqrt() as f32;
    (rms, peak)
}

const fn three_file_fixture() -> (&'static str, &'static str, &'static str) {
    let main_vs = "\
bpm: 128
root: C3
scale: #minor

use \"tracks/kick.tona\"
use \"tracks/bass.tona\"

#intro 4bars { }

#drop 4bars { }

song {
    #intro
    #drop
    marker 5 \"Drop\"
    loop 1..9
}
";
    let kick_vs = "\
kick = Drum(#kick, punch: 0.85)

mix {
    kick -2db
}

#intro {
    kick [x _ _ _ x _ _ _]
}

#drop {
    kick [x _ x _ x _ x _]
}

song {
    kick 5 #drop
    kick.punch 1: 0.75 5: 0.95
}
";
    let bass_vs = "\
bass = Saw(cutoff: 320hz, decay: 220ms).lpf(1.2khz, res: 0.4)

mix {
    bass -4db pan: -0.1
}

#intro {
    bass [C2 _ C2 _ Eb2 _ G2 _]
}

#drop {
    bass [C2 C2 Eb2 C2 F2 F2 G2 Bb1]
}

song {
    bass.cutoff 1: 320hz 5: 1.8khz
}
";
    (main_vs, kick_vs, bass_vs)
}

fn assert_workspace_canonical(ws: &LaneWorkspace) {
    assert_eq!(
        format_script(&ws.main_source),
        ws.main_source,
        "main.tona is not formatter-idempotent:\n{}",
        ws.main_source
    );
    for lane in &ws.lanes {
        assert_eq!(
            format_script(&lane.source),
            lane.source,
            "{} is not formatter-idempotent:\n{}",
            lane.path,
            lane.source
        );
    }
    let compiled = ws.compile();
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "expected 0 compile errors across workspace, got: {errors:?}"
    );
}

#[test]
fn empty_section_bodies_stay_separate_sections() {
    assert_eq!(
        section_names(
            r#"#intro 4bars { }
#drop 4bars { }
"#
        ),
        ["intro", "drop"]
    );
    assert_eq!(
        section_names(
            r#"#a 4bars {
}
#b {
    bass [C2]
}
"#
        ),
        ["a", "b"]
    );
}

#[test]
fn three_file_lane_workspace_renders_identically_to_single_file() {
    let (main_vs, kick_vs, bass_vs) = three_file_fixture();

    let tona_ws = TonaWorkspace::from_directory_sources(
        main_vs,
        &[("tracks/kick.tona", kick_vs), ("tracks/bass.tona", bass_vs)],
        None,
    )
    .expect("directory workspace should load");

    let multi_compiled = tona_ws.compile_full_workspace();
    let multi_errors: Vec<_> = multi_compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        multi_errors.is_empty(),
        "3-file workspace must compile without errors: {multi_errors:?}"
    );
    let multi_graph = multi_compiled.graph.expect("multi-file graph");

    let lane_ws = LaneWorkspace::from_tona_workspace(&tona_ws);
    assert_eq!(lane_ws.lanes.len(), 2);
    assert_eq!(
        owning_file_for_track(&lane_ws, "kick").as_deref(),
        Some("tracks/kick.tona")
    );
    assert_eq!(
        owning_file_for_track(&lane_ws, "bass").as_deref(),
        Some("tracks/bass.tona")
    );

    let joined_source = join_lane_files(&lane_ws);
    assert_eq!(
        format_script(&joined_source),
        joined_source,
        "joined single file must be canonical"
    );

    let single_compiled = compile(&joined_source);
    let single_errors: Vec<_> = single_compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        single_errors.is_empty(),
        "joined single file must compile without errors: {single_errors:?}\nsource:\n{joined_source}"
    );
    let single_graph = single_compiled.graph.expect("single-file graph");

    let (multi_rms, multi_peak) = render_rms_and_peak(multi_graph, RENDER_SECONDS);
    let (single_rms, single_peak) = render_rms_and_peak(single_graph, RENDER_SECONDS);

    assert!(
        multi_rms > 0.001,
        "rendered multi-file workspace must be audible (rms={multi_rms})"
    );
    assert!(
        (multi_rms - single_rms).abs() <= RMS_TOLERANCE,
        "multi-file RMS ({multi_rms}) vs single-file RMS ({single_rms}) exceeded {RMS_TOLERANCE}"
    );
    assert!(
        (multi_peak - single_peak).abs() <= RMS_TOLERANCE,
        "multi-file peak ({multi_peak}) vs single-file peak ({single_peak}) exceeded {RMS_TOLERANCE}"
    );
}

#[test]
fn ownership_diagnostics_fire_with_file_line_and_col() {
    let (main_vs, _kick_vs, bass_vs) = three_file_fixture();

    // 1. SongRowOutsideOwningFile: tracks/kick.tona contains a song row targeting `bass`.
    let kick_wrong_owner = "\
kick = Drum(#kick, punch: 0.85)

song {
    bass 5 #drop
}
";
    let ws_wrong_owner = TonaWorkspace::from_directory_sources(
        main_vs,
        &[
            ("tracks/kick.tona", kick_wrong_owner),
            ("tracks/bass.tona", bass_vs),
        ],
        None,
    )
    .expect("load workspace");
    let diags = ws_wrong_owner.ownership_diagnostics();
    let outside_owner = diags
        .iter()
        .find(|d| d.diagnostic.code == Some(DiagnosticCode::SongRowOutsideOwningFile))
        .expect("expected SongRowOutsideOwningFile diagnostic");
    assert_eq!(outside_owner.path, "tracks/kick.tona");
    assert!(outside_owner.diagnostic.line > 0);
    assert!(outside_owner.diagnostic.column > 0);
    assert!(
        ws_wrong_owner
            .compile_full_workspace()
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::SongRowOutsideOwningFile))
    );

    // 2. SongStructureOutsideMain: tracks/kick.tona contains `#intro`, `marker`, and `loop` in `song {}`.
    let kick_structure_outside_main = "\
kick = Drum(#kick, punch: 0.85)

song {
    #intro
    marker 1 \"BadMarker\"
    loop 1..5
}
";
    let ws_structure = TonaWorkspace::from_directory_sources(
        main_vs,
        &[
            ("tracks/kick.tona", kick_structure_outside_main),
            ("tracks/bass.tona", bass_vs),
        ],
        None,
    )
    .expect("load workspace");
    let struct_diags: Vec<_> = ws_structure
        .ownership_diagnostics()
        .into_iter()
        .filter(|d| d.diagnostic.code == Some(DiagnosticCode::SongStructureOutsideMain))
        .collect();
    assert_eq!(
        struct_diags.len(),
        3,
        "expected SongStructureOutsideMain for section row, marker, and loop: {struct_diags:?}"
    );
    for file_diag in &struct_diags {
        assert_eq!(file_diag.path, "tracks/kick.tona");
        assert!(file_diag.diagnostic.line > 0);
        assert!(file_diag.diagnostic.column > 0);
    }
    assert!(
        ws_structure
            .compile_full_workspace()
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::SongStructureOutsideMain))
    );

    // 3. DuplicateMixRow: both `main.tona` and `tracks/kick.tona` declare a `mix` row for `kick`.
    let main_with_dup_mix = "\
bpm: 128
root: C3
scale: #minor

use \"tracks/kick.tona\"
use \"tracks/bass.tona\"

mix {
    kick -1db
}

#intro 4bars { }

#drop 4bars { }
";
    let kick_with_mix = "\
kick = Drum(#kick, punch: 0.85)

mix {
    kick -2db
}
";
    let ws_dup_mix = TonaWorkspace::from_directory_sources(
        main_with_dup_mix,
        &[
            ("tracks/kick.tona", kick_with_mix),
            ("tracks/bass.tona", bass_vs),
        ],
        None,
    )
    .expect("load workspace");
    let dup_mix_diags = ws_dup_mix.ownership_diagnostics();
    let dup_mix = dup_mix_diags
        .iter()
        .find(|d| d.diagnostic.code == Some(DiagnosticCode::DuplicateMixRow))
        .expect("expected DuplicateMixRow diagnostic");
    assert_eq!(dup_mix.path, "tracks/kick.tona");
    assert!(dup_mix.diagnostic.line > 0);
    assert!(dup_mix.diagnostic.column > 0);
    assert!(
        ws_dup_mix
            .compile_full_workspace()
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::DuplicateMixRow))
    );
}

#[test]
fn ownership_map_covers_tracks_devices_sections_song_rows_lanes_and_mix_rows() {
    let (main_vs, kick_vs, bass_vs) = three_file_fixture();
    let tona_ws = TonaWorkspace::from_directory_sources(
        main_vs,
        &[("tracks/kick.tona", kick_vs), ("tracks/bass.tona", bass_vs)],
        None,
    )
    .expect("load workspace");

    let map = tona_ws.ownership_map().expect("ownership_map");
    assert_eq!(map.owning_file_of_track("kick"), Some("tracks/kick.tona"));
    assert_eq!(map.owning_file_of_track("bass"), Some("tracks/bass.tona"));

    let source_for = |path: &str| -> &str {
        match path {
            "main.tona" => main_vs,
            "tracks/kick.tona" => kick_vs,
            "tracks/bass.tona" => bass_vs,
            other => panic!("unexpected path {other}"),
        }
    };

    let check_entry = |element: OwnedElement, expected_path: &str, expected_substr: &str| {
        let span = map
            .span_of(&element)
            .unwrap_or_else(|| panic!("missing ownership entry for {element:?}"));
        assert_eq!(
            span.path, expected_path,
            "wrong owning file for {element:?}"
        );
        assert!(
            span.line > 0 && span.col > 0,
            "invalid line/col for {element:?}: {span:?}"
        );
        let file_src = source_for(&span.path);
        let slice = &file_src[span.start_byte..span.end_byte];
        assert!(!slice.trim().is_empty(), "empty span slice for {element:?}");
        assert!(
            slice.contains(expected_substr),
            "slice {slice:?} for {element:?} did not contain {expected_substr:?}"
        );
    };

    // Tracks
    check_entry(
        OwnedElement::Track {
            track: "kick".to_string(),
        },
        "tracks/kick.tona",
        "kick = Drum(#kick, punch: 0.85)",
    );
    check_entry(
        OwnedElement::Track {
            track: "bass".to_string(),
        },
        "tracks/bass.tona",
        "bass = Saw(cutoff: 320hz, decay: 220ms).lpf(1.2khz, res: 0.4)",
    );

    // Chained device on bass
    check_entry(
        OwnedElement::Device {
            track: "bass".to_string(),
            slot: 0,
        },
        "tracks/bass.tona",
        ".lpf(1.2khz, res: 0.4)",
    );

    // Sections with length in main.tona
    check_entry(
        OwnedElement::Section {
            section: "intro".to_string(),
        },
        "main.tona",
        "#intro 4bars",
    );
    check_entry(
        OwnedElement::Section {
            section: "drop".to_string(),
        },
        "main.tona",
        "#drop 4bars",
    );

    // Section parts in lane files
    check_entry(
        OwnedElement::SectionPart {
            track: "kick".to_string(),
            section: "intro".to_string(),
        },
        "tracks/kick.tona",
        "kick [x _ _ _ x _ _ _]",
    );
    check_entry(
        OwnedElement::SectionPart {
            track: "bass".to_string(),
            section: "drop".to_string(),
        },
        "tracks/bass.tona",
        "bass [C2 C2 Eb2 C2 F2 F2 G2 Bb1]",
    );

    // Song track row
    check_entry(
        OwnedElement::SongRow {
            track: "kick".to_string(),
            start: SongPosition::at_bar(5),
        },
        "tracks/kick.tona",
        "kick 5 #drop",
    );

    // Automation lane points
    check_entry(
        OwnedElement::LanePoint {
            target: "bass.cutoff".to_string(),
            pos: SongPosition::at_bar(1),
        },
        "tracks/bass.tona",
        "1: 320hz",
    );
    check_entry(
        OwnedElement::LanePoint {
            target: "bass.cutoff".to_string(),
            pos: SongPosition::at_bar(5),
        },
        "tracks/bass.tona",
        "5: 1.8khz",
    );

    // Mix rows
    check_entry(
        OwnedElement::MixRow {
            channel: "kick".to_string(),
        },
        "tracks/kick.tona",
        "kick -2db",
    );
    check_entry(
        OwnedElement::MixRow {
            channel: "bass".to_string(),
        },
        "tracks/bass.tona",
        "bass -4db pan: -0.1",
    );

    // Marker and loop in main.tona
    check_entry(
        OwnedElement::Marker {
            pos: SongPosition::at_bar(5),
        },
        "main.tona",
        "marker 5 \"Drop\"",
    );
    check_entry(OwnedElement::Loop, "main.tona", "loop 1..9");
}

fn extract_spec_part_iii_examples() -> Vec<(String, String)> {
    let spec = include_str!("../SPEC.md");
    let part_iii_idx = spec
        .find("# Part III — Examples")
        .expect("SPEC.md must contain '# Part III — Examples'");
    let part_iii = &spec[part_iii_idx..];

    let mut examples = Vec::new();
    let mut current_heading = String::from("Part III");
    let mut in_block = false;
    let mut block_lines = Vec::new();

    for line in part_iii.lines() {
        if !in_block && let Some(heading) = line.strip_prefix("### ") {
            current_heading = heading.trim().to_string();
        } else if !in_block && line.trim() == "```tona" {
            in_block = true;
            block_lines.clear();
        } else if in_block && line.trim() == "```" {
            in_block = false;
            examples.push((current_heading.clone(), block_lines.join("\n") + "\n"));
        } else if in_block {
            block_lines.push(line);
        }
    }
    examples
}

#[test]
fn explode_and_join_round_trip_all_spec_part_iii_examples() {
    let examples = extract_spec_part_iii_examples();
    assert!(
        examples.len() >= 4,
        "expected at least 4 tona blocks in SPEC.md Part III, found {}",
        examples.len()
    );

    for (title, example_src) in &examples {
        let orig_compiled = compile(example_src);
        let orig_errors: Vec<_> = orig_compiled
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(
            orig_errors.is_empty(),
            "original SPEC example '{title}' failed to compile: {orig_errors:?}"
        );
        let orig_graph = orig_compiled.graph.expect("original graph");

        let ws = explode_into_lane_files(example_src)
            .unwrap_or_else(|err| panic!("explode_into_lane_files failed on '{title}': {err}"));
        assert!(
            !ws.lanes.is_empty(),
            "SPEC example '{title}' must produce at least one lane file"
        );
        assert_workspace_canonical(&ws);

        let multi_compiled = ws.to_tona_workspace().compile_full_workspace();
        let multi_errors: Vec<_> = multi_compiled
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(
            multi_errors.is_empty(),
            "multi-file workspace for '{title}' had compile errors: {multi_errors:?}"
        );
        let multi_graph = multi_compiled.graph.expect("multi-file graph");

        let joined = join_lane_files(&ws);
        assert_eq!(
            format_script(&joined),
            joined,
            "joined source for '{title}' must be canonical"
        );
        let joined_compiled = compile(&joined);
        let joined_errors: Vec<_> = joined_compiled
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(
            joined_errors.is_empty(),
            "joined source for '{title}' had compile errors: {joined_errors:?}\njoined:\n{joined}"
        );
        let joined_graph = joined_compiled.graph.expect("joined graph");

        let (orig_rms, _) = render_rms_and_peak(orig_graph, RENDER_SECONDS);
        let (multi_rms, _) = render_rms_and_peak(multi_graph, RENDER_SECONDS);
        let (joined_rms, _) = render_rms_and_peak(joined_graph, RENDER_SECONDS);

        assert!(
            (orig_rms - joined_rms).abs() <= RMS_TOLERANCE,
            "'{title}': original RMS ({orig_rms}) vs joined RMS ({joined_rms}) exceeded {RMS_TOLERANCE}\n--- ORIGINAL ---\n{example_src}\n--- JOINED ---\n{joined}"
        );
        assert!(
            (orig_rms - multi_rms).abs() <= RMS_TOLERANCE,
            "'{title}': original RMS ({orig_rms}) vs multi-file RMS ({multi_rms}) exceeded {RMS_TOLERANCE}\n--- MAIN.TONA ---\n{}",
            ws.main_source
        );
    }
}

#[test]
fn add_rename_delete_and_reorder_lanes_preserve_canonical_workspace() {
    let starter = "\
bpm: 128
root: C3
scale: #minor

kick = Drum(#kick, punch: 0.85)
bass = Saw(cutoff: 320hz, decay: 220ms).lpf(1.2khz, res: 0.4)
kick.duck(bass, amount: 0.6, release: 90ms)

mix {
    kick -2db
    bass -4db pan: -0.1
}

#intro 4bars {
    kick [x _ _ _ x _ _ _]
    bass [C2 _ C2 _ Eb2 _ G2 _]
}

song {
    #intro
}
";
    let ws0 = explode_into_lane_files(starter).expect("explode starter");
    assert_workspace_canonical(&ws0);
    assert_eq!(
        ws0.lanes
            .iter()
            .map(|l| l.track.as_str())
            .collect::<Vec<_>>(),
        ["kick", "bass"]
    );

    // 1. add_lane("lead", "Saw(cutoff: 1.5khz)")
    let ws1 = add_lane(&ws0, "lead", "Saw(cutoff: 1.5khz)").expect("add_lane lead");
    assert_workspace_canonical(&ws1);
    assert!(ws1.main_source.contains("use \"tracks/lead.tona\""));
    let lead_lane = ws1.lane("lead").expect("tracks/lead.tona must exist");
    assert_eq!(lead_lane.path, "tracks/lead.tona");
    assert!(lead_lane.source.contains("lead = Saw(cutoff: 1.5khz)"));

    // Add `.duck(lead)` and modulation cable references in `tracks/kick.tona`
    // so `rename_lane` and `delete_lane` exercise cross-file reference rewriting and stripping.
    let mut ws1_with_refs = ws1.clone();
    let kick_idx = ws1_with_refs
        .lanes
        .iter()
        .position(|l| l.track == "kick")
        .expect("kick lane");
    ws1_with_refs.lanes[kick_idx].source =
        format_script(&ws1_with_refs.lanes[kick_idx].source.replace(
            "kick.duck(bass, amount: 0.6, release: 90ms)",
            r#"kick.duck(bass, lead, amount: 0.6, release: 90ms)
kick.env(release: 80ms) * -200hz -> lead.cutoff"#,
        ));
    assert_workspace_canonical(&ws1_with_refs);

    // 2. rename_lane("lead", "arp")
    let ws2 = rename_lane(&ws1_with_refs, "lead", "arp").expect("rename_lane lead -> arp");
    assert_workspace_canonical(&ws2);
    assert!(ws2.lane("lead").is_none());
    assert!(!ws2.main_source.contains("tracks/lead.tona"));
    assert!(ws2.main_source.contains("use \"tracks/arp.tona\""));
    let kick_after_rename = ws2.lane("kick").expect("kick lane");
    assert!(
        kick_after_rename
            .source
            .contains("kick.duck(\n    bass,\n    arp,\n    amount: 0.6,\n    release: 90ms,\n)"),
        "expected renamed duck target in tracks/kick.tona:\n{}",
        kick_after_rename.source
    );
    assert!(
        kick_after_rename
            .source
            .contains("kick.env(release: 80ms) * -200hz -> arp.cutoff"),
        "expected renamed modulation target in tracks/kick.tona:\n{}",
        kick_after_rename.source
    );
    let arp_lane = ws2.lane("arp").expect("tracks/arp.tona must exist");
    assert_eq!(arp_lane.path, "tracks/arp.tona");
    assert!(arp_lane.source.contains("arp = Saw(cutoff: 1.5khz)"));

    // 3. reorder_lanes(&["arp", "kick", "bass"])
    let new_order = vec!["arp".to_string(), "kick".to_string(), "bass".to_string()];
    let ws3 = reorder_lanes(&ws2, &new_order).expect("reorder_lanes");
    assert_workspace_canonical(&ws3);
    assert_eq!(
        ws3.lanes
            .iter()
            .map(|l| l.track.as_str())
            .collect::<Vec<_>>(),
        ["arp", "kick", "bass"]
    );
    let arp_use_pos = ws3
        .main_source
        .find("use \"tracks/arp.tona\"")
        .expect("arp use");
    let kick_use_pos = ws3
        .main_source
        .find("use \"tracks/kick.tona\"")
        .expect("kick use");
    let bass_use_pos = ws3
        .main_source
        .find("use \"tracks/bass.tona\"")
        .expect("bass use");
    assert!(
        arp_use_pos < kick_use_pos && kick_use_pos < bass_use_pos,
        "use lines in main.tona must follow reordered lane order:\n{}",
        ws3.main_source
    );

    // 4. delete_lane("arp")
    let ws4 = delete_lane(&ws3, "arp").expect("delete_lane arp");
    assert_workspace_canonical(&ws4);
    assert!(ws4.lane("arp").is_none());
    assert!(!ws4.main_source.contains("arp"));
    let kick_after_delete = ws4.lane("kick").expect("kick lane");
    assert!(
        !kick_after_delete.source.contains("arp"),
        "tracks/kick.tona must have all arp references stripped:\n{}",
        kick_after_delete.source
    );
    assert!(
        kick_after_delete
            .source
            .contains("kick.duck(bass, amount: 0.6, release: 90ms)"),
        "tracks/kick.tona must preserve remaining bass duck target:\n{}",
        kick_after_delete.source
    );
    assert_eq!(
        ws4.lanes
            .iter()
            .map(|l| l.track.as_str())
            .collect::<Vec<_>>(),
        ["kick", "bass"]
    );

    // 5. Error conditions on invalid inputs
    assert!(matches!(
        add_lane(&ws4, "BadName", "Saw()"),
        Err(LaneWorkspaceError::InvalidTrackName(_))
    ));
    assert!(matches!(
        add_lane(&ws4, "kick", "Saw()"),
        Err(LaneWorkspaceError::TrackExists(_))
    ));
    assert!(matches!(
        add_lane(&ws4, "pad", "NonExistentSynth()"),
        Err(LaneWorkspaceError::UnknownModule(_))
    ));
    assert!(matches!(
        rename_lane(&ws4, "missing", "pad"),
        Err(LaneWorkspaceError::UnknownTrack(_))
    ));
    assert!(matches!(
        reorder_lanes(&ws4, &["kick".to_string()]),
        Err(LaneWorkspaceError::InvalidLaneOrder)
    ));
    let lane_file = LaneFile {
        track: "kick".to_string(),
        path: "tracks/kick.tona".to_string(),
        source: String::new(),
    };
    assert_eq!(lane_file.track, "kick");
    assert_eq!(lane_file.path, "tracks/kick.tona");
}
