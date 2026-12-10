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
        "direct_fn" => {
            r#"fn inf(x) {
    inf(x)
}
y = inf(1)
"#
        }
        "mutual_fn" => {
            r#"fn ping(x) {
    pong(x)
}
fn pong(x) {
    ping(x)
}
y = ping(1)
"#
        }
        "mutual_preset" => {
            r#"preset LoopA() = LoopB()
preset LoopB() = LoopA()
d = LoopA()
#s 1bar {
    d [x]
}
song {
    #s
}
"#
        }
        "recursive_macro" => {
            r#"macro inf_m = inf_m()
y = inf_m()
"#
        }
        "module_fn_recursion" => {
            r#"module m {
    fn loop_m(x) {
        loop_m(x)
    }
}
y = m.loop_m(1)
"#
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
        r#"bpm: 120
fn step_inner(val_arg) {{ return val_arg + 1 }}
fn step_outer(val_arg) {{ step_inner(val_arg) * 2 }}
module m {{ fn mod_ret(val_arg) {{ return val_arg + 3 }} }}
{calls}s = Saw()
#p 1bar {{
    s [C4]
}}
song {{
    #p
}}
"#
    );
    assert!(!compile_clean_graph(&seq_src).nodes.is_empty());
}

#[test]
fn r25_f02_module_fn_lexical_scope_and_isolation() {
    // 1. 3-level nested modules: enclosing lexical constant (`k_scale`), multi-statement body,
    //    and unexported outer preset isolation (`a.b.OuterSecret()` MUST fail).
    let nested_hdr = r#"bpm: 120
mastering: #raw
automix: off
preset OuterSecret(p: 0.5) = Saw(cutoff: 900hz)
module a {
k_scale = 2.0
preset Base(p: 0.5) = Drum(#kick, punch: p, decay: 250ms)
fn outer_helper(x) { x * k_scale }
module b {
preset Sub(p: 0.7) = Base(p: p)
fn helper(x) { outer_helper(x) }
fn pub_fn(x) {
x + 1
helper(x) + 0.1
}
}
}
"#;

    let nested_ok = format!(
        r#"{nested_hdr}val_q = a.b.pub_fn(0.3)
assert_eq(val_q, 0.7)
use {{ Sub, pub_fn }} from a.b
val_imp = pub_fn(0.3)
assert_eq(val_imp, 0.7)
kit_inst = Sub(p: 0.75)
#s 1bar {{
    kit_inst [x _ x _]
}}
song {{
    #s
}}
"#
    );
    assert!(!compile_clean_graph(&nested_ok).nodes.is_empty());

    let outer_leak_probe = format!(
        r#"{nested_hdr}d = a.b.OuterSecret()
#s 1bar {{
    d [x]
}}
song {{
    #s
}}
"#
    );
    assert!(
        has_error_diagnostic(&outer_leak_probe),
        "Expected SEVERITY_ERROR on unexported outer preset `a.b.OuterSecret()`"
    );

    // 2. Lexical scope MUST beat caller dynamic scope on both `fn` and `preset`, and omitted
    //    formal params MUST default to `0.0` rather than reading same-named module globals.
    let shadow_src = r#"bpm: 120
mastering: #raw
automix: off
module m {
factor = 10
x = 77
fn helper(val_arg) { val_arg * factor }
fn pub_fn(x) { helper(x) }
fn default_zero(x) { x + 1 }
preset Base(p: 0.8) = Drum(#kick, punch: p, decay: 300ms)
preset Sub() = Base()
}
use { pub_fn, Sub } from m
factor = 999
fn helper(val_arg) { val_arg + 1 }
preset Base(p: 0.1) = Saw(cutoff: 500hz)
got_lex = pub_fn(2)
assert_eq(got_lex, 20)
got_omit = m.default_zero()
assert_eq(got_omit, 1)
kit_sub = Sub()
plug = Vst3("Test/Inspect.vst3", p0: m)
#s 1bar {
    kit_sub.kick.decay = 400ms
    kit_sub [x]
}
song {
    #s
}
"#;
    let shadow_res = tonalang::compile_with_missing_policy(
        shadow_src,
        tonalang::capabilities::MissingPolicy::Replace,
    );
    let g = shadow_res.graph.unwrap_or_else(|| {
        panic!(
            "Expected compiled graph under MissingPolicy::Replace: {:?}",
            shadow_res.diagnostics
        )
    });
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
    let src = r#"bpm: 120
mastering: #raw
automix: off
module a {
preset Base(p: 0.5) = Drum(#kick, punch: p, decay: 250ms)
module b {
preset Sub(p: 0.7) = Base(p: p)
}
}
kit1 = a.b.Sub(p: 0.8)
kit2 = kit1 { kick.decay: 500ms }
#s 1bar {
kit1 [x _ x _]
kit2 [_ x _ x]
}
song {
    #s
}
"#;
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
            r#"bpm: 120
mastering: #raw
automix: off
d = Drum(#{voice}, decay: 1500ms)
#s 1bar {{
    d [{voice} _ {voice} _]
}}
song {{
    #s
}}
"#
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
    let cluster_src = r#"bpm: 120
mastering: #raw
automix: off
d = Drum()
#s 1bar {
    d [<kick hat_closed> snare <kick hat_open> snare]
}
song {
    #s
}
"#;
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
        r#"tempo: 124
shader_doc = """
{multiline_payload}
"""
escaped_str = "{escaped_payload}"
nested_arr = [[0, 1], [2, 3]]
neg_arr = [-1, -2, 0]
assert_eq(nested_arr, [[0, 1], [2, 3]])
assert_eq(neg_arr, [-1, -2, 0])
lead = Saw(cutoff: 1.5.khz)
#s 1.bar {{
lead.play([C3, [E3, G3], ., <A3 C4>@0.7])
}}
arrangement {{
    #s
}}
"#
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
