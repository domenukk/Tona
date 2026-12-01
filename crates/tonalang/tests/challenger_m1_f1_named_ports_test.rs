//! CHALLENGER M1 — independent empirical verification of F1 named-audio-port
//! routing, exercised through the PUBLIC `compile_to_serialized_graph` entry
//! point (a different, more end-to-end path than the worker's private-function
//! unit tests). Builds `CompiledGraph`s by hand and inspects the resulting
//! `SerializedWire.target_port` strings.

use audio_engine::{graph::NodeId, persistence::SerializedGraph};
use hashbrown::HashMap;
use tonalang::{
    audio_engine_bridge::{compile_to_serialized_graph, resolve_target_port},
    types::{AudioConnection, AudioNodeConfig, CompiledGraph},
};

fn node(id: &str, module_type: &str) -> (String, AudioNodeConfig) {
    (
        id.to_string(),
        AudioNodeConfig {
            id: id.to_string(),
            module_type: module_type.to_string(),
            params: HashMap::new(),
        },
    )
}

fn conn(src: &str, tgt: &str, param: Option<&str>, is_mod: bool) -> AudioConnection {
    AudioConnection {
        source_id: src.to_string(),
        source_port: None,
        target_id: tgt.to_string(),
        is_modulation: is_mod,
        target_param: param.map(str::to_string),
        mod_amount: None,
        mod_offset: None,
        mod_via: None,
    }
}

fn graph(
    nodes: Vec<(String, AudioNodeConfig)>,
    connections: Vec<AudioConnection>,
) -> CompiledGraph {
    CompiledGraph {
        bpm: 120.0,
        root: "C".to_string(),
        scale: "major".to_string(),
        nodes: nodes.into_iter().collect(),
        connections,
        events: Vec::new(),
        loop_length_beats: 4.0,
        loop_region_beats: None,
        loop_enabled: true,
        entry_beat: 0.0,
        markers: Vec::new(),
        sections: HashMap::new(),
        section_time_scales: HashMap::new(),
        sample_buffers: HashMap::new(),
    }
}

/// Collect the `target_port` strings for all wires whose target is `target_name`.
fn ports_into(
    sg: &SerializedGraph,
    ids: &HashMap<String, NodeId>,
    target_name: &str,
) -> Vec<String> {
    let tgt = ids[target_name];
    sg.wires
        .iter()
        .filter(|w| w.target_node == tgt)
        .map(|w| w.target_port.clone())
        .collect()
}

#[test]
fn f1_plain_audio_sidechain_routes_to_named_port() {
    // reverb -> out.sidechain as a PLAIN AUDIO connection (is_modulation=false).
    let g = graph(
        vec![node("rev", "Reverb"), node("mstr", "MasterBus")],
        vec![conn("rev", "mstr", Some("sidechain"), false)],
    );
    let (sg, ids) = compile_to_serialized_graph(&g);
    let ports = ports_into(&sg, &ids, "mstr");
    assert_eq!(ports, vec!["sidechain".to_string()], "got {ports:?}");
}

#[test]
fn f1_plain_audio_mixer_aux_returns_route_to_named_ports() {
    let g = graph(
        vec![
            node("fx1", "Reverb"),
            node("fx2", "Delay"),
            node("mix", "Mixer"),
        ],
        vec![
            conn("fx1", "mix", Some("aux1_in"), false),
            conn("fx2", "mix", Some("aux2_in"), false),
        ],
    );
    let (sg, ids) = compile_to_serialized_graph(&g);
    let mut ports = ports_into(&sg, &ids, "mix");
    ports.sort();
    assert_eq!(
        ports,
        vec!["aux1_in".to_string(), "aux2_in".to_string()],
        "got {ports:?}"
    );
}

#[test]
fn f1_none_target_param_lands_on_default_first_input() {
    let g = graph(
        vec![node("bass", "Oscillator"), node("mstr", "MasterBus")],
        vec![conn("bass", "mstr", None, false)],
    );
    let (sg, ids) = compile_to_serialized_graph(&g);
    let ports = ports_into(&sg, &ids, "mstr");
    assert_eq!(
        ports,
        vec!["in".to_string()],
        "None must land on default input; got {ports:?}"
    );
    // Cross-check the resolver agrees the default first input is "in".
    assert_eq!(resolve_target_port("MasterBus", None), "in");
}

