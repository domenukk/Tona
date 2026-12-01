//! Regression tests for voice / DSP-state / master-output preservation across a QUANTIZED
//! hot-reload (`AudioRuntime::hot_reload_quantized`).
//!
//! Root cause (ROOT C): `hot_reload_quantized` used to spawn every reloaded node under a fresh
//! random UUID `NodeId`, so its own preservation guard never matched a persisted node. Every node
//! was re-spawned as a zero-state instance and the in-flight voice / DSP state / master-output
//! routing was orphaned across the swap. With the default mix/master interpose active
//! (`kick -> __automix -> out`), the orphaned voice never reached the new master bus -> SILENCE.
//!
//! The fix reuses the existing `NodeId` for every script name present in BOTH the live and the newly
//! compiled graph. These tests assert the fix generally (not just for the CRDT E2E scenario):
//! non-silence across a quantized swap with the interpose active, a `quantize = 0.0` control, and
//! `NodeId` stability for persisted nodes vs. fresh ids for genuinely-new nodes.

use std::collections::HashSet;

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;
/// Merged-window non-silence threshold (mirrors the CRDT E2E assertion).
const MERGED_PEAK_THRESHOLD: f32 = 0.01;
/// Initial in-flight-voice presence threshold before the swap.
const INITIAL_PEAK_THRESHOLD: f32 = 0.001;

/// Graph A: a single kick struck on every beat. The beat-0 hit is the in-flight voice that must
/// survive the quantized swap.
const SCRIPT_A: &str = r"
bpm: 126
root: G2
scale: #minor

kick = Drum(#kick, punch: 0.9)
kick -> out

#intro 1bar {
    kick.four()
}
";

/// Graph B: keeps `kick` (its voice must be carried) and ADDS `hat` + `stab` (genuinely-new nodes).
/// All note events are at beats 0-3, so with `quantize_bars = 1.0` (next swap beat = 4.0) NONE of
/// them fire in the immediate post-swap window -> the only possible energy is the carried kick voice.
const SCRIPT_B: &str = r"
bpm: 126
root: G2
scale: #minor

kick = Drum(#kick, punch: 0.9)
hat = Drum(#hat_closed)
stab = PolySynth(waveform: #saw, cutoff: 2.4khz)

kick -> out
hat -> out
stab -> out

#groove 1bar {
    kick.four()
    hat [x x x x  x x x x  _ _ _ _  _ _ _ _].vel(0.6)
    stab [Gm7:2beats  Ebmaj7:2beats].vel(0.7)
}
";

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

/// Core regression: with the mix/master interpose ACTIVE (the default `compile()` path) and NO event
/// firing in the immediate post-swap window, the in-flight kick voice must be carried across a
/// quantized swap and produce audible output. Pre-fix this rendered total silence (peak == 0).
#[test]
fn quantized_hot_reload_preserves_in_flight_voice_with_interpose_active() {
    let graph_a = compile_graph(SCRIPT_A);
    let graph_b = compile_graph(SCRIPT_B);

    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph_a, false);
    runtime.play();

    // Strike / establish the in-flight kick voice.
    let mut pre_l = vec![0.0_f32; 1024];
    let mut pre_r = vec![0.0_f32; 1024];
    runtime.process(&mut pre_l, &mut pre_r);
    let peak_a = peak(&pre_l);
    assert!(
        peak_a > INITIAL_PEAK_THRESHOLD,
        "graph A must produce an in-flight voice before the swap: {peak_a}"
    );

    // Quantized swap one bar out; no graph_b event fires before beat 4.0.
    runtime.hot_reload_quantized(graph_b, 1.0);

    let mut merged_l = vec![0.0_f32; 2048];
    let mut merged_r = vec![0.0_f32; 2048];
    runtime.process(&mut merged_l, &mut merged_r);
    let peak_merged = peak(&merged_l);

    assert!(
        peak_merged > MERGED_PEAK_THRESHOLD,
        "quantized swap must preserve the in-flight voice (interpose active); \
         got silence/low energy: {peak_merged}"
    );
}

/// Control: an IMMEDIATE swap (`quantize = 0.0`) must still produce sound. This guards against a
/// bogus "fix" that only avoids silence by effectively disabling the swap window.
#[test]
fn immediate_hot_reload_produces_sound_control() {
    let graph_a = compile_graph(SCRIPT_A);
    let graph_b = compile_graph(SCRIPT_B);

    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph_a, false);
    runtime.play();

    let mut pre_l = vec![0.0_f32; 1024];
    let mut pre_r = vec![0.0_f32; 1024];
    runtime.process(&mut pre_l, &mut pre_r);

    // Immediate swap: graph_b's beat-0 events fire in the rendered window.
    runtime.hot_reload_quantized(graph_b, 0.0);

    let mut merged_l = vec![0.0_f32; 4096];
    let mut merged_r = vec![0.0_f32; 4096];
    runtime.process(&mut merged_l, &mut merged_r);
    let peak_merged = peak(&merged_l);

    assert!(
        peak_merged > MERGED_PEAK_THRESHOLD,
        "immediate (quantize=0.0) swap must produce sound: {peak_merged}"
    );
}

/// The persisted `master` bus (and other still-present nodes) must keep their `NodeId` across the
/// swap, while a genuinely-new node must receive a fresh id. This is the direct, mechanism-level
/// assertion of the fix (id reuse for persisted names).
#[test]
fn quantized_hot_reload_keeps_persisted_node_ids_and_mints_new_ones() {
    let graph_a = compile_graph(SCRIPT_A);
    let graph_b = compile_graph(SCRIPT_B);

    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph_a, false);
    runtime.play();

    let master_id_before = *runtime
        .name_to_node_id
        .get("out")
        .expect("master node present after load_graph");
    let kick_id_before = *runtime
        .name_to_node_id
        .get("kick")
        .expect("kick node present after load_graph");
    let old_ids: HashSet<_> = runtime.name_to_node_id.values().copied().collect();
    // `hat` is genuinely new in graph B; it must not exist yet.
    assert!(!runtime.name_to_node_id.contains_key("hat"));

    let mut pre_l = vec![0.0_f32; 1024];
    let mut pre_r = vec![0.0_f32; 1024];
    runtime.process(&mut pre_l, &mut pre_r);

    runtime.hot_reload_quantized(graph_b, 1.0);

    // Persisted nodes keep their exact id -> the preservation guard skips re-spawn.
    let master_id_after = *runtime
        .name_to_node_id
        .get("out")
        .expect("master node present after swap");
    assert_eq!(
        master_id_before, master_id_after,
        "persisted 'master' node id must be stable across the quantized swap"
    );
    let kick_id_after = *runtime
        .name_to_node_id
        .get("kick")
        .expect("kick node present after swap");
    assert_eq!(
        kick_id_before, kick_id_after,
        "persisted 'kick' node id must be stable across the quantized swap"
    );

    // A genuinely-new node gets a fresh id, distinct from every pre-swap id.
    let hat_id_after = *runtime
        .name_to_node_id
        .get("hat")
        .expect("new 'hat' node present after swap");
    assert!(
        !old_ids.contains(&hat_id_after),
        "genuinely-new node 'hat' must receive a fresh NodeId, not a reused one"
    );
}
