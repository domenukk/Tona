//! FU3 contract tests — musical note / roman-numeral literals as binding names.
//!
//! ## Canonical contract (SPEC §0.1 Law 3 — "Case disambiguates")
//!
//! `crates/tonalang/SPEC.md` §0.1 Law 3 is normative: *an identifier spelled like a
//! pitch/chord (`C`, `C3`, `F#2`, `Am7`) is a pitch; lowercase (`kick`, `lead`,
//! `d`) is a binding. So `let d = Drum()` is legal.* The lexer therefore treats a
//! bare word as a pitch literal ONLY when it starts with an UPPERCASE note letter
//! (`A`–`G`); lowercase note-letter words (`a`, `c`, `d`, `c4`, `bb`, `eb1`) are
//! plain identifiers at BOTH their declaration AND every later reference.
//!
//! This is the *stronger* fix for the original FU3 bug (a lowercase note-named
//! binding used to bind but then re-lex as a pitch at every reference, orphaning
//! the node and rendering silently): the name now RESOLVES consistently, so the
//! node is reachable and audible. These tests assert that positive contract —
//! compile with no error, a graph is produced, AND the reference resolves to the
//! binding (audible render), not merely "no diagnostic".
//!
//! Two name classes remain REJECTED, unchanged:
//! - **Roman-numeral chord degrees** (`i`, `ii`, `iv`, `v`, …): SPEC does not
//!   sanction them as bindings and degree-reference ambiguity is real, so a name
//!   that lexes as a roman numeral is a hard, located error at every binding site.
//! - **`#`-containing words** (`f#`): `#` is not a valid identifier character (it
//!   belongs only in a pitch/chord literal like `F#2` or a `#symbol` tag), so such
//!   a binding name is rejected as an invalid identifier.
//!
//! Positive controls (plain identifiers, and identifiers that merely *start* with a
//! note letter such as `bass`/`arp`) continue to compile and render.

use tonalang::{compile, runtime::AudioRuntime};

/// Collect the error-severity diagnostics from a compile.
fn errors_of(source: &str) -> Vec<tonalang::types::Diagnostic> {
    compile(source)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == "error")
        .collect()
}

/// Compile `source`, assert it produced a graph with no error-severity
/// diagnostics, render it offline for `beats` beats, and return the peak
/// amplitude. A peak > 0 proves the referenced binding RESOLVED (the node is not
/// orphaned) and produced audio.
fn render_peak(source: &str, beats: f32) -> f32 {
    let res = compile(source);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "expected a clean compile; got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("a valid binding must produce a graph");
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, _) = rt.render_offline(beats * (60.0 / 120.0));
    left.iter().fold(0.0_f32, |max, &s| max.max(s.abs()))
}

// ═══════════════════════════════════════════════════════════════════════════
// POSITIVE — lowercase note-letter names BIND and RESOLVE (SPEC §0.1 Law 3)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_fu3_note_name_let_binding_resolves() {
    // `a = PolySynth(...)` — `a` is lowercase, so per Law 3 it is a binding, not
    // the pitch A. It must compile AND the later `a`-reference must resolve to the
    // node (audible), proving the old FU3 orphaned-node bug is fixed by resolution.
    let script = "bpm: 120\n\
        a = PolySynth(waveform: #saw)\n\
        a -> out\n\
        #t 1bar {\n\
            a [C3:4 E3:4 G3:4 _:4]\n\
        }\n";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "note-letter binding `a` must compile without error; got: {:?}",
        res.diagnostics
    );
    assert!(
        res.graph.is_some(),
        "note-letter binding `a` must produce a graph"
    );
    assert!(
        render_peak(script, 4.0) > 0.0,
        "referencing note-letter binding `a` must resolve and render audible audio"
    );
}

