//! M2 Language-Core acceptance tests (SPEC §0.1–§0.6).
//!
//! Each test exercises one canonical spec form end-to-end through `compile()`
//! (lex → parse → evaluate → schedule) and asserts on the resulting graph /
//! scheduled events, so a failure pinpoints the broken language feature.

use tonalang::compile;

/// Compiles a script, asserting there are no diagnostics, and returns the graph.
fn compile_ok(script: &str) -> tonalang::types::CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        res.diagnostics
    );
    res.graph.expect("expected a compiled graph")
}

/// Collects the MIDI note numbers of every `note_on` event for `target`.
fn note_midis(graph: &tonalang::types::CompiledGraph, target: &str) -> Vec<f64> {
    graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .collect()
}

/// Collects the velocities of every `note_on` event for `target`, in event order.
fn note_velocities(graph: &tonalang::types::CompiledGraph, target: &str) -> Vec<f64> {
    graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .filter_map(|e| e.params.get("velocity").and_then(serde_json::Value::as_f64))
        .collect()
}

fn count_note_ons(graph: &tonalang::types::CompiledGraph, target: &str) -> usize {
    graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .count()
}

// ----------------------------------------------------------------------------
// §0.1 Note-case rule
// ----------------------------------------------------------------------------

#[test]
fn test_note_case_uppercase_notes_are_pitches() {
    // Uppercase A–G are notes; C3 = MIDI 48, E3 = 52, G3 = 55.
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 3beats { lead [C3:4 E3:4 G3:4] }
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(midis.contains(&48.0), "C3 should be MIDI 48: {midis:?}");
    assert!(midis.contains(&52.0), "E3 should be MIDI 52: {midis:?}");
    assert!(midis.contains(&55.0), "G3 should be MIDI 55: {midis:?}");
}

#[test]
fn test_note_case_lowercase_word_is_binding_not_note() {
    // A lowercase identifier must NOT be parsed as a note literal; it can be used
    // as a binding name that resolves to a melodic array.
    let graph = compile_ok(
        r#"bpm: 120
cee = [C3:4 E3:4]
lead = Saw()
#s 2beats { lead cee }
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&48.0) && midis.contains(&52.0),
        "binding `cee` should resolve to [C3 E3]: {midis:?}"
    );
}

// ----------------------------------------------------------------------------
// §0.2 Glyph-run desugar
// ----------------------------------------------------------------------------

#[test]
fn test_glyph_run_compact_splits_per_char() {
    // `xoxo` (no spaces) desugars to four sounding steps.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 1beat { kick [xoxo] }
"#,
    );
    assert_eq!(count_note_ons(&graph, "kick"), 4, "xoxo => 4 hits");
}

#[test]
fn test_glyph_run_compact_dots_are_rests() {
    // SPEC §5.2: `_` is the canonical rest glyph, and compact `x__x` and spaced `x _ _ x`
    // must both parse cleanly and yield two sounding hits.
    let compact = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 1beat { kick [x__x] }
"#,
    );
    let spaced = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 1beat { kick [x _ _ x] }
"#,
    );
    assert_eq!(
        count_note_ons(&compact, "kick"),
        2,
        "x__x => 2 hits, 2 rests"
    );
    assert_eq!(
        count_note_ons(&spaced, "kick"),
        2,
        "x _ _ x => 2 hits, 2 rests"
    );
}

#[test]
fn test_glyph_run_single_dot_rests_between_hits() {
    // `[x_x_x_x_]`: eight steps alternating hit/rest => four sounding hits.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 2beats { kick [x_x_x_x_] }
"#,
    );
    assert_eq!(count_note_ons(&graph, "kick"), 4, "x_x_x_x_ => 4 hits");
}

#[test]
fn test_glyph_run_underscore_rests_schedule_single_hit() {
    // `[____x___]` is eight steps with one hit; it previously lexed as one identifier and
    // silently scheduled nothing.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 2beats { kick [____x___] }
"#,
    );
    assert_eq!(count_note_ons(&graph, "kick"), 1, "____x___ => 1 hit");
}

#[test]
fn test_glyph_dot_rests_compact_equals_spaced_spec_0_2() {
    // SPEC §5.2: `[x__x__x_]` is EXACTLY equivalent to `[x _ _ x _ _ x _]` — eight steps,
    // three sounding hits at grid positions 0, 3, 6. Both spellings must parse and match.
    let compact = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 2beats { kick [x__x__x_] }
"#,
    );
    let spaced = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 2beats { kick [x _ _ x _ _ x _] }
