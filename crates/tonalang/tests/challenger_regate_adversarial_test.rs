//! Independent adversarial verification of the 4 M2 gap fixes (SEC-1/S1/S2/SEC-2).
//!
//! Written by `challenger_m2_regate_g4_1`. This file does NOT reuse the worker's own
//! test helpers; it re-derives event timings/velocities directly from the compiled
//! graph via the public `compile()` API, using the EXACT SPEC §0 strings plus
//! adversarial variants, and independently asserts SPEC-correct results.

use tonalang::{compile, types::CompiledGraph};

fn graph_of(script: &str) -> CompiledGraph {
    compile(script).graph.expect("expected a compiled graph")
}

fn diags(script: &str) -> Vec<String> {
    compile(script)
        .diagnostics
        .into_iter()
        .map(|d| format!("[{}] {}", d.severity, d.message))
        .collect()
}

/// `note_on` onset beats for a target, in graph order.
fn times(g: &CompiledGraph, target: &str) -> Vec<f64> {
    g.events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .map(|e| e.time_in_beats)
        .collect()
}

fn midis(g: &CompiledGraph, target: &str) -> Vec<f64> {
    g.events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .collect()
}

fn vels(g: &CompiledGraph, target: &str) -> Vec<f64> {
    g.events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .filter_map(|e| e.params.get("velocity").and_then(serde_json::Value::as_f64))
        .collect()
}

fn count(g: &CompiledGraph, target: &str) -> usize {
    times(g, target).len()
}

/// Sorted onset beats (order-independent timing check).
fn sorted_times(g: &CompiledGraph, target: &str) -> Vec<f64> {
    let mut t = times(g, target);
    t.sort_by(|a, b| a.partial_cmp(b).unwrap());
    t
}

fn approx_eq_seq(got: &[f64], want: &[f64], eps: f64, ctx: &str) {
    assert_eq!(
        got.len(),
        want.len(),
        "{ctx}: len got {got:?} want {want:?}"
    );
    for (g, w) in got.iter().zip(want.iter()) {
        assert!((g - w).abs() < eps, "{ctx}: got {got:?} want {want:?}");
    }
}

// ============================ SEC-1: nested sub-groups ============================

#[test]
fn sec1_exact_spec_counts_and_even_timings() {
    // `[x:4 x:4 [o o o]:4 x:4]` over 4 beats: 6 hits, triplet evenly across beat 2.
    let g = graph_of(
        r#"bpm: 120
#a 4beats {
    kick [x:4 x:4 [o o o]:4 x:4]
}
"#,
    );
    assert_eq!(count(&g, "kick"), 6, "sec1_a count");
    approx_eq_seq(
        &sorted_times(&g, "kick"),
        &[0.0, 1.0, 2.0, 2.0 + 1.0 / 3.0, 2.0 + 2.0 / 3.0, 3.0],
        1e-6,
        "sec1_a timings evenly subdivided",
    );

    // `[[x x]:16]` => 2 evenly across the whole 4-beat slot.
    let g = graph_of(
        r#"bpm: 120
#a 4beats {
    kick [[x x]:16]
}
"#,
    );
    assert_eq!(count(&g, "kick"), 2, "[[x x]] count");
    approx_eq_seq(
        &sorted_times(&g, "kick"),
        &[0.0, 2.0],
        1e-6,
        "[[x x]] timings",
    );

    // `[x:8 [x x]:8]` => 3: x@0, then [x x] subdivides second half.
    let g = graph_of(
        r#"bpm: 120
#a 4beats {
    kick [x:8 [x x]:8]
}
"#,
    );
    assert_eq!(count(&g, "kick"), 3, "[x [x x]] count");
    approx_eq_seq(
        &sorted_times(&g, "kick"),
        &[0.0, 2.0, 3.0],
        1e-6,
        "[x [x x]] timings",
    );

    // `[C3:4 [E3 G3]:4]` => 3 notes; C3@0 E3@1 G3@1.5 over 2 beats.
    let g = graph_of(
        r#"bpm: 120
lead = Saw()
#a 2beats {
    lead [C3:4 [E3 G3]:4]
}
"#,
    );
    assert_eq!(count(&g, "lead"), 3, "[C3 [E3 G3]] count");
    let m = midis(&g, "lead");
    for want in [48.0, 52.0, 55.0] {
        assert!(m.contains(&want), "note {want} present: {m:?}");
    }
    approx_eq_seq(
        &sorted_times(&g, "lead"),
        &[0.0, 1.0, 1.5],
        1e-6,
        "[C3 [E3 G3]] timings",
    );

    // `[[x x]:8 [x x]:8]` => 4 evenly at 0,1,2,3 over 4 beats.
    let g = graph_of(
        r#"bpm: 120
#a 4beats {
    kick [[x x]:8 [x x]:8]
}
"#,
    );
    assert_eq!(count(&g, "kick"), 4, "[[x x] [x x]] count");
    approx_eq_seq(
        &sorted_times(&g, "kick"),
        &[0.0, 1.0, 2.0, 3.0],
        1e-6,
        "[[x x] [x x]] timings",
    );
}

