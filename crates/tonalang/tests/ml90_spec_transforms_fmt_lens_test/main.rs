//! Track ML.90 behavioral, acoustic, formatter, lens, and shader conformance tests
//! (`SPEC.md` §§5–18 & `GRAMMAR.md`).

mod harmony_timeline_fmt_lens;

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{CompileResult, CompiledGraph, constants::SEVERITY_ERROR},
};

pub(crate) const BEAT_TOL: f64 = 1.0e-4;
pub(crate) const VEL_TOL: f64 = 1.0e-3;
pub(crate) const PITCH_TOL: f64 = 1.0e-3;

pub(crate) fn compile_any(src: &str) -> CompileResult {
    compile(src)
}

pub(crate) fn compile_clean(src: &str) -> CompiledGraph {
    let res = compile(src);
    assert!(
        res.diagnostics.is_empty(),
        "expected 0 diagnostics, got {:?}\nsource:\n{src}",
        res.diagnostics
    );
    res.graph
        .unwrap_or_else(|| panic!("expected graph for:\n{src}"))
}

pub(crate) fn compile_no_errors(src: &str) -> CompiledGraph {
    let res = compile(src);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "expected 0 errors, got {errors:?}\nsource:\n{src}"
    );
    res.graph
        .unwrap_or_else(|| panic!("expected graph for:\n{src}"))
}

pub(crate) fn target_notes(graph: &CompiledGraph, target: &str) -> Vec<(f64, f64, f64, f64)> {
    let mut out: Vec<(f64, f64, f64, f64)> = graph
        .events
        .iter()
        .filter(|e| e.target_id == target && e.event_type == "note_on")
        .map(|e| {
            let midi = e
                .params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let dur = e
                .params
                .get("duration_beats")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let vel = e
                .params
                .get("velocity")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            (e.time_in_beats, midi, dur, vel)
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    out
}

#[test]
fn test_p_pipe_q_parallel_layering_and_pcm() {
    let src = "\
bpm: 120
mastering: #raw
p = [C3 _ E3 G3]
q = [C4 _ G4 B4]
lead = Saw(cutoff: 2khz)
#s 1beat {
    lead (p | q)
}
";
    let graph = compile_clean(src);
    let notes = target_notes(&graph, "lead");
    assert_eq!(
        notes.len(),
        6,
        "p | q over 1 beat must schedule all 6 notes from both layers in parallel, got {notes:?}"
    );
    let at_zero: Vec<f64> = notes
        .iter()
        .filter(|n| (n.0 - 0.0).abs() < BEAT_TOL)
        .map(|n| n.1)
        .collect();
    assert_eq!(
        at_zero,
        vec![48.0, 60.0],
        "C3 and C4 must sound together at beat 0.0"
    );
    let at_half: Vec<f64> = notes
        .iter()
        .filter(|n| (n.0 - 0.5).abs() < BEAT_TOL)
        .map(|n| n.1)
        .collect();
    assert_eq!(
        at_half,
        vec![52.0, 67.0],
        "E3 and G4 must sound together at beat 0.5"
    );
    let at_three_quarter: Vec<f64> = notes
        .iter()
        .filter(|n| (n.0 - 0.75).abs() < BEAT_TOL)
        .map(|n| n.1)
        .collect();
    assert_eq!(
        at_three_quarter,
        vec![55.0, 71.0],
        "G3 and B4 must sound together at beat 0.75"
    );

    // Three-way `a | b | c` and `.stack()` also layer in parallel.
    let tri_src = "\
bpm: 120
lead = Saw()
#s 2beats {
    lead ([C3 E3] | [G3 B3] | [C4 D4])
}
";
    let tri = compile_clean(tri_src);
    let tri_notes = target_notes(&tri, "lead");
    // 0.5-beat parallel unit repeated 4 times across 2 beats => 4 * 6 = 24 notes
    assert_eq!(
        tri_notes.len(),
        24,
        "3-layer pipe over 2 beats: {tri_notes:?}"
    );
    let tri_zero: Vec<f64> = tri_notes
        .iter()
        .filter(|n| n.0.abs() < BEAT_TOL)
        .map(|n| n.1)
        .collect();
    assert_eq!(tri_zero, vec![48.0, 55.0, 60.0]);

    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(0.5);
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    assert!(
        peak > 0.02,
        "expected audible layered chord PCM, got {peak}"
    );
}

