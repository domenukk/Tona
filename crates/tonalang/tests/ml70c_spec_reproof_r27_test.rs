//! `ML.70c` Round-27 Gate R regression suite covering `R27-F01` .. `R27-F07`:
//! - `R27-F01`: Even-backslash string escapes (`"dir\\"`) preserve adjacent string literals
//!   (`["dir\\", "1000hz"]`) and delimiter tracking across `tona_fmt` and `tona_fmt_fix`.
//! - `R27-F02`: `fix_deprecated_syntax` / `tona_fmt_fix` preserves canonical 2-step numeric
//!   parameter patterns (`lead.res [0 0.8]`) while rewriting legacy velocity/hold tuples.
//! - `R27-F03`: Track named `kit = Drum(...)` sequences patterns (`kit [kick _ snare _]`,
//!   `kit pat`, `kit (pat)`) while legacy `kit { ... }` / `kit #909` / `kit club { ... }` error.
//! - `R27-F04`: Chained `preset` copy-with-overrides (`keys2 = Rhodes { cutoff: 4khz, reverb.mix: 0.5 }`)
//!   validates and routes downstream FX stage overrides (including `#N` stage selectors).
//! - `R27-F05`: Track copy-with-overrides rejects absent FX stages (`phaser.rate`) and out-of-bounds
//!   `#N` stage indices (`lpf#9.cutoff`) with `SEVERITY_ERROR` without polluting root node params.
//! - `R27-F06`: `Expression::Choose` (`choose([...])`) validates nested step-lock parameter names,
//!   units, and symbolic `#tag` values.
//! - `R27-F07`: Curried and parenthesized callable invocations (`make_adder(5)(10)`,
//!   `((x) => x * 3)(7)`, `m.make_mul(6)(7)`) parse, validate with 0 warnings/errors, and evaluate.