#[test]
fn test_fu3_all_bare_note_letters_bind_and_resolve() {
    // Every bare diatonic pitch letter is a legal binding name and resolves.
    for note in ["a", "b", "c", "d", "e", "f", "g"] {
        let script = format!(
            "bpm: 120\n\
             {note} = PolySynth(waveform: #saw)\n\
             {note} -> out\n\
             #t 1bar {{\n\
                 {note} [C3:4 E3:4 G3:4 _:4]\n\
             }}\n"
        );
        assert!(
            errors_of(&script).is_empty(),
            "note name `{note}` must be a legal binding; got: {:?}",
            errors_of(&script)
        );
        assert!(
            render_peak(&script, 4.0) > 0.0,
            "note-letter binding `{note}` must resolve and render audible audio"
        );
    }
}

#[test]
fn test_fu3_note_with_accidental_or_octave_binds_and_resolves() {
    // Accidental/octave-qualified lowercase words (no `#`) are plain identifiers
    // and must bind and resolve like any other name.
    for note in ["c4", "bb", "eb1"] {
        let script = format!(
            "bpm: 120\n\
             {note} = PolySynth(waveform: #saw)\n\
             {note} -> out\n\
             #t 1bar {{\n\
                 {note} [C3:4 E3:4 G3:4 _:4]\n\
             }}\n"
        );
        assert!(
            errors_of(&script).is_empty(),
            "qualified note name `{note}` must be a legal binding; got: {:?}",
            errors_of(&script)
        );
        assert!(
            render_peak(&script, 4.0) > 0.0,
            "qualified note-letter binding `{note}` must resolve and render audio"
        );
    }
}

#[test]
fn test_fu3_const_binding_note_name_resolves() {
    // `c = 440hz` — `c` is a lowercase value binding. It must resolve when later
    // referenced (here as a synth cutoff), producing a rendering graph.
    let script = "bpm: 120\n\
        c = 440hz\n\
        lead = PolySynth(cutoff: c, waveform: #saw)\n\
        lead -> out\n\
        #t 1bar {\n\
            lead [C3:4 E3:4 G3:4 _:4]\n\
        }\n";
    assert!(
        errors_of(script).is_empty(),
        "note-named value `c` must be a legal binding; got: {:?}",
        errors_of(script)
    );
    assert!(
        render_peak(script, 4.0) > 0.0,
        "value `c` must resolve and the graph must render"
    );
}

#[test]
fn test_fu3_drum_voice_note_name_resolves() {
    // A note-named drum voice binds and resolves: `c` plays a kick pattern.
    let script = "bpm: 120\n\
        c = Drum(#kick, punch: 0.9)\n\
        c -> out\n\
        #t 1bar {\n\
            c [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n\
        }\n";
    assert!(
        errors_of(script).is_empty(),
        "note-named drum voice `c` must be a legal binding; got: {:?}",
        errors_of(script)
    );
    assert!(
        render_peak(script, 4.0) > 0.0,
        "note-named drum voice `c` must resolve and render audible hits"
    );
}

#[test]
fn test_fu3_synth_definition_note_name_resolves() {
    // A note-named instrument preset/track binds and can be routed to `out`.
    let script = "bpm: 120\n\
        preset warm_saw = PolySynth(waveform: #saw)\n\
        e = warm_saw()\n\
        e -> out\n\
        #t 1bar {\n\
            e [C3:4 E3:4 G3:4 _:4]\n\
        }\n";
    assert!(
        errors_of(script).is_empty(),
        "note-named synth binding `e` must be a legal binding; got: {:?}",
        errors_of(script)
    );
    assert!(
        render_peak(script, 4.0) > 0.0,
        "note-named synth binding `e` must resolve and render audio"
    );
}

