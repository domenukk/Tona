//! `ML.70c` Round-26 Gate R regression suite covering `R26-F01` .. `R26-F08`:
//! - `R26-F01`: Lexical self-binding on `RuntimeValue::Lambda` (`f = (x) => f(x)` and reassigned
//!   `f = (x) => f(x)`), tripping `MAX_CALL_DEPTH = 64` cleanly while preserving parameter shadowing.
//! - `R26-F02`: Copy-with-overrides (`kit2 = kit1 { ... }`, `lead2 = lead1 { lpf.cutoff: 900hz }`,
//!   `k = MyKit { ... }`) validates parameters and applies overrides onto cloned downstream FX stages.
//! - `R26-F03`: Per-voice drum step parameter locks (`d [kick(decay: 350ms) cowbell(decay: 180ms)]`)
//!   and `SEVERITY_ERROR` diagnostics on invalid drum step tokens (`d [bogus_drum_voice]`).
//! - `R26-F04`: `#section` symbolic `#tag` snaps (`waveform`, `filter_type`, `Distortion.mode`).
//! - `R26-F05`: `fix_deprecated_syntax` slice velocity tuples (`chop [[0, 0.9] [3, 0.5]]`) vs arrays.
//! - `R26-F06`: `resolve_registry_param_key` preserving direct `ModuleRegistry` keys (`LadderFilter.res`).
//! - `R26-F07`: `tona_fmt` popping closing delimiters after closing `"""` on the same line (`""")`).
//! - `R26-F08`: Shared odd-backslash quote escape parity (`"dir\\" // comment`) across formatters.

use std::process::Command;

use tonalang::{
    compile,
    formatter::{fix::fix_deprecated_syntax, tona_fmt, tona_fmt_fix},
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const CHILD_ENV_KEY: &str = "R26_CHILD_LAMBDA_RECURSION_PROBE";
const MAX_CHAIN_HOPS: usize = 8;
const SR_48K: f32 = 48_000.0;
const FRAMES_SHORT_BLOCK: usize = 4_096;
const FRAMES_HALF_BAR_120BPM: usize = 48_000;
const FRAMES_ONE_BAR_120BPM: usize = 96_000;

const PARAM_TOL: f32 = 1.0e-3;
const FREQ_TOL_HZ: f32 = 1.0;
const LADDER_RES_AT_MAX: f32 = 3.8;
const LADDER_RES_TOL: f32 = 0.1;
const MIN_AUDIBLE_RMS: f32 = 1.0e-3;

const EXPECTED_LPF1_CUTOFF_HZ: f32 = 400.0;
const EXPECTED_LPF2_CUTOFF_HZ: f32 = 900.0;
const EXPECTED_KIT1_DECAY_NORM: f32 = 0.125;
const EXPECTED_KIT2_DECAY_NORM: f32 = 0.25;
const EXPECTED_PRESET_DECAY_NORM: f32 = 0.30;

const EXPECTED_PER_VOICE_NOTE_ONS: usize = 16;
const EXPECTED_LOCKED_DECAY_HITS: usize = 8;

const WF_SAW_ID: f32 = 0.0;
const WF_PULSE_ID: f32 = 1.0;
const WF_TRIANGLE_ID: f32 = 2.0;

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

fn assert_finite_block(stereo: &(Vec<f32>, Vec<f32>)) {
    assert!(!stereo.0.is_empty() && !stereo.1.is_empty());
    assert_eq!(stereo.0.len(), stereo.1.len());
    assert!(
        stereo
            .0
            .iter()
            .chain(&stereo.1)
            .copied()
            .all(f32::is_finite),
        "Expected all rendered stereo samples to be finite"
    );
}

#[must_use]
fn find_fx_stage_node_name(graph: &CompiledGraph, track_root: &str, mod_substr: &str) -> String {
    let needle = mod_substr.to_ascii_lowercase();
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
                return next;
            }
        }
        cur = next;
    }
    panic!("Missing FX stage '{mod_substr}' on track '{track_root}'")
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

#[must_use]
fn lambda_recursion_probe_script(kind: &str) -> &'static str {
    match kind {
        "direct_lambda" => "f = (x_arg) => f(x_arg)\ny = f(1)\n",
        "reassigned_lambda" => "f = (x_arg) => x_arg\nf = (x_arg) => f(x_arg)\ny = f(1)\n",
        _ => panic!("Unknown lambda recursion probe kind: {kind}"),
    }
}

