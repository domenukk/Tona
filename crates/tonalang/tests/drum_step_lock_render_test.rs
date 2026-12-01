//! SPEC §3 per-step parameter locks on `DrumMachine` voices (`X(pitch: 0.9)`, `X(decay: 0.05)`).
//!
//! Regression: a hit glyph followed by named args parsed as a call to a function named `X`, so
//! every lock was silently dropped and all hits rendered identically. Restores after a locked
//! step also used a hard-coded `0.5` instead of the instance's configured pad value
//! (`pitch: 0.3` is applied as an offset from the per-pad defaults).

use tonalang::types::{Expression, Statement};
use tonalang_test_support::render_with_default_chain;

const SAMPLE_RATE: f32 = 48_000.0;
/// One 4/4 bar at 120 bpm.
const RENDER_SECS: f32 = 2.0;
/// Quarter-note hit spacing at 120 bpm.
const HIT_SPACING_SECS: f32 = 0.5;
/// Window used to estimate a hit's fundamental from its zero crossings.
const PITCH_WINDOW_SECS: (f32, f32) = (0.02, 0.22);
/// Early (body) and late (tail) windows used to compare a hit's decay.
const BODY_WINDOW_SECS: (f32, f32) = (0.0, 0.1);
const TAIL_WINDOW_SECS: (f32, f32) = (0.15, 0.45);
/// A pitch-locked hit must cross zero at least this much more often than the base hit.
const MIN_LOCKED_PITCH_RATIO: f64 = 1.3;
/// An unlocked hit after a locked one must return to within this fraction of the base pitch.
const MAX_RESTORED_PITCH_DEVIATION: f64 = 0.1;
/// A decay-locked hit must keep at most this fraction of the base hit's tail/body ratio.
const MAX_LOCKED_TAIL_RATIO: f64 = 0.5;
/// Instance-level pad settings shared by every script below.
const KICK_DECL: &str = "kick = Drum(#kick, pitch: 0.3, decay: 300ms, gain: 0.9)";

/// Builds a dry one-bar kick pattern.
fn kick_script(pattern: &str) -> String {
    format!(
        "mastering: #raw\nbpm: 120\n{KICK_DECL}\nmix {{\n    kick 0db\n}}\n\
         #a 1bar {{\n    kick [{pattern}]\n}}\n"
    )
}

/// Returns the samples of hit `index` between `window` seconds after its onset.
fn hit_window(signal: &[f32], index: usize, window: (f32, f32)) -> &[f32] {
    let onset = index as f32 * HIT_SPACING_SECS;
    let start = ((onset + window.0) * SAMPLE_RATE) as usize;
    let end = ((onset + window.1) * SAMPLE_RATE) as usize;
    &signal[start..end.min(signal.len())]
}

fn zero_crossings(samples: &[f32]) -> f64 {
    samples
        .windows(2)
        .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
        .count() as f64
}

fn energy(samples: &[f32]) -> f64 {
    samples.iter().map(|s| f64::from(*s).powi(2)).sum()
}

/// Tail-to-body energy ratio of hit `index`: small for short decays.
fn tail_ratio(signal: &[f32], index: usize) -> f64 {
    energy(hit_window(signal, index, TAIL_WINDOW_SECS))
        / energy(hit_window(signal, index, BODY_WINDOW_SECS)).max(f64::MIN_POSITIVE)
}

#[test]
fn glyph_with_named_args_parses_as_param_lock() {
    let script = format!("{KICK_DECL}\nkick [X _ X(pitch: 0.9) _]");
    let program = tonalang::compile(&script).ast.expect("script must parse");
    let Some(Statement::ExpressionStatement {
        expression: Expression::MethodCall { args, .. },
        ..
    }) = program.body.last()
    else {
        panic!(
            "expected a trailing `kick [..]` statement: {:?}",
            program.body
        );
    };
    let Some(Expression::ArrayLiteral { elements, .. }) = args.first() else {
        panic!("expected a pattern array argument: {args:?}");
    };
    assert!(
        matches!(&elements[2], Expression::ParamLock { params, .. } if params.contains_key("pitch")),
        "`X(pitch: 0.9)` must be a parameter-locked step: {:?}",
        elements[2]
    );
}

#[test]
fn locked_drum_steps_carry_their_locks_into_events() {
    let graph = tonalang::compile(&kick_script(
        "X _ _ _ X(pitch: 0.9) _ _ _ X(decay: 0.05) _ _ _ X _ _ _",
    ))
    .graph
    .expect("script must compile");
    let mut hits: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .collect();
    hits.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    assert_eq!(hits.len(), 4, "four kick hits expected: {hits:?}");
    assert_eq!(
        hits[1]
            .params
            .get("pitch")
            .and_then(serde_json::Value::as_f64),
        Some(0.9)
    );
    assert_eq!(
        hits[2]
            .params
            .get("decay")
            .and_then(serde_json::Value::as_f64),
        Some(0.05)
    );
    for unlocked in [hits[0], hits[3]] {
        assert!(
            !unlocked.params.contains_key("pitch") && !unlocked.params.contains_key("decay"),
            "unlocked hits carry no locks: {unlocked:?}"
        );
    }
}

#[test]
fn pitch_lock_changes_only_the_locked_hit() {
    let (left, _right) = render_with_default_chain(
        &kick_script("X _ _ _ X(pitch: 0.9) _ _ _ X _ _ _ X _ _ _"),
        SAMPLE_RATE,
        RENDER_SECS,
    );
    let crossings: Vec<f64> = (0..4)
        .map(|hit| zero_crossings(hit_window(&left, hit, PITCH_WINDOW_SECS)))
        .collect();
    let base = crossings[0];
    assert!(
        crossings[1] > base * MIN_LOCKED_PITCH_RATIO,
        "`X(pitch: 0.9)` must raise the kick pitch: {crossings:?}"
    );
    for restored in &crossings[2..] {
        assert!(
            (restored - base).abs() <= base * MAX_RESTORED_PITCH_DEVIATION,
            "unlocked hits must return to the configured `pitch: 0.3`: {crossings:?}"
        );
    }
}

#[test]
fn decay_lock_shortens_only_the_locked_hit() {
    let (left, _right) = render_with_default_chain(
        &kick_script("X _ _ _ X(decay: 0.05) _ _ _ X _ _ _ X _ _ _"),
        SAMPLE_RATE,
        RENDER_SECS,
    );
    let ratios: Vec<f64> = (0..4).map(|hit| tail_ratio(&left, hit)).collect();
    assert!(
        ratios[1] < ratios[0] * MAX_LOCKED_TAIL_RATIO,
        "`X(decay: 0.05)` must shorten the hit: {ratios:?}"
    );
    assert!(
        ratios[2] > ratios[0] * MAX_LOCKED_TAIL_RATIO,
        "the next unlocked hit must return to the configured `decay: 0.3`: {ratios:?}"
    );
}
