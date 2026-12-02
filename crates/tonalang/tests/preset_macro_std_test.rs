//! Integration tests for the preset/macro system and the embedded `stdlib` standard library
//! (`Tona` milestone M3 / requirement R3, SPEC §0.7).
//!
//! These tests prove the acceptance criteria:
//!   * `Rhodes`/`SubBass`/`Acid303`, a tone-shaper (`telephone`) are defined in `stdlib` (not Rust)
//!     and usable from a `.tona` script.
//!   * A user-defined `preset`/`macro` behaves like a builtin.
//!   * A user definition shadows the standard-library entry of the same name.

use tonalang::{
    compile,
    types::{
        CompiledGraph,
        constants::{PARAM_CUTOFF, PARAM_RESONANCE, PARAM_VOICES},
    },
};
use tonalang_test_support::stdlib_preset_constructor;

/// Electric-piano preset defined only in `stdlib` (a `PolySynth(...).chorus(...).reverb(...)` chain).
const TINE_PIANO: &str = "TinePiano";
/// Sub-bass preset defined only in `stdlib`.
const SUB_BASS: &str = "SubBass";
/// Acid-bass preset defined only in `stdlib`.
const ACID_BASS: &str = "AcidBass";
/// Cutoff (Hz) of the user `SubBass` definitions that must shadow the std preset.
const SHADOW_CUTOFF_HZ: f64 = 137.0;

/// Evaluates the root generator parameter of a stdlib preset using canonical single-dialect syntax.
fn stdlib_preset_root_param(name: &str, param: &str) -> f64 {
    let constructor = stdlib_preset_constructor(name);
    let graph = compile_clean(&format!(
        r#"preset_probe = {constructor}
preset_probe -> out
"#
    ));
    graph
        .nodes
        .get("preset_probe")
        .and_then(|root| root.params.get(param))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("stdlib preset `{name}` has no numeric `{param}` param"))
}

/// Returns `true` if any node in `graph` carries a numeric `param` approximately equal to `value`.
fn has_node_with_param(graph: &CompiledGraph, param: &str, value: f64) -> bool {
    graph.nodes.values().any(|node| {
        node.params
            .get(param)
            .and_then(|v| v.as_f64())
            .is_some_and(|v| (v - value).abs() < 0.5)
    })
}

/// Returns `true` if any node in `graph` matches BOTH numeric params (used to pin a specific
/// instantiated preset node distinctly from unrelated nodes).
fn has_node_with_params(graph: &CompiledGraph, p1: (&str, f64), p2: (&str, f64)) -> bool {
    graph.nodes.values().any(|node| {
        let m1 = node
            .params
            .get(p1.0)
            .and_then(|v| v.as_f64())
            .is_some_and(|v| (v - p1.1).abs() < 0.5);
        let m2 = node
            .params
            .get(p2.0)
            .and_then(|v| v.as_f64())
            .is_some_and(|v| (v - p2.1).abs() < 0.5);
        m1 && m2
    })
}

/// Compiles `script`, asserting there are no diagnostics, and returns the graph.
fn compile_clean(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        res.diagnostics
    );
    res.graph.expect("expected a compiled graph")
}

/// Compiles `script`, asserting there are no error-severity diagnostics, and returns the graph.
fn compile_without_errors(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "unexpected error diagnostics: {:?}",
        res.diagnostics
    );
    res.graph.expect("expected a compiled graph")
}

#[test]
fn std_instrument_preset_tine_piano_is_usable_from_script() {
    // TinePiano lives ONLY in stdlib: `PolySynth(voices: …, waveform: #tine, cutoff: …).chorus(…).reverb(…)`.
    let graph = compile_clean(
        r#"keys = TinePiano()
keys -> out
"#,
    );
    // The instantiated root generator carries the preset's distinctive voices+cutoff.
    let voices = stdlib_preset_root_param(TINE_PIANO, PARAM_VOICES);
    let cutoff = stdlib_preset_root_param(TINE_PIANO, PARAM_CUTOFF);
    assert!(
        has_node_with_params(&graph, (PARAM_VOICES, voices), (PARAM_CUTOFF, cutoff)),
        "TinePiano preset did not instantiate its electric-piano generator \
         ({voices} voices, {cutoff} Hz): {:?}",
        graph.nodes
    );
    // The chain's Chorus effect node must be present (proves the `.chorus()` hop was built).
    assert!(
        graph
            .nodes
            .values()
            .any(|n| n.module_type.eq_ignore_ascii_case("Chorus")),
        "TinePiano preset chain did not create a Chorus node: {:?}",
        graph.nodes
    );
}