#[test]
fn test_fast_and_slow_scale_durations_without_retriggering() {
    // `.fast(2)` matches `[...]/32`
    let fast_graph = compile_clean(
        r#"bpm: 120
lead = Saw()
#s 2beats {
    lead ([C3 _ Eb3 G3].fast(2))
}
"#,
    );
    let div32_graph = compile_clean(
        r#"bpm: 120
lead = Saw()
#s 2beats {
    lead ([C3 _ Eb3 G3]/32)
}
"#,
    );
    let fn_notes = target_notes(&fast_graph, "lead");
    let d32_notes = target_notes(&div32_graph, "lead");
    assert_eq!(fn_notes.len(), d32_notes.len());
    for (a, b) in fn_notes.iter().zip(d32_notes.iter()) {
        assert!((a.0 - b.0).abs() < BEAT_TOL, "fast(2) time {a:?} vs {b:?}");
        assert!((a.1 - b.1).abs() < PITCH_TOL, "fast(2) midi {a:?} vs {b:?}");
        assert!((a.2 - b.2).abs() < BEAT_TOL, "fast(2) dur {a:?} vs {b:?}");
    }
    assert!((fn_notes[1].0 - 0.25).abs() < BEAT_TOL);
    assert!((fn_notes[2].0 - 0.375).abs() < BEAT_TOL);

    // Float `.fast(1.5)` scales step durations by 1 / 1.5
    let float_fast = compile_clean(
        r#"bpm: 120
lead = Saw()
#s 1beat {
    lead ([C3 E3 G3].fast(1.5))
}
"#,
    );
    let ff = target_notes(&float_fast, "lead");
    assert!((ff[0].0 - 0.0).abs() < BEAT_TOL);
    assert!((ff[1].0 - (0.25 / 1.5)).abs() < BEAT_TOL, "got {ff:?}");
    assert!((ff[2].0 - (0.5 / 1.5)).abs() < BEAT_TOL, "got {ff:?}");

    // `.slow(2)` matches `[...]/8` WITHOUT retriggering/cloning notes!
    let slow_graph = compile_clean(
        r#"bpm: 120
lead = Saw()
#s 2beats {
    lead ([C3 _ Eb3 G3].slow(2))
}
"#,
    );
    let div8_graph = compile_clean(
        r#"bpm: 120
lead = Saw()
#s 2beats {
    lead ([C3 _ Eb3 G3]/8)
}
"#,
    );
    let sn_notes = target_notes(&slow_graph, "lead");
    let d8_notes = target_notes(&div8_graph, "lead");
    assert_eq!(
        sn_notes.len(),
        3,
        ".slow(2) must NOT clone/retrigger notes; expected 3 notes, got {sn_notes:?}"
    );
    assert_eq!(sn_notes.len(), d8_notes.len());
    for (a, b) in sn_notes.iter().zip(d8_notes.iter()) {
        assert!((a.0 - b.0).abs() < BEAT_TOL, "slow(2) time {a:?} vs {b:?}");
        assert!((a.1 - b.1).abs() < PITCH_TOL, "slow(2) midi {a:?} vs {b:?}");
        assert!((a.2 - b.2).abs() < BEAT_TOL, "slow(2) dur {a:?} vs {b:?}");
    }
}

