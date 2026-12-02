//! Wave R4A Gate-R regression tests:
//! - Item 1: Flat scale degrees `b3`/`b7` vs case-insensitive `parse_note`
//! - Item 6: Lexer `#IVmaj7#11`/`#IV7#9` and bare top-level `#I`/`#IV` section tags
//! - Item 7: Bounded `^N` inversion, slash chords with step locks (`Bbadd9/D:1bar`, `C/E@0.8`),
//!   octave-qualified slash chords (`C4/E`), and `I9sus4`/`C9sus4` `.follow` degree `3`

use tonalang::{
    lexer::Lexer,
    theory::{
        HarmonyChordSpan, is_chord_symbol, resolve_chord_degree, resolve_chord_notes,
        resolve_harmony_symbol,
    },
    types::{
        TokenType,
        constants::{EVENT_NOTE_ON, PARAM_NOTE},
    },
};

use super::{BEAT_TOL, VEL_TOL, collect_pitched_events, compile_ok};

#[test]
fn gate_r_wave_r4_item1_flat_scale_degrees_vs_note_b() {
    // `b3` and `b7` in F# minor must resolve as flat scale degrees (A1=33, E2=40), NOT B3=59 / B7=107.
    let g = compile_ok(
        r#"bpm: 120
root: F#1
scale: #minor
bass = Saw()
#a 2bars { bass [1 _ 1 b3  4 _ 5 b7] }
"#,
    );
    let notes: Vec<u8> = g
        .events
        .iter()
        .filter(|e| e.target_id == "bass" && e.event_type == EVENT_NOTE_ON)
        .filter_map(|e| e.params.get(PARAM_NOTE).and_then(serde_json::Value::as_f64))
        .map(|n| n.round() as u8)
        .collect();
    assert!(
        !notes.contains(&59) && !notes.contains(&107),
        "b3/b7 were hijacked as B3(59)/B7(107): {notes:?}"
    );
    assert!(
        notes.contains(&30) && notes.contains(&33) && notes.contains(&35),
        "expected F#1(30), b3=A1(33), 4=B1(35), got {notes:?}"
    );

    // Mixed uppercase note `B3` with degrees `[B3 2 b3 4]` keeps uppercase `B3` as MIDI 59 while `b3` is a degree.
    let g_mix = compile_ok(
        r#"bpm: 120
root: C3
scale: #major
lead = Saw()
#a 1bar { lead [B3 2 b3 4] }
"#,
    );
    let mix_notes: Vec<u8> = g_mix
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .filter_map(|e| e.params.get(PARAM_NOTE).and_then(serde_json::Value::as_f64))
        .map(|n| n.round() as u8)
        .collect();
    assert_eq!(
        &mix_notes[..4],
        &[59, 50, 51, 53],
        "expected [B3(59), 2(D3=50), b3(Eb3=51), 4(F3=53)], got {mix_notes:?}"
    );
}

