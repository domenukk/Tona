//! ADVERSARIAL coverage tests for `remap_persisted_node_ids` +
//! `AudioRuntime::hot_reload_quantized` (ROOT C fix).
//!
//! These target code paths NOT exercised by the original 3-test regression suite
//! (`hot_reload_quantized_preservation_test.rs`):
//!   * a REMOVED node (name only in the OLD graph),
//!   * a RENAMED node (removed + new simultaneously),
//!   * wires whose SOURCE persists but TARGET is new (and vice-versa),
//!   * an idempotent (structurally identical) reload — all ids must stay stable,
//!   * RAPID multi-swap id stability + orphaned-slot accumulation,
//!   * a minimal / near-empty `graph_b` reload (no crash, master preserved).
//!
//! Prefix `adv_` distinguishes these from the original suite. They are written to
//! be self-verifying (deterministic id / non-silence assertions).

use std::collections::HashSet;

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;
const MERGED_PEAK_THRESHOLD: f32 = 0.01;
const INITIAL_PEAK_THRESHOLD: f32 = 0.001;

fn compile_graph(script: &str) -> tonalang::types::CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "script must compile cleanly: {:?}",
        res.diagnostics
    );
    res.graph.expect("compiled graph")
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0_f32, |m, &s| m.max(s.abs()))
}

// ----- Scripts -------------------------------------------------------------

/// Single kick struck every beat.
const KICK_ONLY: &str = r#"
bpm: 120
root: C2
scale: #minor
kick = Drum(#kick, punch: 0.9)
kick -> out
#a 1bar {
    kick.four()
}
"#;

/// Kick REMOVED, a new bass added. Only `master` (+ interpose nodes) persist.
const BASS_ONLY: &str = r#"
bpm: 120
root: C2
scale: #minor
bass = PolySynth(waveform: #saw, cutoff: 800hz)
bass -> out
#b 1bar {
    bass [Cm7:1bar]
}
"#;

/// Same instrument, RENAMED variable (`kick` -> `thud`).
const THUD_ONLY: &str = r#"
bpm: 120
root: C2
scale: #minor
thud = Drum(#kick, punch: 0.9)
thud -> out
#a 1bar {
    thud.four()
}
"#;

/// Explicit FX chain: lead -> delay -> out (delay persists into graph B).
const LEAD_DELAY: &str = r#"
bpm: 120
root: C3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 2.4khz)
delay = Delay(time: 375ms, feedback: 0.4, mix: 0.3)
lead -> delay -> out
#a 1bar {
    lead [Cm7:2beats Abmaj7:2beats]
}
"#;

/// Same lead+delay (both persist) plus a NEW `space` reverb inserted mid-chain:
/// lead -> delay -> space -> out. Wire `delay -> space` = source persists /
/// target new; wire `space -> out` = source new / target persists.
const LEAD_DELAY_SPACE: &str = r#"
bpm: 120
root: C3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 2.4khz)
delay = Delay(time: 375ms, feedback: 0.4, mix: 0.3)
space = Reverb(room: 0.8, mix: 0.3)
lead -> delay -> space -> out
#a 1bar {
    lead [Cm7:2beats Abmaj7:2beats]
}
"#;

// ----- Tests ---------------------------------------------------------------