#[test]
fn test_every_operates_on_cycles_with_pattern_and_lambda() {
    // Exact SPEC.md:255-259 snippet
    let spec_src = "\
bpm: 120
riff = [C3 _ Eb3 G3]
lead = Saw()
lead (riff + 1octave).reverse().every(4, riff.fast(2))
";
    let g = compile_clean(spec_src);
    let notes = target_notes(&g, "lead");
    // Pass 1..3: [G4(67)@+0.0, Eb4(63)@+0.25, _, C4(60)@+0.75] (1.0 beat each)
    // Pass 4:    [C3(48)@3.0, _, Eb3(51)@3.25, G3(55)@3.375] (0.5 beat, total cycle = 3.5 beats)
    let first_cycle: Vec<(f64, f64)> = notes
        .iter()
        .filter(|n| n.0 < 3.49)
        .map(|n| ((n.0 * 1000.0).round() / 1000.0, n.1))
        .collect();
    let expected = vec![
        (0.0, 67.0),
        (0.25, 63.0),
        (0.75, 60.0),
        (1.0, 67.0),
        (1.25, 63.0),
        (1.75, 60.0),
        (2.0, 67.0),
        (2.25, 63.0),
        (2.75, 60.0),
        (3.0, 48.0),
        (3.25, 51.0),
        (3.375, 55.0),
    ];
    assert_eq!(
        first_cycle, expected,
        "SPEC §6 .every(4, riff.fast(2)) mismatch"
    );

    // Lambda form: `riff.every(3, p => p.reverse())`
    let lam_src = "\
bpm: 120
riff = [C3 E3 G3 B3]
lead = Saw()
#s 3beats {
    lead (riff.every(3, p => p.reverse()))
}
";
    let lg = compile_clean(lam_src);
    let lm: Vec<f64> = target_notes(&lg, "lead").into_iter().map(|n| n.1).collect();
    assert_eq!(
        lm,
        vec![
            48.0, 52.0, 55.0, 59.0, // pass 1
            48.0, 52.0, 55.0, 59.0, // pass 2
            59.0, 55.0, 52.0, 48.0, // pass 3 (reversed)
        ]
    );

    // Track division `.every(1/16)` still works for existing tracks/skills
    let hat_g = compile_no_errors(
        r#"bpm: 120
hat = Drum(#hat_closed)
#s 1bar {
    hat.every(1/16)
}
"#,
    );
    assert_eq!(target_notes(&hat_g, "hat").len(), 16);
}

#[test]
fn test_voice_lead_preserves_durations_velocities_rests_and_ties() {
    // Exact GRAMMAR.md:321 pattern
    let src = "\
bpm: 126
root: C3
scale: #minor
pad = PolySynth(waveform: #pad, cutoff: 2.2khz)
pad [Cm9^1:1bar  Fm9:1bar  Abmaj7/C:1bar  G7:1bar].voice_lead()
";
    let g = compile_clean(src);
    let notes = target_notes(&g, "pad");
    let mut onset_times: Vec<f64> = notes
        .iter()
        .map(|n| (n.0 * 100.0).round() / 100.0)
        .collect();
    onset_times.dedup();
    assert_eq!(
        onset_times,
        vec![0.0, 4.0, 8.0, 12.0],
        ".voice_lead() must preserve 1bar step durations across 4 bars, got {onset_times:?}"
    );
    for &(t, _, dur, _) in &notes {
        assert!(
            dur >= 3.0,
            "chord note at beat {t} lost its 1bar duration: got {dur}"
        );
    }

    // Rests, ties, and `@v` velocity locks preserved across `.voice_lead()`
    let vl_src = "\
bpm: 120
root: C3
scale: #major
pad = Saw(voices: 6)
#s 4bars {
    pad ([Cmaj7@0.5:1bar  ~:1bar  _:1bar  G7@0.75:1bar].voice_lead())
}
";
    let vg = compile_clean(vl_src);
    let vn = target_notes(&vg, "pad");
    let mut v_times: Vec<f64> = vn.iter().map(|n| (n.0 * 100.0).round() / 100.0).collect();
    v_times.dedup();
    assert_eq!(
        v_times,
        vec![0.0, 12.0],
        "rest and tie bars must not trigger chords: {v_times:?}"
    );
    for &(t, _, dur, vel) in &vn {
        if t < 1.0 {
            assert!(
                dur > 7.0,
                "tied first chord should sustain ~2 bars, got {dur}"
            );
            assert!((vel - 0.5).abs() < VEL_TOL, "expected vel 0.5, got {vel}");
        } else {
            assert!((vel - 0.75).abs() < VEL_TOL, "expected vel 0.75, got {vel}");
        }
    }
}

