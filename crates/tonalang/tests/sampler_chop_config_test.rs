//! Evaluator-level tests for the sampler chop configuration methods
//! `.chop(n)` / `.slice(n)` (SPEC §7).
//!
//! These complement `sampler_chop_e2e_test.rs` (which renders real sliced audio)
//! by asserting the fast, pure compile-time contract of the chop methods:
//!   * the requested slice count is stashed on the sampler node as
//!     `PARAM_SLICE_COUNT`,
//!   * `.slice` and `.chop` are interchangeable aliases,
//!   * a missing/invalid argument falls back to the documented default,
//!   * fractional counts round to the nearest whole slice, and
//!   * the methods are ignored on non-sampler receivers (the sampler-target guard).
//!
//! The sample path need not exist: slice configuration is pure compile-time
//! metadata; the audio file is only decoded later by the runtime.

use tonalang::{
    compile,
    types::{
        CompiledGraph,
        constants::{MODULE_SAMPLER, PARAM_SLICE_COUNT},
    },
};

/// Default slice count applied by `.chop()` / `.slice()` with no (or sub-1) argument.
/// Mirrors `DEFAULT_CHOP_SLICES` in `evaluator::methods::sampler`.
const DEFAULT_CHOP_SLICES: u64 = 16;

fn graph_of(script: &str) -> CompiledGraph {
    let res = compile(script);
    res.graph
        .unwrap_or_else(|| panic!("script should compile to a graph: {:?}", res.diagnostics))
}

/// The `slice_count` recorded on the single sampler node in `g`, if present.
fn sampler_slice_count(g: &CompiledGraph) -> Option<u64> {
    g.nodes
        .get("brk")
        .or_else(|| g.nodes.values().find(|n| n.module_type == MODULE_SAMPLER))
        .and_then(|n| n.params.get(PARAM_SLICE_COUNT))
        .and_then(serde_json::Value::as_u64)
}

/// A minimal routed one-sampler graph whose sampler node carries `chain`
/// (e.g. `slice(8)` or `slice()`), so the recorded slice count can be inspected.
fn sampler_chain_graph(chain: &str) -> CompiledGraph {
    graph_of(&format!(
        "bpm: 120\nbrk = Sample(\"break.wav\").{chain}\nbrk -> out\n"
    ))
}

#[test]
fn chop_records_requested_slice_count() {
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(8)")),
        Some(8)
    );
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(4)")),
        Some(4)
    );
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(32)")),
        Some(32)
    );
}

#[test]
fn slice_is_an_alias_for_chop() {
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(6)")),
        Some(6)
    );
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(16)")),
        Some(16)
    );
    // Legacy `.chop(...)` is rejected with RemovedSpelling naming `.slice(...)`.
    let legacy = compile("bpm: 120\nbrk = Sample(\"break.wav\").chop(8)\nbrk -> out\n");
    assert!(
        legacy
            .diagnostics
            .iter()
            .any(|d| d.severity == "error" && d.message.contains(".slice")),
        "legacy .chop() must emit RemovedSpelling pointing to .slice(): {:?}",
        legacy.diagnostics
    );
}

#[test]
fn chop_and_slice_default_without_argument() {
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice()")),
        Some(DEFAULT_CHOP_SLICES)
    );
    let legacy = compile("bpm: 120\nbrk = Sample(\"break.wav\").chop()\nbrk -> out\n");
    assert!(
        legacy.diagnostics.iter().any(|d| d.severity == "error"),
        "legacy .chop() without args must emit RemovedSpelling"
    );
}

#[test]
fn chop_below_one_falls_back_to_default_but_one_is_kept() {
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(0)")),
        Some(DEFAULT_CHOP_SLICES)
    );
    // Exactly one slice is a valid request and must be preserved.
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(1)")),
        Some(1)
    );
}

#[test]
fn chop_rounds_fractional_counts_to_nearest() {
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(4.6)")),
        Some(5)
    );
    assert_eq!(
        sampler_slice_count(&sampler_chain_graph("slice(4.4)")),
        Some(4)
    );
}

#[test]
fn chop_is_ignored_on_non_sampler_receiver() {
    // `.slice` on a Synth must NOT be interpreted as sampler slice configuration: the
    // sampler-target guard ensures no `slice_count` param is recorded on a synth node.
    let res = compile("bpm: 120\nlead = Synth(waveform: #saw).slice(8)\nlead -> out\n");
    if let Some(g) = res.graph {
        assert!(
            g.nodes.values().all(|n| n.module_type != MODULE_SAMPLER),
            "the Synth receiver must not become a sampler node"
        );
        assert!(
            g.nodes
                .values()
                .all(|n| !n.params.contains_key(PARAM_SLICE_COUNT)),
            "slice must not stash a slice_count on a non-sampler node"
        );
    } else {
        assert!(
            res.diagnostics.iter().any(|d| d.severity == "error"),
            "non-sampler .slice(8) rejected cleanly at compile time"
        );
    }
}

