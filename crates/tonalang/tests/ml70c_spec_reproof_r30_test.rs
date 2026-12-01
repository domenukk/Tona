//! `ML.70c` Round-30 Gate R regression suite covering `R30-F01` .. `R30-F06`:
//! - `R30-F01`: Step parameter locks (`C4(cutoff: choose(...))` and `C4(cutoff: rand(...))`)
//!   re-roll per scheduled trigger rather than baking a single static parameter value at array
//!   construction time.
//! - `R30-F02`: Weighted `choose(items, weights)` rejects mismatched lengths, negative weights,
//!   non-finite (`NaN`) weights, and zero-sum weight arrays with `SEVERITY_ERROR`.
//! - `R30-F03`: `tona-fmt` (`format_script`) preserves comma-separated expression arrays (`>= 17`
//!   elements without injecting `| ` pattern bar pipes or `  ` beat spaces) and glued postfix
//!   index/slice expressions (`arr[idx_a + idx_b + idx_c]`, `matrix[1][0]`, `riff[1..4][2]`).
//! - `R30-F04`: Multi-file `tracks/<track>.tona` lane workspaces resolve file-relative
//!   `use "../..."` and `use "./..."` imports alongside workspace-root-relative `use "shared/..."`.
//! - `R30-F05`: `explode_into_lane_files` -> `join_lane_files` achieves a lossless canonical
//!   round-trip across `harmony`, `preset`-instantiated tracks (`WarmPad { cutoff: 1.6khz }`),
//!   `Bus` `mix` row ordering, `#section` track order, and intra-group blank lines.
//! - `R30-F06`: Step-sequenced parameter automation arrays validate 1-dot (`lead.cutoff [...]`,
//!   `d.cutoff [...]`) and multi-dot (`lead.lpf#2.cutoff [...]`) targets, physical units, parameter
//!   ranges, and `#tag` enum domains.

use std::{collections::BTreeSet, path::Path};

use tonalang::{
    compile, compile_file, format_script,
    formatter::tona_fmt,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{explode_into_lane_files, join_lane_files},
};

const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_BAR_120BPM: usize = 96_000;
const FRAMES_SHORT_BLOCK: usize = 4_096;

const MIN_AUDIBLE_RMS: f32 = 1.0e-3;
const PARAM_TOL_F64: f64 = 1.0e-3;
const CUTOFF_400HZ: f64 = 400.0;
const CUTOFF_2000HZ: f64 = 2_000.0;
const QUANTIZE_CENTS_SCALE: f64 = 100.0;
const MIN_DISTINCT_RAND_TRIGGERS: usize = 2;

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings, got: {issues:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

#[must_use]
fn collect_locked_cutoffs(graph: &CompiledGraph, target: &str) -> Vec<f64> {
    let mut vals: Vec<f64> = graph
        .events
        .iter()
        .filter(|ev| ev.target_id == target && ev.event_type == "automate")
        .filter(|ev| {
            ev.params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                == Some("cutoff")
        })
        .filter_map(|ev| ev.params.get("to").and_then(serde_json::Value::as_f64))
        .collect();
    if vals.is_empty() {
        vals = graph
            .events
            .iter()
            .filter(|ev| ev.target_id == target && ev.event_type == "note_on")
            .filter_map(|ev| ev.params.get("cutoff").and_then(serde_json::Value::as_f64))
            .collect();
    }
    vals
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    let rms_ch = |samples: &[f32]| -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum_sq / (samples.len() as f64)).sqrt() as f32
    };
    rms_ch(&stereo.0).max(rms_ch(&stereo.1))
}

fn assert_finite_block(rt: &mut AudioRuntime, frames: usize) {
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|s| s.is_finite()),
        "Expected finite stereo block"
    );
}

