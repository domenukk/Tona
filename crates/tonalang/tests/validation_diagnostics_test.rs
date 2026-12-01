//! Unit tests for parameter and module validation diagnostics in `Tona`.

use tonalang::compile;

#[test]
fn test_unknown_module_warning_diagnostic() {
    let script = r"
bpm: 120
bad = FakeMysterySynth(cutoff: 1000hz)
bad > out
";

    let res = compile(script);
    assert!(
        !res.diagnostics.is_empty(),
        "Should generate diagnostics for unknown module"
    );
    let has_unknown_module = res.diagnostics.iter().any(|d| {
        d.message
            .contains("Unknown audio module 'FakeMysterySynth'")
    });
    assert!(
        has_unknown_module,
        "Diagnostic should identify unknown module: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_unrecognized_parameter_warning_diagnostic() {
    let script = r"
bpm: 120
filter = LadderFilter(cutoff: 500hz, non_existent_knob: 42.0)
filter > out
";

    let res = compile(script);
    assert!(
        !res.diagnostics.is_empty(),
        "Should generate diagnostics for unknown parameter"
    );
    let has_unrecognized_param = res.diagnostics.iter().any(|d| {
        d.message
            .contains("Unrecognized parameter 'non_existent_knob'")
    });
    assert!(
        has_unrecognized_param,
        "Diagnostic should identify unrecognized param: {:?}",
        res.diagnostics
    );
}

/// Line of the module declaration in the single-declaration scripts below (line 1 is empty).
const DECLARATION_LINE: usize = 3;

fn diagnostics_containing<'a>(
    res: &'a tonalang::CompileResult,
    needle: &str,
) -> Vec<&'a tonalang::Diagnostic> {
    res.diagnostics
        .iter()
        .filter(|d| d.message.contains(needle))
        .collect()
}

#[test]
fn test_unknown_module_reported_once_at_its_declaration() {
    let script = r"
bpm: 120
bad = FakeMysterySynth(cutoff: 1000hz)
bad > out
";

    let res = compile(script);
    let reports = diagnostics_containing(&res, "Unknown audio module 'FakeMysterySynth'");
    assert_eq!(
        reports.len(),
        1,
        "expected exactly one report, got: {reports:?}"
    );
    assert_eq!(
        reports[0].line, DECLARATION_LINE,
        "report must point at the declaration: {reports:?}"
    );
}

#[test]
fn test_unrecognized_parameter_reported_once_at_its_declaration() {
    let script = r"
bpm: 120
filter = LadderFilter(cutoff: 500hz, non_existent_knob: 42.0)
filter > out
";

    let res = compile(script);
    let reports = diagnostics_containing(&res, "Unrecognized parameter 'non_existent_knob'");
    assert_eq!(
        reports.len(),
        1,
        "expected exactly one report, got: {reports:?}"
    );
    assert_eq!(
        reports[0].line, DECLARATION_LINE,
        "report must point at the declaration: {reports:?}"
    );
}

#[test]
fn test_unrecognized_method_warning_diagnostic() {
    let script = r"
bpm: 120
bass = PolySynth(waveform: #saw)
bass > out
#main 4beats {
    bass.do_some_magic_trick()
}
";

    let res = compile(script);
    assert!(
        !res.diagnostics.is_empty(),
        "Should generate diagnostics for unknown method"
    );
    let has_unknown_method = res.diagnostics.iter().any(|d| {
        d.message
            .contains("Unrecognized method 'do_some_magic_trick'")
    });
    assert!(
        has_unknown_method,
        "Diagnostic should identify unknown method: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_unautomatable_parameter_warning_diagnostic() {
    let script = r"
bpm: 120
filter = LadderFilter(cutoff: 500hz)
filter > out
#sweep 16beats {
    filter.non_automatable_thing 0.0 -> 1.0 over 16beats
}
";

    let res = compile(script);
    assert!(
        !res.diagnostics.is_empty(),
        "Should generate diagnostics for invalid automation target"
    );
    let has_invalid_auto = res.diagnostics.iter().any(|d| {
        d.message
            .contains("Cannot automate parameter 'non_automatable_thing' on module 'LadderFilter'")
    });
    assert!(
        has_invalid_auto,
        "Diagnostic should identify invalid automation parameter: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_valid_script_produces_zero_diagnostics() {
    let script = r"
bpm: 136
root: Eb1
scale: #minor

kick = Drum(#kick, punch: 0.8, decay: 300ms)
bass = PolySynth(waveform: #saw, cutoff: 1.2khz, res: 0.7)
    .lpf(800hz, res: 0.6, type: #ladder)
    .reverb(room: 0.85, damp: 0.4, mix: 0.3)

#main 4bars {
    kick.four()
    bass [Eb1:1beat Eb1:1beat Eb1:1beat Eb1:1beat]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Valid script should have zero diagnostics, got: {:?}",
        res.diagnostics
    );
}
