//! `ML.70c` Round-28 Gate R regression suite covering `R28-F01` .. `R28-F08`:
//! - `R28-F01`: Canonical `SPEC.md` §5.1 variadic `choose(Eb3, G3)` preserves all options
//!   (and 1-arg array variables) and validates every choice on melodic tracks.
//! - `R28-F02`: `tona_fmt` / `tona_fmt_fix` preserves string literals inside `[...]` arrays
//!   without beat double-spacing or `.` -> `_` mutation, and formats `"""..."""` idempotently.
//! - `R28-F03`: `compile_file` / `compile_with_base_dir` merges `tracks/*.tona` lane workspace
//!   sections, `mix`, and `song` blocks and enforces all 4 `SPEC.md` §17.1 ownership diagnostics.
//! - `R28-F04`: Non-callable invocations (`(42)(1)`, `("hello")(1)`, `num_v = 42; num_v(1)`)
//!   emit `SEVERITY_ERROR`.
//! - `R28-F05`: Wrong-arity and unknown/duplicate keyword-argument calls on user functions,
//!   lambdas, and curried closures emit `SEVERITY_ERROR`.
//! - `R28-F06`: `SPEC.md` §6 `p[a..b]` pattern slice range supports variable and expression
//!   bounds (`riff[idx_a..idx_b]`, `riff[(idx_a + 1)..(idx_b + 1)]`) while keeping `[C4 .. E4]`
//!   rest removal errors intact.
//! - `R28-F07`: Out-of-range `0`-indexed stage selector (`lpf#0`) is rejected with
//!   `SEVERITY_ERROR` across preset overrides, track copies, and section parameter assignments.
//! - `R28-F08`: `choose(...)` and `rand(...)` inside step parameter locks and constructor args
//!   validate units, numeric parameter bounds, and `#tag` domains across all branches.

use std::path::Path;