#[test]
fn test_quantize_scale_tag_explicit_invalid_and_param_locks() {
    // `#scale` resolves to active `(self.root, self.scale)` (C minor: C D Eb F G Ab Bb)
    let src = "\
bpm: 120
root: C3
scale: #minor
lead = Saw()
#s 2beats {
    lead ([C3 _ E3@0.45:2 ~ <E3 B3>@0.7 _ _].quantize(#scale))
}
";
    let g = compile_clean(src);
    let notes = target_notes(&g, "lead");
    // C3(48)@0.0, E3->Eb3(51)@0.5 vel 0.45 dur ~0.75 (2 steps + tie), <Eb3(51), Bb3(58)>@1.25 vel 0.7
    assert_eq!(notes.len(), 4, "got {notes:?}");
    assert!((notes[0].1 - 48.0).abs() < PITCH_TOL);
    assert!((notes[1].0 - 0.5).abs() < BEAT_TOL);
    assert!(
        (notes[1].1 - 51.0).abs() < PITCH_TOL,
        "E3 in C minor -> Eb3(51), got {}",
        notes[1].1
    );
    assert!(
        (notes[1].3 - 0.45).abs() < VEL_TOL,
        "vel lock lost: {}",
        notes[1].3
    );
    assert!(
        notes[1].2 > 0.6,
        "2-step + tie duration lost: {}",
        notes[1].2
    );
    assert!((notes[2].0 - 1.25).abs() < BEAT_TOL);
    assert!((notes[2].1 - 51.0).abs() < PITCH_TOL);
    assert!((notes[3].1 - 58.0).abs() < PITCH_TOL);
    assert!((notes[2].3 - 0.7).abs() < VEL_TOL);

    // Explicit `#dorian` keeps A3 (57) in C dorian (whereas C minor maps Ab3=56)
    let dor = compile_clean(
        r#"bpm: 120
root: C3
scale: #minor
lead = Saw()
#s 1beat {
    lead ([Ab3 _ _ _].quantize(#dorian))
}
"#,
    );
    let dn = target_notes(&dor, "lead");
    assert_eq!(dn.len(), 1);
    // C dorian has G3(55) and A3(57); Ab3(56) snaps to G3(55) or A3(57), not 56
    assert!(dn[0].1 == 55.0 || dn[0].1 == 57.0, "got {}", dn[0].1);

    // Unknown scale tag emits diagnostic
    let bad = compile_any(
        r#"bpm: 120
lead = Saw()
#s 1beat {
    lead ([C3 E3 _ _].quantize(#not_a_real_scale))
}
"#,
    );
    assert!(
        bad.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
        "expected error diagnostic on unknown scale tag, got {:?}",
        bad.diagnostics
    );
}

#[test]
fn test_invert_preserves_rests_ties_and_param_locks() {
    let src = "\
bpm: 120
lead = Saw()
#s 2beats {
    lead ([_ C4 _ E4@0.5:2 ~ G4 _].invert())
}
";
    let g = compile_clean(src);
    let notes = target_notes(&g, "lead");
    // Pivot is first actual note C4 (60): C4->60, E4(64)->56(Ab3), G4(67)->53(F3).
    assert_eq!(
        notes.len(),
        3,
        "rests and ties must remain silent in .invert(), got {notes:?}"
    );
    assert!((notes[0].0 - 0.25).abs() < BEAT_TOL);
    assert!((notes[0].1 - 60.0).abs() < PITCH_TOL);
    assert!((notes[1].0 - 0.75).abs() < BEAT_TOL);
    assert!((notes[1].1 - 56.0).abs() < PITCH_TOL);
    assert!((notes[1].3 - 0.5).abs() < VEL_TOL);
    assert!(
        notes[1].2 > 0.6,
        "E4:2 + ~ duration must survive .invert(), got {}",
        notes[1].2
    );
    assert!((notes[2].0 - 1.5).abs() < BEAT_TOL);
    assert!((notes[2].1 - 53.0).abs() < PITCH_TOL);
}

#[test]
fn test_drunk_and_mutate_named_args_seed_diatonic_and_rest_preservation() {
    let c_minor_pcs = [0, 2, 3, 5, 7, 8, 10];
    let make_script = |seed: u32, transform: &str| {
        format!(
            r#"bpm: 120
root: C3
scale: #minor
seed: {seed}
lead = Saw()
#s 1bar {{
    lead ([C3 _ Eb3@0.55:2 ~ G3 _ Bb3 C4  Eb4 _ G3@0.4 _ C3 _ Eb3 _].{transform})
}}
"#
        )
    };

    // Deterministic under seed, diatonic, preserves rests/ties/locks
    let d1 = compile_clean(&make_script(42, "drunk(step: 2)"));
    let d2 = compile_clean(&make_script(42, "drunk(step: 2)"));
    let d3 = compile_clean(&make_script(9999, "drunk(step: 2)"));
    let dn1 = target_notes(&d1, "lead");
    let dn2 = target_notes(&d2, "lead");
    let dn3 = target_notes(&d3, "lead");
    assert_eq!(
        dn1, dn2,
        ".drunk(step: 2) must reproduce identically under same seed"
    );
    assert_eq!(
        dn1.len(),
        9,
        "rests and ties must never become notes in .drunk()"
    );
    assert_ne!(
        dn1, dn3,
        "distinct seeds should yield distinct .drunk() walks"
    );
    assert!(
        (dn1[1].3 - 0.55).abs() < VEL_TOL,
        "vel lock preserved in .drunk()"
    );
    assert!(dn1[1].2 > 0.6, ":2 + tie preserved in .drunk()");
    for &(_, midi, _, _) in &dn1 {
        let pc = (midi.round() as i32).rem_euclid(12);
        assert!(
            c_minor_pcs.contains(&pc),
            ".drunk() produced out-of-scale pitch {midi} (pc={pc})"
        );
    }

    let m1 = compile_clean(&make_script(77, "mutate(prob: 0.65)"));
    let m2 = compile_clean(&make_script(77, "mutate(prob: 0.65)"));
    let m3 = compile_clean(&make_script(12345, "mutate(prob: 0.65)"));
    let mn1 = target_notes(&m1, "lead");
    let mn2 = target_notes(&m2, "lead");
    let mn3 = target_notes(&m3, "lead");
    assert_eq!(
        mn1, mn2,
        ".mutate(prob:) must reproduce identically under same seed"
    );
    assert_eq!(
        mn1.len(),
        9,
        "rests and ties must never become notes in .mutate()"
    );
    assert_ne!(
        mn1, mn3,
        "distinct seeds should yield distinct .mutate() patterns"
    );
    assert!(
        (mn1[1].3 - 0.55).abs() < VEL_TOL,
        "vel lock preserved in .mutate()"
    );
    for &(_, midi, _, _) in &mn1 {
        let pc = (midi.round() as i32).rem_euclid(12);
        assert!(
            c_minor_pcs.contains(&pc),
            ".mutate() produced out-of-scale pitch {midi} (pc={pc})"
        );
    }

    // Zero step / zero prob must produce zero pitch mutations
    let base = compile_clean(&make_script(42, "vel(1)"));
    let d_zero = compile_clean(&make_script(42, "drunk(step: 0)"));
    let m_zero = compile_clean(&make_script(42, "mutate(prob: 0)"));
    let base_pitches: Vec<f64> = target_notes(&base, "lead").iter().map(|n| n.1).collect();
    let dz_pitches: Vec<f64> = target_notes(&d_zero, "lead").iter().map(|n| n.1).collect();
    let mz_pitches: Vec<f64> = target_notes(&m_zero, "lead").iter().map(|n| n.1).collect();
    assert_eq!(
        dz_pitches, base_pitches,
        "drunk(step: 0) must not mutate pitches"
    );
    assert_eq!(
        mz_pitches, base_pitches,
        "mutate(prob: 0) must not mutate pitches"
    );
}

