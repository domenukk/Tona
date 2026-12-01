//! Integration & Golden Tests for `vibe fmt` (`tonalang::format_script`)

use tonalang::format_script;

#[test]
fn test_golden_techno_example_formatting() {
    let unformatted = "bpm: 142; root: F#1; scale: #phrygian\n\
let kick = Drum(#kick).tape(0.28).gain(-1.5.db) > out\n\
let acid = Saw(decay: 260.ms).ladder(820.hz, res: 0.89, drive: 0.52).phaser().ping_pong(211.ms).reverb(0.90)\n\n\
section #drop(16.bars) {\n\
    kick.four\n\
    acid.cutoff 300.hz->1.8.khz over 8.bars curve: #exp\n\
}\n";

    // SPEC §18: dotless units (§3, Appendix B), no trailing zeros (§18.5), lines of at most 100
    // characters with chained calls continued one per line (§18.2), groups split by a blank line (§2).
    let expected = r"bpm: 142; root: F#1; scale: #phrygian

let kick = Drum(#kick).tape(0.28).gain(-1.5db)
let acid = Saw(decay: 260ms)
    .ladder(820hz, res: 0.89, drive: 0.52)
    .phaser()
    .ping_pong(211ms)
    .reverb(0.9)

section #drop(16bars) {
    kick.four
    acid.cutoff 300hz -> 1.8khz over 8bars curve: #exp
}
";

    let formatted = format_script(unformatted);
    assert_eq!(formatted, expected);
}

#[test]
fn test_formatter_idempotency_golden() {
    let original = "bpm: 120\nroot: C1\nlet lead = Saw()\nlead.play [C3 Eb3 G3 Bb3]\n";
    let once = format_script(original);
    let twice = format_script(&once);
    assert_eq!(once, twice, "Formatter must be strictly idempotent");
}

#[test]
fn test_ladder_runner_dnb_format_compile_and_lens_parity() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let song_path = std::path::Path::new(manifest_dir)
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("examples/ladder_runner_dnb.tona");
    let source = std::fs::read_to_string(&song_path).expect("read ladder_runner_dnb.tona");

    let formatted_once = format_script(&source);
    let formatted_twice = format_script(&formatted_once);
    assert_eq!(
        formatted_once, formatted_twice,
        "format_script must be idempotent on ladder_runner_dnb.tona"
    );
    assert_eq!(
        source, formatted_once,
        "ladder_runner_dnb.tona on disk must match canonical tona-fmt output"
    );

    let compiled = tonalang::compile(&formatted_once);
    assert!(
        compiled.diagnostics.is_empty(),
        "ladder_runner_dnb.tona must compile without diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled AudioGraph");
    assert!((graph.bpm - 174.0).abs() < 1e-6);
    assert!((graph.loop_length_beats - 512.0).abs() < 1e-6);

    let lens = tonalang::lens::extract_document_lens(&formatted_once);
    assert_eq!(lens.sections.len(), 7);
    assert_eq!(lens.instruments.len(), 19);

    let non_empty_chains = lens
        .device_chains
        .iter()
        .filter(|c| !c.devices.is_empty())
        .count();
    assert!(
        non_empty_chains >= 16,
        "Expected multi-line chained FX devices extracted across tracks, got {non_empty_chains}"
    );

    for track_id in ["arp", "sub", "reese", "arp_high"] {
        let has_notes = lens.melodic_sequences.iter().any(|seq| {
            seq.instrument_id == track_id && seq.steps.iter().any(|s| !s.pitches.is_empty())
        });
        assert!(
            has_notes,
            "Expected resolved melodic sequence notes for pattern-var track '{track_id}'"
        );
    }

    for drum_id in ["kick", "snare", "hats"] {
        let has_hits = lens
            .drum_patterns
            .iter()
            .any(|pat| pat.instrument_id == drum_id && pat.cells.iter().any(|c| c.velocity > 0.0));
        assert!(
            has_hits,
            "Expected resolved drum pattern hits for pattern-var track '{drum_id}'"
        );
    }
}