use tonalang::{
    compile, compile_file, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_BAR_120BPM: usize = 96_000;
const FRAMES_SHORT_BLOCK: usize = 4_096;
const MAX_CHAIN_HOPS: usize = 12;

const MIN_AUDIBLE_RMS: f32 = 1.0e-3;
const FREQ_TOL_HZ: f32 = 1.5;
const MIDI_EB3: f64 = 51.0;
const MIDI_G3: f64 = 55.0;
const MIDI_TOL: f64 = 1.0e-3;

const EXPECTED_LPF1_500HZ: f32 = 500.0;
const EXPECTED_LPF2_2000HZ: f32 = 2_000.0;
const EXPECTED_LPF1_800HZ: f32 = 800.0;
const EXPECTED_LPF2_1500HZ: f32 = 1_500.0;
const EXPECTED_TWO_STAGES: usize = 2;
const EXPECTED_SLICE_NOTES_TWO_BARS: usize = 32;
const MIDI_D4: f64 = 62.0;
const MIDI_E5: f64 = 76.0;
const BEAT_FOUR: f64 = 4.0;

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
fn has_diagnostic_code(source: &str, code: DiagnosticCode) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR && d.code == Some(code))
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
fn collect_fx_stages(graph: &CompiledGraph, track_root: &str, mod_substr: &str) -> Vec<String> {
    let needle = mod_substr.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut cur = track_root.to_string();
    for _ in 0..MAX_CHAIN_HOPS {
        let next_opt = graph
            .connections
            .iter()
            .find(|c| {
                c.source_id == cur
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && !matches!(c.target_id.as_str(), "out" | "master" | "master_limiter")
                    && !c.target_id.ends_with("_filter")
            })
            .or_else(|| {
                graph.connections.iter().find(|c| {
                    c.source_id == cur
                        && !c.is_modulation
                        && c.target_param.is_none()
                        && !matches!(c.target_id.as_str(), "out" | "master" | "master_limiter")
                })
            })
            .map(|c| c.target_id.clone());
        let Some(next) = next_opt else {
            break;
        };
        if let Some(cfg) = graph.nodes.get(&next) {
            let mt = cfg.module_type.to_ascii_lowercase();
            let matches_filter_alias = needle == "filter"
                && (mt.contains("pass")
                    || mt.contains("svf")
                    || mt.contains("zdf")
                    || mt.contains("ladder"));
            if mt.contains(&needle) || matches_filter_alias {
                found.push(next.clone());
            }
        }
        cur = next;
    }
    found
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

fn write_workspace_case(root: &Path, main_src: &str, tracks: &[(&str, &str)]) {
    let tracks_dir = root.join("tracks");
    std::fs::create_dir_all(&tracks_dir).expect("create tracks dir");
    std::fs::write(root.join("main.tona"), main_src).expect("write main.tona");
    for (rel_path, content) in tracks {
        std::fs::write(root.join(rel_path), content).expect("write track lane file");
    }
}

#[test]
fn r28_f01_variadic_choose_preserves_all_options_and_validates_melodic_steps() {
    let src = "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n\
        pool = [Eb3, G3]\n\
        lead = Saw(cutoff: 800hz)\n\
        alt_lead = Saw(cutoff: 900hz)\n\
        drums_t = Drum(decay: 200ms)\n\
        #s 8bars {\n\
            lead [choose(Eb3, G3) C4(cutoff: choose(400hz, 1.2khz)) _ E4]\n\
            alt_lead [choose(pool) _ _ _]\n\
            drums_t [kick(decay: choose(120ms, 350ms)) _ snare(gain: choose(-6db, 0db)) _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);

    let count_pitch = |target: &str, expected_midi: f64| -> usize {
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
    };

    let saw_eb3 = count_pitch("lead", MIDI_EB3);
    let saw_g3 = count_pitch("lead", MIDI_G3);
    assert!(
        saw_eb3 > 0 && saw_g3 > 0,
        "Variadic choose(Eb3, G3) must sample both options across 8 bars, got Eb3={saw_eb3}, G3={saw_g3}"
    );
    let alt_eb3 = count_pitch("alt_lead", MIDI_EB3);
    let alt_g3 = count_pitch("alt_lead", MIDI_G3);
    assert!(
        alt_eb3 > 0 && alt_g3 > 0,
        "Variable-backed choose(pool) must sample both options, got Eb3={alt_eb3}, G3={alt_g3}"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(rms > MIN_AUDIBLE_RMS, "Expected audible output, got {rms}");

    let bad_melodic = "bpm: 120\nlead = Saw()\n#s 1bar {\n    lead [choose(Eb3, kick) _ _ _]\n}\nsong {\n    #s\n}\n";
    assert!(
        has_error_diagnostic(bad_melodic),
        "Drum step token inside melodic choose(Eb3, kick) must emit SEVERITY_ERROR"
    );
}

#[test]
fn r28_f02_tona_fmt_and_fix_preserve_string_arrays_and_shader_triple_quotes_idempotently() {
    let canonical_torture = "bpm: 128\n\n\
        wgsl_src = \"\"\"\n\
            // @compute shader comment with \"quotes\" and [0 0.8] and 1000hz\n\
            @compute @workgroup_size(8, 8, 1)\n\
            fn main() {\n\
                let arr = array<f32, 2>(0.25, 0.75);\n\
                let g = arr[0] * 0.5;\n\
            }\n\
        \"\"\"\n\
        meta_tags = [\"a\\\"b // not comment [1000hz]\", \"a . b\", \"dir\\\\\", \"1000hz\"]  // real comment\n\n\
        lead = Saw(cutoff: 1.2khz)\n\
        vis  = VideoOut(theme: #cyberpunk, bloom: 0.5)\n\n\
        #main 1bar {\n    \
            lead.res [0 0.8]\n    \
            lead [C4 E4 G4 B4]\n    \
            vis #neon_tunnel\n\
        }\n\n\
        song {\n    \
            #main\n\
        }\n";

    let fmt1 = tona_fmt(canonical_torture);
    let fmt2 = tona_fmt(&fmt1);
    assert_eq!(fmt1, fmt2, "tona_fmt must be idempotent");

    let fixed1 = tona_fmt_fix(canonical_torture);
    let fixed2 = tona_fmt_fix(&fixed1);
    let refmt = format_script(&fixed1);
    assert_eq!(fixed1, fixed2, "tona_fmt_fix must be idempotent");
    assert_eq!(
        refmt, fixed1,
        "format_script(tona_fmt_fix(s)) must equal tona_fmt_fix(s)"
    );

    for must_keep in [
        "\"a\\\"b // not comment [1000hz]\"",
        "\"a . b\"",
        "\"dir\\\\\"",
        "\"1000hz\"",
        "lead.res [0 0.8]",
        "let g = arr[0] * 0.5;",
    ] {
        assert!(
            fixed1.contains(must_keep),
            "tona_fmt_fix corrupted `{must_keep}` in:\n{fixed1}"
        );
    }
    assert!(!compile_clean_graph(&fixed1).nodes.is_empty());
}

#[test]
fn r28_f03_compile_file_merges_lane_workspace_sections_and_enforces_ownership_diagnostics() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let ok_dir = tmp.path().join("ws_ok");
    let main_src = "bpm: 124\nroot: C3\nscale: #minor\n\n\
        use \"tracks/kick.tona\"\nuse \"tracks/bass.tona\"\n\n\
        #groove 2bars { }\n\n\
        song {\n    #groove\n    marker 1 \"Start\"\n    loop 1..3\n}\n";
    let kick_src = "kick = Drum(#kick, decay: 210ms)\n\n\
        mix {\n    kick -2db\n}\n\n\
        #groove {\n    kick [X _ _ _  X _ _ _]\n}\n";
    let bass_src = "bass = Saw(cutoff: 360hz, res: 0.3).saturate(0.2)\n\n\
        mix {\n    bass -4db\n}\n\n\
        #groove {\n    bass [C2 _ C2 _  Eb2 _ G1 _]\n}\n\n\
        song {\n    bass.cutoff  1: 360hz  2: 900hz\n}\n";
    write_workspace_case(
        &ok_dir,
        main_src,
        &[
            ("tracks/kick.tona", kick_src),
            ("tracks/bass.tona", bass_src),
        ],
    );

    let res_ok = compile_file(&ok_dir.join("main.tona"));
    let issues_ok: Vec<String> = res_ok
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("{:?}: {}", d.code, d.message))
        .collect();
    assert!(
        issues_ok.is_empty(),
        "compile_file(main.tona) on valid lane workspace emitted diagnostics: {issues_ok:?}"
    );
    let graph = res_ok.graph.expect("compiled lane workspace graph");
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "compile_file(main.tona) must merge lane sections and render audibly, got rms={rms}"
    );

    let ownership_cases = [
        (
            "ws_struct_outside_main",
            "kick = Drum(#kick)\n#g {\n    kick [X _ _ _]\n}\nsong {\n    #g\n}\n",
            "bpm: 120\nuse \"tracks/kick.tona\"\n#g 1bar { }\n",
            DiagnosticCode::SongStructureOutsideMain,
        ),
        (
            "ws_row_outside_owner",
            "kick = Drum(#kick)\n#g {\n    kick [X _ _ _]\n}\nsong {\n    other_t 1 #g\n}\n",
            "bpm: 120\nuse \"tracks/kick.tona\"\nother_t = Saw()\n#g 1bar {\n    other_t [C4]\n}\nsong {\n    #g\n}\n",
            DiagnosticCode::SongRowOutsideOwningFile,
        ),
        (
            "ws_dup_mix",
            "kick = Drum(#kick)\nmix {\n    kick -3db\n}\n#g {\n    kick [X _ _ _]\n}\n",
            "bpm: 120\nuse \"tracks/kick.tona\"\nmix {\n    kick -1db\n}\n#g 1bar { }\nsong {\n    #g\n}\n",
            DiagnosticCode::DuplicateMixRow,
        ),
        (
            "ws_dup_sec_len",
            "kick = Drum(#kick)\n#g 1bar {\n    kick [X _ _ _]\n}\n",
            "bpm: 120\nuse \"tracks/kick.tona\"\n#g 1bar { }\nsong {\n    #g\n}\n",
            DiagnosticCode::DuplicateSectionLength,
        ),
    ];
    for (sub, lane_code, main_code, expected_code) in ownership_cases {
        let dir = tmp.path().join(sub);
        write_workspace_case(&dir, main_code, &[("tracks/kick.tona", lane_code)]);
        let res = compile_file(&dir.join("main.tona"));
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.code == Some(expected_code)),
            "Expected {expected_code:?} on {sub}, got: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn r28_f04_non_callable_invocations_emit_severity_error() {
    let neg_cases = [
        "x = (42)(1)\n",
        "x = (\"hello\")(1)\n",
        "x = (true)(1)\n",
        "num_v = 42\nx = num_v(1)\n",
        "str_v = \"hi\"\nx = str_v(1)\n",
        "arr_v = [1, 2]\nx = arr_v(1)\n",
    ];
    for snippet in neg_cases {
        let full = format!(
            "bpm: 120\n{snippet}s = Saw()\n#p 1bar {{\n    s [C4]\n}}\nsong {{\n    #p\n}}\n"
        );
        assert!(
            has_error_diagnostic(&full),
            "Non-callable invocation `{snippet}` must emit SEVERITY_ERROR"
        );
    }

    let pos = "bpm: 120\nmake_adder = (a_val) => (b_val) => a_val + b_val\n\
        assert_eq(make_adder(5)(10), 15)\n\
        assert_eq(((x_arg) => (y_arg) => x_arg + y_arg)(3)(4), 7)\n\
        s = Saw()\n#p 1bar {\n    s [C4]\n}\nsong {\n    #p\n}\n";
    assert!(!compile_clean_graph(pos).nodes.is_empty());
}

