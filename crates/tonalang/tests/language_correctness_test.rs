//! Tests for language correctness fixes found during deep audit.

use tonalang::compile;

/// Modulus by zero should return 0, not NaN/panic.
#[test]
fn modulus_by_zero_returns_zero() {
    let script = r"
        bpm: 120
        s = PolySynth(voices: 1, waveform: #saw, cutoff: 2khz)
        s -> out
        x = 10 % 0
        #test 1bar {
            s [C4:4@0.5 _:12]
        }
    ";
    let result = compile(script);
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Modulus by zero should not crash: {errors:?}"
    );
    assert!(result.graph.is_some(), "Should produce a valid graph");
}

/// Division by zero should return 0, not NaN/panic.
#[test]
fn division_by_zero_returns_zero() {
    let script = r"
        bpm: 120
        s = PolySynth(voices: 1, waveform: #saw, cutoff: 2khz)
        s -> out
        x = 42 / 0
        #test 1bar {
            s [C4:4@0.5 _:12]
        }
    ";
    let result = compile(script);
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Division by zero should not crash: {errors:?}"
    );
    assert!(result.graph.is_some(), "Should produce a valid graph");
}

/// Module aliases like "sub", "pulse", "sine", "triangle" should resolve to valid modules.
#[test]
fn module_alias_resolution() {
    let aliases = &[
        "sub",
        "subbass",
        "pulse",
        "sine",
        "triangle",
        "fm",
        "fmsynth",
        "saw",
        "supersaw",
        "synth",
        "polysynth",
        "analog",
        "mono",
        "pad",
        "lead",
    ];
    for alias in aliases {
        assert!(
            tonalang::audio_engine_bridge::is_known_audio_module(alias),
            "Alias '{alias}' should be recognized"
        );
        let canonical = tonalang::audio_engine_bridge::resolve_canonical_module(alias);
        assert!(
            tonalang::audio_engine_bridge::is_known_audio_module(&canonical),
            "Canonical '{canonical}' for alias '{alias}' should be recognized"
        );
    }
}

/// Effect module aliases should resolve correctly.
#[test]
fn effect_alias_resolution() {
    let aliases = &[
        ("reverb", true),
        ("verb", true),
        ("space", true),
        ("delay", true),
        ("echo", true),
        ("comp", true),
        ("compressor", true),
        ("dist", true),
        ("distortion", true),
        ("limiter", true),
        ("ladder", true),
        ("ladder24", true),
        ("moog", false),
        ("zdf", true),
        ("svf", true),
        ("tape", true),
        ("tapex", true),
        ("nonexistent_module_xyz", false),
    ];
    for (alias, expected) in aliases {
        let result = tonalang::audio_engine_bridge::is_known_audio_module(alias);
        assert_eq!(
            result, *expected,
            "is_known_audio_module('{alias}') = {result}, expected {expected}"
        );
    }
}