#[test]
fn sec1_adversarial_deep_and_mixed() {
    // Deeper nesting `[x:4 [x [x x]]:4]` over 2 beats: x@0, then [x [x x]] over beat 1-2:
    // x@1, [x x]@1.5-2 => 1.5, 1.75.  => 4 events.
    let g = graph_of(
        r#"bpm: 120
#a 2beats {
    kick [x:4 [x [x x]]:4]
}
"#,
    );
    assert_eq!(count(&g, "kick"), 4, "deep nest count");
    approx_eq_seq(
        &sorted_times(&g, "kick"),
        &[0.0, 1.0, 1.5, 1.75],
        1e-6,
        "deep nest timings",
    );

    // Mixed glyph/tuplet/accent `[x:4 [o o]:4 X:4]` on drum AND `[G2:4 [E3 E3]:4 C3:4]` on synth
    // over 3 beats (step=1 beat, SPEC.md §5.1): 4 events at 0, 1, 1.5, 2.
    let g_drum = graph_of(
        r#"bpm: 120
#a 3beats {
    kick [x:4 [o o]:4 X:4]
}
"#,
    );
    assert_eq!(count(&g_drum, "kick"), 4, "mixed drum count");
    approx_eq_seq(
        &sorted_times(&g_drum, "kick"),
        &[0.0, 1.0, 1.5, 2.0],
        1e-6,
        "mixed drum timings",
    );
    let g = graph_of(
        r#"bpm: 120
lead = Saw()
#a 3beats {
    lead [G2:4 [E3 E3]:4 C3:4]
}
"#,
    );
    assert_eq!(count(&g, "lead"), 4, "mixed melodic count");
    approx_eq_seq(
        &sorted_times(&g, "lead"),
        &[0.0, 1.0, 1.5, 2.0],
        1e-6,
        "mixed melodic timings",
    );
    assert!(midis(&g, "lead").contains(&48.0), "mixed: C3 note present");
}

#[test]
fn sec1_legacy_note_velocity_pair_preserved() {
    // Single `note@velocity` lock => 1 event (NOT subdivided to 2).
    let g1 = graph_of(
        r#"bpm: 120
lead = Saw()
#a 2beats {
    lead [C3@0.5:8]
}
"#,
    );
    assert_eq!(count(&g1, "lead"), 1, "single note@vel => 1 event");
    // Velocity is honored: a 0.5-lock yields a lower velocity than a 0.9-lock.
    let g_lo = graph_of(
        r#"bpm: 120
lead = Saw()
#a 2beats {
    lead [C3@0.5:8]
}
"#,
    );
    let g_hi = graph_of(
        r#"bpm: 120
lead = Saw()
#a 2beats {
    lead [C3@0.9:8]
}
"#,
    );
    let v_lo = vels(&g_lo, "lead");
    let v_hi = vels(&g_hi, "lead");
    assert!(!v_lo.is_empty() && !v_hi.is_empty(), "velocities present");
    assert!(
        v_lo[0] < v_hi[0],
        "0.5-pair vel {v_lo:?} < 0.9-pair vel {v_hi:?}"
    );

    // Two locked notes => 2 events, per-note velocity ordering honored (0.9 > 0.4).
    let g2 = graph_of(
        r#"bpm: 120
lead = Saw()
#a 2beats {
    lead [D3@0.9:4 F3@0.4:4]
}
"#,
    );
    assert_eq!(count(&g2, "lead"), 2, "two pairs => 2 events");
    let v2 = vels(&g2, "lead");
    assert!(v2[0] > v2[1], "pair velocities 0.9 > 0.4: {v2:?}");
    let m2 = midis(&g2, "lead");
    assert!(
        m2.contains(&50.0) && m2.contains(&53.0),
        "D3/F3 midis: {m2:?}"
    );
}

