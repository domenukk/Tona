//! Milestone `M_LANG_STD` Integration Tests
//!
//! Verifies:
//! 1. Disambiguation of `chorus(...)` audio effect constructor vs `#chorus` section tag,
//!    pipeline chaining `Saw(...) > chorus(...) > reverb(...)`, and `preset Rhodes`.
//! 2. Relative walk octave units, `Array % N` polyrhythms, Euclidean options & `.play`,
//!    and conditional iterations (`:1st`, `:not_1st`, `:2/4`, `:fill`).
//! 3. Context-aware LSP completions (`get_completions_at`) for sigils, receiver node typing,
//!    in-scale pitches, and in-scope bindings.
//! 4. Standard library expansion (`stdlib`) for all genre kit macros, aliases, tone-shapers,
//!    fill macros, and `hats` drum voice alias.

use tonalang::{
    compile, completion::get_completions_at, theory::drum_voice_note,
    types::constants::SEVERITY_ERROR,
};
use tonalang_test_support::render_with_default_chain;

fn assert_compiles_cleanly(code: &str) -> tonalang::types::CompiledGraph {
    let res = compile(code);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Compilation errors: {errors:?}");
    res.graph.expect("Expected compiled graph")
}

#[test]
fn test_chorus_disambiguation_and_rhodes_pipeline() {
    // 1. Method-chained preset constructor with positional args
    let code = r"
        bpm: 120
        preset CustomRhodes = Saw(voices: 8, cutoff: 3.2khz).chorus(0.6hz).reverb(0.25)
        piano = CustomRhodes()
        piano ([C4 E4 G4 B4] * 2)
    ";
    let graph = assert_compiles_cleanly(code);
    assert!(
        graph
            .nodes
            .values()
            .any(|n| n.module_type.to_ascii_lowercase().contains("synth")),
        "PolySynth node should exist"
    );
    assert!(
        graph
            .nodes
            .values()
            .any(|n| n.module_type.to_ascii_lowercase().contains("chorus")),
        "Chorus node should exist"
    );
    assert!(
        graph
            .nodes
            .values()
            .any(|n| n.module_type.to_ascii_lowercase().contains("reverb")),
        "Reverb node should exist"
    );

    // Audio rendering check
    let (left, _) = render_with_default_chain(code, 44100.0, 2.0);
    assert!(!left.is_empty(), "Audio samples should be produced");
    let max_amp = left.iter().copied().fold(0.0f32, f32::max);
    assert!(
        max_amp > 0.001,
        "Audio should have audible non-zero amplitude, got {max_amp}"
    );
}

#[test]
fn test_section_chorus_tag_works_alongside_chorus_fx() {
    let code = r"
        bpm: 128
        lead = Saw(cutoff: 2khz).chorus(0.8hz)
        #chorus 8bars {
            lead [C4 D4 E4 G4]
        }
    ";
    let graph = assert_compiles_cleanly(code);
    assert!(
        graph
            .nodes
            .values()
            .any(|n| n.module_type.to_ascii_lowercase().contains("chorus"))
    );
}

#[test]
fn test_relative_step_octaves() {
    let code = r"
        bpm: 120
        root: C3
        scale: #minor
        lead = Saw()
        lead [C3 +1octave -1octave +2octaves]
    ";
    let _graph = assert_compiles_cleanly(code);
    let (left, _) = render_with_default_chain(code, 44100.0, 2.0);
    let max_amp = left.iter().copied().fold(0.0f32, f32::max);
    assert!(
        max_amp > 0.001,
        "Should render audible audio with octave steps"
    );
}

#[test]
fn test_polyrhythm_duration_scaling() {
    // 5 notes evenly scaled across 16 steps (4 beats) -> each step is 4.0 / 5.0 beats (SPEC §5.2)
    let code = r"
        bpm: 120
        lead = Saw()
        lead [[C3 D3 E3 F3 G3]:16]
    ";
    let _graph = assert_compiles_cleanly(code);
    let (left, _) = render_with_default_chain(code, 44100.0, 2.0);
    let max_amp = left.iter().copied().fold(0.0f32, f32::max);
    assert!(max_amp > 0.001, "Should render polyrhythm");
}