#[test]
fn gate_r_wave_r4_item6_lexer_sharp_roman_extensions_and_section_headers() {
    // Inside `[...]`, `#IVmaj7#11` and `#IV7#9` lex as single RomanNum tokens (not split at second `#`).
    let bracket_toks = Lexer::new("[#IVmaj7#11 #IV7#9 #I #IV]")
        .tokenize()
        .expect("tokenize sharp roman extensions");
    let non_bracket: Vec<(&str, TokenType)> = bracket_toks
        .iter()
        .filter(|t| {
            !matches!(
                t.token_type,
                TokenType::LBracket | TokenType::RBracket | TokenType::Eof
            )
        })
        .map(|t| (t.value.as_str(), t.token_type.clone()))
        .collect();
    assert_eq!(
        non_bracket,
        vec![
            ("#IVmaj7#11", TokenType::RomanNum),
            ("#IV7#9", TokenType::RomanNum),
            ("#I", TokenType::RomanNum),
            ("#IV", TokenType::RomanNum),
        ],
        "unexpected tokens: {non_bracket:?}"
    );

    // Bare top-level `#I`, `#II`, `#IV`, `#V`, `#VI`, `#VII` must lex as SymbolTag (section headers),
    // while explicit chord suffixes (`#iv°`, `#IVmaj7`, `#IV7`) still lex as RomanNum.
    let top_toks = Lexer::new("#I #II #IV #V #VI #VII #iv° #IVmaj7 #IV7")
        .tokenize()
        .expect("tokenize top-level tags");
    let kind_of = |sym: &str| {
        top_toks
            .iter()
            .find(|t| t.value.as_str() == sym)
            .map(|t| t.token_type.clone())
    };
    for sec in ["#I", "#II", "#IV", "#V", "#VI", "#VII"] {
        assert_eq!(
            kind_of(sec),
            Some(TokenType::SymbolTag),
            "top-level {sec} must remain SymbolTag"
        );
    }
    for chord in ["#iv°", "#IVmaj7", "#IV7"] {
        assert_eq!(
            kind_of(chord),
            Some(TokenType::RomanNum),
            "explicit chord suffix {chord} must lex as RomanNum"
        );
    }

    // End-to-end compilation of sections named `#I` and `#IV`.
    let g = compile_ok(
        r#"bpm: 120
lead = Saw()
#I 1bar { lead [C4:1bar] }
#IV 1bar { lead [F4:1bar] }
song {
    #I
    #IV
}
"#,
    );
    let evs = collect_pitched_events(&g, "lead");
    assert_eq!(evs.len(), 2, "expected 2 notes across #I and #IV: {evs:?}");
}