#[test]
fn r28_f05_user_function_and_lambda_wrong_arity_and_unknown_kwarg_diagnostics() {
    let neg_cases = [
        "make_adder = (a_val) => (b_val) => a_val + b_val\nx = make_adder(5)(10, 20)\n",
        "make_adder = (a_val) => (b_val) => a_val + b_val\nx = make_adder(5)()\n",
        "x = ((x_a, y_a) => x_a + y_a)(3)\n",
        "make_adder = (a_val) => (b_val) => a_val + b_val\nx = make_adder(5)(bogus_kw: 10)\n",
        "x = ((x_a, y_a) => x_a + y_a)(1, x_a: 2, y_a: 3)\n",
        "fn add2(a_p, b_p) {\n    return a_p + b_p\n}\nx = add2(1, 2, 3)\n",
        "fn add2(a_p, b_p) {\n    return a_p + b_p\n}\nx = add2(1, bogus_kw: 2)\n",
        "fn add2(a_p, b_p) {\n    return a_p + b_p\n}\nx = add2(1, a_p: 2, b_p: 3)\n",
    ];
    for snippet in neg_cases {
        let full = format!(
            "bpm: 120\n{snippet}s = Saw()\n#p 1bar {{\n    s [C4]\n}}\nsong {{\n    #p\n}}\n"
        );
        assert!(
            has_error_diagnostic(&full),
            "Wrong-arity / invalid-kwarg call `{snippet}` must emit SEVERITY_ERROR"
        );
    }

    let valid_named = "bpm: 120\nfn sub2(lhs_p, rhs_p) {\n    return lhs_p - rhs_p\n}\n\
        fn default_zero(x_p) {\n    return x_p + 1\n}\n\
        assert_eq(sub2(rhs_p: 3, lhs_p: 10), 7)\n\
        assert_eq(default_zero(), 1)\n\
        s = Saw()\n#p 1bar {\n    s [C4]\n}\nsong {\n    #p\n}\n";
    assert!(!compile_clean_graph(valid_named).nodes.is_empty());
}