// ============================ S1: swing on drums ============================

#[test]
fn s1_drum_swing_delays_offbeats_never_drops() {
    // swing(0.3) on 8 eighth-notes over 4 beats: 8 hits, off-beats delayed.
    let g = graph_of(
        r#"bpm: 120
#a 4beats {
    kick ([x x x x x x x x]/8).swing(0.3)
}
"#,
    );
    assert_eq!(count(&g, "kick"), 8, "swing(0.3) preserves 8 hits");
    let t3 = sorted_times(&g, "kick");
    assert!(
        (t3[0] - 0.0).abs() < 1e-6 && t3[1] > 0.5 && t3[1] < 0.75,
        "swing(0.3) off-beat delayed past 0.5: {t3:?}"
    );

    // swing(0): straight grid, off-beats at exactly 0.5.
    let g0 = graph_of(
        r#"bpm: 120
#a 4beats {
    kick ([x x x x x x x x]/8).swing(0)
}
"#,
    );
    assert_eq!(count(&g0, "kick"), 8, "swing(0) => 8 hits");
    approx_eq_seq(
        &sorted_times(&g0, "kick"),
        &[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5],
        1e-6,
        "swing(0) straight grid",
    );

    // swing(0.6): larger delay than swing(0.3), still 8 hits.
    let g6 = graph_of(
        r#"bpm: 120
#a 4beats {
    kick ([x x x x x x x x]/8).swing(0.6)
}
"#,
    );
    assert_eq!(count(&g6, "kick"), 8, "swing(0.6) => 8 hits");
    let t6 = sorted_times(&g6, "kick");
    // Monotonic: larger swing => later off-beat than smaller swing.
    assert!(
        t6[1] > t3[1] && t3[1] > 0.5,
        "swing monotonic 0<0.3<0.6: {t3:?} {t6:?}"
    );
}

#[test]
fn s1_melody_swing_still_correct() {
    // Swing on a melodic voice: 8 notes at 1/8 grid (0.5 beat), off-beats delayed, none dropped.
    let g = graph_of(
        r#"bpm: 120
lead = Saw()
#a 4beats {
    lead ([C3 D3 E3 F3 G3 A3 B3 C4]/8).swing(0.3)
}
"#,
    );
    assert_eq!(count(&g, "lead"), 8, "melody swing preserves 8 notes");
    let sw = sorted_times(&g, "lead");
    for (i, t) in sw.iter().enumerate() {
        if i % 2 == 0 {
            assert!(
                (t - (i as f64) * 0.5).abs() < 1e-6,
                "on-beat {i} on grid: {sw:?}"
            );
        } else {
            let grid = (i as f64) * 0.5;
            assert!(*t > grid + 1e-9, "off-beat {i} delayed past {grid}: {sw:?}");
        }
    }

    // Straight (no swing) melody at the same grid: off-beat at exactly 0.5.
    let gs = graph_of(
        r#"bpm: 120
lead = Saw()
#a 4beats {
    lead [C3 D3 E3 F3 G3 A3 B3 C4]/8
}
"#,
    );
    let st = sorted_times(&gs, "lead");
    let sw = sorted_times(&g, "lead");
    assert!(
        (st[1] - 0.5).abs() < 1e-6 && sw[1] > st[1],
        "melody off-beat delayed vs straight"
    );
}

// ============================ S2: glyph-on-melodic warnings ============================