fn write_workspace_files(root: &Path, main_src: &str, files: &[(&str, &str)]) {
    std::fs::create_dir_all(root.join("tracks")).expect("create tracks dir");
    std::fs::write(root.join("main.tona"), main_src).expect("write main.tona");
    for (rel_path, content) in files {
        let full = root.join(rel_path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(full, content).expect("write workspace file");
    }
}

#[test]
fn r30_f01_step_parameter_locks_reroll_choose_and_rand_per_trigger() {
    let src = "bpm: 120\nseed: 23\nmastering: #raw\nautomix: off\n\
        pool_cuts = [400hz, 2khz]\n\
        only_second = [0.0, 1.0]\n\
        even_weights = [0.5, 0.5]\n\
        lock_det = Saw(cutoff: 900hz)\n\
        lock_var = Saw(cutoff: 900hz)\n\
        lock_reroll = Saw(cutoff: 900hz)\n\
        lock_rand = Saw(cutoff: 900hz)\n\
        #s 16bars {\n\
            lock_det [C4(cutoff: choose([400hz, 2khz], [0.0, 1.0])) _ _ _]\n\
            lock_var [C4(cutoff: choose(pool_cuts, only_second)) _ _ _]\n\
            lock_reroll [C4(cutoff: choose([400hz, 2khz], even_weights)) _ _ _]\n\
            lock_rand [C4(cutoff: rand(400hz, 2khz)) _ _ _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);

    for tgt in ["lock_det", "lock_var"] {
        let cuts = collect_locked_cutoffs(&graph, tgt);
        let any_400 = cuts
            .iter()
            .any(|&c| (c - CUTOFF_400HZ).abs() < PARAM_TOL_F64);
        let count_2k = cuts
            .iter()
            .filter(|&&c| (c - CUTOFF_2000HZ).abs() < PARAM_TOL_F64)
            .count();
        assert!(
            !cuts.is_empty() && !any_400 && count_2k > 0,
            "Expected {tgt} to lock exclusively 2kHz, got {cuts:?}"
        );
    }

    let reroll_cuts = collect_locked_cutoffs(&graph, "lock_reroll");
    let count_400 = reroll_cuts
        .iter()
        .filter(|&&c| (c - CUTOFF_400HZ).abs() < PARAM_TOL_F64)
        .count();
    let count_2k = reroll_cuts
        .iter()
        .filter(|&&c| (c - CUTOFF_2000HZ).abs() < PARAM_TOL_F64)
        .count();
    assert!(
        count_400 > 0 && count_2k > 0,
        "Step-lock choose([400hz, 2khz], [0.5, 0.5]) must re-roll per trigger across 16 bars, got 400Hz={count_400}, 2kHz={count_2k}"
    );

    let rand_cuts = collect_locked_cutoffs(&graph, "lock_rand");
    assert!(
        rand_cuts
            .iter()
            .all(|&c| (CUTOFF_400HZ..=CUTOFF_2000HZ).contains(&c)),
        "Step-lock rand(400hz, 2khz) produced out-of-bounds value: {rand_cuts:?}"
    );
    let distinct_rand: BTreeSet<u64> = rand_cuts
        .iter()
        .map(|&c| (c * QUANTIZE_CENTS_SCALE).round() as u64)
        .collect();
    assert!(
        distinct_rand.len() >= MIN_DISTINCT_RAND_TRIGGERS,
        "Step-lock rand(400hz, 2khz) baked a single static cutoff across 16 bars: {rand_cuts:?}"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_finite_block(&mut rt, FRAMES_SHORT_BLOCK);
}

#[test]
fn r30_f02_weighted_choose_rejects_mismatched_lengths_and_negative_zero_nan_weights() {
    let invalid_cases = [
        "lead = Saw()\n#s 1bar {\n    lead [choose([C4, E4, G4], [0.8, 0.2]) _ _ _]\n}\n",
        "pool = [C4, E4, G4]\nw = [0.8, 0.2]\nlead = Saw()\n#s 1bar {\n    lead [choose(pool, w) _ _ _]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead [choose([C4, G4], [-1.0, 0.0]) _ _ _]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead [choose([C4, G4], [-0.5, 1.0]) _ _ _]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead [choose([C4, G4], [0.0, 0.0]) _ _ _]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead [choose([C4, G4], [0.0 / 0.0, 1.0]) _ _ _]\n}\n",
        "x = choose([10, 20, 30], [0.5, 0.5])\nlead = Saw()\n#s 1bar {\n    lead [C4]\n}\n",
    ];
    for body in invalid_cases {
        let full = format!("bpm: 120\n{body}song {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&full),
            "Invalid weighted choose `{body}` must emit SEVERITY_ERROR"
        );
    }

    let valid_src = "bpm: 120\nseed: 11\n\
        pool = [C4, E4, G4]\n\
        w = [0.5, 0.3, 0.2]\n\
        lead = Saw()\n\
        #s 1bar {\n\
            lead [choose(pool, w) choose([C4, G4], [1.0, 0.0]) _ _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    assert!(!compile_clean_graph(valid_src).nodes.is_empty());
}

#[test]
fn r30_f03_tona_fmt_preserves_comma_arrays_and_postfix_index_slice_expressions() {
    let raw_src = "bpm: 120\n\n\
        fn make_arr() {\n    return [100hz, 200hz, 400hz]\n}\n\
        fn pick_cell(m, r, c) {\n    return m[r][c]\n}\n\n\
        arr = [10, 20, 30]\n\
        matrix = [[10, 20], [30, 40]]\n\
        lut20 = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19]\n\
        riff = [C4 E4 F4 G4  A4 B4 C5 D5]\n\
        idx_a = 0\n\
        idx_b = 1\n\
        idx_c = 1\n\
        val_x = arr[2]\n\
        y = matrix[1][0]\n\
        elem_19 = lut20[19]\n\
        z = riff[1..4][2]\n\
        w = (make_arr())[2]\n\
        q = arr[idx_a + idx_b + idx_c]\n\
        p = pick_cell(matrix, 1, 0)\n\
        assert_eq(val_x, 30)\n\
        assert_eq(y, 30)\n\
        assert_eq(elem_19, 19)\n\
        assert_eq(w, 400hz)\n\
        assert_eq(q, 30)\n\
        assert_eq(p, 30)\n\n\
        hats = Drum(#hat_closed, decay: 55ms)\n\
        lead = Saw(cutoff: w)\n\n\
        #s 1bar {\n    hats [x[XX] _ x _]\n    lead [z _ E4 _]\n}\n\n\
        song {\n    #s\n}\n";

    assert!(!compile_clean_graph(raw_src).nodes.is_empty());

    let fmt1 = format_script(raw_src);
    let fmt2 = format_script(&fmt1);
    assert_eq!(fmt1, fmt2, "format_script must be idempotent");

    for expected_substr in [
        "[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19]",
        "arr[2]",
        "matrix[1][0]",
        "lut20[19]",
        "riff[1..4][2]",
        "(make_arr())[2]",
        "m[r][c]",
        "arr[idx_a + idx_b + idx_c]",
        "hats [x[XX] _ x _]",
    ] {
        assert!(
            fmt1.contains(expected_substr),
            "format_script corrupted `{expected_substr}`:\n{fmt1}"
        );
    }
    assert!(
        !fmt1.contains("| 16,"),
        "format_script must never inject pattern bar pipe `| ` into comma array:\n{fmt1}"
    );
    assert!(!compile_clean_graph(&fmt1).nodes.is_empty());
}

#[test]
fn r30_f04_lane_workspace_resolves_file_relative_use_imports_inside_track_files() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let shared_src = "SHARED_CUT = 720hz\n";
    let local_helper_src = "LEAD_RES = 0.35\n";
    let main_src = "bpm: 124\nroot: C3\nscale: #minor\n\n\
        use \"tracks/lead.tona\"\n\n\
        #verse 2bars {\n}\n\n\
        song {\n    #verse\n}\n";
    let lead_rel_src = "use \"../shared/constants.tona\"\n\
        use \"./lead_helper.tona\"\n\n\
        lead = Saw(cutoff: SHARED_CUT, res: LEAD_RES)\n\n\
        #verse {\n    lead [C3 _ Eb3 _  G3 _ C4 _]\n}\n";

    let ws_rel = tmp.path().join("ws_rel");
    write_workspace_files(
        &ws_rel,
        main_src,
        &[
            ("shared/constants.tona", shared_src),
            ("tracks/lead_helper.tona", local_helper_src),
            ("tracks/lead.tona", lead_rel_src),
        ],
    );

    let res = compile_file(&ws_rel.join("main.tona"));
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Lane workspace relative `use \"../shared/constants.tona\"` emitted diagnostics: {issues:?}"
    );
    let graph = res.graph.expect("compiled lane workspace graph");
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(rms > MIN_AUDIBLE_RMS, "Expected audible output, got {rms}");
}