#[test]
fn test_filter_preserves_grid_and_map_velocity_uses_real_step_velocity() {
    // `.filter(n => n >= C3)` replaces dropped notes with equal-duration rests!
    let f_src = "\
bpm: 120
lead = Saw()
#s 2beats {
    lead ([G2 C3 A2:2 E3 _ G3 B2].filter(n => n >= C3))
}
";
    let fg = compile_clean(f_src);
    let fn_notes = target_notes(&fg, "lead");
    // Step grid: G2@0.0(drop->rest 0.25), C3@0.25, A2:2@0.5(drop->rest 0.5), E3@1.0, _@1.25, G3@1.5, B2@1.75(drop)
    let f_pairs: Vec<(f64, f64)> = fn_notes.iter().map(|n| (n.0, n.1)).collect();
    assert_eq!(
        f_pairs,
        vec![(0.25, 48.0), (1.0, 52.0), (1.5, 55.0)],
        ".filter() must keep exact grid timing by replacing filtered notes with equal-duration rests"
    );

    // `.map_velocity` passes real glyph & @v velocities on BOTH literals and bound pattern vars
    let mv_src = "\
bpm: 120
scale_fn = 0.5
pat = [X _ x o  x@0.6 _ _ _]
hats = Drum(#hat_closed)
lead = Saw()
#s 2beats {
    hats (pat.map_velocity((i, v) => v * scale_fn))
    lead ([C3@0.4 _ E3@0.9 ~  G3@0.8 _ _ _].map_velocity((i, v) => v * 1.5))
}
";
    let mvg = compile_clean(mv_src);
    let hn = target_notes(&mvg, "hats");
    assert_eq!(
        hn.len(),
        4,
        "rests must never become hits in map_velocity: {hn:?}"
    );
    let h_vels: Vec<f64> = hn.iter().map(|n| n.3).collect();
    // X=1.0->0.5, x=0.8->0.4, o=0.35->0.175, x@0.6->0.3
    for (got, want) in h_vels.iter().zip([0.5, 0.4, 0.175, 0.3]) {
        assert!(
            (got - want).abs() < VEL_TOL,
            "hats map_velocity got {h_vels:?}"
        );
    }
    let ln = target_notes(&mvg, "lead");
    assert_eq!(
        ln.len(),
        3,
        "rests/ties untouched on literal map_velocity: {ln:?}"
    );
    // C3@0.4*1.5=0.6, E3@0.9*1.5->clamped 1.0, G3@0.8*1.5->clamped 1.0
    assert!((ln[0].3 - 0.6).abs() < VEL_TOL, "got {ln:?}");
    assert!((ln[1].3 - 1.0).abs() < VEL_TOL, "got {ln:?}");
    assert!((ln[2].3 - 1.0).abs() < VEL_TOL, "got {ln:?}");
}

