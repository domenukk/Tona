//! Comprehensive test coverage for `Tona` production cleanup (R8).
//!
//! Tests cover: SSOT alias resolution, warning diagnostics, parser safety,
//! edge cases, refactoring parity, and integration tests.

use tonalang::{
    analysis::AudioAnalyzer,
    audio_engine_bridge::{is_known_audio_module, resolve_canonical_module},
    compile,
    runtime::AudioRuntime,
    types::{CompiledGraph, constants::NODE_MASTER},
};

// ═══════════════════════════════════════════════════════════════════════════
// Category 1: SSOT Alias Tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_ssot_all_aliases_resolve() {
    // Every alias in the SSOT table resolves to a valid canonical module name
    let aliases = &[
        "PolySynth",
        "Synth",
        "Oscillator",
        "DrumMachine",
        "DrumSynth",
        "Sampler",
        "LadderFilter",
        "Delay",
        "Reverb",
        "Compressor",
        "Distortion",
        "Mixer",
        "Lfo",
        "LFO",
        "Amplifier",
        "Limiter",
        "Chorus",
        "Phaser",
        "Flanger",
        "EQ",
        "Equalizer",
        "AutoPan",
        "Arpeggiator",
        "Arranger",
    ];
    for alias in aliases {
        let canonical = resolve_canonical_module(alias);
        assert!(
            is_known_audio_module(&canonical),
            "Alias '{alias}' resolved to '{canonical}' which is NOT a known module"
        );
    }
}

#[test]
fn test_ssot_is_known_agrees_with_resolve() {
    // For every alias: is_known_audio_module(alias) == true IFF resolve_canonical_module(alias) != alias
    // (aliases resolve to different canonical names; unknown modules resolve to themselves)
    let known_aliases = &[
        "PolySynth",
        "DrumSynth",
        "LadderFilter",
        "Reverb",
        "Compressor",
        "Mixer",
        "Lfo",
    ];
    for alias in known_aliases {
        assert!(
            is_known_audio_module(alias),
            "Alias '{alias}' should be known"
        );
        let resolved = resolve_canonical_module(alias);
        assert!(
            !resolved.is_empty(),
            "Alias '{alias}' resolved to empty string"
        );
    }

    // Unknown module should NOT be known
    assert!(
        !is_known_audio_module("CompletelyFakeModule123"),
        "Fake module should not be known"
    );
}