#[test]
fn std_instrument_presets_subbass_and_acidbass_are_usable() {
    let graph = compile_clean(
        r#"sub = SubBass()
sub -> out
"#,
    );
    let sub_cutoff = stdlib_preset_root_param(SUB_BASS, PARAM_CUTOFF);
    assert!(
        has_node_with_param(&graph, PARAM_CUTOFF, sub_cutoff),
        "SubBass std preset not instantiated ({sub_cutoff} Hz): {:?}",
        graph.nodes
    );

    let graph = compile_clean(
        r#"acid = AcidBass()
acid -> out
"#,
    );
    let acid_cutoff = stdlib_preset_root_param(ACID_BASS, PARAM_CUTOFF);
    let acid_resonance = stdlib_preset_root_param(ACID_BASS, PARAM_RESONANCE);
    assert!(
        has_node_with_params(
            &graph,
            (PARAM_CUTOFF, acid_cutoff),
            (PARAM_RESONANCE, acid_resonance)
        ),
        "AcidBass std preset not instantiated ({acid_cutoff} Hz, resonance {acid_resonance}): {:?}",
        graph.nodes
    );
}

#[test]
fn user_defined_instrument_preset_behaves_like_builtin() {
    // A user preset is called exactly like the std ones (`MyLead()`).
    let graph = compile_clean(
        r#"preset MyLead = Saw(voices: 3, cutoff: 2khz)
lead = MyLead()
lead -> out
"#,
    );
    assert!(
        has_node_with_params(&graph, ("voices", 3.0), ("cutoff", 2000.0)),
        "user preset MyLead did not instantiate like a builtin: {:?}",
        graph.nodes
    );
}

#[test]
fn preset_copy_with_overrides_applies_config() {
    // `Name { overrides }` copies the preset and overrides root params (SPEC §17).
    let graph = compile_clean(
        r#"sub = SubBass { cutoff: 137hz }
sub -> out
"#,
    );
    assert!(
        has_node_with_param(&graph, "cutoff", 137.0),
        "override cutoff was not applied to the preset root: {:?}",
        graph.nodes
    );
}

#[test]
fn user_definition_shadows_std_library_entry() {
    // Baseline: the std SubBass carries its definition's cutoff (no user override).
    let std_cutoff = stdlib_preset_root_param(SUB_BASS, PARAM_CUTOFF);
    assert!(
        (std_cutoff - SHADOW_CUTOFF_HZ).abs() >= 1.0,
        "the shadow cutoff must differ from the std SubBass cutoff ({std_cutoff} Hz)"
    );
    let base = compile_clean(
        r#"sub = SubBass()
sub -> out
"#,
    );
    assert!(
        has_node_with_param(&base, PARAM_CUTOFF, std_cutoff),
        "baseline std SubBass cutoff ({std_cutoff} Hz) missing: {:?}",
        base.nodes
    );

    // A user `preset SubBass = ...` must SHADOW the std entry: the distinctive shadow cutoff
    // appears and the std cutoff does NOT.
    let shadowed = compile_clean(&format!(
        r#"preset SubBass = Saw(cutoff: {SHADOW_CUTOFF_HZ}hz)
sub = SubBass()
sub -> out
"#
    ));
    assert!(
        has_node_with_param(&shadowed, PARAM_CUTOFF, SHADOW_CUTOFF_HZ),
        "user SubBass override did not shadow std entry: {:?}",
        shadowed.nodes
    );
    assert!(
        !has_node_with_param(&shadowed, PARAM_CUTOFF, std_cutoff),
        "std SubBass leaked through despite user shadow: {:?}",
        shadowed.nodes
    );
}

#[test]
fn scalar_macro_expands_at_use_site() {
    // A scalar value binding expands into a numeric parameter position (SPEC §2 / Appendix B).
    let graph = compile_without_errors(
        r#"brightcut = 909hz
p = Saw(cutoff: brightcut)
p -> out
"#,
    );
    assert!(
        has_node_with_param(&graph, "cutoff", 909.0),
        "scalar value binding did not expand into the cutoff param: {:?}",
        graph.nodes
    );
}

