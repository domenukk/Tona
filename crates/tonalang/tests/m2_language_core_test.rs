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
    let graph = compile_ok("bpm: 120\nlead = Saw()\n#s 3beats { lead [C3:4 E3:4 G3:4] }\n");
    let midis = note_midis(&graph, "lead");
    assert!(midis.contains(&48.0), "C3 should be MIDI 48: {midis:?}");
    assert!(midis.contains(&52.0), "E3 should be MIDI 52: {midis:?}");
    assert!(midis.contains(&55.0), "G3 should be MIDI 55: {midis:?}");
}

#[test]
fn test_note_case_lowercase_word_is_binding_not_note() {
    // A lowercase identifier must NOT be parsed as a note literal; it can be used
    // as a binding name that resolves to a melodic array.
    let graph = compile_ok("bpm: 120\ncee = [C3:4 E3:4]\nlead = Saw()\n#s 2beats { lead cee }\n");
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
    let graph = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 1beat { kick [xoxo] }\n");
    assert_eq!(count_note_ons(&graph, "kick"), 4, "xoxo => 4 hits");
}

#[test]
fn test_glyph_run_compact_dots_are_rests() {
    // SPEC §5.2: `_` is the canonical rest glyph, and compact `x__x` and spaced `x _ _ x`
    // must both parse cleanly and yield two sounding hits.
    let compact = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 1beat { kick [x__x] }\n");
    let spaced = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 1beat { kick [x _ _ x] }\n");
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
    let graph = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 2beats { kick [x_x_x_x_] }\n");
    assert_eq!(count_note_ons(&graph, "kick"), 4, "x_x_x_x_ => 4 hits");
}

#[test]
fn test_glyph_run_underscore_rests_schedule_single_hit() {
    // `[____x___]` is eight steps with one hit; it previously lexed as one identifier and
    // silently scheduled nothing.
    let graph = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 2beats { kick [____x___] }\n");
    assert_eq!(count_note_ons(&graph, "kick"), 1, "____x___ => 1 hit");
}

#[test]
fn test_glyph_dot_rests_compact_equals_spaced_spec_0_2() {
    // SPEC §5.2: `[x__x__x_]` is EXACTLY equivalent to `[x _ _ x _ _ x _]` — eight steps,
    // three sounding hits at grid positions 0, 3, 6. Both spellings must parse and match.
    let compact = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 2beats { kick [x__x__x_] }\n");
    let spaced = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 2beats { kick [x _ _ x _ _ x _] }\n");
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
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead [C3 +7semitones]\n");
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
    let g_frac = compile_ok("bpm: 120\nlead = Saw()\n#s 0.25beats { lead [C3@0.8] }\n");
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
    let v_int = eval_legacy_vel("bpm: 120\nlead = Saw()\n#s 0.25beats { lead [C3@8] }\n");
    let v_pct = eval_legacy_vel("bpm: 120\nlead = Saw()\n#s 0.25beats { lead [C3@80%] }\n");
    assert!(
        (v_frac - v_int).abs() < 1e-9 && (v_frac - v_pct).abs() < 1e-9,
        "@0.8 == @8 == @80%: {v_frac} {v_int} {v_pct}"
    );
}

#[test]
fn test_glyph_velocities_accent_hit_ghost_ratios() {
    // X accent (1.0), x hit (0.8), o ghost (0.35): ratios must hold regardless of
    // the voice's base velocity.
    let graph = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 0.75beats { kick [X x o] }\n");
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
        "bpm: 120\nkick = Drum(#kick)\n#s 0.75beats { kick [X x o]; kick.vel(1.0 / 0.85) }\n",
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
        "bpm: 120\nlead = Saw()\n#s 0.5beats { lead [C3->G3 E3]; lead.vel(0.8 / 0.85) }\n",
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
        "bpm: 120\nlead = PolySynth(cutoff: 1khz)\n#s 8bars { lead [C3:8bars]; lead.cutoff 400hz -> 4khz over 8bars }\n",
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
        "bpm: 120\nlead = PolySynth(cutoff: 1khz)\n#s 4bars { lead [C3:4bars]; lead.gain 0.2 -> 0.8 over 4bars }\n",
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
    let script = format!("bpm: 120\nsrc = [C3 D3 E3 F3]\nlead = Saw()\nlead ({expr})\n");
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
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead ([C3].append([G3]))\n");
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
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead ([C3 E3 G3].invert())\n");
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&44.0) && midis.contains(&41.0),
        "pivot inversion: {midis:?}"
    );
}

