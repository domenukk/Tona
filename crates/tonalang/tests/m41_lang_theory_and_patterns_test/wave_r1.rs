//! Wave R1 Gate-R regression tests (Bugs #1–#10: Lexer, Harmony Theory, Durations, Gate, Prob,
//! Top-Level Chords/Euclidean, Reverb `decay: 1bar`, and Positional `adsr`).

use tonalang::{
    lexer::Lexer,
    theory::{
        HarmonyChordSpan, is_roman_numeral_symbol, resolve_chord_degree, resolve_chord_notes,
        resolve_harmony_symbol,
    },
    types::TokenType,
};

use super::{BEAT_TOL, VEL_TOL, collect_pitched_events, compile_ok};

#[test]
fn gate_r_wave_r1_bugs_1_to_4_lexer_and_harmony_theory() {
    // Bug 1: `#iv°`, `#IV:1bar`, `#iv`, `#ii°` lex as RomanNum while `#intro`/`#minor`/`#kick`/`#smooth` stay SymbolTag.
    let toks = Lexer::new("[#iv° #IV:1bar #iv #ii° #intro #minor #kick #smooth]")
        .tokenize()
        .expect("lex sharp romans");
    let tok_kind = |v: &str| {
        toks.iter()
            .find(|t| t.value.as_str() == v)
            .map(|t| t.token_type.clone())
    };
    for roman in ["#iv°", "#IV", "#iv", "#ii°"] {
        assert_eq!(tok_kind(roman), Some(TokenType::RomanNum), "{roman}");
    }
    for tag in ["#intro", "#minor", "#kick", "#smooth"] {
        assert_eq!(tok_kind(tag), Some(TokenType::SymbolTag), "{tag}");
    }
    let g_sharp = compile_ok(
        r#"bpm: 120
root: C4
pad = PolySynth()
#s 2bars { pad [#IV:1bar #iv°:1bar] }
"#,
    );
    let sharp_evs = collect_pitched_events(&g_sharp, "pad");
    assert_eq!(
        sharp_evs.len(),
        2,
        "expected #IV and #iv° events: {sharp_evs:?}"
    );
    assert_eq!(sharp_evs[0].1, vec![66, 70, 73]);
    assert_eq!(sharp_evs[1].1, vec![66, 69, 72]);

    // Bug 2: `imaj7`/`imaj9`/`imaj13` minor-major 7th/9th/13th in C minor.
    assert_eq!(
        resolve_chord_notes("imaj7", "C4", "minor"),
        vec![60.0, 63.0, 67.0, 71.0]
    );
    assert_eq!(
        resolve_chord_notes("imaj9", "C4", "minor"),
        vec![60.0, 63.0, 67.0, 71.0, 74.0]
    );
    assert_eq!(
        resolve_chord_notes("imaj13", "C4", "minor"),
        vec![60.0, 63.0, 67.0, 71.0, 74.0, 81.0]
    );
    assert_eq!(
        resolve_harmony_symbol("imaj7", "C4", "minor").map(|(_, n)| n),
        Some(vec![60, 63, 67, 71])
    );

    // Bug 3: `dom7..13` parity, unrecognized words rejected, `I2m7` rejected, `C7b9b13` & `CM7`.
    assert_eq!(
        resolve_harmony_symbol("idom7", "C4", "minor").map(|(_, n)| n),
        Some(vec![60, 63, 67, 70])
    );
    assert_eq!(
        resolve_harmony_symbol("Vdom9", "C4", "major").map(|(_, n)| n),
        Some(vec![67, 71, 74, 77, 81])
    );
    assert_eq!(resolve_harmony_symbol("Banana", "C4", "major"), None);
    assert!(!is_roman_numeral_symbol("I2m7"));
    assert_eq!(
        resolve_chord_notes("C7b9b13", "C4", "major"),
        vec![60.0, 64.0, 67.0, 70.0, 73.0, 80.0]
    );
    assert_eq!(
        resolve_chord_notes("CM7", "C4", "major"),
        vec![60.0, 64.0, 67.0, 71.0]
    );
    assert_eq!(
        resolve_harmony_symbol("CM7", "C4", "major").map(|(_, n)| n),
        Some(vec![60, 64, 67, 71])
    );

    // Bug 4: `.follow` case-folding on `Isus4`/`IVsus2` must not treat uppercase I/IV as minor.
    let isus4 = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 0,
        midi_notes: vec![60, 65, 67],
        symbol: "Isus4".to_string(),
    };
    assert_eq!(resolve_chord_degree(&isus4, "7", None, 60), Some(71));
    let ivsus2 = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 5,
        midi_notes: vec![65, 67, 72],
        symbol: "IVsus2".to_string(),
    };
    assert_eq!(resolve_chord_degree(&ivsus2, "7", None, 60), Some(76));
}