#[test]
fn f1_same_target_different_ports_not_merged() {
    // One None (=> in) and one Some(sidechain) (=> sidechain) into the SAME master,
    // from DIFFERENT sources. Must produce two distinct wires.
    let g = graph(
        vec![
            node("kick", "Oscillator"),
            node("duck", "Oscillator"),
            node("mstr", "MasterBus"),
        ],
        vec![
            conn("kick", "mstr", None, false),
            conn("duck", "mstr", Some("sidechain"), false),
        ],
    );
    let (sg, ids) = compile_to_serialized_graph(&g);
    let mut ports = ports_into(&sg, &ids, "mstr");
    ports.sort();
    assert_eq!(
        ports,
        vec!["in".to_string(), "sidechain".to_string()],
        "connections must not be merged; got {ports:?}"
    );
}

#[test]
fn f1_same_source_same_target_different_ports_not_merged() {
    // Harder case: SAME source AND SAME target, differing only by target_param.
    // The dedup key must include target_param so both survive.
    let g = graph(
        vec![node("kick", "Oscillator"), node("mstr", "MasterBus")],
        vec![
            conn("kick", "mstr", None, false),
            conn("kick", "mstr", Some("sidechain"), false),
        ],
    );
    let (sg, ids) = compile_to_serialized_graph(&g);
    let mut ports = ports_into(&sg, &ids, "mstr");
    ports.sort();
    assert_eq!(
        ports,
        vec!["in".to_string(), "sidechain".to_string()],
        "same-src/same-tgt/diff-port must not merge; got {ports:?}"
    );
}

#[test]
fn f1_mixer_none_group_stays_positional() {
    // None-target audio into a Mixer keeps positional in{N} wiring, not the
    // control default port and not aux ports.
    let g = graph(
        vec![
            node("a", "Oscillator"),
            node("b", "Oscillator"),
            node("c", "Oscillator"),
            node("mix", "Mixer"),
        ],
        vec![
            conn("a", "mix", None, false),
            conn("b", "mix", None, false),
            conn("c", "mix", None, false),
        ],
    );
    let (sg, ids) = compile_to_serialized_graph(&g);
    let mut ports = ports_into(&sg, &ids, "mix");
    ports.sort();
    assert_eq!(
        ports,
        vec!["in0".to_string(), "in1".to_string(), "in2".to_string()],
        "got {ports:?}"
    );
}

#[test]
fn f1_default_none_wiring_is_stable_baseline() {
    // Regression/parity: a graph containing ONLY None connections must produce
    // wires whose target ports are exactly the resolver defaults — proving the
    // dedup/group key change did not perturb existing corpus behavior.
    let g = graph(
        vec![
            node("osc", "Oscillator"),
            node("cmp", "Compressor"),
            node("mstr", "MasterBus"),
        ],
        vec![
            conn("osc", "cmp", None, false),
            conn("cmp", "mstr", None, false),
        ],
    );
    let (sg, ids) = compile_to_serialized_graph(&g);
    let into_cmp = ports_into(&sg, &ids, "cmp");
    let into_mstr = ports_into(&sg, &ids, "mstr");
    assert_eq!(
        into_cmp,
        vec![resolve_target_port("Compressor", None)],
        "got {into_cmp:?}"
    );
    assert_eq!(
        into_mstr,
        vec![resolve_target_port("MasterBus", None)],
        "got {into_mstr:?}"
    );
}

#[test]
fn f1_resolver_direct_named_ports() {
    // Direct resolver checks (public fn) for the exact named ports F1 targets.
    assert_eq!(
        resolve_target_port("MasterBus", Some("sidechain")),
        "sidechain"
    );
    assert_eq!(resolve_target_port("Mixer", Some("aux1_in")), "aux1_in");
    assert_eq!(resolve_target_port("Mixer", Some("aux2_in")), "aux2_in");
    // Unknown/typo'd port silently degrades to default first input (documented).
    let fallback = resolve_target_port("MasterBus", Some("nonexistent_port_xyz"));
    assert_eq!(
        fallback, "in",
        "unknown port should fall back to default input, got {fallback}"
    );
}