"#,
    );
    assert_eq!(
        count_note_ons(&compact, "kick"),
        3,
        "x__x__x_ => 3 hits (5 rests)"
    );
    assert_eq!(
        count_note_ons(&spaced, "kick"),
        3,
        "x _ _ x _ _ x _ => 3 hits (5 rests)"
    );
    let onsets = |g: &tonalang::types::CompiledGraph| -> Vec<f64> {
        let mut t: Vec<f64> = g
            .events
            .iter()
            .filter(|e| e.event_type == "note_on" && e.target_id == "kick")
            .map(|e| e.time_in_beats)
            .collect();
        t.sort_by(|a, b| a.partial_cmp(b).unwrap());
        t
    };
    assert_eq!(
        onsets(&compact),
        onsets(&spaced),
        "compact `x__x__x_` and spaced `x _ _ x _ _ x _` must schedule identical onsets"
    );
}

#[test]
fn test_dotted_unit_interval_still_parses_in_pattern() {
    // Glued unit intervals on numbers inside a pattern (`+7semitones`). C3 (48) walked +7 semitones is G3 (55).
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead [C3 +7semitones]
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(midis.contains(&48.0), "C3 should be MIDI 48: {midis:?}");
    assert!(
        midis.contains(&55.0),
        "C3 +7semitones should be G3 (55): {midis:?}"
    );
}

// ----------------------------------------------------------------------------
// §0.3 Velocity
// ----------------------------------------------------------------------------

#[test]
fn test_velocity_forms_normalize_equivalently() {
    // Canonical @0.8 compiles cleanly; legacy @8 and @80% emit RemovedSpelling and rewrite to @0.8.
    let g_frac = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 0.25beats { lead [C3@0.8] }
"#,
    );
    let v_frac = note_velocities(&g_frac, "lead")[0];
    let eval_legacy_vel = |src: &str| {
        let res = compile(src);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.code == Some(tonalang::DiagnosticCode::RemovedSpelling))
        );
        let fixed = tonalang::formatter::tona_fmt_fix(src);
        let graph = compile_ok(&fixed);
        note_velocities(&graph, "lead")[0]
    };
    let v_int = eval_legacy_vel(
        r#"bpm: 120
lead = Saw()
#s 0.25beats { lead [C3@8] }
"#,
    );
    let v_pct = eval_legacy_vel(
        r#"bpm: 120
lead = Saw()
#s 0.25beats { lead [C3@80%] }
"#,
    );
    assert!(
        (v_frac - v_int).abs() < 1e-9 && (v_frac - v_pct).abs() < 1e-9,
        "@0.8 == @8 == @80%: {v_frac} {v_int} {v_pct}"
    );
}

#[test]
fn test_glyph_velocities_accent_hit_ghost_ratios() {
    // X accent (1.0), x hit (0.8), o ghost (0.35): ratios must hold regardless of
    // the voice's base velocity.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 0.75beats { kick [X x o] }
"#,
    );
    let vels = note_velocities(&graph, "kick");
    assert_eq!(vels.len(), 3, "X x o => 3 hits: {vels:?}");
    let (accent, hit, ghost) = (vels[0], vels[1], vels[2]);
    assert!(accent > hit && hit > ghost, "X > x > o: {vels:?}");
    assert!((hit / accent - 0.8).abs() < 1e-6, "x/X == 0.8: {vels:?}");
    assert!(
        (ghost / accent - 0.35).abs() < 1e-6,
        "o/X == 0.35: {vels:?}"
    );
}

#[test]
fn test_glyph_velocities_produce_canonical_values() {
    // SPEC §5.1: scaled to reference master velocity (1.0), the drum glyphs resolve to their exact
    // canonical velocities — X accent 1.0, x hit 0.8, o ghost 0.35 — three DISTINCT levels.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 0.75beats { kick [X x o]; kick.vel(1.0 / 0.85) }
"#,
    );
    let vels = note_velocities(&graph, "kick");
    assert_eq!(vels.len(), 3, "X x o => 3 hits: {vels:?}");
    assert!((vels[0] - 1.0).abs() < 1e-9, "X accent == 1.0: {vels:?}");
    assert!((vels[1] - 0.8).abs() < 1e-9, "x hit == 0.8: {vels:?}");
    assert!((vels[2] - 0.35).abs() < 1e-9, "o ghost == 0.35: {vels:?}");
}