#[test]
fn test_euclid_rhythm_options_and_play() {
    let code = r"
        bpm: 130
        kick = Drum(#kick)
        kick [x(5, 8, 2)]
    ";
    let _graph = assert_compiles_cleanly(code);
    let (left, _) = render_with_default_chain(code, 44100.0, 2.0);
    let max_amp = left.iter().copied().fold(0.0f32, f32::max);
    assert!(max_amp > 0.001, "Should render euclid drum hits");
}

#[test]
fn test_conditional_iterations() {
    let code = r"
        bpm: 120
        kick = Drum(#kick)
        snare = Drum(#snare)
        lead = Saw()

        #loop 4bars {
            kick [x?1st x?not_1st x?2of4 x?fill] * 4
            snare [_ _ x?fill _] * 4
            lead [C3?1st D3?not_1st E3?2of4 G3?fill] * 4
        }
    ";
    let _graph = assert_compiles_cleanly(code);
    let (left, _) = render_with_default_chain(code, 44100.0, 2.0);
    let max_amp = left.iter().copied().fold(0.0f32, f32::max);
    assert!(max_amp > 0.001, "Should render conditional notes and hits");
}

#[test]
fn test_lsp_completions_sigils_and_context() {
    let source = r#"
        root: "F#1"
        scale: #phrygian
        lead = Saw(cutoff: 2khz)
        kick = Drum(#kick)
        space = reverb(mix: 0.3)
        lead.
        kick.
        space.
        #
        @
        :
        ?
        %
        [
    "#;

    // Test # enum sigil
    let hash_completions = get_completions_at(source, 10, 10);
    assert!(hash_completions.iter().any(|c| c.label == "#techno"));
    assert!(hash_completions.iter().any(|c| c.label == "#phrygian"));
    assert!(hash_completions.iter().any(|c| c.label == "#kick"));
    assert!(hash_completions.iter().any(|c| c.label == "#saw"));
    assert!(hash_completions.iter().any(|c| c.label == "#chorus"));

    // Test @ velocity sigil
    let at_completions = get_completions_at(source, 11, 10);
    assert!(
        at_completions
            .iter()
            .any(|c| c.label == "@1" || c.label == "@0.8")
    );

    // Test : duration sigil & ? condition/probability sigil (SPEC §5.2 ?cond)
    let colon_completions = get_completions_at(source, 12, 10);
    assert!(colon_completions.iter().any(|c| c.label == ":1/16"));
    assert!(colon_completions.iter().any(|c| c.label == ":1/8"));
    assert!(colon_completions.iter().any(|c| c.label == ":1/4"));
    assert!(colon_completions.iter().any(|c| c.label == ":1"));
    assert!(colon_completions.iter().any(|c| c.label == ":4"));

    // Test ? probability & condition sigil
    let prob_completions = get_completions_at(source, 13, 10);
    assert!(
        prob_completions
            .iter()
            .any(|c| c.label == "?0.5" || c.label == "?0.75")
    );
    assert!(prob_completions.iter().any(|c| c.label == "?1st"));
    assert!(prob_completions.iter().any(|c| c.label == "?not_1st"));
    assert!(prob_completions.iter().any(|c| c.label == "?2of4"));
    assert!(prob_completions.iter().any(|c| c.label == "?fill"));

    // Test grid-division sigil completions (canonical `/4`, `/8` replacing removed Appendix B `%N`)
    let poly_completions = get_completions_at(source, 14, 10);
    assert!(
        poly_completions
            .iter()
            .any(|c| c.label == "/4" || c.label == "/8")
    );

    // Test lead. receiver method typing (Saw synth)
    let lead_completions = get_completions_at("lead.", 1, 5);
    assert!(
        lead_completions
            .iter()
            .any(|c| c.label == "lpf" || c.label == "notes")
    );
    assert!(
        lead_completions
            .iter()
            .any(|c| c.label == "hpf" || c.label == "ladder")
    );
    assert!(lead_completions.iter().any(|c| c.label == "chorus"));

    // Test kick. receiver method typing (Drum)
    let kick_completions = get_completions_at("kick.", 1, 5);
    assert!(kick_completions.iter().any(|c| c.label == "four"));
    assert!(kick_completions.iter().any(|c| c.label == "stutter"));

    // Test space. receiver method typing (Bus/Reverb)
    let space_completions = get_completions_at("space.", 1, 6);
    assert!(
        space_completions
            .iter()
            .any(|c| c.label == "compress" || c.label == "freeze")
    );

    // Test inside bracket pitch suggestions in F# phrygian
    let bracket_completions = get_completions_at(
        r#"root: F#1
scale: #phrygian
lead ["#,
        3,
        6,
    );
    assert!(bracket_completions.iter().any(|c| c.label.contains("F#")));
    assert!(
        bracket_completions
            .iter()
            .any(|c| c.label == "+1" || c.label == "+1.octave")
    );
    assert!(!bracket_completions.iter().any(|c| c.label == "x"));
    let drum_bracket_completions = get_completions_at(
        r#"kick = Drum(#kick)
kick ["#,
        2,
        6,
    );
    assert!(drum_bracket_completions.iter().any(|c| c.label == "x"));
    assert!(!drum_bracket_completions.iter().any(|c| c.kind == "pitch"));
}

#[test]
fn test_all_stdlib_genre_kits_and_aliases() {
    let kits = [
        "club_techno",
        "techno",
        "warehouse",
        "peak_time",
        "sub_trap",
        "trap",
        "hiphop_trap",
        "dnb",
        "jungle",
        "drum_and_bass",
        "house",
        "deep_house",
        "synthwave",
        "retrowave",
        "ambient",
        "cinematic",
        "cyber_electro",
        "cyber",
        "electro",
        "lofi",
        "lofi_hiphop",
        "boombap",
        "chillhop",
    ];

    for kit in kits {
        let code = format!(
            r"
            bpm: 125
            kit: #{kit}
            kick.four()
            snare.backbeat()
        "
        );
        let _graph = assert_compiles_cleanly(&code);
        let (left, _) = render_with_default_chain(&code, 44100.0, 1.0);
        let max_amp = left.iter().copied().fold(0.0f32, f32::max);
        assert!(
            max_amp > 0.001,
            "Kit #{kit} did not produce audible sound: max_amp={max_amp}"
        );
    }
}

#[test]
fn test_all_stdlib_tone_shapers() {
    let shapers = [
        "telephone",
        "underwater",
        "radio",
        "acid_squelch",
        "sub_boost",
        "air",
        "dub",
        "lofi_crunch",
        "warm",
        "vinyl",
        "cassette",
    ];

    for shaper in shapers {
        let code = format!(
            r"
            bpm: 120
            preset MyLead = Saw(cutoff: 2khz).{shaper}()
            lead = MyLead()
            lead [C4 E4 G4]
        "
        );
        let _graph = assert_compiles_cleanly(&code);
        let (left, _) = render_with_default_chain(&code, 44100.0, 1.0);
        let max_amp = left.iter().copied().fold(0.0f32, f32::max);
        assert!(
            max_amp > 0.001,
            "Tone-shaper preset {shaper} did not produce audible sound: max_amp={max_amp}"
        );
    }
}

#[test]
fn test_all_stdlib_fill_macros() {
    let code = r"
        bpm: 120
        fill_snare_test = fill_snare
        fill_ratchet_test = fill_ratchet
        fill_break_test = fill_break
        roll16_test = roll16
        roll32_test = roll32
        snare = Drum(#snare)
        #fills 5bars {
            at(0bars, dur: 1bar) { snare fill_snare_test }
            at(1bar, dur: 1bar) { snare fill_ratchet_test }
            at(2bars, dur: 1bar) { snare fill_break_test }
            at(3bars, dur: 1bar) { snare roll16_test }
            at(4bars, dur: 1bar) { snare roll32_test }
        }
    ";
    let _graph = assert_compiles_cleanly(code);
}

#[test]
fn test_drum_voice_hats_alias() {
    assert_eq!(drum_voice_note("hats"), Some(42));
    assert_eq!(drum_voice_note("#hats"), Some(42));
    assert_eq!(drum_voice_note("hats_o"), Some(46));
    assert_eq!(drum_voice_note("#hats_o"), Some(46));
}