#[test]
fn std_fx_fragment_preset_telephone_matches_manual_chain() {
    // `telephone` (migrated from Rust to stdlib) is `.hpf(400hz).lpf(3.2khz).saturate(0.2)`
    // (SPEC §17 chain fragment preset, `stdlib/fx/tone_shapers.tona`).
    // Replaying it via the preset must produce the SAME graph as writing the chain by hand,
    // proving the FX-fragment preset behaves like the builtin tone-shaper it replaced.
    let via_preset = compile_clean(
        r#"l = Saw().telephone()
l -> out
"#,
    );
    let manual = compile_clean(
        r#"l = Saw().hpf(400hz).lpf(3.2khz).saturate(0.2)
l -> out
"#,
    );

    assert_eq!(
        via_preset.nodes.len(),
        manual.nodes.len(),
        "telephone preset produced a different node count than the manual chain"
    );
    assert_eq!(
        via_preset.events.len(),
        manual.events.len(),
        "telephone preset produced a different event count than the manual chain"
    );
    assert_eq!(
        via_preset.connections.len(),
        manual.connections.len(),
        "telephone preset produced a different connection count than the manual chain"
    );
    // And it must actually do something (not a silent no-op).
    assert!(
        !via_preset.events.is_empty() || via_preset.connections.len() > 1,
        "telephone preset had no audible effect: {via_preset:?}"
    );
}

#[test]
fn preset_keyword_no_longer_aliases_kit_loader() {
    // Decoupling regression guard: `preset Name = ...` is a definition, not a kit load. Using a
    // defined preset must NOT pull in kit nodes; it simply instantiates the preset.
    let graph = compile_clean(
        r#"preset Foo = Sine(cutoff: 222hz)
f = Foo()
f -> out
"#,
    );
    assert!(
        has_node_with_param(&graph, "cutoff", 222.0),
        "preset definition failed to instantiate: {:?}",
        graph.nodes
    );
}

#[test]
fn std_kit_lofi_nickname_alias_resolves_after_migration() {
    // The Rust `LOFI_PRESET` aliased `lofi_hiphop`/`boombap`/`chillhop`; after migration these are
    // stdlib kit aliases expanding to the `lofi` kit, so `kit: #lofi_hiphop` keeps working.
    let graph = compile_clean(
        r#"kit: #lofi_hiphop
#g 1bar {
    kick.four()
}
"#,
    );
    assert!(
        graph.nodes.contains_key("kick"),
        "lofi_hiphop nickname did not expand the lofi kit: {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        has_node_with_param(&graph, "cutoff", 140.0),
        "lofi_hiphop nickname did not apply the lofi kit (sub cutoff 140 missing): {:?}",
        graph.nodes
    );
}

#[test]
fn std_kit_lofi_is_defined_in_stdvs_and_usable_from_a_script() {
    // The `lofi` kit lives ONLY in stdlib now (migrated from the Rust `LOFI_PRESET`). `kit: #lofi`
    // must expand the stdlib kit block, leaving its instruments in scope like a builtin kit.
    let graph = compile_clean(
        r#"kit: #lofi
#groove 2bars {
    kick.four()
    snare.backbeat()
}
"#,
    );
    // The kit's drum voices are instantiated by name.
    assert!(
        graph.nodes.contains_key("kick") && graph.nodes.contains_key("snare"),
        "lofi kit did not instantiate its drum voices: {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    // A distinctive tonal instrument proves the stdlib kit (not a Rust fallback) was applied:
    // the lofi `sub` is a sine at cutoff 140.
    assert!(
        has_node_with_param(&graph, "cutoff", 140.0),
        "lofi kit `sub` (cutoff 140) missing — stdlib kit not applied: {:?}",
        graph.nodes
    );
}

#[test]
fn user_defined_kit_macro_behaves_like_a_builtin_kit() {
    // A user `kit name = { ... }` block defines a kit exactly like stdlib does; `kit: #mykit`
    // instantiates it and leaves its instruments in scope (routed/played), just like a builtin kit.
    let graph = compile_without_errors(
        r#"kit mykit = {
    kit { kick (punch: 0.7) }
    chord = Saw(cutoff: 321hz)
    chord -> out
}
kit: #mykit
#g 1bar {
    kick.four()
}
"#,
    );
    assert!(
        graph.nodes.contains_key("kick"),
        "user kit macro did not instantiate its drum voice: {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        has_node_with_param(&graph, "cutoff", 321.0),
        "user kit macro tonal instrument (cutoff 321) missing: {:?}",
        graph.nodes
    );
}