#[test]
fn r28_f06_pattern_slice_range_supports_variable_and_expression_bounds() {
    let src = "bpm: 124\nmastering: #raw\nautomix: off\n\
        riff = [C4 D4 E4 F4  G4 A4 B4 C5]\n\
        idx_a = 1\n\
        idx_b = 5\n\
        sub_var = riff[idx_a..idx_b]\n\
        sub_expr = riff[(idx_a + 1)..(idx_b + 1)]\n\
        lead = Saw(cutoff: 1.4khz)\n\
        #a 1bar {\n\
            lead sub_var\n\
        }\n\
        #b 1bar {\n\
            lead (sub_expr + 12semitones)\n\
        }\n\
        song {\n\
            #a\n\
            #b\n\
        }\n";
    let graph = compile_clean_graph(src);
    let lead_notes = graph
        .events
        .iter()
        .filter(|ev| ev.target_id == "lead" && ev.event_type == "note_on")
        .count();
    assert_eq!(lead_notes, EXPECTED_SLICE_NOTES_TWO_BARS);

    let first_sec_a = graph
        .events
        .iter()
        .find(|ev| {
            ev.target_id == "lead"
                && ev.event_type == "note_on"
                && ev.time_in_beats.abs() < MIDI_TOL
        })
        .and_then(|ev| ev.params.get("note").and_then(serde_json::Value::as_f64))
        .expect("note at beat 0 in #a");
    assert!(
        (first_sec_a - MIDI_D4).abs() < MIDI_TOL,
        "riff[1..5] must start on D4 (62), got {first_sec_a}"
    );
    let first_sec_b = graph
        .events
        .iter()
        .find(|ev| {
            ev.target_id == "lead"
                && ev.event_type == "note_on"
                && (ev.time_in_beats - BEAT_FOUR).abs() < MIDI_TOL
        })
        .and_then(|ev| ev.params.get("note").and_then(serde_json::Value::as_f64))
        .expect("note at beat 4 in #b");
    assert!(
        (first_sec_b - MIDI_E5).abs() < MIDI_TOL,
        "riff[2..6] + 12semitones must start on E5 (76), got {first_sec_b}"
    );

    let bad_dots = "bpm: 120\ns = Saw()\n#p 1bar {\n    s [C4 .. E4]\n}\nsong {\n    #p\n}\n";
    assert!(
        has_diagnostic_code(bad_dots, DiagnosticCode::RemovedSpelling),
        "Legacy `..` rest inside pattern must still emit RemovedSpelling"
    );
}