#[test]
fn r30_f05_explode_and_join_lane_files_roundtrips_preset_tracks_bus_mix_and_harmony() {
    let raw_torture = "// Round-30 Lane Roundtrip Torture\n\
        bpm: 126\n\
        root: F2\n\
        scale: #minor\n\
        harmony [i:1bar  bVI:1bar]\n\n\
        preset WarmPad = PolySynth(waveform: #pad, voices: 6).chorus(mix: 0.3)\n\
        macro energy = 0.5 { lead.lpf#1.cutoff: 500hz..3khz }\n\n\
        kick = Drum(#kick, decay: 200ms)\n\
        lead = Saw(cutoff: 2khz)\n\
            .lpf(900hz, res: 0.35)\n\
            .lpf(2.4khz, res: 0.25)\n\
            .chorus(mix: 0.25)\n\
            .reverb(mix: 0.2)\n\
        keys = WarmPad { cutoff: 1.6khz }\n\
        space = Bus().reverb(room: 0.85)\n\n\
        kick.duck(lead, amount: 0.7, release: 80ms)\n\n\
        mix {\n\
            kick   -2db\n\
            lead   -5db   space: -12db\n\
            keys   -7db   space: -8db\n\
            space  -6db\n\
        }\n\n\
        #intro 2bars {\n\
            keys harmony\n\
        }\n\n\
        #drop 2bars {\n\
            kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            keys harmony\n\
            lead.follow(harmony, [1 _ 3 5  _ 5 3 _  1 _ 3 5  _ 7 5 _])\n\
        }\n\n\
        song {\n\
            #intro\n\
            #drop\n\
            marker 3 \"Drop In\"\n\
            loop 3..5\n\
            lead.lpf#1.cutoff  3: 600hz  5: 2.8khz\n\
        }\n\n\
        live {\n\
            launch: 1bar\n\
            #intro  then #drop\n\
            #drop   then stop\n\
        }\n";

    let canon_single = tona_fmt(raw_torture);
    assert_eq!(tona_fmt(&canon_single), canon_single);
    let single_graph = compile_clean_graph(&canon_single);

    let exploded = explode_into_lane_files(&canon_single).expect("explode_into_lane_files");
    assert!(
        exploded.lanes.iter().any(|l| l.path == "tracks/keys.tona"),
        "Preset-instantiated `keys = WarmPad {{ cutoff: 1.6khz }}` must be extracted to tracks/keys.tona, got lanes: {:?}",
        exploded.lanes.iter().map(|l| &l.path).collect::<Vec<_>>()
    );
    assert_eq!(
        tona_fmt(&exploded.main_source),
        exploded.main_source,
        "exploded.main_source must be canonical:\n{}",
        exploded.main_source
    );
    for lane in &exploded.lanes {
        assert_eq!(
            tona_fmt(&lane.source),
            lane.source,
            "lane `{}` must be canonical:\n{}",
            lane.path,
            lane.source
        );
    }
    assert!(
        exploded
            .to_tona_workspace()
            .ownership_diagnostics()
            .is_empty(),
        "exploded workspace must emit 0 ownership diagnostics"
    );

    let tmp = tempfile::tempdir().expect("create tempdir");
    let disk_dir = tmp.path().join("torture_ws");
    let lane_pairs: Vec<(&str, &str)> = exploded
        .lanes
        .iter()
        .map(|l| (l.path.as_str(), l.source.as_str()))
        .collect();
    write_workspace_files(&disk_dir, &exploded.main_source, &lane_pairs);
    let disk_res = compile_file(&disk_dir.join("main.tona"));
    let disk_issues: Vec<String> = disk_res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("{:?}: {}", d.code, d.message))
        .collect();
    assert!(
        disk_issues.is_empty(),
        "On-disk exploded workspace emitted diagnostics: {disk_issues:?}"
    );
    let disk_graph = disk_res.graph.expect("compiled exploded workspace graph");
    let single_notes = single_graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .count();
    let disk_notes = disk_graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .count();
    assert_eq!(single_notes, disk_notes);

    let joined = join_lane_files(&exploded);
    assert_eq!(tona_fmt(&joined), joined);
    assert_eq!(joined, canon_single);
}