#[test]
fn r26_f01_lambda_self_recursion_and_reassignment() {
    match std::env::var(CHILD_ENV_KEY) {
        Ok(kind) => {
            let res = compile(lambda_recursion_probe_script(&kind));
            assert!(
                res.diagnostics.iter().any(|d| {
                    d.severity == SEVERITY_ERROR
                        && d.message.contains("Maximum recursion depth (64) exceeded")
                }),
                "Expected recursion guard error for `{kind}`, got: {:?}",
                res.diagnostics
            );
            return;
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(err) => panic!("Unexpected {CHILD_ENV_KEY} error: {err}"),
    }

    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("current_exe failed: {e}"));
    for kind in ["direct_lambda", "reassigned_lambda"] {
        let out = Command::new(&exe)
            .env(CHILD_ENV_KEY, kind)
            .arg("--exact")
            .arg("r26_f01_lambda_self_recursion_and_reassignment")
            .arg("--nocapture")
            .output()
            .unwrap_or_else(|e| panic!("Failed spawning child `{kind}`: {e}"));
        assert!(
            out.status.success(),
            "Lambda recursion probe `{kind}` failed (`status={}`):\nstdout={}\nstderr={}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        let in_proc = compile(lambda_recursion_probe_script(kind));
        assert!(
            in_proc.diagnostics.iter().any(|d| {
                d.severity == SEVERITY_ERROR
                    && d.message.contains("Maximum recursion depth (64) exceeded")
            }),
            "In-process lambda recursion `{kind}` missing depth error: {:?}",
            in_proc.diagnostics
        );
    }

    let shadow_src = "bpm: 120\nf = (f) => f + 1\nans = f(41)\nassert_eq(ans, 42)\ns = Saw()\n#p 1bar {\n    s [C4]\n}\nsong {\n    #p\n}\n";
    assert!(!compile_clean_graph(shadow_src).nodes.is_empty());
}

#[test]
fn r26_f02_copy_with_overrides_validation_and_cloned_fx_stages() {
    let valid_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        kit1 = Drum(decay: 250ms)\n\
        kit2 = kit1 { kick.decay: 500ms, snare.gain: -6db }\n\
        lead1 = Saw(cutoff: 1800hz).lpf(cutoff: 400hz, res: 0.2)\n\
        lead2 = lead1 { lpf.cutoff: 900hz }\n\
        preset MyKit(p: 0.8) = Drum(#kick, punch: p, decay: 200ms)\n\
        kit3 = MyKit { kick.decay: 600ms }\n\
        #s 1bar {\n\
            kit1 [kick _ snare _]\n\
            kit2 [_ kick _ snare]\n\
            kit3 [kick _ _ _]\n\
            lead1 [C3 _ _ _]\n\
            lead2 [_ _ E3 _]\n\
        }\n\
        song {\n    #s\n}\n";
    let g = compile_clean_graph(valid_src);
    let lpf1 = find_fx_stage_node_name(&g, "lead1", "filter");
    let lpf2 = find_fx_stage_node_name(&g, "lead2", "filter");

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_finite_block(&rt.process_block(FRAMES_SHORT_BLOCK));

    assert!(
        (read_runtime_node_param(&rt, "kit1", "pad0_decay") - EXPECTED_KIT1_DECAY_NORM).abs()
            <= PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "kit2", "pad0_decay") - EXPECTED_KIT2_DECAY_NORM).abs()
            <= PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "kit3", "pad0_decay") - EXPECTED_PRESET_DECAY_NORM).abs()
            <= PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, &lpf1, "cutoff") - EXPECTED_LPF1_CUTOFF_HZ).abs()
            <= FREQ_TOL_HZ
    );
    assert!(
        (read_runtime_node_param(&rt, &lpf2, "cutoff") - EXPECTED_LPF2_CUTOFF_HZ).abs()
            <= FREQ_TOL_HZ,
        "Cloned track filter stage must receive `lpf.cutoff: 900hz` override"
    );

    for bad_body in [
        "kit1 = Drum()\nkit2 = kit1 { kick.bogus: 1 }\n",
        "lead1 = Saw()\nlead2 = lead1 { totally_bogus: 1 }\n",
        "lead1 = Saw().lpf(cutoff: 400hz)\nlead2 = lead1 { lpf.bogus_param: 1 }\n",
        "preset MyKit(p: 0.8) = Drum(#kick, punch: p, decay: 200ms)\nk = MyKit { kick.bogus: 1 }\n",
    ] {
        let full = format!(
            "bpm: 120\n{bad_body}s = Saw()\n#p 1bar {{\n    s [C4]\n}}\nsong {{\n    #p\n}}\n"
        );
        assert!(
            has_error_diagnostic(&full),
            "Expected SEVERITY_ERROR on invalid copy-with-overrides:\n{full}"
        );
    }
}

