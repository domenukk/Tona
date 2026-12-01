//! `ML.70c` Round-29 Gate R regression suite covering `R29-F01` .. `R29-F06`:
//! - `R29-F01`: Weighted `choose([C4, G4], [0.8, 0.2])`, zero-weight `choose([10, 20], [1.0, 0.0])`,
//!   and variable-backed `choose(pool, weights)` honor cumulative weights across both expression
//!   evaluation and per-trigger pattern scheduling while preserving variadic `choose(Eb3, G3)`.
//! - `R29-F02`: Postfix single-element array indexing `arr[2]` and `arr[idx + 1]` evaluate cleanly
//!   without breaking pattern literals (`lead [C4 E4]`), subdivisions (`x[XX]`), or slices
//!   (`riff[0..4]`), and emit `SEVERITY_ERROR` on negative, non-integer, or out-of-bounds indices.
//! - `R29-F03`: Multi-file lane workspaces preserve non-lane `use "shared/..."` and
//!   `use "stdlib/..."` imports in `main.tona` alongside `use "tracks/*.tona"`.
//! - `R29-F04`: Strict diagnostics reject out-of-range `rand(...)` constructor bounds and invalid
//!   elements inside variable-backed `choose(pool_var)` pools across melodic steps, units, numeric
//!   ranges, and `#tag` domains.
//! - `R29-F05`: Step-sequenced parameter automation (`lead.lpf#0.cutoff [...]`,
//!   `lead.lpf#3.cutoff [...]`) validates 1-based `#N` stage selectors and emits `SEVERITY_ERROR`
//!   on `#0` or out-of-bounds stages.
//! - `R29-F06`: `explode_into_lane_files` -> `join_lane_files` preserves canonical `SPEC.md` §2/§18
//!   intra-group line spacing and `=` alignment for a byte-identical lossless round-trip.

use std::path::Path;