#[test]
fn test_ssot_missing_aliases_fixed() {
    // Verify sub, subbass, pulse, sine, triangle, looper, fmsynth all resolve correctly
    let expected_aliases = &[
        ("sub", true),
        ("SubBass", true),
        ("pulse", true),
        ("sine", true),
        ("triangle", true),
        ("FmSynth", true),
        ("FM", true),
        ("MasterBus", true),
    ];
    for &(alias, should_be_known) in expected_aliases {
        let known = is_known_audio_module(alias);
        if should_be_known {
            assert!(
                known,
                "Alias '{alias}' should be recognized as a known audio module"
            );
        }
        let canonical = resolve_canonical_module(alias);
        assert!(
            !canonical.is_empty(),
            "Alias '{alias}' should resolve to a non-empty canonical name"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Category 2: Warning Diagnostic Tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_modulus_by_zero_emits_warning() {
    // Parse+eval "x = 10 % 0" and verify a Warning diagnostic is emitted
    let script = r"
bpm: 120
x = 10 % 0
lead = PolySynth(waveform: #saw)
lead -> out
#test 1bar {
    lead [C3:1bar]
}
";
    let res = compile(script);
    let has_warning = res.diagnostics.iter().any(|d| {
        d.message.to_ascii_lowercase().contains("modulus")
            || d.message.to_ascii_lowercase().contains("remainder")
            || d.message.to_ascii_lowercase().contains("zero")
    });
    assert!(
        has_warning,
        "Modulus by zero should emit a warning diagnostic; got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_unknown_module_emits_warning() {
    // Call map_to_audio_engine_module("NonexistentModule") and verify warning via compile diagnostics
    let script = r"
bpm: 120
bad = NonexistentModuleXYZ123(cutoff: 1khz)
bad -> out
";
    let res = compile(script);
    assert!(
        !res.diagnostics.is_empty(),
        "Unknown module should emit a diagnostic"
    );
    let has_unknown = res
        .diagnostics
        .iter()
        .any(|d| d.message.contains("Unknown") || d.message.contains("unknown"));
    assert!(
        has_unknown,
        "Should have a diagnostic about unknown module, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_unknown_parameter_emits_warning() {
    // Verify that an invalid parameter produces a diagnostic
    let script = r"
bpm: 120
flt = LadderFilter(cutoff: 500hz, completely_fake_param: 42.0)
flt -> out
";
    let res = compile(script);
    let has_param_warning = res.diagnostics.iter().any(|d| {
        d.message.contains("completely_fake_param")
            || d.message.contains("Unknown")
            || d.message.contains("unrecognized")
            || d.message.contains("Unrecognized")
    });
    assert!(
        has_param_warning,
        "Unknown parameter should emit a warning, got: {:?}",
        res.diagnostics
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// Category 3: Parser Safety Tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_parser_empty_input() {
    // Parse empty string — should not panic, should return empty AST or error
    let res = compile("");
    // Empty input should not produce errors (just empty compilation)
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Empty input should not produce errors, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_parser_unterminated_string() {
    // Parse `x = "hello` — should produce error, not panic
    let script = r#"
bpm: 120
x = "hello
"#;
    let res = compile(script);
    // Should handle gracefully (either error diagnostic or continue)
    // The key assertion is: this does NOT panic
    // If we get here, the parser didn't panic
    assert!(
        res.diagnostics.iter().any(|d| d.severity == "error")
            || res.graph.is_none()
            || res.diagnostics.is_empty(),
        "Unterminated string should be handled gracefully"
    );
}

#[test]
fn test_parser_malformed_expression() {
    // Parse `x = + * /` — should produce error, not panic
    let script = r"
bpm: 120
x = + * /
";
    let _res = compile(script);
    // Key assertion: didn't panic
}

#[test]
fn test_lexer_advance_at_eof() {
    // Verify lexer handles advancing past EOF gracefully
    let script = "";
    let _res = compile(script);
    // If we get here, no panic occurred
}

// ═══════════════════════════════════════════════════════════════════════════
// Category 4: Edge Case Tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_division_by_zero() {
    // Eval "x = 1 / 0" — should not panic
    let script = r"
bpm: 120
x = 1 / 0
lead = PolySynth(waveform: #saw)
lead -> out
#test 1bar {
    lead [C3:1bar]
}
";
    let res = compile(script);
    // Should compile without panicking
    // Infinity is a valid float result for 1/0
    std::hint::black_box(&res);
}

#[test]
fn test_empty_section() {
    // Parse+eval "#empty 1bar {}" — should work without errors
    let script = r"
bpm: 128
lead = PolySynth(waveform: #saw)
lead -> out
#empty 1bar {
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Empty section should not produce errors, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should produce a graph");
    assert!(graph.sections.contains_key("empty"));
}

#[test]
fn test_script_only_comments() {
    // Parse "// just a comment\n// another" — should produce empty AST
    let script = r"
// just a comment
// another comment
// nothing else
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Comment-only script should not produce errors, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_deeply_nested_sections() {
    // Multiple nested sub-blocks should work without stack overflow
    let script = r"
bpm: 128
kick = Drum(#kick)
kick -> out
#outer 4bars {
    at(0beats) {
        kick.four()
    }
    at(4beats) {
        kick.four()
    }
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Nested sections should not produce errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should produce a graph");
    assert_ne!(graph.events.len(), 0);
}

// ═══════════════════════════════════════════════════════════════════════════
// Category 5: Refactoring Parity Tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_refactored_function_call_parity() {
    // Verify that a script using progression() produces valid scheduled output
    let script = r#"
bpm: 130
chords = progression("neo_soul")
lead = PolySynth(waveform: #saw, cutoff: 2khz)
lead -> out
#test 1bar {
    lead (chords.slow(4))
}
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Refactored function_call should work: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should compile");
    assert!(!graph.events.is_empty(), "Should produce events");

    // Verify render produces audio
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(4.0 * (60.0 / 130.0));
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
}

#[test]
fn test_refactored_sequencing_parity() {
    // Verify library patterns and bracket patterns produce correct output after refactoring
    let script = r"
bpm: 128
kick = Drum(#kick)
hat = Drum(#hat_closed)
bass = PolySynth(waveform: #saw, cutoff: 120hz)
kick -> out
hat -> out
bass -> out

#test 2bars {
    kick.four()
    hat [x _ x _  x _ x _] * 2
    bass [Eb1 _ Gb1 _]/4
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Sequencing parity: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should compile");
    assert!(
        graph.events.len() >= 8,
        "Should have kick + hat + bass events"
    );

    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, _) = rt.render_offline(8.0 * (60.0 / 128.0));
    let peak = left.iter().fold(0.0_f32, |max, &s| max.max(s.abs()));
    assert!(peak > 0.001, "Should produce audible output, peak={peak}");
}

#[test]
fn test_refactored_automation_parity() {
    // Verify ramp automation and filter routing work correctly
    let script = r"
bpm: 135
lead = PolySynth(waveform: #saw, cutoff: 4khz)
filter = LadderFilter(cutoff: 800hz, res: 0.75)
lead -> filter -> out

#auto_sec 2bars {
    lead [Eb2 Gb2 Bb2 Db3].vel(0.9)
    filter.cutoff 800hz -> 3.2khz over 2bars
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Automation parity: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should compile");
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(8.0 * (60.0 / 135.0));
    assert_ne!(left.len(), 0);
    let analyzer = AudioAnalyzer::new(44100.0);
    let report = analyzer.analyze(&left, &right, 135.0);
    assert_eq!(report.nan_inf_count, 0);
}

// ═══════════════════════════════════════════════════════════════════════════
// Category 6: Integration Tests — All example .tona files compile
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_all_example_files_compile() {
    tonalang_test_support::ensure_flm_voice_cache_for_tests();
    // For each .tona file in examples/: parse + compile, verify no errors
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples");

    assert!(
        examples_dir.exists(),
        "Examples directory not found at: {}",
        examples_dir.display()
    );

    let mut vs_files = Vec::new();
    for entry in std::fs::read_dir(&examples_dir).expect("Cannot read examples dir") {
        let entry = entry.expect("Cannot read dir entry");
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "tona") {
            vs_files.push(path);
        }
    }

    assert!(
        !vs_files.is_empty(),
        "No .tona files found in examples directory"
    );

    let sample_rate = 44100.0_f32;
    let mut compiled_count = 0;

    for path in &vs_files {
        let source = std::fs::read_to_string(path).expect("Cannot read .tona file");
        let res = compile(&source);

        let errors: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .collect();
        assert!(
            errors.is_empty(),
            "Example '{}' has compile errors: {:?}",
            path.file_name().unwrap().to_string_lossy(),
            errors
        );

        if let Some(mut graph) = res.graph {
            tonalang_test_support::start_at_first_onset(&mut graph);
            let mut runtime = AudioRuntime::new(sample_rate);
            runtime.load_graph(graph, false);
            let (left, right) = runtime.render_offline(0.5);
            assert_ne!(left.len(), 0);
            assert_eq!(left.len(), right.len());

            // Verify no NaN/Inf
            for &s in &left {
                assert!(
                    !s.is_nan() && !s.is_infinite(),
                    "Example '{}' produced NaN/Inf",
                    path.file_name().unwrap().to_string_lossy()
                );
            }

            // Verify audio has peak > 0
            let peak = left.iter().fold(0.0_f32, |max, &s| max.max(s.abs()));
            assert!(
                peak > 0.0,
                "Example '{}' produced silent audio (peak={})",
                path.file_name().unwrap().to_string_lossy(),
                peak
            );

            compiled_count += 1;
        }
    }

    println!(
        "Successfully compiled and rendered {compiled_count}/{} example files",
        vs_files.len()
    );
    assert!(
        compiled_count >= 20,
        "Expected at least 20 example files to compile, got {compiled_count}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// Category 7: Performance Benchmark (as timing test)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_parse_compile_performance() {
    // Measure parse + compile time for representative scripts of varying complexity
    use std::time::Instant;

    let simple_script = r"
bpm: 128
kick = Drum(#kick)
kick -> out
#test 1bar { kick.four() }
";

    let medium_script = r"
bpm: 130
kick = Drum(#kick)
hat = Drum(#hat_closed)
bass = PolySynth(waveform: #saw, cutoff: 120hz)
lead = PolySynth(waveform: #saw, cutoff: 2khz)
delay = Delay(time: 250ms, feedback: 0.4, mix: 0.3)
verb = Reverb(room: 0.7, mix: 0.3)

kick -> out
hat -> out
bass -> out
lead -> delay -> verb -> out

#main 4bars {
    kick.four()
    hat [x _ x _  x _ x _] * 2
    bass [Eb1 Eb1 Gb1 Bb1].vel(0.8)/4
    lead [Eb3 Gb3 Bb3 Db4].vel(0.7)/8
}
";

    let complex_script = r"
bpm: 135
kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare)
hat = Drum(#hat_closed)
bass = PolySynth(waveform: #saw, cutoff: 120hz)
lead = PolySynth(waveform: #saw, cutoff: 4khz)
pad = PolySynth(waveform: #triangle, cutoff: 800hz)
filter = LadderFilter(cutoff: 800hz, res: 0.75)
delay = Delay(time: 187ms, feedback: 0.45, mix: 0.25)
verb = Reverb(room: 0.8, mix: 0.35)
comp = Compressor(thresh: -12db, ratio: 4.0, attack: 10ms, release: 100ms)

kick -> comp -> out
snare -> verb -> out
hat -> out
bass -> filter -> out
lead -> delay -> verb -> out
pad -> out

#intro 8bars {
    kick.four()
    hat [x _ x _  x _ x _  x _ x _  x _ x _]
    bass [Eb1 Eb1 Gb1 Bb1  Eb1 Eb1 Ab1 Gb1].vel(0.8)/4
}

#drop 8bars {
    kick.four()
    snare [_ _ _ _  X _ _ _] * 2
    hat [x x x x  x x x x  x x x x  x x x x]
    bass [Eb1 Eb1 Gb1 Bb1  Eb1 Db2 Ab1 Gb1].vel(0.9)/4
    lead [Eb3 Gb3 Bb3 Db4  Eb4 Db4 Bb3 Gb3].vel(0.7)/8
    pad [Ebm9:2bars Gbmaj7:2bars Db9:2bars Bbm7:2bars]
}
";

    let scripts = &[
        ("simple", simple_script),
        ("medium", medium_script),
        ("complex", complex_script),
    ];

    for (name, script) in scripts {
        let start = Instant::now();
        let iterations = 10;
        for _ in 0..iterations {
            std::hint::black_box(compile(script));
        }
        let elapsed = start.elapsed();
        let per_iter = elapsed / iterations;
        println!(
            "BENCHMARK: {name} parse+compile: {per_iter:?} per iteration ({iterations} iterations, total: {elapsed:?})"
        );
        // Sanity: should complete in reasonable time
        assert!(
            per_iter.as_millis() < if cfg!(debug_assertions) { 2500 } else { 50 },
            "Parse+compile for '{name}' took too long: {per_iter:?}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Additional: Time signature helper tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_time_signature_parsing() {
    // Verify that different time signatures are handled correctly
    let script_34 = r"
bpm: 120
meter: 3/4
kick = Drum(#kick)
kick -> out
#waltz 4bars {
    kick.four()
}
";
    let res = compile(script_34);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "3/4 time sig should compile: {:?}",
        res.diagnostics
    );

    let script_78 = r"
bpm: 120
meter: 7/8
kick = Drum(#kick)
kick -> out
#odd 4bars {
    kick.four()
}
";
    let res78 = compile(script_78);
    assert!(
        res78.diagnostics.iter().all(|d| d.severity != "error"),
        "7/8 time sig should compile: {:?}",
        res78.diagnostics
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// Additional: Constant value verification tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_step_pattern_string_handling() {
    // Verify bracket pattern play works with the refactored code
    let script = r"
bpm: 128
kick = Drum(#kick)
kick -> out
#pattern 1bar {
    kick [x _ x _  x _ x _] * 2
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Step pattern should work: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should compile");
    assert!(
        graph.events.len() >= 4,
        "Should have at least 4 kick hits, got {}",
        graph.events.len()
    );
}

#[test]
fn test_euclid_rhythm_generation() {
    // Verify canonical euclidean step modifier works after refactoring
    let script = r"
bpm: 128
kick = Drum(#kick)
kick -> out
#euclid_sec 2bars {
    kick [x(3, 8)]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Euclidean rhythm should work: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should compile");
    // 3 hits in 8 steps repeated over 2 bars
    assert!(
        !graph.events.is_empty(),
        "Euclidean pattern should produce events"
    );
}

#[test]
fn test_malformed_number_literal_emits_warning() {
    // Tokenize a malformed number like 1.2.3 (two dots) at the lexer level.
    // The lexer should downgrade it to an Ident and emit a warning diagnostic.
    let mut lexer = tonalang::lexer::Lexer::new("1.2.3");
    let tokens = lexer
        .tokenize()
        .expect("lexer should not hard-error on malformed number");
    let has_malformed_warning = lexer.diagnostics.iter().any(|d| {
        d.message.to_ascii_lowercase().contains("malformed")
            && d.message.to_ascii_lowercase().contains("number")
    });
    assert!(
        has_malformed_warning,
        "Malformed number literal should emit a warning diagnostic; got diagnostics: {:?}, tokens: {:?}",
        lexer.diagnostics, tokens
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// Category 8: FU3 — Reserved terminal-keyword misuse diagnostics
// ═══════════════════════════════════════════════════════════════════════════
//
// Using a reserved output-terminal keyword (out/master/main/dac/output) as the
// name of a generator/instrument declaration used to canonicalize the generator
// onto the single `out` terminal, silently collapsing its own routing into a
// pruned self-edge and rendering SILENT with no diagnostic. It must now emit a
// clear ERROR diagnostic instead of producing a dead/silent node.

#[test]
fn test_fu3_master_generator_name_errors() {
    // `master = PolySynth(...)` — the challenger's silent-render datapoint.
    // Must produce an actionable ERROR diagnostic, not a silent graph.
    let script = r"
bpm: 120
master = PolySynth(waveform: #saw)
master -> out
#test 1bar {
    master [C3:1bar]
}
";
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        !errors.is_empty(),
        "reserved keyword `master` used as a generator name must emit an error; got: {:?}",
        res.diagnostics
    );
    assert!(
        errors.iter().any(|d| {
            d.message.contains("master") && d.message.to_ascii_lowercase().contains("reserved")
        }),
        "error should name the reserved keyword and explain it; got: {errors:?}"
    );
    assert!(
        res.graph.is_none(),
        "a reserved-keyword generator misuse must fail compilation (no graph)"
    );
}

#[test]
fn test_fu3_all_terminal_keywords_error_as_generator_names() {
    // Every reserved terminal alias must be rejected as a generator name.
    for kw in ["out", "master", "main", "dac", "output"] {
        let script = format!(
            r#"bpm: 120
{kw} = PolySynth(waveform: #saw)
{kw} -> out
"#
        );
        let res = compile(&script);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.severity == "error"
                    && d.message.to_ascii_lowercase().contains("reserved")),
            "reserved keyword `{kw}` as a generator name must emit a reserved-keyword error; got: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn test_fu3_masterbus_override_is_not_rejected() {
    // The legitimate master-override path: `master = MasterBus(...)` is NOT a
    // generator, so it must still compile cleanly (no FU3 error).
    let script = r"
bpm: 120
master = MasterBus(eq_high_gain: 3db, eq_low_gain: -2db)
lead = PolySynth(waveform: #saw)
lead -> out
#test 1bar {
    lead [C3:1bar]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "MasterBus master-override must not trigger the FU3 error; got: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some(), "master-override should compile");
}

#[test]
fn test_fu3_non_reserved_generator_name_still_renders() {
    // Positive control: a non-reserved instrument name compiles AND renders audio.
    let script = r"
bpm: 120
lead = PolySynth(waveform: #saw)
lead -> out
#test 1bar {
    lead [C3:1beat E3:1beat G3:1beat _:1beat]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "non-reserved generator name must compile; got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("should compile");
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, _) = rt.render_offline(4.0 * (60.0 / 120.0));
    let peak = left.iter().fold(0.0_f32, |max, &s| max.max(s.abs()));
    assert!(
        peak > 0.0,
        "non-reserved instrument should render audible audio, peak={peak}"
    );
}

/// Legacy terminal alias that must fold onto [`NODE_MASTER`] instead of becoming its own node.
const MASTER_ALIAS: &str = "master";

/// Master-override params shared by the `master` and `out` binding parity test.
const MASTER_OVERRIDE_PARAMS: &str = r#"MasterBus(comp_thresh: -2db, limiter_ceiling: -1.5db)
lead = PolySynth(waveform: #saw)
lead -> out
#test 1bar {
    lead [C3:1bar]
}
"#;

#[test]
fn test_bare_master_binding_matches_let_declaration() {
    // Bare `master = MasterBus(...)` and `out = MasterBus(...)` must fold onto the single `out`
    // terminal (`NODE_MASTER`) without creating a phantom `master` node, while removed `let` is
    // strictly rejected.
    let via_master = compile(&format!(
        r#"bpm: 120
master = {MASTER_OVERRIDE_PARAMS}"#
    ))
    .graph
    .expect("bare master override compiles");
    let via_out = compile(&format!(
        r#"bpm: 120
out = {MASTER_OVERRIDE_PARAMS}"#
    ))
    .graph
    .expect("bare out override compiles");
    let node_ids = |graph: &CompiledGraph| {
        let mut ids: Vec<String> = graph.nodes.keys().cloned().collect();
        ids.sort();
        ids
    };
    assert_eq!(node_ids(&via_master), node_ids(&via_out));
    assert!(
        !node_ids(&via_master).iter().any(|id| id == MASTER_ALIAS),
        "bare `master = MasterBus(...)` must not create a phantom `master` node: {:?}",
        node_ids(&via_master)
    );
    let out_params = |graph: &CompiledGraph| {
        graph.nodes.get(NODE_MASTER).map(|node| {
            (
                node.module_type.clone(),
                node.params.get("limiter_ceiling").cloned(),
            )
        })
    };
    assert_eq!(out_params(&via_master), out_params(&via_out));
}

#[test]
fn test_fu3_bare_terminal_keywords_error_as_generator_names() {
    // The bare spelling must hit the FU3 guard on every non-out terminal alias.
    for kw in ["master", "main", "dac", "output"] {
        let script = format!(
            r#"bpm: 120
{kw} = PolySynth(waveform: #saw)
{kw} -> out
"#
        );
        let res = compile(&script);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.severity == "error"
                    && d.message.to_ascii_lowercase().contains("reserved")),
            "bare reserved keyword `{kw}` as a generator name must emit an error; got: {:?}",
            res.diagnostics
        );
    }
}

/// Builds a one-bar melody script around `pattern` for tie-repetition parity checks.
fn tie_repetition_script(pattern: &str) -> String {
    format!(
        r#"bpm: 120
lead = PolySynth(waveform: #saw)
lead -> out
#a 1bar {{
    lead {pattern}/8
}}
"#
    )
}

#[test]
fn test_tie_repetition_matches_spelled_out_ties() {
    // `~ * 3` must hold the previous step across 3 steps exactly like `~ ~ ~` (as `_ * 3` does for rests).
    let compile_events = |pattern: &str| {
        let res = compile(&tie_repetition_script(pattern));
        assert!(
            res.diagnostics.is_empty(),
            "{pattern} must compile cleanly: {:?}",
            res.diagnostics
        );
        res.graph.expect("tie pattern compiles").events
    };
    let repeated = compile_events("[F2@0.4 ~ * 3 Ab2@0.4 ~ * 3]");
    let spelled = compile_events("[F2@0.4 ~ ~ ~ Ab2@0.4 ~ ~ ~]");
    assert_eq!(repeated, spelled);
}
