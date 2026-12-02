use super::*;

// ----------------------------------------------------------------------------
// §0.6 Glyph drum-only enforcement — X/x/o are drum vocabulary, not melodic
// ----------------------------------------------------------------------------

#[test]
fn test_glyph_on_melodic_voice_warns() {
    // Accent/ghost glyphs on a melodic (non-drum) voice are a drum-only misuse and must emit a diagnostic.
    let msgs = diagnostic_messages(
        r#"bpm: 120
lead = PolySynth(waveform: #saw)
lead [X x o]
"#,
    );
    assert!(
        msgs.iter().any(|m| m.contains("drum-only")),
        "melodic glyph misuse should diagnose drum-only: {msgs:?}"
    );
}

#[test]
fn test_glyph_on_drum_voice_does_not_warn() {
    // The same glyphs on a drum voice are canonical: they schedule hits and produce no warning.
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 0.75beats { kick [X x o] }
"#,
    );
    assert_eq!(count_note_ons(&graph, "kick"), 3, "X x o => 3 drum hits");
}

// ----------------------------------------------------------------------------
// §0.2 D3 — the legacy quoted step-string form is deprecated
// ----------------------------------------------------------------------------

#[test]
fn test_quoted_step_string_is_deprecated_but_still_plays() {
    // SPEC §0.2 D3: the legacy `"x_x_x_x_"` quoted step-string emits a deprecation diagnostic
    // while evaluator lowering still schedules hits.
    let script = r#"bpm: 120
kick = Drum(#kick)
kick.play("x_x_x_x_")
"#;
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
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 2bars { lead [[C3 D3 E3 F3]:32] }
"#,
    );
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
    let g5 = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 4bars { kick [x(5, 16)] }
"#,
    );
    let g3 = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 4bars { kick [x(3, 16)] }
"#,
    );
    let h5 = count_note_ons(&g5, "kick");
    let h3 = count_note_ons(&g3, "kick");
    assert!(h5 > 0 && h3 > 0, "euclid should schedule hits: {h5} / {h3}");
    assert!(h5 > h3, "5 hits/cycle > 3 hits/cycle: {h5} vs {h3}");
}

#[test]
fn test_transform_quantize_snaps_to_scale() {
    // Db3(49) is out of C major; quantize snaps it to the nearest tone (tie -> lower = C3=48).
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead ([Db3].quantize(#major))
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
p = [C3].detune(50)
lead = Saw()
lead p
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
lead ([C3 E3].stack([G3, B3]))
"#,
    );
    let midis = note_midis(&graph, "lead");
    for m in [48.0, 55.0, 52.0, 59.0] {
        assert!(midis.contains(&m), "stack layers {m}: {midis:?}");
    }
}

#[test]
fn test_transform_swing_delays_offbeats() {
    // swing pushes off-beat (odd-index) notes later in time. Same note count, later total time.
    let base = compile_ok(
        r#"bpm: 120
lead = Saw()
lead ([C3 C3 C3 C3]/8)
"#,
    );
    let swung = compile_ok(
        r#"bpm: 120
lead = Saw()
lead (([C3 C3 C3 C3]/8).swing(1.0))
"#,
    );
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
    let tied = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 0.75beats { lead [C3 ~ ~] }
"#,
    );
    let plain = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 0.25beats { lead [C3] }
"#,
    );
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
    let tied = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 0.5beats { kick [x ~] }
"#,
    );
    let plain = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 0.25beats { kick [x] }
"#,
    );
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
        r#"bpm: 120
riff = [C3 E3 G3]
lead = Synth()
lead (riff + 1octave).reverse().every(4, [C4@1])
"#,
    );
    let glued = compile_ok(
        r#"bpm: 120
riff = [C3 E3 G3]
lead = Synth()
lead ((riff + 1octave).reverse().every(4, [C4@1]))
"#,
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
    let via_inline = compile_ok(
        r#"bpm: 120
lead = Synth()
lead [C3 +2 -1]
"#,
    );
    let via_bound = compile_ok(
        r#"bpm: 120
riff = [C3 +2 -1]
lead = Synth()
lead riff
"#,
    );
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
    let graph = compile_ok(
        r#"base = 60
bpm: base*2
lead = Synth()
lead [C3]
"#,
    );
    assert!(
        (graph.bpm - 120.0).abs() < 1e-9,
        "bpm: base*2 with base=60 must be 120.0, got {}",
        graph.bpm
    );
    let graph2 = compile_ok(
        r#"base = 50
bpm: base*3
lead = Synth()
lead [C3]
"#,
    );
    assert!(
        (graph2.bpm - 150.0).abs() < 1e-9,
        "bpm: base*3 with base=50 must be 150.0, got {}",
        graph2.bpm
    );
}