#[test]
fn s2_all_melodic_setters_warn_on_glyphs() {
    let canon_ds = diags(
        r#"bpm: 120
lead = PolySynth(waveform: #saw)
lead [x x x x]
"#,
    );
    assert!(
        canon_ds.iter().any(|m| m.contains("drum-only")),
        "canonical pattern with glyphs on melodic track must report drum-only, got: {canon_ds:?}"
    );
    for setter in ["notes", "melody", "chords", "degrees", "play"] {
        let script = format!(
            r#"bpm: 120
lead = PolySynth(waveform: #saw)
lead.{setter} [x x x x]
"#
        );
        let ds = diags(&script);
        assert!(
            ds.iter().any(|m| m.contains("drum-only")),
            ".{setter} with glyphs must warn (drum-only), got: {ds:?}"
        );
    }
}

// ============================ SEC-2: scalar-note transform promotion ============================

#[test]
fn sec2_scalar_transform_matches_bracketed_no_warning() {
    let scalar = r#"bpm: 120
lead = Saw()
#a 2beats {
    lead ((C3 + 2).fast(2))
}
"#;
    let bracket = r#"bpm: 120
lead = Saw()
#a 2beats {
    lead (([C3] + 2).fast(2))
}
"#;

    let ds = diags(scalar);
    assert!(
        !ds.iter().any(|m| m.contains("Unrecognized method")),
        "scalar transform must not warn Unrecognized: {ds:?}"
    );

    let gs = graph_of(scalar);
    let gb = graph_of(bracket);
    let cs = count(&gs, "lead");
    let cb = count(&gb, "lead");
    assert!(cs > 0, "scalar transform schedules events");
    assert_eq!(cs, cb, "scalar ({cs}) == bracketed ({cb})");
    // C3+2 = MIDI 50 (D3). fast(2) duplicates => D3 notes.
    let m = midis(&gs, "lead");
    assert!(
        m.iter().all(|&x| (x - 50.0).abs() < 1e-6),
        "C3+2 == D3(50): {m:?}"
    );
}

#[test]
fn sec2_non_transform_scalar_methods_fall_through() {
    // A non-transform method on a scalar note must NOT be swallowed by the array
    // promotion; it falls through to normal node handling and still schedules events.
    let g = graph_of(
        r#"bpm: 120
#a 4beats {
    C3.four()
}
"#,
    );
    assert_eq!(
        count(&g, "C3"),
        4,
        "C3.four() falls through and schedules 4 hits"
    );

    // A scalar arithmetic receiver with a non-transform method also falls through.
    let g2 = graph_of(
        r#"bpm: 120
#a 4beats {
    (C3 + 2).four()
}
"#,
    );
    let total: usize = g2
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .count();
    assert!(
        total >= 2,
        "(C3+2).four() falls through, schedules >=2 events: total {total}"
    );
}

// ============================ Determinism (live == render) ============================

#[test]
fn determinism_event_streams_identical_across_compiles() {
    let scripts = [
        r#"bpm: 120
#a 4beats {
    kick [x:4 x:4 [o o o]:4 x:4]
}
"#,
        r#"bpm: 120
#a 4beats {
    kick ([x x x x x x x x]/8).swing(0.3)
}
"#,
        r#"bpm: 120
lead = Saw()
#a 2beats {
    lead [C3:4 [E3 G3]:4]
}
"#,
        r#"bpm: 120
#a 2beats {
    kick [x:4 [x [x x]]:4]
}
"#,
    ];
    for s in scripts {
        let a = graph_of(s);
        let b = graph_of(s);
        // Compare full event streams (order, time, type, target, params).
        assert_eq!(
            a.events.len(),
            b.events.len(),
            "event count stable for {s:?}"
        );
        for (ea, eb) in a.events.iter().zip(b.events.iter()) {
            assert!(
                (ea.time_in_beats - eb.time_in_beats).abs() < 1e-12
                    && ea.target_id == eb.target_id
                    && ea.event_type == eb.event_type
                    && ea.params == eb.params,
                "non-deterministic event for {s:?}: {ea:?} vs {eb:?}"
            );
        }
    }
}