#[test]
fn test_slide_arrow_in_play_schedules_glide_target() {
    // SPEC §5.2: a `->` step in a pattern is a REAL pitch glide, not an inert flag —
    // the primary (from) note is scheduled AND a trailing target note slides to the destination.
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 0.5beats { lead [C3->G3 E3]; lead.vel(0.8 / 0.85) }
"#,
    );
    let midis: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| {
            (e.event_type == "note_on" || e.event_type == "note_glide") && e.target_id == "lead"
        })
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .collect();
    assert_eq!(midis.len(), 3, "a `->` glide adds a target note: {midis:?}");
    assert!(midis.contains(&48.0), "C3 (glide-from) present: {midis:?}");
    assert!(
        midis.contains(&55.0),
        "G3 (glide-target) present: {midis:?}"
    );
    assert!(midis.contains(&52.0), "E3 (plain step) present: {midis:?}");
    let vels: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| {
            (e.event_type == "note_on" || e.event_type == "note_glide") && e.target_id == "lead"
        })
        .filter_map(|e| e.params.get("velocity").and_then(serde_json::Value::as_f64))
        .collect();
    assert!(
        vels.iter().any(|v| (v - 0.8 * 0.95).abs() < 1e-6),
        "glide-target velocity ~= 0.76: {vels:?}"
    );
}

// ----------------------------------------------------------------------------
// §0.4 Arrow-sweep
// ----------------------------------------------------------------------------

fn automation_events<'a>(
    graph: &'a tonalang::types::CompiledGraph,
    target: &str,
) -> Vec<&'a tonalang::types::ScheduledEvent> {
    graph
        .events
        .iter()
        .filter(|e| {
            e.event_type == "automate"
                && e.params
                    .get("target_id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|t| t.contains(target))
        })
        .collect()
}

#[test]
fn test_arrow_sweep_cutoff_creates_ramp() {
    let graph = compile_ok(
        r#"bpm: 120
lead = PolySynth(cutoff: 1khz)
#s 8bars { lead [C3:8bars]; lead.cutoff 400hz -> 4khz over 8bars }
"#,
    );
    let autos = automation_events(&graph, "lead");
    assert!(
        !autos.is_empty(),
        "cutoff sweep should schedule an automation"
    );
    let ev = autos[0];
    let from = ev
        .params
        .get("from")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    let to = ev
        .params
        .get("to")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    assert!((from - 400.0).abs() < 1.0, "from ~= 400: {from}");
    assert!((to - 4000.0).abs() < 1.0, "to ~= 4000: {to}");
}

#[test]
fn test_arrow_sweep_generalizes_to_any_param() {
    // The sweep must work for an arbitrary parameter, not just cutoff/res.
    let graph = compile_ok(
        r#"bpm: 120
lead = PolySynth(cutoff: 1khz)
#s 4bars { lead [C3:4bars]; lead.gain 0.2 -> 0.8 over 4bars }
"#,
    );
    let autos = automation_events(&graph, "lead");
    assert!(
        autos.iter().any(|e| {
            let to = e.params.get("to").and_then(serde_json::Value::as_f64);
            to.is_some_and(|v| (v - 0.8).abs() < 1e-6)
        }),
        "gain sweep to 0.8 should be scheduled: {autos:?}"
    );
}

// ----------------------------------------------------------------------------
// §0.5 Transforms (one canonical name per idea)
// ----------------------------------------------------------------------------

fn transform_midis(expr: &str) -> Vec<f64> {
    let script = format!(
        r#"bpm: 120
src = [C3 D3 E3 F3]
lead = Saw()
lead ({expr})
"#
    );
    let graph = compile_ok(&script);
    note_midis(&graph, "lead")
}

#[test]
fn test_transform_take_keeps_first_n() {
    let midis = transform_midis("src[0..2]"); // C3=48, D3=50
    assert!(midis.contains(&48.0) && midis.contains(&50.0), "{midis:?}");
    assert!(
        !midis.contains(&52.0) && !midis.contains(&53.0),
        "src[0..2] drops E3/F3: {midis:?}"
    );
}