#[test]
fn r26_f03_drum_voice_step_locks_and_invalid_step_token_diagnostics() {
    let lock_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        d = Drum()\n\
        #s 1bar {\n\
            d [kick(decay: 350ms) cowbell(decay: 180ms) snare?1.0 hat_closed@0.6]\n\
        }\n\
        song {\n    #s\n}\n";
    let g = compile_clean_graph(lock_src);
    let note_ons: Vec<_> = g
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "d")
        .collect();
    assert_eq!(note_ons.len(), EXPECTED_PER_VOICE_NOTE_ONS);
    let locked_decay_hits = note_ons
        .iter()
        .filter(|e| e.params.contains_key("decay"))
        .count();
    assert_eq!(locked_decay_hits, EXPECTED_LOCKED_DECAY_HITS);

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    let rms = stereo_rms(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "Expected audible drum pattern, got rms={rms}"
    );

    let valid_glyphs = "bpm: 120\nd = Drum()\n#s 1bar {\n    d [X x o _]\n}\nsong {\n    #s\n}\n";
    assert!(compile_clean_graph(valid_glyphs).events.len() >= 3);

    for bad_pat in [
        "d [C2 D2 F#2 _]",
        "d [bogus_drum_voice _ _ _]",
        "d [<kick bogus_drum_voice> _ _ _]",
    ] {
        let bad_src =
            format!("bpm: 120\nd = Drum()\n#s 1bar {{\n    {bad_pat}\n}}\nsong {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&bad_src),
            "Expected SEVERITY_ERROR for invalid drum step pattern `{bad_pat}`"
        );
    }
}

#[test]
fn r26_f04_multi_section_symbolic_tag_snaps() {
    let snap_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = PolySynth(waveform: #saw, filter_type: #svf)\n\
        grit = Saw().distortion(#soft, drive: 0.4)\n\
        #s1 1bar {\n\
            syn [C4 E4 G4 B4]\n\
            grit [C3 _ _ _]\n\
        }\n\
        #s2 1bar {\n\
            syn.waveform = #square\n\
            syn.filter_type = #diode\n\
            grit.distortion.mode = #fuzz\n\
            syn [D4 F4 A4 C5]\n\
            grit [D3 _ _ _]\n\
        }\n\
        #s3 1bar {\n\
            syn.waveform = #triangle\n\
            syn.filter_type = #ladder\n\
            grit.distortion.mode = #fold\n\
            syn [E4 G4 B4 D5]\n\
            grit [E3 _ _ _]\n\
        }\n\
        song {\n\
            #s1\n\
            #s2\n\
            #s3\n\
        }\n";
    let g = compile_clean_graph(snap_src);
    let dist_node = find_fx_stage_node_name(&g, "grit", "Distortion");

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();

    assert_finite_block(&rt.process_block(FRAMES_HALF_BAR_120BPM));
    let wf_1 = read_runtime_node_param(&rt, "syn", "waveform");
    let ft_1 = read_runtime_node_param(&rt, "syn", "filter_type");
    let dm_1 = read_runtime_node_param(&rt, &dist_node, "mode");

    assert_finite_block(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    let wf_2 = read_runtime_node_param(&rt, "syn", "waveform");
    let ft_2 = read_runtime_node_param(&rt, "syn", "filter_type");
    let dm_2 = read_runtime_node_param(&rt, &dist_node, "mode");

    assert_finite_block(&rt.process_block(FRAMES_ONE_BAR_120BPM));
    let wf_3 = read_runtime_node_param(&rt, "syn", "waveform");
    let ft_3 = read_runtime_node_param(&rt, "syn", "filter_type");
    let dm_3 = read_runtime_node_param(&rt, &dist_node, "mode");

    assert!(
        (wf_1 - WF_SAW_ID).abs() <= PARAM_TOL,
        "Expected #saw (0.0) in #s1, got {wf_1}"
    );
    assert!(
        (wf_2 - WF_PULSE_ID).abs() <= PARAM_TOL,
        "Expected #square (1.0) in #s2, got {wf_2}"
    );
    assert!(
        (wf_3 - WF_TRIANGLE_ID).abs() <= PARAM_TOL,
        "Expected #triangle (2.0) in #s3, got {wf_3}"
    );
    assert!(
        (ft_1 - ft_2).abs() > PARAM_TOL
            && (ft_2 - ft_3).abs() > PARAM_TOL
            && (ft_1 - ft_3).abs() > PARAM_TOL,
        "Expected 3 distinct filter_type values across #s1/#s2/#s3, got ({ft_1}, {ft_2}, {ft_3})"
    );
    assert!(
        (dm_1 - dm_2).abs() > PARAM_TOL
            && (dm_2 - dm_3).abs() > PARAM_TOL
            && (dm_1 - dm_3).abs() > PARAM_TOL,
        "Expected 3 distinct Distortion.mode values across #s1/#s2/#s3, got ({dm_1}, {dm_2}, {dm_3})"
    );
}