#[test]
fn gate_r_wave_r1_bugs_5_to_10_durations_gate_prob_chords_reverb_adsr() {
    // Bug 5: unitless `(dur: 2)` at 180 BPM stays 2.0 beats; `1:250ms` is 0.5 beats at 120 BPM; `|` bar-line passes.
    let g_dur = compile_ok(
        r#"bpm: 180
lead = Saw()
#s 1bar { lead [C4(dur: 2) E4(dur: 2)] }
"#,
    );
    let dur_evs = collect_pitched_events(&g_dur, "lead");
    assert_eq!(dur_evs.len(), 2);
    assert!(
        (dur_evs[0].2 - 2.0).abs() < BEAT_TOL,
        "dur: {}",
        dur_evs[0].2
    );
    assert!(
        (dur_evs[1].0 - 2.0).abs() < BEAT_TOL,
        "t1: {}",
        dur_evs[1].0
    );

    let g_deg_ms = compile_ok(
        r#"bpm: 120
root: C4
scale: #major
lead = Saw()
#s 1bar { lead [1:250ms 3:250ms] }
"#,
    );
    let deg_ms_evs = collect_pitched_events(&g_deg_ms, "lead");
    assert!(
        (deg_ms_evs[0].2 - 0.5).abs() < BEAT_TOL,
        "1:250ms dur={}",
        deg_ms_evs[0].2
    );
    assert!(
        (deg_ms_evs[1].0 - 0.5).abs() < BEAT_TOL,
        "3:250ms start={}",
        deg_ms_evs[1].0
    );

    let g_bar_ms = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 2bars { lead [C4:1000ms D4:1000ms | E4:2000ms] }
"#,
    );
    assert_eq!(collect_pitched_events(&g_bar_ms, "lead").len(), 3);

    // Bug 6: scalar `.gate(0.5)` on explicit `:1beat` and `:4` step spans preserves spacing and scales gate.
    let g_gate = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 1bar { lead ([C4:1beat E4:1beat G4:1beat B4:1beat].gate(0.5)) }