#[test]
fn gate_r_wave_r4_item7_slash_locks_octave_slash_and_9sus4_follow() {
    // 7b: Letter-root slash chords with step modifiers (`Bbadd9/D:1bar`, `Bb/D:1bar`, `C/E:1bar`, `C/E@0.8`).
    let g_dur = compile_ok(
        r#"bpm: 120
root: C4
pad = PolySynth()
#a 1bar { pad [Bbadd9/D:1bar] }
"#,
    );
    let dur_evs = collect_pitched_events(&g_dur, "pad");
    assert_eq!(
        dur_evs.len(),
        1,
        "Bbadd9/D:1bar must emit 1 chord event: {dur_evs:?}"
    );
    assert_eq!(
        dur_evs[0].1,
        vec![62, 70, 74, 77, 84],
        "Bbadd9/D chord tones mismatch: {:?}",
        dur_evs[0].1
    );
    assert!(
        (dur_evs[0].2 - 3.4).abs() < 0.05,
        "Bbadd9/D:1bar gated duration (4.0 * 0.85 = 3.4): {:?}",
        dur_evs[0]
    );

    let g_ce_dur = compile_ok(
        r#"bpm: 120
root: C4
pad = PolySynth()
#a 1bar { pad [C/E:1bar] }
"#,
    );
    let ce_dur_evs = collect_pitched_events(&g_ce_dur, "pad");
    assert_eq!(
        ce_dur_evs.len(),
        1,
        "C/E:1bar must emit 1 chord event instead of dividing C/E: {ce_dur_evs:?}"
    );
    assert!(
        ce_dur_evs[0].1.len() >= 3 && (ce_dur_evs[0].2 - 3.4).abs() < 0.05,
        "C/E:1bar must keep chord tones and 1-bar gated duration: {:?}",
        ce_dur_evs[0]
    );

    let g_bb_dur = compile_ok(
        r#"bpm: 120
root: C4
pad = PolySynth()
#a 1bar { pad [Bb/D:1bar] }
"#,
    );
    let bb_dur_evs = collect_pitched_events(&g_bb_dur, "pad");
    assert_eq!(
        bb_dur_evs.len(),
        1,
        "Bb/D:1bar must emit 1 chord event instead of dividing Bb/D: {bb_dur_evs:?}"
    );
    assert!(
        bb_dur_evs[0].1.len() >= 3 && (bb_dur_evs[0].2 - 3.4).abs() < 0.05,
        "Bb/D:1bar must keep chord tones and 1-bar gated duration: {:?}",
        bb_dur_evs[0]
    );

    let g_vel = compile_ok(
        r#"bpm: 120
root: C4
pad = PolySynth()
#a 1bar { pad [C/E@0.8] }
"#,
    );
    let vel_evs = collect_pitched_events(&g_vel, "pad");
    assert_eq!(
        vel_evs.len(),
        1,
        "C/E@0.8 must emit 1 chord event: {vel_evs:?}"
    );
    assert_eq!(
        vel_evs[0].1,
        vec![52, 60, 64, 67],
        "C/E@0.8 chord tones mismatch: {:?}",
        vel_evs[0].1
    );
    assert!(
        (vel_evs[0].3 - (0.85 * 0.8)).abs() < VEL_TOL,
        "C/E@0.8 must scale velocity by @0.8 (0.85 * 0.8 = 0.68): {vel_evs:?}"
    );

    let g_pair = compile_ok(
        r#"bpm: 120
root: C4
pad = PolySynth()
#a 2bars { pad [Bbadd9/D:1bar C/E:1bar] }
"#,
    );
    let pair_evs = collect_pitched_events(&g_pair, "pad");
    assert_eq!(
        pair_evs.len(),
        2,
        "2-bar [Bbadd9/D:1bar C/E:1bar] progression must schedule 2 chords cleanly: {pair_evs:?}"
    );
    assert!(
        (pair_evs[1].0 - 4.0).abs() < BEAT_TOL,
        "C/E:1bar must start at beat 4.0: {pair_evs:?}"
    );

    // 7c: Octave-qualified slash chords (`C4/E`) consistent across `is_chord_symbol`, `resolve_chord_notes`, and `resolve_harmony_symbol`.
    assert!(is_chord_symbol("C4/E"));
    let expected_c4_e: Vec<u8> = resolve_chord_notes("C4/E", "C4", "major")
        .into_iter()
        .map(|n| n.round() as u8)
        .collect();
    let resolved_c4_e = resolve_harmony_symbol("C4/E", "C4", "major");
    assert_eq!(
        resolved_c4_e,
        Some((0, expected_c4_e)),
        "resolve_harmony_symbol(\"C4/E\") must match resolve_chord_notes(\"C4/E\")"
    );

    // 7d: `I9sus4` / `C9sus4` `.follow` degree `3` returns suspended 4th (5 semitones), while `Csus2` returns 2.
    let i9sus4 = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 0,
        midi_notes: vec![60, 65, 67, 70, 74],
        symbol: "I9sus4".to_string(),
    };
    let c9sus4 = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 0,
        midi_notes: vec![60, 65, 67, 70, 74],
        symbol: "C9sus4".to_string(),
    };
    let csus2 = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 0,
        midi_notes: vec![60, 62, 67],
        symbol: "Csus2".to_string(),
    };
    assert_eq!(resolve_chord_degree(&i9sus4, "3", None, 60), Some(65));
    assert_eq!(resolve_chord_degree(&c9sus4, "3", None, 60), Some(65));
    assert_eq!(resolve_chord_degree(&csus2, "3", None, 60), Some(62));

    // 7a: Bounded `^N` inversion runs in O(1) for huge inversion counts in both `tonband` and `tonalang`.
    let start = std::time::Instant::now();
    let huge_notes = resolve_chord_notes("C^9999999999", "C4", "major");
    let huge_harm = resolve_harmony_symbol("C^9999999999", "C4", "major");
    let huge_compile = compile_ok(
        r#"bpm: 120
pad = PolySynth()
#a 1bar { pad [C^9999999999] }
"#,
    );
    assert!(
        start.elapsed().as_millis() < 2_000,
        "huge chord inversion must run in O(1), took {:?}",
        start.elapsed()
    );
    assert_eq!(huge_notes.len(), 3);
    assert!(huge_harm.is_some());
    assert_ne!(huge_compile.events.len(), 0);
    assert!((BEAT_TOL - 1.0e-3).abs() < 1.0e-9);
}