#[test]
fn test_fu3_function_note_name_param_resolves() {
    // A note-named function PARAMETER (`a`) is a legal binding; the function
    // compiles and the surrounding graph renders.
    let script = "bpm: 120\n\
        fn shift(a) {\n\
            return a + 7\n\
        }\n\
        lead = PolySynth(waveform: #saw)\n\
        lead -> out\n\
        #t 1bar {\n\
            lead [C3:4 E3:4 G3:4 _:4]\n\
        }\n";
    assert!(
        errors_of(script).is_empty(),
        "note-named function parameter `a` must be a legal binding; got: {:?}",
        errors_of(script)
    );
    assert!(
        render_peak(script, 4.0) > 0.0,
        "graph using a fn with a note-named parameter must render"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// NEGATIVE — roman-numeral and `#`-containing names remain rejected (UNCHANGED)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_fu3_roman_numeral_name_let_binding_errors() {
    // `v = ...` — `v` lexes as the roman-numeral chord degree V.
    let script = "bpm: 120\nv = PolySynth(waveform: #saw)\nv -> out\n";
    let errors = errors_of(script);
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains('v') && d.message.contains("roman-numeral")),
        "roman-numeral name `v` must be rejected with an explanatory error; got: {errors:?}"
    );
    assert!(
        compile(script).graph.is_none(),
        "a roman-numeral-named binding must fail compilation (no graph)"
    );
}

#[test]
fn test_fu3_all_roman_numerals_rejected_as_binding_names() {
    for roman in ["i", "ii", "iii", "iv", "v", "vi", "vii"] {
        let script = format!("bpm: 120\n{roman} = PolySynth(waveform: #saw)\n");
        let errors = errors_of(&script);
        assert!(
            !errors.is_empty(),
            "roman-numeral name `{roman}` must be rejected as a binding name"
        );
        assert!(
            compile(&script).graph.is_none(),
            "roman-numeral name `{roman}` must fail compilation (no graph)"
        );
    }
}

#[test]
fn test_fu3_function_name_roman_numeral_rejected() {
    // Function definition NAME that lexes as a roman numeral is rejected.
    let name_script = "bpm: 120\nfn i() {\n}\n";
    assert!(
        errors_of(name_script)
            .iter()
            .any(|d| d.message.contains("function")),
        "roman-numeral function name `i` must be rejected"
    );
}

#[test]
fn test_fu3_hash_containing_binding_name_rejected() {
    // `f#` lexes into a bare word, but `#` is not a valid identifier character —
    // it belongs only in a pitch/chord literal (`F#2`) or a `#symbol` tag. It must
    // be rejected as an invalid identifier (NOT as a note-pitch binding).
    let script = "bpm: 120\nf# = PolySynth(waveform: #saw)\n";
    let errors = errors_of(script);
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("f#") && d.message.contains("identifier character")),
        "`#`-containing name `f#` must be rejected as an invalid identifier; got: {errors:?}"
    );
    assert!(
        compile(script).graph.is_none(),
        "a `#`-containing binding name must fail compilation (no graph)"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// POSITIVE controls — plain / note-prefixed identifiers still compile & render
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_fu3_non_note_binding_name_still_renders() {
    // Positive control: a plain identifier compiles AND renders audible audio.
    let script = r#"
bpm: 120
lead = PolySynth(waveform: #saw)
lead -> out
#test 1bar {
    lead [C3:4 E3:4 G3:4 _:4]
}
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "non-note binding name must compile; got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("should compile");
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, _) = rt.render_offline(4.0 * (60.0 / 120.0));
    let peak = left.iter().fold(0.0_f32, |max, &s| max.max(s.abs()));
    assert!(
        peak > 0.0,
        "non-note instrument should render audible audio, peak={peak}"
    );
}

#[test]
fn test_fu3_note_prefixed_identifiers_still_compile() {
    // Identifiers that merely START with a note letter (or spell longer words)
    // lex as plain identifiers, not Note/RomanNum, and must NOT be rejected.
    // These mirror real corpus names (bass, arp, gate, echo, drone, …).
    for name in ["bass", "arp", "gate", "echo", "drone", "acid", "chords_a"] {
        let script = format!("bpm: 120\n{name} = PolySynth(waveform: #saw)\n{name} -> out\n");
        let res = compile(&script);
        assert!(
            res.diagnostics.iter().all(|d| d.severity != "error"),
            "identifier `{name}` must compile without an FU3 error; got: {:?}",
            res.diagnostics
        );
        assert!(
            res.graph.is_some(),
            "identifier `{name}` must produce a graph"
        );
    }
}