#[test]
fn r28_f07_zero_indexed_stage_selector_rejected_across_presets_copies_and_sections() {
    let neg_cases = [
        "preset P() = Saw().lpf(cutoff: 800hz).lpf(cutoff: 2khz)\nbad = P { lpf#0.cutoff: 500hz }\n",
        "preset P() = Saw().lpf(cutoff: 800hz).lpf(cutoff: 2khz)\nbad = P(lpf#0.cutoff: 500hz)\n",
        "preset P() = Saw().lpf(cutoff: 800hz).lpf(cutoff: 2khz)\nt1 = P()\nt2 = t1 { lpf#0.cutoff: 1.5khz }\n",
        "t1 = Saw().lpf(cutoff: 800hz).lpf(cutoff: 2khz)\n#z 1bar {\n    t1.lpf#0.cutoff = 1.5khz\n    t1 [C4]\n}\n",
    ];
    for snippet in neg_cases {
        let full = format!(
            "bpm: 120\n{snippet}s = Saw()\n#p 1bar {{\n    s [C4]\n}}\nsong {{\n    #p\n}}\n"
        );
        assert!(
            has_error_diagnostic(&full),
            "0-indexed stage selector `{snippet}` must emit SEVERITY_ERROR"
        );
    }

    let pos = "bpm: 120\nmastering: #raw\nautomix: off\n\
        preset P() = Saw().lpf(cutoff: 800hz).lpf(cutoff: 2khz)\n\
        t_s1 = P { lpf#1.cutoff: 500hz }\n\
        t1 = P()\n\
        t2 = t1 { lpf#2.cutoff: 1.5khz }\n\
        #s 1bar {\n\
            t_s1 [C4 _ _ _]\n\
            t2 [_ E4 _ _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(pos);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph.clone(), false);
    rt.play();
    assert_finite_block(&mut rt, FRAMES_SHORT_BLOCK);

    let s1_stages = collect_fx_stages(&graph, "t_s1", "filter");
    assert_eq!(s1_stages.len(), EXPECTED_TWO_STAGES);
    assert!(
        (read_runtime_node_param(&rt, &s1_stages[0], "cutoff") - EXPECTED_LPF1_500HZ).abs()
            <= FREQ_TOL_HZ
    );
    assert!(
        (read_runtime_node_param(&rt, &s1_stages[1], "cutoff") - EXPECTED_LPF2_2000HZ).abs()
            <= FREQ_TOL_HZ
    );

    let t2_stages = collect_fx_stages(&graph, "t2", "filter");
    assert_eq!(t2_stages.len(), EXPECTED_TWO_STAGES);
    assert!(
        (read_runtime_node_param(&rt, &t2_stages[0], "cutoff") - EXPECTED_LPF1_800HZ).abs()
            <= FREQ_TOL_HZ
    );
    assert!(
        (read_runtime_node_param(&rt, &t2_stages[1], "cutoff") - EXPECTED_LPF2_1500HZ).abs()
            <= FREQ_TOL_HZ
    );
}

#[test]
fn r28_f08_choose_and_rand_inside_step_locks_and_ctors_validate_units_ranges_and_tags() {
    let neg_cases = [
        "lead = Saw()\n#s 1bar {\n    lead [C4(cutoff: choose(400hz, 999khz)) _ _ _]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead [C4(cutoff: choose(400hz, 50ms)) _ _ _]\n}\n",
        "d = Drum()\n#s 1bar {\n    d [kick(decay: choose(120ms, 440hz)) _ _ _]\n}\n",
        "d = Drum()\n#s 1bar {\n    d [kick(decay: choose(120ms, 99s)) _ _ _]\n}\n",
        "lead = Saw(waveform: choose(#saw, #bogus_wave))\n#s 1bar {\n    lead [C4]\n}\n",
        "lead = Saw()\n#s 1bar {\n    lead [C4(cutoff: rand(400hz, 999khz)) _ _ _]\n}\n",
    ];
    for snippet in neg_cases {
        let full = format!("bpm: 120\n{snippet}song {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&full),
            "Invalid choose/rand param `{snippet}` must emit SEVERITY_ERROR"
        );
    }
}