#[test]
fn test_global_tempo_expression_multiplies_note_letter_named_var() {
    let graph = compile_ok(
        r#"e = 60
bpm: e*2
lead = Synth()
lead [C3]
"#,
    );
    assert!(
        (graph.bpm - 120.0).abs() < 1e-9,
        "bpm: e*2 with e=60 must be 120.0 (not silent 0.0), got {}",
        graph.bpm
    );
    let graph_a = compile_ok(
        r#"a = 10
bpm: a*2
lead = Synth()
lead [C3]
"#,
    );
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
        let src = format!(
            r#"{name} = {val}
bpm: {name}*{factor}
lead = Synth()
lead [C3]
"#
        );
        let g = compile_ok(&src);
        assert!(
            (g.bpm - expected).abs() < 1e-9,
            "bpm: {name}*{factor} with {name}={val} must be {expected} (not silent 0.0), got {}",
            g.bpm
        );
    }
    let graph_g3 = compile_ok(
        r#"g3 = 30
bpm: g3*4
lead = Synth()
lead [C3]
"#,
    );
    assert!(
        (graph_g3.bpm - 120.0).abs() < 1e-9,
        "bpm: g3*4 with g3=30 must be 120.0 (not silent 0.0), got {}",
        graph_g3.bpm
    );
}

#[test]
fn test_multiply_voice_repeat_still_works_for_genuine_voice() {
    let graph = compile_ok(
        r#"bpm: 120
kick*4
"#,
    );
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
    let graph2 = compile_ok(
        r#"bpm: 120
kick*2
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
d = Drum()
#s 1beat { d [x x x x] }
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
snare = Drum()
#s 0.5beats { snare [x x] }
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 1bar { kick [x:4 x:4 [o o o]:4 x:4] }
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
kick = Drum(#kick)
#s 1bar { kick [[x x]:8 [x x]:8] }
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 2beats { lead [C3:4 [E3 G3]:4] }
"#,
    );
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
    let graph = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 2beats { lead [D3:4@0.9 F3:4@0.4] }
"#,
    );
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
        r#"bpm: 120
kick = Drum(#kick)
#s 1bar { kick (([x x x x x x x x]/8).swing(0.3)) }
"#,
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
        r#"bpm: 120
kick = Drum(#kick)
#s 1bar { kick (([x x x x x x x x]/8).swing(0)) }
"#,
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
        let script = format!(
            r#"bpm: 120
lead = PolySynth(waveform: #saw)
lead.{setter} [x x x x]
"#
        );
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
    let scalar = r#"bpm: 120
lead = Saw()
#s 1bar { lead ((C3 + 2).fast(2)) }
"#;
    let bracketed = r#"bpm: 120
lead = Saw()
#s 1bar { lead (([C3] + 2).fast(2)) }
"#;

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
    let g_c6 = compile_ok(
        r#"bpm: 120
syn = PolySynth(voices: 1)
#s 2bars { syn [C6@0.9:2bars] }
"#,
    );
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

    let g_c5 = compile_ok(
        r#"bpm: 120
lead = PolySynth()
#s 1bar { lead [C5 E5 G5 C6] }
"#,
    );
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

    let g_prog = compile_ok(
        r#"bpm: 120
pad = PolySynth()
#s 1bar { pad [Dm7 G7 Cmaj7] }
"#,
    );
    assert!(
        g_prog
            .events
            .iter()
            .any(|e| e.target_id == "pad" && e.event_type == "play_chord"),
        "[Dm7 G7 Cmaj7] with unambiguous chords must still schedule play_chord"
    );
}
