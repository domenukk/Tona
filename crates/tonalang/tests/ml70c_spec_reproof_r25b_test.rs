//! `ML.70c` Round-25b Gate R regression suite covering `R25-F01` .. `R25-F05`:
//! - `R25-F01`: Bounded `MAX_CALL_DEPTH = 64` recursion guard across `fn`, `preset`, `lambda`,
//!   and `macro` evaluations (emitting `SEVERITY_ERROR` instead of stack-overflowing `SIGABRT`,
//!   while deterministically decrementing `call_depth` across normal and early-`return` calls).
//! - `R25-F02`: Module `Function` lexical scope capture (`lexical_env`), multi-statement body
//!   execution (early-returning only on `Statement::Return`), omitted-parameter `0.0` defaults,
//!   lexical-over-caller shadowing precedence, and module export isolation (`OuterSecret` / stdlib
//!   bindings never re-exported into `module m` or `m.to_json_val()`).
//! - `R25-F03`: Dotted property keys in copy-with-overrides (`kit2 = kit1 { kick.decay: 500ms }`)
//!   clone `kit1` cleanly without destroying the source track.
//! - `R25-F04`: Canonical drum voice step tokens (`d [kick _ snare _]`, all 25 voices, and
//!   `<kick hat_closed>` chord clusters) schedule `note_on` events and render audible audio.
//! - `R25-F05`: `tona_fmt_fix` preserves multi-line `"""..."""` string interiors verbatim,
//!   protects quoted `"..."` spans with `\"` escapes (`#tts`, `80.ms`), and preserves commas in
//!   nested expression arrays (`[[0, 1], [2, 3]]`) while still rewriting `.play([C3, [E3, G3], .])`.

use std::process::Command;

use tonalang::{
    compile, format_script,
    formatter::tona_fmt_fix,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const CHILD_ENV_KEY: &str = "R25B_CHILD_RECURSION_PROBE";
const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_BAR_120BPM: usize = 96_000;
const PARAM_TOL: f32 = 1.0e-4;
const MIN_AUDIBLE_RMS: f32 = 1.0e-3;

const EXPECTED_KIT1_DECAY_NORM: f32 = 0.125;
const EXPECTED_KIT2_DECAY_NORM: f32 = 0.25;
const EXPECTED_KIT2_SNAP_NORM: f32 = 0.8;
const SEQUENTIAL_CALL_ITERS: usize = 80;

const ALL_25_DRUM_VOICES: [&str; 25] = [
    "kick",
    "snare",
    "clap",
    "hat_closed",
    "hat_open",
    "ride",
    "crash",
    "perc",
    "tom",
    "cowbell",
    "conga",
    "conga_hi",
    "conga_lo",
    "bongo",
    "bongo_hi",
    "bongo_lo",
    "rim",
    "shaker",
    "clave",
    "tom_hi",
    "tom_mid",
    "tom_lo",
    "hats_c",
    "sub_kick",
    "tambourine",
];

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
fn recursion_probe_script(kind: &str) -> &'static str {
    match kind {
        "direct_fn" => "fn inf(x) {\n    inf(x)\n}\ny = inf(1)\n",
        "mutual_fn" => "fn ping(x) {\n    pong(x)\n}\nfn pong(x) {\n    ping(x)\n}\ny = ping(1)\n",
        "mutual_preset" => {
            "preset LoopA() = LoopB()\npreset LoopB() = LoopA()\nd = LoopA()\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n"
        }
        "recursive_macro" => "macro inf_m = inf_m()\ny = inf_m()\n",
        "module_fn_recursion" => {
            "module m {\n    fn loop_m(x) {\n        loop_m(x)\n    }\n}\ny = m.loop_m(1)\n"
        }
        _ => panic!("Unknown recursion probe kind: {kind}"),
    }
}

