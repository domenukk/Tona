//! Regression tests: static `.lpf` / `.hpf` calls are chain DEVICES (SPEC §9), so a declared
//! track's effect chain — including a sliced `Sample(...)` — keeps its filters in the audio path.
//!
//! Before the fix, `.lpf(x)` / `.hpf(x)` scheduled a cutoff SWEEP against the anonymous
//! constructor id (`sample_0`), which the declaration rename then orphaned, so every
//! `amen = Sample("..").hpf(420.hz)` played the raw sample.

use tonalang::{
    compile,
    types::{
        AudioConnection, CompiledGraph, ScheduledEvent,
        constants::{
            MODULE_HIGH_PASS, MODULE_LOW_PASS, MODULE_SAMPLER, PARAM_SLICE_COUNT, SEVERITY_ERROR,
        },
    },
};

const PARAM_CUTOFF: &str = "cutoff";
const PARAM_SLICE_INDEX: &str = "slice_index";
const PARAM_TARGET_ID: &str = "target_id";
const EVENT_AUTOMATE: &str = "automate";
const EVENT_NOTE_ON: &str = "note_on";
const SLICES: u64 = 32;
const HPF_HZ: f64 = 420.0;
const LPF_HZ: f64 = 300.0;
/// Upper bound on chain hops walked from a source towards the output.
const MAX_CHAIN_HOPS: usize = 16;

fn graph_of(script: &str) -> CompiledGraph {
    let result = compile(script);
    let errors: Vec<String> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(ToString::to_string)
        .collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    result.graph.expect("script should compile to a graph")
}

fn song(declarations: &str, section_rows: &str) -> String {
    format!(
        r#"bpm: 174
automix: off
{declarations}
#a 1bar {{
{section_rows}
}}
"#
    )
}

fn audio_out_of<'a>(g: &'a CompiledGraph, source: &str) -> Vec<&'a AudioConnection> {
    g.connections
        .iter()
        .filter(|c| c.source_id == source && !c.is_modulation)
        .collect()
}

/// The single-successor audio path starting at `source` (source first).
fn chain_from(g: &CompiledGraph, source: &str) -> Vec<String> {
    let mut path = vec![source.to_string()];
    for _ in 0..MAX_CHAIN_HOPS {
        let outs = audio_out_of(g, path.last().expect("path is never empty"));
        let [only] = outs.as_slice() else { break };
        path.push(only.target_id.clone());
    }
    path
}

fn module_of<'a>(g: &'a CompiledGraph, id: &str) -> &'a str {
    g.nodes
        .get(id)
        .map_or("<missing>", |n| n.module_type.as_str())
}

fn cutoff_of(g: &CompiledGraph, id: &str) -> Option<f64> {
    g.nodes[id].params.get(PARAM_CUTOFF)?.as_f64()
}

/// Asserts `source`'s audio path runs through devices of `modules` (in order) with `cutoffs`,
/// and that `source` has no other audio output bypassing them.
fn assert_chain(g: &CompiledGraph, source: &str, modules: &[&str], cutoffs: &[f64]) {
    let path = chain_from(g, source);
    let devices: Vec<&str> = path[1..].iter().map(|id| module_of(g, id)).collect();
    assert!(
        devices.starts_with(modules),
        "{source} path {path:?} ({devices:?}) must start with {modules:?}"
    );
    for (id, want) in path[1..].iter().zip(cutoffs) {
        assert_eq!(cutoff_of(g, id), Some(*want), "cutoff of {id}");
    }
    assert_eq!(
        audio_out_of(g, source).len(),
        1,
        "{source} must not bypass its chain"
    );
}

fn note_ons<'a>(g: &'a CompiledGraph, target: &str) -> Vec<&'a ScheduledEvent> {
    g.events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON && e.target_id == target)
        .collect()
}

fn assert_sliced_sampler(g: &CompiledGraph, id: &str) {
    let node = &g.nodes[id];
    assert_eq!(node.module_type, MODULE_SAMPLER);
    assert_eq!(
        node.params
            .get(PARAM_SLICE_COUNT)
            .and_then(serde_json::Value::as_u64),
        Some(SLICES)
    );
}

/// Asserts the `[0 1 2 3]` slice pattern reaches the sampler as slice-index note-ons.
fn assert_slice_steps_trigger_sampler(g: &CompiledGraph, id: &str) {
    let slice_indices: Vec<u64> = note_ons(g, id)
        .iter()
        .map(|e| {
            e.params
                .get(PARAM_SLICE_INDEX)
                .and_then(serde_json::Value::as_u64)
                .expect("every sliced step carries its slice index")
        })
        .collect();
    assert!(
        slice_indices.starts_with(&[0, 1, 2, 3]),
        "slice steps must trigger {id}: {:?}",
        g.events
    );
}