use tonalang::{
    compile,
    formatter::{fix::fix_deprecated_syntax, tona_fmt, tona_fmt_fix},
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_BAR_120BPM: usize = 96_000;
const MAX_CHAIN_HOPS: usize = 12;

const PARAM_TOL: f32 = 1.0e-3;
const FREQ_TOL_HZ: f32 = 1.5;
const MIN_AUDIBLE_RMS: f32 = 1.0e-3;

const EXPECTED_RHODES_CUTOFF_4000HZ: f32 = 4_000.0;
const EXPECTED_REVERB_MIX_050: f32 = 0.50;
const EXPECTED_LPF1_CUTOFF_400HZ: f32 = 400.0;
const EXPECTED_LPF2_CUTOFF_2400HZ: f32 = 2_400.0;
const EXPECTED_TWO_FILTER_STAGES: usize = 2;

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

#[must_use]
fn collect_fx_stage_names(
    graph: &CompiledGraph,
    track_root: &str,
    mod_substr: &str,
) -> Vec<String> {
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
            if mt.contains(&needle)
                || (needle == "filter" && (mt.contains("pass") || mt.contains("svf")))
            {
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

#[test]
fn r27_f01_even_backslash_string_escapes_preserve_literals_and_delimiters() {
    let src = "song {\n    #p\n}\nbpm: 120\npaths = [\"dir\\\\\", \"1000hz\"]\ns = Saw(cutoff: 1200hz)\n#p 1bar {\n    s [C4 E4 G4 B4]\n}\n";
    let fmt1 = tona_fmt(src);
    let fmt2 = tona_fmt(&fmt1);
    assert_eq!(
        fmt1, fmt2,
        "tona_fmt must be idempotent on even-backslash strings"
    );
    assert!(
        fmt1.contains("\"1000hz\""),
        "String literal \"1000hz\" after \"dir\\\\\" was corrupted:\n{fmt1}"
    );
    assert!(
        fmt1.contains("cutoff: 1.2khz"),
        "Code unit outside string should normalize to 1.2khz:\n{fmt1}"
    );

    let fix1 = tona_fmt_fix(src);
    let fix2 = tona_fmt_fix(&fix1);
    assert_eq!(
        fix1, fix2,
        "tona_fmt_fix must be idempotent on even-backslash strings"
    );
    assert!(
        fix1.contains("\"1000hz\""),
        "tona_fmt_fix corrupted \"1000hz\" after \"dir\\\\\":\n{fix1}"
    );
    assert!(!compile_clean_graph(&fmt1).nodes.is_empty());
}

#[test]
fn r27_f02_fix_deprecated_syntax_preserves_two_step_numeric_patterns_and_rewrites_tuples() {
    assert_eq!(
        fix_deprecated_syntax("chop [[0, 0.9] [3, 0.5]]"),
        "chop [0@0.9 3@0.5]"
    );
    assert_eq!(
        fix_deprecated_syntax("lead [[F4, 0.84] [Ab4, 0.68]]"),
        "lead [F4@0.84 Ab4@0.68]"
    );
    assert_eq!(
        fix_deprecated_syntax("lead [[F4, hold: 3] _]"),
        "lead [F4:3 _]"
    );
    assert_eq!(
        fix_deprecated_syntax("lead.play([C3, 0.8])"),
        "lead [C3@0.8]"
    );
    assert_eq!(
        fix_deprecated_syntax("pad [pat, hold: 4.bars]"),
        "pad pat * 4"
    );

    let canonical_src = "bpm: 120\n\
        grid_i = [[0, 1], [2, 3]]\n\
        grid_f = [[0.0, 0.5], [1.0, 0.25]]\n\
        labels = [\"[0, 0.9]\", \"keep .\"]\n\
        lead = Saw(cutoff: 1.2khz)\n\
        #s 1bar {\n\
            lead.res [0 0.8]\n\
            lead [C4 E4 G4 B4]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let fixed1 = tona_fmt_fix(canonical_src);
    let fixed2 = tona_fmt_fix(&fixed1);
    assert_eq!(fixed1, fixed2, "tona_fmt_fix must be idempotent");
    assert!(
        fixed1.contains("lead.res [0 0.8]"),
        "Canonical 2-step numeric pattern `lead.res [0 0.8]` was corrupted:\n{fixed1}"
    );
    assert!(
        fixed1.contains("[[0, 1], [2, 3]]"),
        "grid_i corrupted:\n{fixed1}"
    );
    assert!(
        fixed1.contains("\"[0, 0.9]\""),
        "labels corrupted:\n{fixed1}"
    );
    assert!(!compile_clean_graph(&fixed1).nodes.is_empty());
}

#[test]
fn r27_f03_kit_named_drum_track_sequences_patterns_while_legacy_kit_blocks_error() {
    let valid_kit_track = "bpm: 120\n\
        kit = Drum(decay: 220ms)\n\
        hat_pat = [hat _ hat _]\n\
        #a 1bar {\n\
            kit [kick _ snare _]\n\
            kit hat_pat\n\
            kit (hat_pat)\n\
        }\n\
        song {\n\
            #a\n\
        }\n";
    let graph = compile_clean_graph(valid_kit_track);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "Expected audible RMS from `kit = Drum(...)` track, got {rms}"
    );

    for legacy_kit in [
        "bpm: 120\nkit {\n    kick: Sample(\"kick.wav\")\n}\n",
        "bpm: 120\nkit #909\n",
        "bpm: 120\nkit club {\n    kick: Sample(\"kick.wav\")\n}\n",
    ] {
        assert!(
            has_error_diagnostic(legacy_kit),
            "Legacy kit syntax must still emit SEVERITY_ERROR:\n{legacy_kit}"
        );
    }
}

#[test]
fn r27_f04_chained_preset_copy_with_overrides_routes_and_validates_downstream_fx_stages() {
    let valid_preset_fx = "bpm: 120\nmastering: #raw\nautomix: off\n\
        preset Rhodes = PolySynth(waveform: #tine_piano, voices: 8).chorus(0.6hz).reverb(mix: 0.25)\n\
        preset DualFiltered = Saw().lpf(400hz).lpf(1200hz)\n\
        keys2 = Rhodes { cutoff: 4khz, reverb.mix: 0.5 }\n\
        lead2 = DualFiltered { lpf#2.cutoff: 2400hz }\n\
        #s 1bar {\n\
            keys2 [D4 F4 A4 C5]\n\
            lead2 [C3 E3 G3 B3]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(valid_preset_fx);
    let k2_revs = collect_fx_stage_names(&graph, "keys2", "reverb");
    let l2_lpfs = collect_fx_stage_names(&graph, "lead2", "filter");
    assert_eq!(l2_lpfs.len(), EXPECTED_TWO_FILTER_STAGES);

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "Expected audible RMS from chained presets, got {rms}"
    );

    let k2_cut = read_runtime_node_param(&rt, "keys2", "cutoff");
    assert!(
        (k2_cut - EXPECTED_RHODES_CUTOFF_4000HZ).abs() <= FREQ_TOL_HZ,
        "Expected keys2 cutoff=4000Hz, got {k2_cut}"
    );
    let k2_mix = read_runtime_node_param(&rt, &k2_revs[0], "mix");
    assert!(
        (k2_mix - EXPECTED_REVERB_MIX_050).abs() <= PARAM_TOL,
        "Expected keys2 Reverb.mix=0.5, got {k2_mix}"
    );
    let l2_f1 = read_runtime_node_param(&rt, &l2_lpfs[0], "cutoff");
    let l2_f2 = read_runtime_node_param(&rt, &l2_lpfs[1], "cutoff");
    assert!(
        (l2_f1 - EXPECTED_LPF1_CUTOFF_400HZ).abs() <= FREQ_TOL_HZ,
        "Expected lead2 lpf#1 cutoff=400Hz, got {l2_f1}"
    );
    assert!(
        (l2_f2 - EXPECTED_LPF2_CUTOFF_2400HZ).abs() <= FREQ_TOL_HZ,
        "Expected lead2 lpf#2 cutoff=2400Hz, got {l2_f2}"
    );

    for bad_override in [
        "Rhodes { phaser.rate: 1hz }",
        "Rhodes { reverb#2.mix: 0.5 }",
        "Rhodes { reverb.mix: 50ms }",
        "Rhodes { reverb.bogus_param: 0.5 }",
    ] {
        let bad_src = format!(
            "bpm: 120\npreset Rhodes = PolySynth(waveform: #tine_piano, voices: 8).chorus(0.6hz).reverb(mix: 0.25)\nk = {bad_override}\n#s 1bar {{\n    k [C4]\n}}\nsong {{\n    #s\n}}\n"
        );
        assert!(
            has_error_diagnostic(&bad_src),
            "Expected SEVERITY_ERROR for invalid preset stage override `{bad_override}`"
        );
    }
}

#[test]
fn r27_f05_track_copy_with_overrides_rejects_missing_and_out_of_bounds_fx_stages() {
    for bad_clone in [
        "t1 = Saw().lpf(400hz).lpf(1200hz)\nt2 = t1 { lpf#9.cutoff: 2400hz }",
        "t1 = Saw().lpf(400hz)\nt2 = t1 { phaser.rate: 1hz }",
    ] {
        let src = format!(
            "bpm: 120\n{bad_clone}\ns = Saw()\n#p 1bar {{\n    s [C4]\n}}\nsong {{\n    #p\n}}\n"
        );
        let res = compile(&src);
        assert!(
            res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
            "Expected SEVERITY_ERROR for invalid clone override:\n{src}\ndiagnostics={:?}",
            res.diagnostics
        );
        if let Some(g) = &res.graph
            && let Some(t2_cfg) = g.nodes.get("t2")
        {
            assert!(
                !t2_cfg.params.keys().any(|k| k.contains('.')),
                "Unresolved stage.param must not be inserted onto root node params: {:?}",
                t2_cfg.params
            );
        }
    }
}

#[test]
fn r27_f06_choose_stochastic_expression_validates_drum_step_locks_units_and_tags() {
    for bad_pat in [
        "d [choose([kick(decay: 440hz), snare]) _ _ _]",
        "d [choose([kick(bogus_lock_key: 1), snare]) _ _ _]",
        "d [choose([kick(type: #not_a_drum_voice), snare]) _ _ _]",
    ] {
        let src =
            format!("bpm: 120\nd = Drum()\n#s 1bar {{\n    {bad_pat}\n}}\nsong {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&src),
            "Expected SEVERITY_ERROR for invalid step lock inside choose([...]): `{bad_pat}`"
        );
    }

    let valid_choose = "bpm: 120\n\
        d = Drum()\n\
        #s 1bar {\n\
            d [choose([kick(decay: 350ms, gain: -3db), snare(decay: 180ms)]) _ _ _]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    assert!(!compile_clean_graph(valid_choose).nodes.is_empty());
}

#[test]
fn r27_f07_curried_and_parenthesized_callable_invocations_compile_and_evaluate_cleanly() {
    let curried_src = "bpm: 120\n\
        make_adder = (a_val) => (b_val) => a_val + b_val\n\
        fn curried_sub(a_val) {\n\
            return (b_val) => a_val - b_val\n\
        }\n\
        module m {\n\
            make_mul = (k_val) => (v_val) => k_val * v_val\n\
        }\n\
        assert_eq(make_adder(5)(10), 15)\n\
        assert_eq(((x_arg) => x_arg * 3)(7), 21)\n\
        assert_eq(curried_sub(20)(8), 12)\n\
        assert_eq(m.make_mul(6)(7), 42)\n\
        s = Saw()\n\
        #p 1bar {\n\
            s [C4]\n\
        }\n\
        song {\n\
            #p\n\
        }\n";
    let fmt1 = tona_fmt(curried_src);
    let fmt2 = tona_fmt(&fmt1);
    assert_eq!(fmt1, fmt2, "tona_fmt must be idempotent on curried calls");
    assert!(!compile_clean_graph(&fmt1).nodes.is_empty());

    let non_callable_src = "bpm: 120\n\
        fn ret_num() {\n\
            return 5\n\
        }\n\
        bad = ret_num()(10)\n\
        s = Saw()\n\
        #p 1bar {\n\
            s [C4]\n\
        }\n\
        song {\n\
            #p\n\
        }\n";
    assert!(
        has_error_diagnostic(non_callable_src),
        "Invoking a non-callable return value must emit SEVERITY_ERROR"
    );
}