#[test]
fn r30_f06_step_sequenced_param_arrays_validate_units_ranges_tags_and_single_dot_targets() {
    let neg_cases = [
        "lead = Saw()\n#s 1bar {\n    lead.cutoff [400hz 50ms]\n    lead [C4]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead.cutoff [400hz 999khz]\n    lead [C4]\n}\n",
        "lead = Saw().lpf(800hz).lpf(2khz)\n#s 1bar {\n    lead.lpf#2.cutoff [400hz 50ms]\n    lead [C4]\n}\n",
        "lead = Saw().lpf(800hz).lpf(2khz)\n#s 1bar {\n    lead.lpf#2.cutoff [400hz 999khz]\n    lead [C4]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead.waveform [#saw #bogus_wave]\n    lead [C4]\n}\n",
        "d = Drum(#kick)\n#s 1bar {\n    d.cutoff [400hz 800hz]\n    d [X _ _ _]\n}\n",
        "lead = Saw().lpf(800hz).lpf(2khz)\n#s 1bar {\n    lead.lpf#0.cutoff [400hz 800hz]\n    lead [C4]\n}\n",
        "lead = Saw().lpf(800hz).lpf(2khz)\n#s 1bar {\n    lead.lpf#3.cutoff [400hz 800hz]\n    lead [C4]\n}\n",
    ];
    for body in neg_cases {
        let full = format!("bpm: 120\n{body}song {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&full),
            "Invalid step-sequenced parameter array `{body}` must emit SEVERITY_ERROR"
        );
    }

    let pos_src = "bpm: 120\n\
        lead = Saw().lpf(cutoff: 800hz).lpf(cutoff: 2khz)\n\
        #s 1bar {\n\
            lead.cutoff [400hz _ 1.2khz ~]\n\
            lead.waveform [#saw #square]\n\
            lead.lpf#2.cutoff [400hz * 2 2khz * 2]\n\
            lead [C4 E4 G4 B4]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    assert!(!compile_clean_graph(pos_src).nodes.is_empty());
}