#[test]
fn sliced_sampler_pattern_compiles_without_diagnostics() {
    // Chaining `.slice(n)` returns the sampler node, so a sequenced slice pattern
    // compiles cleanly (no warnings/errors) — the compile-time counterpart of the
    // E2E render test.
    let asset = format!("{}/tests/assets/chop4.wav", env!("CARGO_MANIFEST_DIR"));
    let res = compile(&format!(
        "bpm: 120\nbrk = Sample(\"{asset}\").slice(4)\nbrk [0 1 2 3]\nbrk -> out\n"
    ));
    let problems: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity != "info")
        .collect();
    assert!(
        problems.is_empty(),
        "sliced chop pattern must compile clean, got: {problems:?}"
    );
    let g = res.graph.expect("must produce a graph");
    assert_eq!(sampler_slice_count(&g), Some(4));
}

#[test]
fn slice_and_trim_record_start_end_and_pitch_params() {
    let g = sampler_chain_graph("slice(8, start: 0.125, end: 0.875, pitch: +3semitones)");
    assert_eq!(sampler_slice_count(&g), Some(8));
    let brk = g.nodes.get("brk").expect("brk sampler node");
    assert_eq!(
        brk.params
            .get("start_ratio")
            .and_then(serde_json::Value::as_f64),
        Some(0.125)
    );
    assert_eq!(
        brk.params
            .get("end_ratio")
            .and_then(serde_json::Value::as_f64),
        Some(0.875)
    );
    assert_eq!(
        brk.params.get("pitch").and_then(serde_json::Value::as_f64),
        Some(3.0)
    );

    let g_trim = sampler_chain_graph("slice(16, start: 0.25, end: 0.75)");
    assert_eq!(sampler_slice_count(&g_trim), Some(16));
    let brk_trim = g_trim.nodes.get("brk").expect("brk sampler node");
    assert_eq!(
        brk_trim
            .params
            .get("start_ratio")
            .and_then(serde_json::Value::as_f64),
        Some(0.25)
    );
    assert_eq!(
        brk_trim
            .params
            .get("end_ratio")
            .and_then(serde_json::Value::as_f64),
        Some(0.75)
    );

    let legacy_trim = compile("bpm: 120\nbrk = Sample(\"break.wav\").slice(16).trim(0.25, 0.75)\n");
    assert!(
        legacy_trim
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "removed .trim() method must fail strictly"
    );
}

#[test]
fn combined_pitch_reverse_and_repeat_step_modifiers_schedule_correctly() {
    let res = compile(
        "bpm: 120\n\
         brk = Sample(\"break.wav\").slice(8)\n\
         brk [0(pitch: +5semitones, reverse: true) 1(pitch: -3semitones, reverse: true) 2.rev*2 _]\n\
         brk -> out\n",
    );
    let problems: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity != "info")
        .collect();
    assert!(
        problems.is_empty(),
        "combined slice modifiers must compile clean, got: {problems:?}"
    );
    let g = res.graph.expect("graph expected");
    let brk_events: Vec<_> = g
        .events
        .iter()
        .filter(|e| e.target_id == "brk" && e.event_type == "note_on")
        .collect();
    // 0(pitch: +5st, rev) (1) + 1(pitch: -3st, rev) (1) + 2.rev*2 (2) = 4 events per 4-step cycle
    assert!(
        brk_events.len() >= 4,
        "expected at least 4 scheduled slice events, got {}",
        brk_events.len()
    );
    assert_eq!(
        brk_events[0]
            .params
            .get("slice_index")
            .and_then(serde_json::Value::as_u64),
        Some(0)
    );
    assert_eq!(
        brk_events[0]
            .params
            .get("reverse")
            .and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        brk_events[0]
            .params
            .get("pitch")
            .or_else(|| brk_events[0].params.get("pitch_shift"))
            .and_then(serde_json::Value::as_f64),
        Some(5.0)
    );

    assert_eq!(
        brk_events[1]
            .params
            .get("slice_index")
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    assert_eq!(
        brk_events[1]
            .params
            .get("reverse")
            .and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        brk_events[1]
            .params
            .get("pitch")
            .or_else(|| brk_events[1].params.get("pitch_shift"))
            .and_then(serde_json::Value::as_f64),
        Some(-3.0)
    );

    for ev in &brk_events[2..4] {
        assert_eq!(
            ev.params
                .get("slice_index")
                .and_then(serde_json::Value::as_u64),
            Some(2)
        );
        assert_eq!(
            ev.params
                .get("reverse")
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
    }
}

#[test]
fn sampler_chop_rests_stay_silent_without_triggering_slice_zero() {
    let res = compile(
        "bpm: 120\n\
         brk = Sample(\"break.wav\").slice(16)\n\
         #intro 1bar {\n\
             brk [0 _ 2 _].vel(0.9)\n\
         }\n",
    );
    let g = res.graph.expect("graph expected");
    let first_bar_events: Vec<_> = g
        .events
        .iter()
        .filter(|e| e.target_id == "brk" && e.event_type == "note_on" && e.time_in_beats < 4.0)
        .collect();
    assert_eq!(
        first_bar_events.len(),
        8,
        "4-step pattern [0 _ 2 _] repeated across 1 bar (16 steps) must emit 8 hits (not 16)"
    );
    assert_eq!(
        first_bar_events[0]
            .params
            .get("slice_index")
            .and_then(serde_json::Value::as_u64),
        Some(0)
    );
    assert_eq!(
        first_bar_events[1]
            .params
            .get("slice_index")
            .and_then(serde_json::Value::as_u64),
        Some(2)
    );
}