#[test]
fn r25_f01_recursion_guard() {
    match std::env::var(CHILD_ENV_KEY) {
        Ok(kind) => {
            let res = compile(recursion_probe_script(&kind));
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
    for kind in [
        "direct_fn",
        "mutual_fn",
        "mutual_preset",
        "recursive_macro",
        "module_fn_recursion",
    ] {
        let out = Command::new(&exe)
            .env(CHILD_ENV_KEY, kind)
            .arg("--exact")
            .arg("r25_f01_recursion_guard")
            .arg("--nocapture")
            .output()
            .unwrap_or_else(|e| panic!("Failed spawning child recursion probe `{kind}`: {e}"));
        assert!(
            out.status.success(),
            "Recursion probe `{kind}` crashed or failed (`status={}`):\nstdout={}\nstderr={}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );

        let in_proc = compile(recursion_probe_script(kind));
        assert!(
            in_proc.diagnostics.iter().any(|d| {
                d.severity == SEVERITY_ERROR
                    && d.message.contains("Maximum recursion depth (64) exceeded")
            }),
            "In-process recursion probe `{kind}` missing depth error: {:?}",
            in_proc.diagnostics
        );
    }

    // Verify `call_depth` deterministically decrements across normal and early-`return` calls:
    // > 64 sequential calls must succeed with 0 errors.
    let calls = "r_step = step_outer(1) + m.mod_ret(1)\n".repeat(SEQUENTIAL_CALL_ITERS);
    let seq_src = format!(
        "bpm: 120\n\
         fn step_inner(val_arg) {{ return val_arg + 1 }}\n\
         fn step_outer(val_arg) {{ step_inner(val_arg) * 2 }}\n\
         module m {{ fn mod_ret(val_arg) {{ return val_arg + 3 }} }}\n\
         {calls}\
         s = Saw()\n#p 1bar {{\n    s [C4]\n}}\nsong {{\n    #p\n}}\n"
    );
    assert!(!compile_clean_graph(&seq_src).nodes.is_empty());
}

#[test]
fn r25_f02_module_fn_lexical_scope_and_isolation() {
    // 1. 3-level nested modules: enclosing lexical constant (`k_scale`), multi-statement body,
    //    and unexported outer preset isolation (`a.b.OuterSecret()` MUST fail).
    let nested_hdr = "bpm: 120\nmastering: #raw\nautomix: off\n\
        preset OuterSecret(p: 0.5) = Saw(cutoff: 900hz)\n\
        module a {\n\
            k_scale = 2.0\n\
            preset Base(p: 0.5) = Drum(#kick, punch: p, decay: 250ms)\n\
            fn outer_helper(x) { x * k_scale }\n\
            module b {\n\
                preset Sub(p: 0.7) = Base(p: p)\n\
                fn helper(x) { outer_helper(x) }\n\
                fn pub_fn(x) {\n\
                    x + 1\n\
                    helper(x) + 0.1\n\
                }\n\
            }\n\
        }\n";

    let nested_ok = format!(
        "{nested_hdr}\
         val_q = a.b.pub_fn(0.3)\n\
         assert_eq(val_q, 0.7)\n\
         use {{ Sub, pub_fn }} from a.b\n\
         val_imp = pub_fn(0.3)\n\
         assert_eq(val_imp, 0.7)\n\
         kit_inst = Sub(p: 0.75)\n\
         #s 1bar {{\n    kit_inst [x _ x _]\n}}\n\
         song {{\n    #s\n}}\n"
    );
    assert!(!compile_clean_graph(&nested_ok).nodes.is_empty());

    let outer_leak_probe = format!(
        "{nested_hdr}d = a.b.OuterSecret()\n#s 1bar {{\n    d [x]\n}}\nsong {{\n    #s\n}}\n"
    );
    assert!(
        has_error_diagnostic(&outer_leak_probe),
        "Expected SEVERITY_ERROR on unexported outer preset `a.b.OuterSecret()`"
    );

    // 2. Lexical scope MUST beat caller dynamic scope on both `fn` and `preset`, and omitted
    //    formal params MUST default to `0.0` rather than reading same-named module globals.
    let shadow_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module m {\n\
            factor = 10\n\
            x = 77\n\
            fn helper(val_arg) { val_arg * factor }\n\
            fn pub_fn(x) { helper(x) }\n\
            fn default_zero(x) { x + 1 }\n\
            preset Base(p: 0.8) = Drum(#kick, punch: p, decay: 300ms)\n\
            preset Sub() = Base()\n\
        }\n\
        use { pub_fn, Sub } from m\n\
        factor = 999\n\
        fn helper(val_arg) { val_arg + 1 }\n\
        preset Base(p: 0.1) = Saw(cutoff: 500hz)\n\
        got_lex = pub_fn(2)\n\
        assert_eq(got_lex, 20)\n\
        got_omit = m.default_zero()\n\
        assert_eq(got_omit, 1)\n\
        kit_sub = Sub()\n\
        plug = Vst3(\"Test/Inspect.vst3\", p0: m)\n\
        #s 1bar {\n    kit_sub.kick.decay = 400ms\n    kit_sub [x]\n}\n\
        song {\n    #s\n}\n";
    let g = compile_clean_graph(shadow_src);
    let sub_node = g
        .nodes
        .get("kit_sub")
        .unwrap_or_else(|| panic!("Missing `kit_sub` node"));
    assert_eq!(sub_node.module_type, "DrumMachine");

    let plug_obj = g
        .nodes
        .get("plug")
        .and_then(|n| n.params.get("p0"))
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| panic!("Missing serialized `m` object on `plug.p0`"));
    let expected_own = [
        "factor",
        "x",
        "helper",
        "pub_fn",
        "default_zero",
        "Base",
        "Sub",
    ];
    let unexpected: Vec<&String> = plug_obj
        .keys()
        .filter(|k| !expected_own.contains(&k.as_str()))
        .collect();
    assert!(
        unexpected.is_empty(),
        "`module m` leaked inherited/internal keys into `to_json_val()`: {unexpected:?}"
    );
}

#[test]
fn r25_f03_dotted_copy_override_preserves_source_track() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module a {\n\
            preset Base(p: 0.5) = Drum(#kick, punch: p, decay: 250ms)\n\
            module b {\n\
                preset Sub(p: 0.7) = Base(p: p)\n\
            }\n\
        }\n\
        kit1 = a.b.Sub(p: 0.8)\n\
        kit2 = kit1 { kick.decay: 500ms }\n\
        #s 1bar {\n\
            kit1 [x _ x _]\n\
            kit2 [_ x _ x]\n\
        }\n\
        song {\n    #s\n}\n";
    let g = compile_clean_graph(src);
    assert!(g.nodes.contains_key("kit1"), "`kit1` must remain in graph");
    assert!(g.nodes.contains_key("kit2"), "`kit2` must exist in graph");

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    let stereo = rt.process_block(FRAMES_ONE_BAR_120BPM);
    let rms = stereo_rms(&stereo);
    let d1_dec = read_runtime_node_param(&rt, "kit1", "pad0_decay");
    let d2_dec = read_runtime_node_param(&rt, "kit2", "pad0_decay");
    let d2_snap = read_runtime_node_param(&rt, "kit2", "pad0_snap");

    assert!(rms > MIN_AUDIBLE_RMS, "Expected audible output, rms={rms}");
    assert!(
        (d1_dec - EXPECTED_KIT1_DECAY_NORM).abs() <= PARAM_TOL,
        "Expected kit1 pad0_decay={EXPECTED_KIT1_DECAY_NORM}, got {d1_dec}"
    );
    assert!(
        (d2_dec - EXPECTED_KIT2_DECAY_NORM).abs() <= PARAM_TOL,
        "Expected kit2 pad0_decay={EXPECTED_KIT2_DECAY_NORM}, got {d2_dec}"
    );
    assert!(
        (d2_snap - EXPECTED_KIT2_SNAP_NORM).abs() <= PARAM_TOL,
        "Expected kit2 pad0_snap={EXPECTED_KIT2_SNAP_NORM}, got {d2_snap}"
    );
}

#[test]
fn r25_f04_drum_voice_step_tokens_render_audible() {
    for voice in ALL_25_DRUM_VOICES {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             d = Drum(#{voice}, decay: 1500ms)\n\
             #s 1bar {{\n    d [{voice} _ {voice} _]\n}}\n\
             song {{\n    #s\n}}\n"
        );
        let g = compile_clean_graph(&src);
        let note_ons = g
            .events
            .iter()
            .filter(|e| e.event_type == "note_on")
            .count();
        assert_eq!(note_ons, 8, "Expected 8 note_on events for `d [{voice}]`");

        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(g, false);
        rt.play();
        let stereo = rt.process_block(FRAMES_ONE_BAR_120BPM);
        let rms = stereo_rms(&stereo);
        assert!(
            rms > MIN_AUDIBLE_RMS,
            "Expected audible synthesis for `d [{voice}]`, got rms={rms}"
        );
    }

    // Simultaneous `<kick hat_closed>` drum chord cluster
    let cluster_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        d = Drum()\n\
        #s 1bar {\n    d [<kick hat_closed> snare <kick hat_open> snare]\n}\n\
        song {\n    #s\n}\n";
    let g_cluster = compile_clean_graph(cluster_src);
    let cluster_notes = g_cluster
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .count();
    assert_eq!(
        cluster_notes, 24,
        "Expected 24 note_on events for `<kick hat_closed>` drum cluster bar"
    );
}

#[test]
fn r25_f05_tona_fmt_fix_triple_strings_escaped_quotes_and_nested_arrays() {
    let multiline_payload =
        "let x = vec2(0.0, 0.0);\narr = [0, 0]\n// keep shader comment\n. 80.ms #tts";
    let escaped_payload = "a \\\"[0, 0]\\\" . #tts 80.ms";
    let src = format!(
        "tempo: 124\n\
         shader_doc = \"\"\"\n{multiline_payload}\n\"\"\"\n\
         escaped_str = \"{escaped_payload}\"\n\
         nested_arr = [[0, 1], [2, 3]]\n\
         neg_arr = [-1, -2, 0]\n\
         assert_eq(nested_arr, [[0, 1], [2, 3]])\n\
         assert_eq(neg_arr, [-1, -2, 0])\n\
         lead = Saw(cutoff: 1.5.khz)\n\
         #s 1.bar {{\n\
             lead.play([C3, [E3, G3], ., <A3 C4>@0.7])\n\
         }}\n\
         arrangement {{\n    #s\n}}\n"
    );

    let fixed = tona_fmt_fix(&src);
    assert!(
        fixed.contains(multiline_payload),
        "`tona_fmt_fix` corrupted `\"\"\"...\"\"\"` interior:\n{fixed}"
    );
    assert!(
        fixed.contains(escaped_payload),
        "`tona_fmt_fix` corrupted escaped quoted string:\n{fixed}"
    );
    assert!(
        fixed.contains("[[0, 1], [2, 3]]"),
        "`tona_fmt_fix` stripped commas in nested expression array:\n{fixed}"
    );
    assert!(
        fixed.contains("[-1, -2, 0]"),
        "`tona_fmt_fix` corrupted negative expression array:\n{fixed}"
    );
    assert!(
        fixed.contains("lead [C3 [E3 G3] _ <A3 C4>@0.7]"),
        "`tona_fmt_fix` failed legacy `.play(...)` pattern rewrite:\n{fixed}"
    );

    assert!(!compile_clean_graph(&fixed).nodes.is_empty());
    let fmt1 = format_script(&fixed);
    let fmt2 = format_script(&fmt1);
    assert_eq!(
        fmt1, fmt2,
        "`format_script` must be idempotent after `tona_fmt_fix`"
    );
}