#[test]
fn test_transform_inv_is_chord_inversion() {
    // inv(1) raises the lowest note (C3=48) an octave to 60; 48 no longer present.
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead ([C3 E3 G3].inv(1))\n");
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
        "bpm: 120\ndeltas = [C3 E3 G3].intervals()\nassert_eq(deltas, [4, 3])\nlead = Saw()\n#s 0.5beats { lead (deltas + 48) }\n",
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
    compile_ok("bpm: 120\nkick = Drum(#kick)\nkick [x? x?0.7 x?0.35 x]\n");
}

#[test]
fn test_pipe_layering_stacks_voices() {
    // `a | b` layers two patterns (== stack(a, b)); both voices sound.
    let graph = compile_ok("bpm: 120\na = [C3]\nb = [G3]\nlead = Saw()\nlead (a | b)\n");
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
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead [C3 +2 -1]\n");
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
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead [C3 +7semitones]\n");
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
    let graph = compile_ok("bpm: 120\nlead = Saw()\n#s 2bars { lead [choose([Eb3, G3])] }\n");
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
    let graph =
        compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 2bars { kick [choose([\"X\", \"x\"])] }\n");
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
    let graph = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 1bar { kick [x x x] }\n");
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
        let src = format!("bpm: 120\nkick = Drum(#kick)\n#s 1bar {{ kick [{pat}] }}\n");
        let graph = compile_ok(&src);
        let hits = count_note_ons(&graph, "kick");
        assert!(
            hits > len,
            "length {len} should loop beyond one cycle: got {hits}"
        );
    }
}

// ----------------------------------------------------------------------------
// §0.6 Glyph drum-only enforcement — X/x/o are drum vocabulary, not melodic
// ----------------------------------------------------------------------------

#[test]
fn test_glyph_on_melodic_voice_warns() {
    // Accent/ghost glyphs on a melodic (non-drum) voice are a drum-only misuse and must emit a diagnostic.
    let msgs = diagnostic_messages("bpm: 120\nlead = PolySynth(waveform: #saw)\nlead [X x o]\n");
    assert!(
        msgs.iter().any(|m| m.contains("drum-only")),
        "melodic glyph misuse should diagnose drum-only: {msgs:?}"
    );
}

#[test]
fn test_glyph_on_drum_voice_does_not_warn() {
    // The same glyphs on a drum voice are canonical: they schedule hits and produce no warning.
    let graph = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 0.75beats { kick [X x o] }\n");
    assert_eq!(count_note_ons(&graph, "kick"), 3, "X x o => 3 drum hits");
}

// ----------------------------------------------------------------------------
// §0.2 D3 — the legacy quoted step-string form is deprecated
// ----------------------------------------------------------------------------

#[test]
fn test_quoted_step_string_is_deprecated_but_still_plays() {
    // SPEC §0.2 D3: the legacy `"x_x_x_x_"` quoted step-string emits a deprecation diagnostic
    // while evaluator lowering still schedules hits.
    let script = "bpm: 120\nkick = Drum(#kick)\nkick.play(\"x_x_x_x_\")\n";
    let msgs = diagnostic_messages(script);
    assert!(
        msgs.iter()
            .any(|m| m.contains("step-string") && m.contains("deprecated")),
        "quoted step-string should emit a D3 deprecation warning: {msgs:?}"
    );
    let prog = tonalang::parse_script(script).expect("parse deprecated form");
    let mut ev = tonalang::evaluator::Evaluator::new();
    let graph = ev.compile(&prog);
    assert!(
        count_note_ons(&graph, "kick") >= 4,
        "deprecated form must still schedule hits"
    );
}

// ----------------------------------------------------------------------------
// Group `:length` spreads notes evenly across a window
// ----------------------------------------------------------------------------

#[test]
fn test_melody_dur_without_step_spreads_notes_evenly() {
    // `[C3 D3 E3 F3]:32` spreads 4 notes evenly across 32 16th-steps (8 beats => step 2.0, notes at 0/2/4/6).
    let graph = compile_ok("bpm: 120\nlead = Saw()\n#s 2bars { lead [[C3 D3 E3 F3]:32] }\n");
    assert_eq!(
        count_note_ons(&graph, "lead"),
        4,
        "group :32 must place one note per element, not repeat-fill"
    );
    let midis = note_midis(&graph, "lead");
    assert_eq!(
        midis,
        vec![48.0, 50.0, 52.0, 53.0],
        "C3 D3 E3 F3: {midis:?}"
    );
    let last = max_note_time(&graph, "lead");
    assert!(
        (last - 6.0).abs() < 1e-6,
        "4 notes over 8 beats => step 2.0, last note at beat 6.0: got {last}"
    );
}

// ----------------------------------------------------------------------------
// §0.5 Canonical transforms — pruned synonyms migrated + new canonical adds
// ----------------------------------------------------------------------------

#[test]
fn test_transform_reverse_canonical_spelling() {
    // `reverse` is the canonical name (retrograde synonym pruned); [C3 D3 E3 F3] -> F3 first.
    let midis = transform_midis("src.reverse()");
    assert!(midis.len() >= 4, "{midis:?}");
    assert_eq!(midis[0], 53.0, "reverse puts F3=53 first: {midis:?}");
}

#[test]
fn test_transform_rotate_canonical_spelling() {
    // `rotate` is canonical (shift synonym pruned); rotate(1) puts D3=50 first, keeps all notes.
    let midis = transform_midis("src.rotate(1)");
    for m in [48.0, 50.0, 52.0, 53.0] {
        assert!(
            midis.contains(&m),
            "rotate keeps all notes ({m}): {midis:?}"
        );
    }
    assert_eq!(midis[0], 50.0, "rotate(1) puts D3=50 first: {midis:?}");
}

#[test]
fn test_transform_euclid_canonical_function() {
    // Canonical inline Euclidean step `x(k, n)` distributes `k` hits over `n` steps.
    let g5 = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 4bars { kick [x(5, 16)] }\n");
    let g3 = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 4bars { kick [x(3, 16)] }\n");
    let h5 = count_note_ons(&g5, "kick");
    let h3 = count_note_ons(&g3, "kick");
    assert!(h5 > 0 && h3 > 0, "euclid should schedule hits: {h5} / {h3}");
    assert!(h5 > h3, "5 hits/cycle > 3 hits/cycle: {h5} vs {h3}");
}

#[test]
fn test_transform_quantize_snaps_to_scale() {
    // Db3(49) is out of C major; quantize snaps it to the nearest tone (tie -> lower = C3=48).
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead ([Db3].quantize(#major))\n");
    let midis = note_midis(&graph, "lead");
    assert!(!midis.is_empty(), "quantize must still schedule a note");
    assert!(
        midis.iter().all(|m| (*m - 48.0).abs() < 1e-9),
        "Db3 snaps to C3=48 in C major: {midis:?}"
    );
}

#[test]
fn test_transform_detune_shifts_by_cents() {
    // detune(50) raises each pitch by 50 cents = half a semitone: C3(48) -> 48.5.
    let graph = compile_ok("bpm: 120\np = [C3].detune(50)\nlead = Saw()\nlead p\n");
    let midis = note_midis(&graph, "lead");
    assert!(!midis.is_empty(), "detune must still schedule a note");
    assert!(
        midis.iter().all(|m| (*m - 48.5).abs() < 1e-6),
        "C3 + 50 cents = 48.5: {midis:?}"
    );
}

#[test]
fn test_transform_stack_layers_into_chords() {
    // stack layers element-wise: [C3 E3].stack([G3 B3]) sounds C3+G3 then E3+B3.
    let graph = compile_ok("bpm: 120\nlead = Saw()\nlead ([C3 E3].stack([G3, B3]))\n");
    let midis = note_midis(&graph, "lead");
    for m in [48.0, 55.0, 52.0, 59.0] {
        assert!(midis.contains(&m), "stack layers {m}: {midis:?}");
    }
}

#[test]
fn test_transform_swing_delays_offbeats() {
    // swing pushes off-beat (odd-index) notes later in time. Same note count, later total time.
    let base = compile_ok("bpm: 120\nlead = Saw()\nlead ([C3 C3 C3 C3]/8)\n");
    let swung = compile_ok("bpm: 120\nlead = Saw()\nlead (([C3 C3 C3 C3]/8).swing(1.0))\n");
    let bt = note_times(&base, "lead");
    let st = note_times(&swung, "lead");
    assert_eq!(
        bt.len(),
        st.len(),
        "swing keeps the note count: {bt:?} {st:?}"
    );
    assert!(
        bt != st,
        "swing must change some note times: {bt:?} vs {st:?}"
    );
    let sum_base: f64 = bt.iter().sum();
    let sum_swung: f64 = st.iter().sum();
    assert!(
        sum_swung > sum_base,
        "swing pushes off-beats later overall: {sum_base} vs {sum_swung}"
    );
}

// ----------------------------------------------------------------------------
// §5.1 Tie `~` sustains the previous note (melody + drum paths)
// ----------------------------------------------------------------------------

#[test]
fn test_tie_sustains_previous_note_in_melody() {
    // `[C3 ~ ~]`: one C3 note sustained across two ties (no extra notes), lengthening its
    // duration versus a single un-tied `[C3]`.
    let tied = compile_ok("bpm: 120\nlead = Saw()\n#s 0.75beats { lead [C3 ~ ~] }\n");
    let plain = compile_ok("bpm: 120\nlead = Saw()\n#s 0.25beats { lead [C3] }\n");
    let tied_notes = count_note_ons(&tied, "lead");
    let tied_dur = note_durations(&tied, "lead");
    let plain_dur = note_durations(&plain, "lead");
    assert_eq!(tied_notes, 1, "ties do not add new notes: got {tied_notes}");
    assert!(
        tied_dur[0] > plain_dur[0] + 1e-9,
        "tie lengthens the sustained note: tied={tied_dur:?} plain={plain_dur:?}"
    );
}

#[test]
fn test_tie_sustains_previous_note_in_drums() {
    // Drum path honours the tie too: `[x ~]` sustains the hit rather than adding a second one.
    let tied = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 0.5beats { kick [x ~] }\n");
    let plain = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 0.25beats { kick [x] }\n");
    assert_eq!(
        count_note_ons(&tied, "kick"),
        1,
        "tie adds no extra drum hit"
    );
    let tied_dur = note_durations(&tied, "kick");
    let plain_dur = note_durations(&plain, "kick");
    assert!(
        tied_dur[0] > plain_dur[0] + 1e-9,
        "tie lengthens the drum hit: tied={tied_dur:?} plain={plain_dur:?}"
    );
}

// ----------------------------------------------------------------------------
// §6 Transform composition on a space-separated parenthesized pattern
// ----------------------------------------------------------------------------

#[test]
fn test_transform_composes_on_spaced_paren_group_spec_0_5() {
    // SPEC §6: `lead (riff + 1octave).reverse().every(4, [C4@1])` — transforms compose on the pattern.
    let spaced = compile_ok(
        "bpm: 120\nriff = [C3 E3 G3]\nlead = Synth()\nlead (riff + 1octave).reverse().every(4, [C4@1])\n",
    );
    let glued = compile_ok(
        "bpm: 120\nriff = [C3 E3 G3]\nlead = Synth()\nlead ((riff + 1octave).reverse().every(4, [C4@1]))\n",
    );
    let spaced_midis = note_midis(&spaced, "lead");
    let glued_midis = note_midis(&glued, "lead");
    assert!(
        !spaced_midis.is_empty(),
        "spaced transform-composed pattern must schedule notes"
    );
    assert_eq!(
        spaced_midis, glued_midis,
        "spaced `(…).reverse()` must match nested `((…).reverse())`: spaced={spaced_midis:?} glued={glued_midis:?}"
    );
}

// ----------------------------------------------------------------------------
// §5.1 Relative-step walk parity between inline literal and bound pattern
// ----------------------------------------------------------------------------

#[test]
fn test_play_relative_steps_walk_like_notes_spec_0_6() {
    let via_inline = compile_ok("bpm: 120\nlead = Synth()\nlead [C3 +2 -1]\n");
    let via_bound = compile_ok("bpm: 120\nriff = [C3 +2 -1]\nlead = Synth()\nlead riff\n");
    let inline_midis = note_midis(&via_inline, "lead");
    let bound_midis = note_midis(&via_bound, "lead");
    // Top-level patterns loop across the default 4-bar (64-16th) window (SPEC §5.3).
    assert_eq!(
        inline_midis.len(),
        64,
        "lead [C3 +2 -1] must schedule and loop all 3 walked steps across 4 bars: {inline_midis:?}"
    );
    assert_eq!(&inline_midis[..6], &[48.0, 52.0, 50.0, 48.0, 52.0, 50.0]);
    assert_eq!(
        inline_midis, bound_midis,
        "inline relative walk must equal bound pattern walk: inline={inline_midis:?} bound={bound_midis:?}"
    );
}

// ----------------------------------------------------------------------------
// Global tempo expression must never silently yield 0 BPM
// ----------------------------------------------------------------------------

#[test]
fn test_global_tempo_expression_evaluates_variable_arithmetic() {
    let graph = compile_ok("base = 60\nbpm: base*2\nlead = Synth()\nlead [C3]\n");
    assert!(
        (graph.bpm - 120.0).abs() < 1e-9,
        "bpm: base*2 with base=60 must be 120.0, got {}",
        graph.bpm
    );
    let graph2 = compile_ok("base = 50\nbpm: base*3\nlead = Synth()\nlead [C3]\n");
    assert!(
        (graph2.bpm - 150.0).abs() < 1e-9,
        "bpm: base*3 with base=50 must be 150.0, got {}",
        graph2.bpm
    );
}

#[test]
fn test_global_tempo_expression_multiplies_note_letter_named_var() {
    let graph = compile_ok("e = 60\nbpm: e*2\nlead = Synth()\nlead [C3]\n");
    assert!(
        (graph.bpm - 120.0).abs() < 1e-9,
        "bpm: e*2 with e=60 must be 120.0 (not silent 0.0), got {}",
        graph.bpm
    );
    let graph_a = compile_ok("a = 10\nbpm: a*2\nlead = Synth()\nlead [C3]\n");
    assert!(
        (graph_a.bpm - 20.0).abs() < 1e-9,
        "bpm: a*2 with a=10 must be 20.0 (not silent 0.0), got {}",
        graph_a.bpm
    );
    for (name, val, factor, expected) in [
        ("a", 30.0, 2.0, 60.0),
        ("b", 45.0, 2.0, 90.0),
        ("c", 50.0, 3.0, 150.0),
        ("d", 20.0, 5.0, 100.0),
        ("f", 44.0, 2.0, 88.0),
        ("g", 40.0, 3.0, 120.0),
    ] {
        let src = format!("{name} = {val}\nbpm: {name}*{factor}\nlead = Synth()\nlead [C3]\n");
        let g = compile_ok(&src);
        assert!(
            (g.bpm - expected).abs() < 1e-9,
            "bpm: {name}*{factor} with {name}={val} must be {expected} (not silent 0.0), got {}",
            g.bpm
        );
    }
    let graph_g3 = compile_ok("g3 = 30\nbpm: g3*4\nlead = Synth()\nlead [C3]\n");
    assert!(
        (graph_g3.bpm - 120.0).abs() < 1e-9,
        "bpm: g3*4 with g3=30 must be 120.0 (not silent 0.0), got {}",
        graph_g3.bpm
    );
}

#[test]
fn test_multiply_voice_repeat_still_works_for_genuine_voice() {
    let graph = compile_ok("bpm: 120\nkick*4\n");
    let hits = count_note_ons(&graph, "kick");
    assert_eq!(
        hits, 32,
        "kick*4 must voice-repeat 4 hits/bar over 8 bars: got {hits}"
    );
    let notes = note_midis(&graph, "kick");
    assert!(
        notes.iter().all(|n| (*n - 36.0).abs() < 1e-9),
        "voice-repeat schedules kick notes (MIDI 36): {notes:?}"
    );
    let graph2 = compile_ok("bpm: 120\nkick*2\n");
    assert_eq!(
        count_note_ons(&graph2, "kick"),
        16,
        "kick*2 must voice-repeat 2 hits/bar over 8 bars"
    );
}

// ----------------------------------------------------------------------------
// §8 `d = Drum()` constructs a default drum voice, warning-free
// ----------------------------------------------------------------------------

#[test]
fn test_bare_drum_constructor_defaults_to_kick_spec_0_1() {
    let graph = compile_ok("bpm: 120\nd = Drum()\n#s 1beat { d [x x x x] }\n");
    let node = graph.nodes.get("d").expect("node `d` should exist");
    let voice = node
        .params
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("kick");
    assert_eq!(
        voice, "kick",
        "bare Drum() must default to the kick voice (never 'd'), got '{voice}'"
    );
    assert_eq!(count_note_ons(&graph, "d"), 4, "[x x x x] => 4 hits");
    assert_eq!(
        note_midis(&graph, "d"),
        vec![36.0, 36.0, 36.0, 36.0],
        "bare Drum() must schedule kick MIDI 36"
    );
}

#[test]
fn test_named_drum_binding_uses_name_as_voice_hint() {
    let graph = compile_ok("bpm: 120\nsnare = Drum()\n#s 0.5beats { snare [x x] }\n");
    let node = graph.nodes.get("snare").expect("node `snare` should exist");
    let voice = node
        .params
        .get("type")
        .and_then(serde_json::Value::as_str)
        .expect("Drum() should set a `type` voice param");
    assert_eq!(
        voice, "snare",
        "`snare = Drum()` should use `snare` as its voice hint, got '{voice}'"
    );
}

// ----------------------------------------------------------------------------
// §5.2 Nested sub-group subdivisions — glyph & note sub-groups
// ----------------------------------------------------------------------------

#[test]
fn test_nested_glyph_triplet_subgroup_spec_0_2() {
    // SPEC §5.2: `[o o o]:4` puts three hits in one beat (triplet eighths).
    // `[x:4 x:4 [o o o]:4 x:4]` over 1 bar (4 beats) yields 6 hits at 0, 1, 2, 2+1/3, 2+2/3, 3.
    let graph =
        compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 1bar { kick [x:4 x:4 [o o o]:4 x:4] }\n");
    assert_eq!(
        count_note_ons(&graph, "kick"),
        6,
        "nested triplet sub-group must keep all 6 events"
    );
    let times = note_times(&graph, "kick");
    let expected = [0.0, 1.0, 2.0, 2.0 + 1.0 / 3.0, 2.0 + 2.0 / 3.0, 3.0];
    for (got, want) in times.iter().zip(expected.iter()) {
        assert!(
            (got - want).abs() < 1e-6,
            "triplet timing: got {times:?}, want {expected:?}"
        );
    }
}

#[test]
fn test_nested_glyph_subgroups_are_subdivisions_not_pairs() {
    // A nested 2-element glyph sub-group `[x x]:8` (2 beats) subdivides evenly at 0, 1, 2, 3.
    let graph = compile_ok("bpm: 120\nkick = Drum(#kick)\n#s 1bar { kick [[x x]:8 [x x]:8] }\n");
    assert_eq!(
        count_note_ons(&graph, "kick"),
        4,
        "[[x x]:8 [x x]:8] => 4 hits"
    );
    let times = note_times(&graph, "kick");
    for (got, want) in times.iter().zip([0.0, 1.0, 2.0, 3.0].iter()) {
        assert!((got - want).abs() < 1e-6, "sub-group timing: {times:?}");
    }
}

#[test]
fn test_nested_note_subgroup_subdivides_in_slot() {
    // `[C3:4 [E3 G3]:4]` over 2 beats => C3@0, E3@1, G3@1.5.
    let graph = compile_ok("bpm: 120\nlead = Saw()\n#s 2beats { lead [C3:4 [E3 G3]:4] }\n");
    assert_eq!(
        count_note_ons(&graph, "lead"),
        3,
        "[C3:4 [E3 G3]:4] => 3 notes"
    );
    let midis = note_midis(&graph, "lead");
    for m in [48.0, 52.0, 55.0] {
        assert!(midis.contains(&m), "expected MIDI {m}: {midis:?}");
    }
    let times = note_times(&graph, "lead");
    for (got, want) in times.iter().zip([0.0, 1.0, 1.5].iter()) {
        assert!(
            (got - want).abs() < 1e-6,
            "note sub-group timing: {times:?}"
        );
    }
}

#[test]
fn test_legacy_note_velocity_pair_still_supported() {
    // Canonical `@v` per-step velocity modifiers (`[D3@0.9 F3@0.4]`) preserve distinct velocities.
    let graph = compile_ok("bpm: 120\nlead = Saw()\n#s 2beats { lead [D3:4@0.9 F3:4@0.4] }\n");
    assert_eq!(count_note_ons(&graph, "lead"), 2, "two @v steps");
    let midis = note_midis(&graph, "lead");
    assert!(
        midis.contains(&50.0) && midis.contains(&53.0),
        "D3/F3: {midis:?}"
    );
    let vels = note_velocities(&graph, "lead");
    assert!(vels[0] > vels[1], "step velocities 0.9 vs 0.4: {vels:?}");
}

// ----------------------------------------------------------------------------
// §6 Swing transform on drums — delays off-beats, never drops hits
// ----------------------------------------------------------------------------

#[test]
fn test_drum_swing_transform_preserves_hits_and_delays_offbeats() {
    // Eight 8th-note hits over 1 bar (step = 0.5 beat): off-beat (odd) hits shift later by
    // SPEC §4 `swing * 2/3` of a step = `0.3 * 0.5 * (2.0 / 3.0) = 0.1` beats.
    let swung = compile_ok(
        "bpm: 120\nkick = Drum(#kick)\n#s 1bar { kick (([x x x x x x x x]/8).swing(0.3)) }\n",
    );
    assert_eq!(
        count_note_ons(&swung, "kick"),
        8,
        "swing must preserve all 8 hits"
    );
    let times = note_times(&swung, "kick");
    let expected = [0.0, 0.6, 1.0, 1.6, 2.0, 2.6, 3.0, 3.6];
    for (got, want) in times.iter().zip(expected.iter()) {
        assert!(
            (got - want).abs() < 1e-6,
            "swung drum timing: got {times:?}, want {expected:?}"
        );
    }

    let straight = compile_ok(
        "bpm: 120\nkick = Drum(#kick)\n#s 1bar { kick (([x x x x x x x x]/8).swing(0)) }\n",
    );
    let straight_times = note_times(&straight, "kick");
    assert_eq!(count_note_ons(&straight, "kick"), 8);
    assert!(
        (straight_times[1] - 0.5).abs() < 1e-6 && times[1] > straight_times[1],
        "off-beat must be delayed vs the straight grid: {times:?} vs {straight_times:?}"
    );
}

// ----------------------------------------------------------------------------
// §5.1 Glyph-on-melodic diagnostic parity across melodic setters
// ----------------------------------------------------------------------------

#[test]
fn test_glyph_on_melodic_setters_warn_like_play() {
    for setter in ["notes", "melody", "chords", "degrees"] {
        let script =
            format!("bpm: 120\nlead = PolySynth(waveform: #saw)\nlead.{setter} [x x x x]\n");
        let msgs = diagnostic_messages(&script);
        assert!(
            msgs.iter().any(|m| m.contains("drum-only")),
            ".{setter} with glyphs must diagnose drum-only: {msgs:?}"
        );
    }
}

// ----------------------------------------------------------------------------
// §6 Scalar note is the degenerate pattern — transforms compose on it
// ----------------------------------------------------------------------------

#[test]
fn test_scalar_note_transform_composes_like_bracketed() {
    let scalar = "bpm: 120\nlead = Saw()\n#s 1bar { lead ((C3 + 2).fast(2)) }\n";
    let bracketed = "bpm: 120\nlead = Saw()\n#s 1bar { lead (([C3] + 2).fast(2)) }\n";

    let msgs = diagnostic_messages(scalar);
    assert!(
        !msgs.iter().any(|m| m.contains("Unrecognized method")),
        "scalar transform must not warn 'Unrecognized method': {msgs:?}"
    );

    let scalar_graph = compile_ok(scalar);
    let bracketed_graph = compile_ok(bracketed);
    let scalar_notes = count_note_ons(&scalar_graph, "lead");
    assert!(scalar_notes > 0, "scalar transform must schedule events");
    assert_eq!(
        scalar_notes,
        count_note_ons(&bracketed_graph, "lead"),
        "scalar and bracketed transform forms must match"
    );
}

#[test]
fn test_octave_5_and_6_note_patterns_are_not_hijacked_as_chords() {
    let g_c6 =
        compile_ok("bpm: 120\nsyn = PolySynth(voices: 1)\n#s 2bars { syn [C6@0.9:2bars] }\n");
    let c6_notes: Vec<f64> = g_c6
        .events
        .iter()
        .filter(|e| e.target_id == "syn" && e.event_type == "note_on")
        .filter_map(|e| e.params.get("note")?.as_f64())
        .collect();
    assert_eq!(
        c6_notes,
        vec![84.0],
        "[C6@0.9:2bars] must schedule single MIDI 84 note_on, not a C6 major-sixth chord: {:?}",
        g_c6.events
    );

    let g_c5 = compile_ok("bpm: 120\nlead = PolySynth()\n#s 1bar { lead [C5 E5 G5 C6] }\n");
    let melody_notes: Vec<f64> = g_c5
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .filter_map(|e| e.params.get("note")?.as_f64())
        .collect();
    assert!(
        melody_notes.starts_with(&[72.0, 76.0, 79.0, 84.0]),
        "[C5 E5 G5 C6] must schedule melodic note_on pitches [72, 76, 79, 84], got {melody_notes:?}"
    );

    let g_prog = compile_ok("bpm: 120\npad = PolySynth()\n#s 1bar { pad [Dm7 G7 Cmaj7] }\n");
    assert!(
        g_prog
            .events
            .iter()
            .any(|e| e.target_id == "pad" && e.event_type == "play_chord"),
        "[Dm7 G7 Cmaj7] with unambiguous chords must still schedule play_chord"
    );
}
