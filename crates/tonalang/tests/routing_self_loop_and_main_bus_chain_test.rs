//! Gate R regression tests for:
//! 3. Self-loop and zero-delay cycle audio routing (`lead -> lead`, `a -> b -> a`)
//!    must emit an explicit compiler error diagnostic instead of silently rendering silence.
//! 4. `main = Bus(...).limit(ceiling: -1.5db)` must preserve its inline FX chain instead of
//!    renaming the pre-FX `Bus` root to `out` and deleting its outgoing FX edges.

use audio_engine::fast_math::db_to_linear;
use tonalang::{
    DiagnosticCode, compile,
    types::constants::{NODE_MASTER, SEVERITY_ERROR},
};

const SAMPLE_RATE_44100: f32 = 44_100.0;
const RENDER_SECS: f32 = 2.0;
const TARGET_CEILING_DB: f32 = -1.5;
const CEILING_HEADROOM_TOLERANCE_DB: f32 = 0.35;
const SELF_LOOP_EXPECTED_LINE: usize = 4;
const TWO_HOP_CYCLE_EXPECTED_LINE: usize = 6;

fn render_peak_linear(script: &str) -> f32 {
    let compiled = compile(script);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Expected script to compile cleanly, got diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let mut rt = tonalang::runtime::AudioRuntime::new(SAMPLE_RATE_44100);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(RENDER_SECS);
    left.iter()
        .chain(right.iter())
        .map(|s| s.abs())
        .fold(0.0_f32, f32::max)
}

#[test]
fn test_direct_self_loop_routing_emits_error_diagnostic() {
    let script = r"
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 2400hz, gain: 0.5)
lead -> lead
lead [C4 E4 G4 B4] * 4
";
    let res = compile(script);
    let has_loop_err = res.diagnostics.iter().any(|d| {
        d.severity == SEVERITY_ERROR
            && d.code == Some(DiagnosticCode::AudioFeedbackLoop)
            && d.line == SELF_LOOP_EXPECTED_LINE
    });
    assert!(
        has_loop_err,
        "Expected SEVERITY_ERROR AudioFeedbackLoop at line {SELF_LOOP_EXPECTED_LINE} for `lead -> lead`, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_two_hop_audio_cycle_emits_error_diagnostic() {
    let script = r"
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 2400hz, gain: 0.5)
fx_a = LowPass(cutoff: 2000hz)
fx_b = HighPass(cutoff: 200hz)
lead -> fx_a -> fx_b -> fx_a
lead [C4 E4 G4 B4] * 4
";
    let res = compile(script);
    let has_cycle_err = res.diagnostics.iter().any(|d| {
        d.severity == SEVERITY_ERROR
            && d.code == Some(DiagnosticCode::AudioFeedbackLoop)
            && d.line == TWO_HOP_CYCLE_EXPECTED_LINE
    });
    assert!(
        has_cycle_err,
        "Expected SEVERITY_ERROR AudioFeedbackLoop at line {TWO_HOP_CYCLE_EXPECTED_LINE} for `fx_a -> fx_b -> fx_a`, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_main_bus_with_inline_limiter_preserves_fx_chain_and_ceiling() {
    let script = r"
bpm: 174
automix: off
mastering: #raw
kick = Drum(#kick, punch: 0.96, decay: 235ms, tone: 0.58, gain: 3.5db)
snare = Drum(#snare, snap: 0.36, tone: 0.58, decay: 180ms, gain: 3.4db)
sub = PolySynth(waveform: #sine, cutoff: 140hz, gain: -2db)
lead = PolySynth(waveform: #saw, cutoff: 3200hz, gain: 0db)
pad = PolySynth(waveform: #saw, cutoff: 1800hz, gain: -2db)
drums = Bus(kick, snare).limit(ceiling: -3.5db, release: 25ms)
music = Bus(lead, pad).limit(ceiling: -3.5db, release: 25ms)
main = Bus(sub, drums, music).limit(ceiling: -1.5db, release: 35ms)
kick [X _ _ _ _ _ _ _ _ _ X _ _ _ _ _] * 4
snare [_ _ _ _ X _ _ _ _ _ _ _ X _ _ _] * 4
sub [F1 ~ ~ ~ F1 ~ ~ ~ Ab1 ~ ~ ~ Eb1 ~ ~ ~] * 4
lead [F4 Ab4 C5 Eb5 F4 Ab4 C5 G5] * 4
pad [Fm7:1bar Abmaj7:1bar] * 2
";
    let compiled = compile(script);
    let graph = compiled.graph.expect("main bus chain compiles");

    // The limiter attached to `main = Bus(...).limit(...)` MUST remain connected into `out`.
    let has_connected_main_limiter = graph.connections.iter().any(|c| {
        !c.is_modulation
            && c.target_id == NODE_MASTER
            && graph
                .nodes
                .get(&c.source_id)
                .is_some_and(|n| n.module_type.eq_ignore_ascii_case("Limiter"))
    });
    assert!(
        has_connected_main_limiter,
        "main = Bus(...).limit(...) severed its limiter chain before `{NODE_MASTER}`! \
         connections={:?}",
        graph
            .connections
            .iter()
            .map(|c| format!("{} -> {}", c.source_id, c.target_id))
            .collect::<Vec<_>>()
    );

    // Rendered audio MUST actually obey the -1.5 dB ceiling (no +0.3 dBFS clipping).
    let peak = render_peak_linear(script);
    let max_allowed = db_to_linear(TARGET_CEILING_DB + CEILING_HEADROOM_TOLERANCE_DB);
    assert!(
        peak > 0.1 && peak <= max_allowed,
        "main = Bus(...).limit(ceiling: -1.5db) failed to limit peak! peak={peak:.4} \
         (max allowed={max_allowed:.4})"
    );
}

#[test]
fn test_user_named_track_filter_after_hpf_preserves_linear_chain_without_cycle() {
    let script = r"
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 3200hz, gain: 0.5)
lead_hpf = HighPass(cutoff: 220hz)
lead_filter = LowPass(cutoff: 1800hz)
lead -> lead_hpf -> lead_filter -> out
lead [C4 E4 G4 B4] * 4
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "User-declared `lead_filter` after `lead_hpf` must NOT be mistaken for a companion auto-filter or form a cycle, got: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("linear chain compiles");
    let has_lead_to_hpf = graph
        .connections
        .iter()
        .any(|c| !c.is_modulation && c.source_id == "lead" && c.target_id == "lead_hpf");
    let has_hpf_to_filter = graph
        .connections
        .iter()
        .any(|c| !c.is_modulation && c.source_id == "lead_hpf" && c.target_id == "lead_filter");
    let has_reversed_edge = graph
        .connections
        .iter()
        .any(|c| !c.is_modulation && c.source_id == "lead_filter" && c.target_id == "lead_hpf");
    assert!(
        has_lead_to_hpf && has_hpf_to_filter && !has_reversed_edge,
        "Expected linear `lead -> lead_hpf -> lead_filter`, got connections: {:?}",
        graph
            .connections
            .iter()
            .map(|c| format!("{} -> {}", c.source_id, c.target_id))
            .collect::<Vec<_>>()
    );
}