#[test]
fn test_transform_drop_removes_first_n() {
    let midis = transform_midis("src[2..4]"); // keep E3=52, F3=53
    assert!(midis.contains(&52.0) && midis.contains(&53.0), "{midis:?}");
    assert!(
        !midis.contains(&48.0) && !midis.contains(&50.0),
        "src[2..4] removes C3/D3: {midis:?}"
    );
}

#[test]
fn test_transform_slice_range_bracket_sugar() {
    // `src[1..3]` desugars to `.slice_range(1, 3)` == middle two elements.
    let midis = transform_midis("src[1..3]");
    assert!(midis.contains(&50.0) && midis.contains(&52.0), "{midis:?}");
    assert!(
        !midis.contains(&53.0),
        "slice [1..3] excludes F3: {midis:?}"
    );
}

#[test]
fn test_transform_append_concatenates() {
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead ([C3].append([G3]))
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&48.0) && midis.contains(&55.0),
        "append => C3 and G3: {midis:?}"
    );
}

#[test]
fn test_transform_speed_resamples() {
    // speed(2) compresses [C3 D3 E3 F3] to indices 0 and 2 => C3, E3.
    let midis = transform_midis("src.speed(2)");
    assert!(midis.contains(&48.0) && midis.contains(&52.0), "{midis:?}");
    assert!(
        !midis.contains(&50.0) && !midis.contains(&53.0),
        "speed(2) drops D3/F3: {midis:?}"
    );
}

#[test]
fn test_transform_invert_pivots_around_first_note() {
    // invert around C3 (48): E3(52) -> 44, G3(55) -> 41.
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead ([C3 E3 G3].invert())
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&44.0) && midis.contains(&41.0),
        "pivot inversion: {midis:?}"
    );
}

#[test]
fn test_transform_inv_is_chord_inversion() {
    // inv(1) raises the lowest note (C3=48) an octave to 60; 48 no longer present.
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead ([C3 E3 G3].inv(1))
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&60.0),
        "inv(1) raises C3 to C4=60: {midis:?}"
    );
    assert!(
        !midis.contains(&48.0),
        "inv(1) removes original C3=48: {midis:?}"
    );
}

#[test]
fn test_transform_intervals_reports_differences() {
    // intervals of [C3 E3 G3] = [4, 3] semitone deltas (and +48 shifts into MIDI range 52, 51).
    let graph = compile_ok(
        r#"bpm: 120
deltas = [C3 E3 G3].intervals()
assert_eq(deltas, [4, 3])
lead = Saw()
#s 0.5beats { lead (deltas + 48) }
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&52.0) && midis.contains(&51.0),
        "intervals + 48 => [52, 51]: {midis:?}"
    );
}

// ----------------------------------------------------------------------------
// §0.2 / §0.6 probabilistic + pipe layering (parse-level acceptance)
// ----------------------------------------------------------------------------

#[test]
fn test_probabilistic_hit_forms_parse() {
    // x?, x?0.7 and x?0.35 must all compile cleanly.
    compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
kick [x? x?0.7 x?0.35 x]
"#,
    );
}

#[test]
fn test_pipe_layering_stacks_voices() {
    // `a | b` layers two patterns (== stack(a, b)); both voices sound.
    let graph = compile_ok(
        r#"bpm: 120
a = [C3]
b = [G3]
lead = Saw()
lead (a | b)
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&48.0) && midis.contains(&55.0),
        "pipe stack => C3 and G3: {midis:?}"
    );
}

// ----------------------------------------------------------------------------
// Shared helpers for the Part-2 (M2) items below.
// ----------------------------------------------------------------------------

/// Collects the (sorted) start times of every `note_on` event for `target`.
fn note_times(graph: &tonalang::types::CompiledGraph, target: &str) -> Vec<f64> {
    let mut times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .map(|e| e.time_in_beats)
        .collect();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    times
}

/// Collects the messages of all diagnostics produced when compiling `script`.
fn diagnostic_messages(script: &str) -> Vec<String> {
    tonalang::compile(script)
        .diagnostics
        .iter()
        .map(|d| d.message.to_string())
        .collect()
}

/// Latest `note_on` start time for `target` (0.0 if none), for window-bound checks.
fn max_note_time(graph: &tonalang::types::CompiledGraph, target: &str) -> f64 {
    graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .map(|e| e.time_in_beats)
        .fold(0.0_f64, f64::max)
}