#[test]
fn r26_f05_fmt_fix_slice_velocity_tuples_and_expression_arrays() {
    assert_eq!(
        fix_deprecated_syntax("chop [[0, 0.9] [3, 0.5]]"),
        "chop [0@0.9 3@0.5]"
    );
    assert_eq!(
        fix_deprecated_syntax("bass [[C2, 0.9] _ [G2, 0.6] _]"),
        "bass [C2@0.9 _ G2@0.6 _]"
    );

    let expr_arrays = "bpm: 120\n\
        pair = [0, 0]\n\
        pair2 = [1, 2]\n\
        matrix = [[0, 1], [2, 3]]\n\
        cube = [[[1, 2]], [[3, 4]]]\n";
    let fixed = tona_fmt_fix(expr_arrays);
    assert!(fixed.contains("[0, 0]"));
    assert!(fixed.contains("[1, 2]"));
    assert!(fixed.contains("[[0, 1], [2, 3]]"));
    assert!(fixed.contains("[[[1, 2]], [[3, 4]]]"));
}

#[test]
fn r26_f06_ladder_filter_res_registry_key_and_macro_bounds() {
    let valid_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw(cutoff: 1khz).lpf(cutoff: 800hz, res: 0.3, type: #ladder)\n\
        macro m_res = 0.5 {\n\
            lead.lpf.res: 0.1..0.95\n\
        }\n\
        #s 1bar {\n    lead [C4 E4 G4 B4]\n}\n\
        song {\n    #s\n}\n";
    let g = compile_clean_graph(valid_src);
    let lpf_node = find_fx_stage_node_name(&g, "lead", "LadderFilter");
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.update_parameter_live("m_res", "value", 1.0);
    assert_finite_block(&rt.process_block(FRAMES_SHORT_BLOCK));
    let res_at_1 = read_runtime_node_param(&rt, &lpf_node, "resonance");
    assert!(
        (res_at_1 - LADDER_RES_AT_MAX).abs() <= LADDER_RES_TOL,
        "Expected LadderFilter engine resonance ~3.8 at macro=1.0, got {res_at_1}"
    );

    for bad_macro in [
        "lead = Saw().lpf(800hz, type: #ladder)\nmacro m = 0.5 { lead.lpf.res: 0.1..5.5 }\n",
        "lead = Saw().lpf(800hz, type: #ladder)\nmacro m = 0.5 { lead.lpf.res: 10hz..100hz }\n",
    ] {
        let full =
            format!("bpm: 120\n{bad_macro}#s 1bar {{\n    lead [C4]\n}}\nsong {{\n    #s\n}}\n");
        assert!(
            has_error_diagnostic(&full),
            "Expected SEVERITY_ERROR on invalid LadderFilter.res macro:\n{full}"
        );
    }
}

#[test]
fn r26_f07_tona_fmt_multiline_triple_quote_in_call_pops_closing_delim() {
    let src = "bpm: 120\n\
        vid = VideoOut(shader: \"\"\"\n\
        @compute @workgroup_size(8, 8, 1)\n\
        fn main() {\n\
            let uv = vec2<f32>(0.5, 0.5);\n\
        }\n\
        \"\"\")\n\
        lead = Saw(cutoff: 1.4khz)\n\
        #verse 1bar {\n    lead [C4 E4 G4 B4]\n}\n\
        song {\n    #verse\n}\n";
    let fmt1 = tona_fmt(src);
    let fmt2 = tona_fmt(&fmt1);
    assert_eq!(fmt1, fmt2, "`tona_fmt` must be idempotent:\n{fmt1}");
    assert!(fmt1.lines().any(|l| l == "lead = Saw(cutoff: 1.4khz)"));
    assert!(fmt1.lines().any(|l| l == "#verse 1bar {"));
    assert!(fmt1.lines().any(|l| l == "song {"));
}

#[test]
fn r26_f08_even_backslash_string_quotes_before_comments_and_triple_quotes() {
    let src = "tempo: 120\n\
        win_dir = \"dir\\\\\" // trailing comment with [0, 0] . 80.ms \"\"\"not triple\"\"\"\n\
        s = Saw()\n\
        #p 1.bar {\n    s [C4]\n}\n\
        arrangement {\n    #p\n}\n";
    let fixed1 = tona_fmt_fix(src);
    let fixed2 = tona_fmt_fix(&fixed1);
    let fmt1 = tona_fmt(&fixed1);

    assert_eq!(fixed1, fixed2);
    assert_eq!(fmt1, fixed1);
    assert!(
        fixed1.contains("\"dir\\\\\"")
            && fixed1.contains("// trailing comment with [0, 0] . 80.ms \"\"\"not triple\"\"\""),
        "Trailing comment after `\"dir\\\\\"` was corrupted:\n{fixed1}"
    );
    assert!(!compile_clean_graph(&fixed1).nodes.is_empty());
}