use tonalang::{
    compile, compile_file,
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
const FREQ_TOL_HZ: f32 = 1.5;
const MIDI_TOL: f64 = 1.0e-3;

const MIDI_EB3: f64 = 51.0;
const MIDI_G3: f64 = 55.0;
const MIDI_C4: f64 = 60.0;
const MIDI_G4: f64 = 67.0;

const EXPECTED_CUTOFF_400HZ: f32 = 400.0;
const MIN_WEIGHTED_C4_HITS: usize = 80;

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
fn count_target_pitch(graph: &CompiledGraph, target: &str, expected_midi: f64) -> usize {
    graph
        .events
        .iter()
        .filter(|ev| {
            ev.target_id == target
                && ev.event_type == "note_on"
                && ev
                    .params
                    .get("note")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|m| (m - expected_midi).abs() < MIDI_TOL)
        })
        .count()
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

#[must_use]
fn read_runtime_node_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let id = rt
        .name_to_node_id
        .get(node_name)
        .copied()
        .or_else(|| {
            rt.name_to_node_id
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(node_name))
                .map(|(_, &nid)| nid)
        })
        .unwrap_or_else(|| panic!("Missing node '{node_name}'"));
    let dense = *rt
        .context
        .state
        .node_id_to_dense
        .get(&id)
        .unwrap_or_else(|| panic!("Missing dense slot for '{node_name}'"));
    let node = rt
        .context
        .state
        .nodes
        .get(dense)
        .and_then(Option::as_ref)
        .unwrap_or_else(|| panic!("Missing live node for '{node_name}'"));
    node.get_parameter(param)
        .and_then(|val| val.as_control())
        .unwrap_or(f32::NAN)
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
fn r29_f01_weighted_choose_literal_and_variable_pools_across_expressions_and_scheduling() {
    let src = "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\n\
        pool_nums = [10, 20]\n\
        pool_notes = [C4, G4]\n\
        zero_second = [1.0, 0.0]\n\
        skew_weights = [0.8, 0.2]\n\
        assert_eq(choose([10, 20], [1.0, 0.0]), 10)\n\
        assert_eq(choose([10, 20], [1.0, 0.0]), 10)\n\
        assert_eq(choose([10, 20], [1.0, 0.0]), 10)\n\
        assert_eq(choose([10, 20], [1.0, 0.0]), 10)\n\
        assert_eq(choose(pool_nums, zero_second), 10)\n\
        assert_eq(choose(pool_nums, zero_second), 10)\n\
        assert_eq(choose(pool_nums, zero_second), 10)\n\
        assert_eq(choose(pool_nums, zero_second), 10)\n\
        w_lead = Saw(cutoff: 900hz)\n\
        z_lead = Saw(cutoff: 900hz)\n\
        vz_lead = Saw(cutoff: 900hz)\n\
        var2_lead = Saw(cutoff: 900hz)\n\
        #s 32bars {\n\
            w_lead [choose([C4, G4], [0.8, 0.2]) choose([C4, G4], [0.8, 0.2]) choose(pool_notes, skew_weights) choose([C4, G4], [0.8, 0.2])]\n\
            z_lead [choose([C4, G4], [1.0, 0.0]) choose([C4, G4], [1.0, 0.0]) _ _]\n\
            vz_lead [choose(pool_notes, zero_second) choose(pool_notes, zero_second) _ _]\n\
            var2_lead [choose(Eb3, G3) _ _ _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);

    let w_c4 = count_target_pitch(&graph, "w_lead", MIDI_C4);
    let w_g4 = count_target_pitch(&graph, "w_lead", MIDI_G4);
    let z_g4 = count_target_pitch(&graph, "z_lead", MIDI_G4);
    let vz_g4 = count_target_pitch(&graph, "vz_lead", MIDI_G4);
    let var_eb3 = count_target_pitch(&graph, "var2_lead", MIDI_EB3);
    let var_g3 = count_target_pitch(&graph, "var2_lead", MIDI_G3);

    assert_eq!(z_g4, 0, "Zero-weight literal item must never be selected");
    assert_eq!(
        vz_g4, 0,
        "Zero-weight variable-pool item must never be selected"
    );
    assert!(
        w_c4 >= MIN_WEIGHTED_C4_HITS && w_g4 > 0,
        "Expected ~80/20 skew across 128 triggers, got C4={w_c4}, G4={w_g4}"
    );
    assert!(
        var_eb3 > 0 && var_g3 > 0,
        "2-arg variadic choose(Eb3, G3) must sample both notes, got Eb3={var_eb3}, G3={var_g3}"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_finite_block(&mut rt, FRAMES_SHORT_BLOCK);
}

#[test]
fn r29_f02_postfix_array_single_index_and_bounds_diagnostics() {
    let pos_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        arr = [100hz, 200hz, 400hz]\n\
        idx = 1\n\
        picked = arr[2]\n\
        expr_picked = arr[idx + 1]\n\
        nested = [[10, 20], [30, 40]]\n\
        riff = [C4 E4 F4 G4  A4 B4 C5 D5]\n\
        assert_eq(picked, 400hz)\n\
        assert_eq(expr_picked, 400hz)\n\
        assert_eq(nested[1][0], 30)\n\
        s = Saw(cutoff: arr[2])\n\
        d = Drum(#hat, decay: 60ms)\n\
        #p 1bar {\n\
            s [C4 _ E4 _]\n\
            d [x[XX] _ x _]\n\
        }\n\
        #q 1bar {\n\
            s riff[0..4]\n\
        }\n\
        song {\n\
            #p\n\
            #q\n\
        }\n";
    let graph = compile_clean_graph(pos_src);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let cutoff = read_runtime_node_param(&rt, "s", "cutoff");
    assert!(
        (cutoff - EXPECTED_CUTOFF_400HZ).abs() <= FREQ_TOL_HZ,
        "Saw(cutoff: arr[2]) expected 400 Hz, got {cutoff}"
    );
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(rms > MIN_AUDIBLE_RMS, "Expected audible output, got {rms}");

    let neg_cases = [
        "arr = [100hz, 200hz, 400hz]\nx = arr[3]\n",
        "arr = [100hz, 200hz, 400hz]\ni = -1\nx = arr[i]\n",
        "arr = [100hz, 200hz, 400hz]\nx = arr[1.5]\n",
        "not_arr = 42\nx = not_arr[0]\n",
    ];
    for snippet in neg_cases {
        let full = format!(
            "bpm: 120\n{snippet}s = Saw()\n#p 1bar {{\n    s [C4]\n}}\nsong {{\n    #p\n}}\n"
        );
        assert!(
            has_error_diagnostic(&full),
            "Invalid array index `{snippet}` must emit SEVERITY_ERROR"
        );
    }
}