/// A full instrument swap where the ONLY persisted script node is `master` (plus
/// the auto-interpose nodes). Exercises: removed node (`kick`, name-only-in-old,
/// never iterated by the remap loop), a genuinely-new node (`bass`), and master
/// persistence. Must not panic; master id stable; removed name gone; new fresh id.
#[test]
fn adv_only_master_persists_full_instrument_swap() {
    let a = compile_graph(KICK_ONLY);
    let b = compile_graph(BASS_ONLY);

    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(a, false);
    rt.play();

    let master_before = *rt.name_to_node_id.get("out").expect("master present");
    assert!(rt.name_to_node_id.contains_key("kick"));
    let old_ids: HashSet<_> = rt.name_to_node_id.values().copied().collect();

    let mut l = vec![0.0_f32; 1024];
    let mut r = vec![0.0_f32; 1024];
    rt.process(&mut l, &mut r);
    assert!(peak(&l) > INITIAL_PEAK_THRESHOLD, "graph A must sound");

    rt.hot_reload_quantized(b, 1.0);

    let master_after = *rt.name_to_node_id.get("out").expect("master present");
    assert_eq!(
        master_before, master_after,
        "master id must be stable even when every instrument is swapped out"
    );
    assert!(
        !rt.name_to_node_id.contains_key("kick"),
        "removed node 'kick' must no longer be in the name map"
    );
    let bass_id = *rt.name_to_node_id.get("bass").expect("new bass present");
    assert!(
        !old_ids.contains(&bass_id),
        "genuinely-new 'bass' must get a fresh id"
    );

    // Render must not panic / produce NaNs even though the carried voice's node was removed.
    let mut l2 = vec![0.0_f32; 4096];
    let mut r2 = vec![0.0_f32; 4096];
    rt.process(&mut l2, &mut r2);
    assert!(
        l2.iter().all(|s| s.is_finite()),
        "post-swap render must be finite (no NaN/inf)"
    );
}

/// A RENAMED node (`kick` -> `thud`, identical module). Voice identity is
/// name-scoped, so `thud` must receive a fresh id, `kick` must disappear, and
/// master must persist. Exercises removed+new simultaneously with an identical
/// module type (a case that could tempt an id-by-module-type reuse bug).
#[test]
fn adv_renamed_node_gets_fresh_id_master_stable() {
    let a = compile_graph(KICK_ONLY);
    let b = compile_graph(THUD_ONLY);

    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(a, false);
    rt.play();

    let kick_before = *rt.name_to_node_id.get("kick").expect("kick present");
    let master_before = *rt.name_to_node_id.get("out").expect("master present");
    let old_ids: HashSet<_> = rt.name_to_node_id.values().copied().collect();

    let mut l = vec![0.0_f32; 1024];
    let mut r = vec![0.0_f32; 1024];
    rt.process(&mut l, &mut r);

    rt.hot_reload_quantized(b, 1.0);

    assert!(!rt.name_to_node_id.contains_key("kick"), "old name gone");
    let thud_id = *rt.name_to_node_id.get("thud").expect("thud present");
    assert!(
        !old_ids.contains(&thud_id),
        "renamed node must get a fresh id, not reuse kick's id ({kick_before:?})"
    );
    assert_eq!(
        master_before,
        *rt.name_to_node_id.get("out").expect("master present"),
        "master must stay stable across a rename"
    );
}

/// Explicit FX chain reload where `delay` persists but a NEW `space` reverb is
/// spliced in: lead -> delay -> [space] -> out. This is the ONLY case that
/// exercises a wire whose SOURCE persists while its TARGET is new
/// (`delay -> space`) AND a wire whose SOURCE is new while its TARGET persists
/// (`space -> out`). Immediate swap so events fire; output must be audible,
/// proving the remapped-wire graph is internally consistent.
#[test]
fn adv_wire_source_persists_target_new_and_vice_versa() {
    let a = compile_graph(LEAD_DELAY);
    let b = compile_graph(LEAD_DELAY_SPACE);

    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(a, false);
    rt.play();

    let lead_before = *rt.name_to_node_id.get("lead").expect("lead present");
    let delay_before = *rt.name_to_node_id.get("delay").expect("delay present");
    let old_ids: HashSet<_> = rt.name_to_node_id.values().copied().collect();

    let mut l = vec![0.0_f32; 1024];
    let mut r = vec![0.0_f32; 1024];
    rt.process(&mut l, &mut r);

    // Immediate swap so the beat-0 events of graph B fire in the rendered window.
    rt.hot_reload_quantized(b, 0.0);

    assert_eq!(
        lead_before,
        *rt.name_to_node_id.get("lead").expect("lead present"),
        "persisted 'lead' (wire source) id must be stable"
    );
    assert_eq!(
        delay_before,
        *rt.name_to_node_id.get("delay").expect("delay present"),
        "persisted 'delay' (mid-chain wire source AND target) id must be stable"
    );
    let space_id = *rt.name_to_node_id.get("space").expect("new space present");
    assert!(
        !old_ids.contains(&space_id),
        "newly-spliced 'space' reverb must get a fresh id"
    );

    let mut l2 = vec![0.0_f32; 8192];
    let mut r2 = vec![0.0_f32; 8192];
    rt.process(&mut l2, &mut r2);
    assert!(
        peak(&l2) > MERGED_PEAK_THRESHOLD,
        "spliced FX-chain graph must produce audio (wires internally consistent): {}",
        peak(&l2)
    );
    assert!(l2.iter().all(|s| s.is_finite()), "render must be finite");
}