#[test]
fn test_vel_scale_and_ramp_and_overshoot_and_roll_subdivision() {
    // `.vel(scale)` multiplicatively scales `@v` notes, glyphs, clusters, and chords
    let scale_src = "\
bpm: 120
hats = Drum(#hat_closed)
lead = Saw(voices: 6)
#s 1beat {
    hats [x@0.8 o _ X].vel(0.5)
    lead [C3@0.8 <E3@0.6 G3@1> _ Cmaj7].vel(0.5)
}
";
    let sg = compile_clean(scale_src);
    let hn = target_notes(&sg, "hats");
    assert_eq!(hn.len(), 3, "got {hn:?}");
    assert!(
        (hn[0].3 - 0.4).abs() < VEL_TOL,
        "[x@0.8].vel(0.5) must be 0.4, got {}",
        hn[0].3
    );
    assert!(
        (hn[1].3 - 0.175).abs() < VEL_TOL,
        "[o].vel(0.5) must be 0.175, got {}",
        hn[1].3
    );
    assert!(
        (hn[2].3 - 0.5).abs() < VEL_TOL,
        "[X].vel(0.5) must be 0.5, got {}",
        hn[2].3
    );

    let ln = target_notes(&sg, "lead");
    // beat 0.0: C3@0.4, beat 0.25: E3@0.3 + G3@0.5, beat 0.75: Cmaj7 (4 notes @ 0.5)
    let c3 = ln.iter().find(|n| n.0.abs() < BEAT_TOL).expect("C3");
    assert!(
        (c3.3 - 0.4).abs() < VEL_TOL,
        "C3@0.8.vel(0.5) must be 0.4, got {}",
        c3.3
    );
    let cluster: Vec<_> = ln
        .iter()
        .filter(|n| (n.0 - 0.25).abs() < BEAT_TOL)
        .collect();
    assert_eq!(cluster.len(), 2);
    assert!(
        (cluster[0].3 - 0.3).abs() < VEL_TOL,
        "E3@0.6.vel(0.5) must be 0.3, got {}",
        cluster[0].3
    );
    assert!(
        (cluster[1].3 - 0.5).abs() < VEL_TOL,
        "G3@1.vel(0.5) must be 0.5, got {}",
        cluster[1].3
    );
    let chord: Vec<_> = ln
        .iter()
        .filter(|n| (n.0 - 0.75).abs() < BEAT_TOL)
        .collect();
    assert!(chord.len() >= 3);
    for ch_n in chord {
        assert!(
            (ch_n.3 - 0.5).abs() < 0.06,
            "chord .vel(0.5) expected ~0.5, got {}",
            ch_n.3
        );
    }

    // `.vel(from -> to)` on plain pattern, `@v` pattern, and `snare.roll(16, dur: 2bars).vel(0.3 -> 1)`
    let ramp_src = "\
bpm: 120
lead  = Saw()
pluck = Saw()
snare = Drum(#snare)
hat8  = Drum(#hat_closed)
hat32 = Drum(#hat_closed)
#s 2bars {
    lead  ([A3 C4 E4 G4].vel(0.3 -> 0.9))
    pluck ([C4@0.5 E4@0.5 G4@0.5 B4@0.5].vel(0.4 -> 1))
    snare.roll(16, dur: 2bars).vel(0.3 -> 1)
    hat8.roll(8, dur: 1bar)
    hat32.roll(32, dur: 1bar)
}
";
    let rg = compile_clean(ramp_src);
    let rl = &target_notes(&rg, "lead")[..4];
    for (got, want) in rl.iter().zip([0.3, 0.5, 0.7, 0.9]) {
        assert!((got.3 - want).abs() < VEL_TOL, "plain vel ramp got {rl:?}");
    }
    let rp = &target_notes(&rg, "pluck")[..4];
    // 0.5 * [0.4, 0.6, 0.8, 1.0] = [0.2, 0.3, 0.4, 0.5]
    for (got, want) in rp.iter().zip([0.2, 0.3, 0.4, 0.5]) {
        assert!((got.3 - want).abs() < VEL_TOL, "@v vel ramp got {rp:?}");
    }
    let rs = target_notes(&rg, "snare");
    let ref_roll = compile_clean(
        r#"bpm: 120
snare = Drum(#snare)
#s 2bars {
    snare.roll(1/16, dur: 2bars)
}
"#,
    );
    assert_eq!(
        rs.len(),
        32,
        "snare.roll(16, dur: 2bars) must emit 32 16th-note hits over 2 bars, got {}",
        rs.len()
    );
    assert_eq!(rs.len(), target_notes(&ref_roll, "snare").len());
    assert!(
        (rs[0].3 - 0.3).abs() < VEL_TOL,
        "roll start vel {}",
        rs[0].3
    );
    assert!(
        (rs[31].3 - 1.0).abs() < VEL_TOL,
        "roll end vel {}",
        rs[31].3
    );
    assert!(rs[15].3 > rs[0].3 && rs[15].3 < rs[31].3);
    assert_eq!(target_notes(&rg, "hat8").len(), 8);
    assert_eq!(target_notes(&rg, "hat32").len(), 32);

    // Overshoot diagnostic catches `@v * scale > 1.0` and names `.vel` (not removed `vol:`)
    let over = compile_any(
        r#"bpm: 120
lead = Saw()
#s 1beat {
    lead ([C4@0.9 E4@0.4 _ _].vel(1.5))
}
"#,
    );
    let warn = over
        .diagnostics
        .iter()
        .find(|d| d.message.contains("exceed 1.0"))
        .unwrap_or_else(|| {
            panic!(
                "expected velocity overshoot warning, got {:?}",
                over.diagnostics
            )
        });
    assert!(
        warn.message.contains("1 of 2")
            && warn.message.contains(".vel")
            && !warn.message.contains("`vol:`"),
        "unexpected overshoot warning text: {}",
        warn.message
    );
}