"#,
    );
    let gate_evs = collect_pitched_events(&g_gate, "lead");
    assert_eq!(gate_evs.len(), 4);
    assert!((gate_evs[0].2 - 0.5).abs() < VEL_TOL && (gate_evs[1].0 - 1.0).abs() < BEAT_TOL);
    let g_span = compile_ok(
        r#"bpm: 120
lead = Saw()
#s 1bar { lead ([C4:4 E4:4 G4:4 B4:4].gate(0.5)) }
"#,
    );
    let span_evs = collect_pitched_events(&g_span, "lead");
    assert_eq!(span_evs.len(), 4);
    assert!((span_evs[0].2 - 0.5).abs() < VEL_TOL && (span_evs[1].0 - 1.0).abs() < BEAT_TOL);

    // Bug 7: `(prob: 0.0)` and `(chance: 0.0)` silence chords and never leak `chance` into DSP params.
    let g_prob = compile_ok(
        r#"bpm: 120
pad = PolySynth()
#s 2bars { pad [Cmaj7(prob: 0.0):1bar Fmaj7(chance: 0.0):1bar] }
"#,
    );
    let prob_evs = collect_pitched_events(&g_prob, "pad");
    assert_eq!(
        prob_evs.len(),
        0,
        "prob:0.0 / chance:0.0 must silence chords, got {prob_evs:?}"
    );
    let g_ch = compile_ok(
        r#"bpm: 120
pad = PolySynth()
#s 1bar { pad [Cmaj7(chance: 1.0):1bar] }
"#,
    );
    let ch_evs: Vec<_> = g_ch
        .events
        .iter()
        .filter(|e| e.target_id == "pad")
        .collect();
    assert_eq!(ch_evs.len(), 1);
    assert!(
        !ch_evs[0].params.contains_key("chance"),
        "chance leaked into DSP params"
    );

    // Bug 8: top-level `pad [C6/9/G:1bar]` and `pad [i(3,8)]` must emit clean non-duplicated events.
    let g_top_c = compile_ok(
        r#"bpm: 120
pad = PolySynth()
pad [C6/9/G:1bar]
"#,
    );
    let top_c_times: Vec<f64> = collect_pitched_events(&g_top_c, "pad")
        .into_iter()
        .map(|e| e.0)
        .collect();
    assert_eq!(
        top_c_times.len(),
        4,
        "expected 4 clean 1bar chords, got {top_c_times:?}"
    );
    let g_top_e = compile_ok(
        r#"bpm: 120
root: C4
scale: #minor
pad = PolySynth()
pad [i(3,8)]
"#,
    );
    let mut top_e_times: Vec<i64> = collect_pitched_events(&g_top_e, "pad")
        .into_iter()
        .map(|e| (e.0 * 1000.0).round() as i64)
        .collect();
    let total_e = top_e_times.len();
    top_e_times.sort_unstable();
    top_e_times.dedup();
    assert_eq!(
        total_e,
        top_e_times.len(),
        "stacked duplicate timestamps in pad [i(3,8)]"
    );
    assert!(
        total_e <= 24,
        "expected clean non-stacked i(3,8) events, got {total_e}"
    );

    // Bug 9: `reverb(decay: 1bar)` and `Reverb(decay: 1bar)` reroute to `rt60` and pass range check.
    let g_rev1 = compile_ok(
        r#"bpm: 120
lead = Saw().reverb(decay: 1bar)
#s 1bar { lead [C4:1bar] }
"#,
    );
    let rev1 = g_rev1
        .nodes
        .values()
        .find(|n| n.module_type == "Reverb")
        .expect("Reverb node");
    let rt60_1 = rev1
        .params
        .get("rt60")
        .and_then(serde_json::Value::as_f64)
        .expect("rt60");
    assert!(
        (rt60_1 - 2.0).abs() < BEAT_TOL,
        "expected rt60=2.0s, got {rt60_1}"
    );
    let g_rev2 = compile_ok(
        r#"bpm: 120
rev = Reverb(decay: 1bar)
lead = Saw()
lead > rev
#s 1bar { lead [C4:1bar] }
"#,
    );
    let rt60_2 = g_rev2.nodes["rev"]
        .params
        .get("rt60")
        .and_then(serde_json::Value::as_f64)
        .expect("rt60");
    assert!(
        (rt60_2 - 2.0).abs() < BEAT_TOL,
        "expected Reverb rt60=2.0s, got {rt60_2}"
    );

    // Bug 10: positional `adsr(1beat, 2beats, 0.5, 1bar)` compiles cleanly with tempo-synced seconds
    // both as a value builtin (`eval_builtin_adsr_fn`) and as a module constructor (`e = adsr(...)`).
    let g_adsr = compile_ok(
        r#"bpm: 120
assert_eq(adsr(1beat, 2beats, 0.5, 1bar).attack, 0.5)
assert_eq(adsr(1beat, 2beats, 0.5, 1bar).decay, 1.0)
assert_eq(adsr(1beat, 2beats, 0.5, 1bar).sustain, 0.5)
assert_eq(adsr(1beat, 2beats, 0.5, 1bar).release, 2.0)
e = adsr(1beat, 2beats, 0.5, 1bar)
lead = Saw()
#s 1bar { lead [C4:1bar] }
"#,
    );
    let e_params = &g_adsr.nodes["e"].params;
    for (k, exp) in [
        ("attack", 0.5_f64),
        ("decay", 1.0),
        ("sustain", 0.5),
        ("release", 2.0),
    ] {
        let got = e_params
            .get(k)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_else(|| panic!("missing adsr param {k}: {e_params:?}"));
        assert!(
            (got - exp).abs() < BEAT_TOL,
            "adsr.{k}: expected {exp}, got {got}"
        );
    }
}