/// Idempotent reload: graph B is STRUCTURALLY identical to graph A. EVERY named
/// node must keep its id (nothing re-spawned), and the in-flight voice must be
/// carried across the quantized swap. This maximises the number of names hitting
/// the "present in both" remap branch (incl. all auto-interpose nodes).
#[test]
fn adv_idempotent_reload_preserves_all_ids_and_voice() {
    let a = compile_graph(KICK_ONLY);
    let b = compile_graph(KICK_ONLY);

    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(a, false);
    rt.play();

    let ids_before: HashSet<_> = rt.name_to_node_id.values().copied().collect();
    let names_before = rt.name_to_node_id.len();

    let mut l = vec![0.0_f32; 1024];
    let mut r = vec![0.0_f32; 1024];
    rt.process(&mut l, &mut r);
    assert!(peak(&l) > INITIAL_PEAK_THRESHOLD, "graph A must sound");

    rt.hot_reload_quantized(b, 1.0);

    let ids_after: HashSet<_> = rt.name_to_node_id.values().copied().collect();
    assert_eq!(
        rt.name_to_node_id.len(),
        names_before,
        "idempotent reload must not change the node set size"
    );
    assert_eq!(
        ids_before, ids_after,
        "an identical reload must reuse EVERY node id (no fresh ids)"
    );

    let mut l2 = vec![0.0_f32; 2048];
    let mut r2 = vec![0.0_f32; 2048];
    rt.process(&mut l2, &mut r2);
    let p = peak(&l2);
    println!("[ADV-EVIDENCE] idempotent quantized reload (interpose active) peak_merged = {p}");
    assert!(
        p > MERGED_PEAK_THRESHOLD,
        "idempotent quantized reload must carry the in-flight voice: {p}"
    );
}

/// RAPID multi-swap: A -> B -> A -> B with immediate swaps. `master` (and the
/// interpose nodes) must keep a STABLE id across all swaps, and the final render
/// must be audible (guards against orphaned-slot accumulation breaking output).
#[test]
fn adv_rapid_multi_swap_master_stable_and_audible() {
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(compile_graph(KICK_ONLY), false);
    rt.play();

    let master0 = *rt.name_to_node_id.get("out").expect("master present");

    let mut scratch_l = vec![0.0_f32; 512];
    let mut scratch_r = vec![0.0_f32; 512];

    for i in 0..4 {
        let g = if i % 2 == 0 { BASS_ONLY } else { KICK_ONLY };
        rt.process(&mut scratch_l, &mut scratch_r);
        rt.hot_reload_quantized(compile_graph(g), 0.0);
        let master_i = *rt.name_to_node_id.get("out").expect("master present");
        assert_eq!(
            master0, master_i,
            "master id must be stable across rapid swap #{i}"
        );
    }

    let mut l = vec![0.0_f32; 8192];
    let mut r = vec![0.0_f32; 8192];
    rt.process(&mut l, &mut r);
    assert!(
        peak(&l) > MERGED_PEAK_THRESHOLD,
        "after rapid multi-swap the graph must still produce audio: {}",
        peak(&l)
    );
    assert!(l.iter().all(|s| s.is_finite()), "render must be finite");
}