#[test]
fn static_hpf_on_sample_inserts_high_pass_device() {
    let g = graph_of(&song(
        "amen = Sample(\"breaks/amen.wav\").hpf(420hz)",
        "    amen [0 1 2 3]",
    ));
    assert_chain(&g, "amen", &[MODULE_HIGH_PASS], &[HPF_HZ]);
    assert!(
        g.events.iter().all(|e| e.event_type != EVENT_AUTOMATE),
        "a static .hpf must not schedule a sweep: {:?}",
        g.events
    );
}

#[test]
fn hpf_before_slice_keeps_device_and_slices_root_sampler() {
    let g = graph_of(&song(
        "amen = Sample(\"breaks/amen.wav\").hpf(420hz).slice(32, choke: true)",
        "    amen [0 1 2 3]",
    ));
    assert_sliced_sampler(&g, "amen");
    assert_chain(&g, "amen", &[MODULE_HIGH_PASS], &[HPF_HZ]);
    assert_slice_steps_trigger_sampler(&g, "amen");
}

#[test]
fn lpf_after_slice_keeps_device_and_slices_root_sampler() {
    let g = graph_of(&song(
        "amen = Sample(\"breaks/amen.wav\").slice(32, choke: true).lpf(300hz)",
        "    amen [0 1 2 3]",
    ));
    assert_sliced_sampler(&g, "amen");
    assert_chain(&g, "amen", &[MODULE_LOW_PASS], &[LPF_HZ]);
    assert_slice_steps_trigger_sampler(&g, "amen");
}

#[test]
fn chained_filters_insert_in_written_order() {
    let g = graph_of(&song(
        "hiss = Noise().hpf(800hz).lpf(6khz)",
        "    hiss [x x]",
    ));
    assert_chain(
        &g,
        "hiss",
        &[MODULE_HIGH_PASS, MODULE_LOW_PASS],
        &[800.0, 6000.0],
    );
}

#[test]
fn declaration_sweep_follows_renamed_node() {
    let g = graph_of(&song(
        "lead = Saw().lpf(400hz -> 3800hz)",
        "    lead [C4 E4]",
    ));
    let sweeps: Vec<&ScheduledEvent> = g
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_AUTOMATE)
        .collect();
    assert!(
        !sweeps.is_empty(),
        "arrow sweep form must schedule an automate sweep"
    );
    for sweep in sweeps {
        assert_eq!(
            sweep.target_id, "lead",
            "sweep orphaned on ctor id: {sweep:?}"
        );
        assert_eq!(
            sweep
                .params
                .get(PARAM_TARGET_ID)
                .and_then(serde_json::Value::as_str),
            Some("lead")
        );
    }
}

#[test]
fn lfo_cable_reaches_chain_lpf_device() {
    let g = graph_of(&song(
        "breath = Lfo(rate: 1/4)\nair = Noise().lpf(2khz)\nbreath * 900hz -> air.lpf.cutoff",
        "    air [x x]",
    ));
    let lpf_id = &chain_from(&g, "air")[1];
    assert_eq!(module_of(&g, lpf_id), MODULE_LOW_PASS);
    assert!(
        g.connections.iter().any(|c| c.is_modulation
            && c.target_id == *lpf_id
            && c.target_param.as_deref() == Some(PARAM_CUTOFF)),
        "LFO must modulate the lpf device: {:?}",
        g.connections
    );
}

fn cutoff_sweep_targets(g: &CompiledGraph) -> Vec<&str> {
    g.events
        .iter()
        .filter(|e| e.event_type == EVENT_AUTOMATE)
        .filter_map(|e| {
            e.params
                .get(PARAM_TARGET_ID)
                .and_then(serde_json::Value::as_str)
        })
        .collect()
}

#[test]
fn track_cutoff_addresses_source_or_chain_filter() {
    let g = graph_of(&song(
        r#"arp = Saw(cutoff: 800hz).lpf(2khz)
riser = Noise().lpf(2khz)"#,
        r#"    arp [C4 E4]
    riser [x x]
    arp.cutoff 800hz -> 9khz over 1bar
    riser.cutoff 800hz -> 9khz over 1bar"#,
    ));
    let riser_lpf = chain_from(&g, "riser")[1].clone();
    assert_eq!(module_of(&g, &riser_lpf), MODULE_LOW_PASS);
    let targets = cutoff_sweep_targets(&g);
    assert!(
        targets.contains(&"arp"),
        "synth owns its cutoff: {targets:?}"
    );
    assert!(
        targets.contains(&riser_lpf.as_str()),
        "Noise has no cutoff, so riser.cutoff is its lpf device: {targets:?}"
    );
}