#[test]
fn r29_f03_lane_workspace_preserves_non_lane_stdlib_and_shared_use_imports_in_main() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let ws_dir = tmp.path().join("ws_main_imports");
    let main_src = "bpm: 124\nroot: C3\nscale: #minor\n\n\
        use \"stdlib/instruments/plucks.tona\"\n\
        use \"shared/constants.tona\"\n\
        use \"tracks/lead.tona\"\n\n\
        assert_eq(SHARED_CUT, 680hz)\n\
        bus_pad = StaccatoLadderPluck { cutoff: SHARED_CUT }\n\n\
        #verse 2bars {\n\
            bus_pad [C4 _ G4 _  Eb4 _ Bb3 _]\n\
        }\n\n\
        song {\n\
            #verse\n\
        }\n";
    let shared_src = "SHARED_CUT = 680hz\n";
    let lead_src = "lead = Saw(cutoff: 900hz)\n\n\
        #verse {\n\
            lead [C3 _ Eb3 _  G3 _ C4 _]\n\
        }\n";
    write_workspace_files(
        &ws_dir,
        main_src,
        &[
            ("shared/constants.tona", shared_src),
            ("tracks/lead.tona", lead_src),
        ],
    );

    let res = compile_file(&ws_dir.join("main.tona"));
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Lane workspace with stdlib + shared/constants.tona imports emitted diagnostics: {issues:?}"
    );
    let graph = res.graph.expect("compiled lane workspace graph");
    let bus_notes = graph
        .events
        .iter()
        .filter(|ev| ev.target_id == "bus_pad" && ev.event_type == "note_on")
        .count();
    let lead_notes = graph
        .events
        .iter()
        .filter(|ev| ev.target_id == "lead" && ev.event_type == "note_on")
        .count();
    assert!(bus_notes > 0 && lead_notes > 0);

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(rms > MIN_AUDIBLE_RMS, "Expected audible output, got {rms}");
}

#[test]
fn r29_f04_strict_diagnostics_on_ctor_rand_bounds_and_variable_choose_pools() {
    let neg_cases = [
        "lead = Saw(cutoff: rand(300hz, 999khz))\n#s 1bar {\n    lead [C4]\n}\n",
        "lead = Saw(cutoff: rand(300hz, 50ms))\n#s 1bar {\n    lead [C4]\n}\n",
        "pool_with_bad = [C4, kick]\nlead = Saw()\n#s 1bar {\n    lead [choose(pool_with_bad) _ _ _]\n}\n",
        "pool_bad_unit = [300hz, 50ms]\nlead = Saw()\n#s 1bar {\n    lead [C4(cutoff: choose(pool_bad_unit)) _ _ _]\n}\n",
        "pool_bad_range = [300hz, 999khz]\nlead = Saw()\n#s 1bar {\n    lead [C4(cutoff: choose(pool_bad_range)) _ _ _]\n}\n",
        "pool_bad_wave = [#saw, #bogus_wave]\nlead = Saw(waveform: choose(pool_bad_wave))\n#s 1bar {\n    lead [C4]\n}\n",
    ];
    for body in neg_cases {
        let full = format!("bpm: 120\n{body}song {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&full),
            "Invalid stochastic param/pool `{body}` must emit SEVERITY_ERROR"
        );
    }

    let pos = "bpm: 120\nseed: 5\n\
        pool_ok_notes = [C4, E4, G4]\n\
        pool_ok_cuts = [300hz, 1.2khz]\n\
        pool_ok_waves = [#saw, #square]\n\
        lead = Saw(waveform: choose(pool_ok_waves), cutoff: rand(300hz, 1.5khz))\n\
        #s 1bar {\n\
            lead [choose(pool_ok_notes) C4(cutoff: choose(pool_ok_cuts)) _ _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    assert!(!compile_clean_graph(pos).nodes.is_empty());
}