/// Durations of every `note_on` event for `target`, in event order.
fn note_durations(graph: &tonalang::types::CompiledGraph, target: &str) -> Vec<f64> {
    graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .filter_map(|e| {
            e.params
                .get("duration_beats")
                .and_then(serde_json::Value::as_f64)
        })
        .collect()
}

// ----------------------------------------------------------------------------
// §0.6 Relative walk (scale-degree + chromatic steps)
// ----------------------------------------------------------------------------

#[test]
fn test_relative_walk_moves_by_scale_degrees() {
    // Default root C3 / scale major => tones C(48) D(50) E(52) F(53) G(55).
    // `[C3 +2 -1]`: cursor 48 -> +2 degrees = E3(52) -> -1 degree = D3(50).
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead [C3 +2 -1]
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(midis.len() >= 3, "expected at least 3 notes: {midis:?}");
    assert_eq!(
        &midis[..3],
        &[48.0, 52.0, 50.0],
        "diatonic relative walk C3 +2 -1: {midis:?}"
    );
}

#[test]
fn test_relative_walk_chromatic_semitones() {
    // `+7semitones` is a chromatic step: C3(48) + 7 = G3(55), regardless of scale.
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead [C3 +7semitones]
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(midis.len() >= 2, "expected at least 2 notes: {midis:?}");
    assert_eq!(
        &midis[..2],
        &[48.0, 55.0],
        "chromatic relative walk C3 +7semitones: {midis:?}"
    );
}

// ----------------------------------------------------------------------------
// §0.6 Per-trigger choice — `choose(...)` / `?p` re-roll on every trigger
// ----------------------------------------------------------------------------

#[test]
fn test_choose_rerolls_each_trigger_in_melody() {
    // A single `choose([Eb3, G3])` looped many times (Law-6 fill) must yield BOTH pitches
    // across triggers. Resolve-once semantics would make every repeat identical, so seeing
    // both Eb3(51) and G3(55) proves a fresh roll per trigger.
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 2bars { lead [choose([Eb3, G3])] }
"#,
    );
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.len() > 4,
        "should loop many triggers: {}",
        midis.len()
    );
    assert!(
        midis.contains(&51.0),
        "Eb3 chosen on some trigger: {midis:?}"
    );
    assert!(
        midis.contains(&55.0),
        "G3 chosen on some trigger: {midis:?}"
    );
    assert!(
        midis.iter().all(|m| *m == 51.0 || *m == 55.0),
        "only the two options ever appear: {midis:?}"
    );
}

#[test]
fn test_choose_rerolls_each_trigger_in_drums() {
    // Same per-trigger re-roll in the drum path: `choose(["X", "x"])` alternates accent (1.0)
    // and hit (0.8) velocities across triggers, so more than one distinct velocity appears.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 2bars { kick [choose(["X", "x"])] }
"#,
    );
    let vels = note_velocities(&graph, "kick");
    assert!(vels.len() > 4, "should loop many triggers: {}", vels.len());
    let distinct: std::collections::HashSet<u64> = vels.iter().map(|v| v.to_bits()).collect();
    assert!(
        distinct.len() >= 2,
        "re-roll should yield both X and x velocities across triggers: {vels:?}"
    );
}

// ----------------------------------------------------------------------------
// Law 6 — a pattern loops at its own length to fill the window (odd lengths too)
// ----------------------------------------------------------------------------

#[test]
fn test_law6_odd_length_pattern_fills_window() {
    // A 3-step pattern must loop to fill the 4-beat window, not play once, and never overshoot.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 1bar { kick [x x x] }
"#,
    );
    let hits = count_note_ons(&graph, "kick");
    assert!(
        hits > 3,
        "odd 3-step pattern should loop to fill window: got {hits}"
    );
    assert!(
        max_note_time(&graph, "kick") < 4.0,
        "hits must be truncated to the window (< 4 beats)"
    );
}

#[test]
fn test_law6_various_odd_lengths_all_loop() {
    // 3, 5 and 7 step patterns each loop beyond a single cycle to fill the window.
    for len in [3_usize, 5, 7] {
        let pat = vec!["x"; len].join(" ");
        let src = format!(
            r#"bpm: 120
kick = Drum(#kick)
#s 1bar {{ kick [{pat}] }}
"#
        );
        let graph = compile_ok(&src);
        let hits = count_note_ons(&graph, "kick");
        assert!(
            hits > len,
            "length {len} should loop beyond one cycle: got {hits}"
        );
    }
}

mod part2;
