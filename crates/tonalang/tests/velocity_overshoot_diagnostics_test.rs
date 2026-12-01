//! Velocity overshoot diagnostics: a sequencing call whose `vol:` × per-step velocity exceeds the
//! engine's normalized full scale (`1.0`) must warn at the call site, because every scheduler
//! clamps such notes to the same level and the phrase silently loses its accents.

use tonalang::{
    compile,
    types::{CompiledGraph, Diagnostic, constants::SEVERITY_WARNING},
};

/// Phrase fragment every overshoot warning carries so authors can grep for it.
const OVERSHOOT_PHRASE: &str = "note velocities exceed";
/// Engine full-scale note velocity (mirrors `velocity_overshoot::MAX_NOTE_VELOCITY`).
const FULL_SCALE_VELOCITY: f64 = 1.0;
/// Parameter key carrying a scheduled note's velocity.
const VELOCITY_PARAM: &str = "velocity";

fn overshoot_warnings(diagnostics: &[Diagnostic]) -> Vec<&Diagnostic> {
    diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_WARNING && d.message.contains(OVERSHOOT_PHRASE))
        .collect()
}

fn compile_ok(source: &str) -> (CompiledGraph, Vec<Diagnostic>) {
    let result = compile(source);
    let graph = result
        .graph
        .unwrap_or_else(|| panic!("script must compile: {:?}", result.diagnostics));
    (graph, result.diagnostics)
}

fn scheduled_velocities(graph: &CompiledGraph, target: &str) -> Vec<f64> {
    graph
        .events
        .iter()
        .filter(|event| event.target_id == target)
        .filter_map(|event| {
            event
                .params
                .get(VELOCITY_PARAM)
                .and_then(serde_json::Value::as_f64)
        })
        .collect()
}

const MELODY_OVERSHOOT: &str = r"
bpm: 120
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
#a 1bar {
    lead [C4(vel: 1.8 / 0.85):1beat D4@0.5:1beat E4(vel: 1.35 / 0.85):1beat F4@0.4:1beat]
}
";

const MELODY_IN_RANGE: &str = r"
bpm: 120
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
#a 1bar {
    lead [C4@1:1beat D4@0.5:1beat E4@0.9:1beat F4@0.4:1beat]
}
";

const CHORDS_OVERSHOOT: &str = r"
bpm: 120
keys = PolySynth(voices: 8, waveform: #saw, cutoff: 3khz)
#a 1bar {
    keys [<C3(vel: 0.9 * 1.4 / 0.85) E3 G3>:2beats <F3@0.5 A3@0.5 C4@0.5>:2beats]
}
";

const DRUM_STEP_OVERSHOOT: &str = r"
bpm: 120
kick = Drum(#kick, punch: 0.9, decay: 250ms)
#a 1bar {
    kick [x(vel: 2.5):2 _ x@0.5:2 _  x(vel: 2.5):2 _ x@0.5:2 _]
}
";

const DRUM_STEP_IN_RANGE: &str = r"
bpm: 120
kick = Drum(#kick, punch: 0.9, decay: 250ms)
#a 1bar {
    kick [X:2 _ x@0.5:2 _  X:2 _ x@0.5:2 _]
}
";

#[test]
fn melody_velocity_overshoot_warns_once_with_counts() {
    let (_, diagnostics) = compile_ok(MELODY_OVERSHOOT);
    let warnings = overshoot_warnings(&diagnostics);
    assert_eq!(
        warnings.len(),
        1,
        "expected exactly one overshoot warning, got {diagnostics:?}"
    );
    let message = &warnings[0].message;
    // vol 1.5 pushes C4 (1.8), E4 (1.35) above full scale; D4 (0.75) and F4 (0.6) stay in range.
    assert!(
        message.contains("2 of 4"),
        "warning must report 2 of 4 clipped notes: {message}"
    );
    assert!(
        message.contains("1.80"),
        "warning must report the 1.80 peak: {message}"
    );
}

#[test]
fn melody_within_full_scale_does_not_warn() {
    let (_, diagnostics) = compile_ok(MELODY_IN_RANGE);
    assert!(
        overshoot_warnings(&diagnostics).is_empty(),
        "in-range velocities must not warn: {diagnostics:?}"
    );
}

#[test]
fn chord_velocity_overshoot_warns() {
    let (_, diagnostics) = compile_ok(CHORDS_OVERSHOOT);
    assert_eq!(
        overshoot_warnings(&diagnostics).len(),
        1,
        "a chord tuple at 0.9 x vol 1.4 must warn: {diagnostics:?}"
    );
}

#[test]
fn drum_step_overshoot_warns_and_schedules_within_full_scale() {
    let (graph, diagnostics) = compile_ok(DRUM_STEP_OVERSHOOT);
    assert_eq!(
        overshoot_warnings(&diagnostics).len(),
        1,
        "drum steps at vol 2.5 must warn: {diagnostics:?}"
    );
    let velocities = scheduled_velocities(&graph, "kick");
    assert!(!velocities.is_empty(), "kick hits must be scheduled");
    assert!(
        velocities.iter().all(|v| *v <= FULL_SCALE_VELOCITY),
        "scheduled step velocities must stay within full scale: {velocities:?}"
    );
}

#[test]
fn drum_step_within_full_scale_does_not_warn() {
    let (_, diagnostics) = compile_ok(DRUM_STEP_IN_RANGE);
    assert!(
        overshoot_warnings(&diagnostics).is_empty(),
        "in-range drum steps must not warn: {diagnostics:?}"
    );
}