#[test]
fn r29_f05_step_sequenced_param_automation_rejects_stage_zero_and_oob_stages() {
    let neg_cases = [
        "lead = Saw().lpf(800hz).lpf(2khz)\n#s 1bar {\n    lead.lpf#0.cutoff [400hz 800hz 1.6khz 3.2khz]\n    lead [C4]\n}\n",
        "lead = Saw().lpf(800hz).lpf(2khz)\n#s 1bar {\n    lead.lpf#3.cutoff [400hz 800hz 1.6khz 3.2khz]\n    lead [C4]\n}\n",
        "lead = Saw().lpf(800hz).lpf(2khz)\n#s 1bar {\n    lead.bogus_stage.cutoff [400hz 800hz]\n    lead [C4]\n}\n",
    ];
    for body in neg_cases {
        let full = format!("bpm: 120\n{body}song {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&full),
            "Invalid step-sequenced stage target `{body}` must emit SEVERITY_ERROR"
        );
    }

    let pos = "bpm: 120\n\
        lead = Saw().lpf(cutoff: 800hz).lpf(cutoff: 2khz)\n\
        #s 1bar {\n\
            lead.res [0 0.8]\n\
            lead.lpf#1.cutoff [400hz 800hz 1.2khz 1.6khz]\n\
            lead.lpf#2.cutoff [1.5khz 2khz 2.5khz 3khz]\n\
            lead [C4 E4 G4 B4]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    assert!(!compile_clean_graph(pos).nodes.is_empty());
}

#[test]
fn r29_f06_explode_and_join_lane_files_lossless_canonical_roundtrip() {
    let single_src = tona_fmt(
        "bpm: 126\nroot: F2\nscale: #minor\n\n\
         kick = Drum(#kick, decay: 200ms)\n\
         bass = Saw(cutoff: 380hz, res: 0.35).saturate(0.2)\n\n\
         mix {\n\
             kick -2db\n\
             bass -4db\n\
         }\n\n\
         #groove 2bars {\n\
             kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
             bass [F1 _ F1 _  Ab1 _ C2 _  F1 _ F1 _  Eb1 _ C1 _]\n\
         }\n\n\
         song {\n\
             #groove\n\
             bass.cutoff  1: 380hz  2: 1.1khz\n\
         }\n",
    );

    let exploded = explode_into_lane_files(&single_src).expect("explode_into_lane_files");
    assert_eq!(
        tona_fmt(&exploded.main_source),
        exploded.main_source,
        "exploded main.tona must already be canonical without intra-group blank lines:\n{}",
        exploded.main_source
    );

    let tmp = tempfile::tempdir().expect("create tempdir");
    let round_dir = tmp.path().join("ws_roundtrip");
    let lane_pairs: Vec<(&str, &str)> = exploded
        .lanes
        .iter()
        .map(|lane| (lane.path.as_str(), lane.source.as_str()))
        .collect();
    write_workspace_files(&round_dir, &exploded.main_source, &lane_pairs);

    let ws_res = compile_file(&round_dir.join("main.tona"));
    let issues: Vec<String> = ws_res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("{:?}: {}", d.code, d.message))
        .collect();
    assert!(
        issues.is_empty() && ws_res.graph.is_some(),
        "Exploded workspace failed to compile cleanly: {issues:?}"
    );

    let joined = join_lane_files(&exploded);
    assert_eq!(tona_fmt(&joined), joined, "joined output must be canonical");
    assert_eq!(
        joined, single_src,
        "join_lane_files(explode_into_lane_files(s)) must equal canonical single_src"
    );
}
