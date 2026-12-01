//! Conformance tests for M15.4 (ML.52): Voice lyric lines, syllable parsing, and diagnostics.

use audio_engine::dsp::vocal_synth::parse_lyric_syllables;
use tonalang::{compile, lexer::Lexer, parser::Parser, types::DiagnosticCode};

#[test]
fn test_parse_lyric_syllables_conformance() {
    let syllables = parse_lyric_syllables("Walk-ing through the ne-on rain");
    assert_eq!(
        syllables,
        vec!["Walk", "ing", "through", "the", "ne", "on", "rain"]
    );

    let syllables2 = parse_lyric_syllables("Search-ing for a mid-night flame");
    assert_eq!(
        syllables2,
        vec!["Search", "ing", "for", "a", "mid", "night", "flame"]
    );

    let melisma = parse_lyric_syllables("rain _ _");
    assert_eq!(melisma, vec!["rain", "_", "_"]);
}

#[test]
fn test_voice_lyric_matching_compiles_cleanly() {
    let source = r#"
bpm: 124
root: F3
scale: #minor
lead = Voice(voice: #nova)
lead [Ab3:2 C4:2 C4:2 Bb3:2  Ab3:2 F3:2 Ab3:4
    | Ab3:2 C4:2 Db4:2 C4:2  Ab3:2 F3:2 Ab3:4]
    """
    Walk-ing through the ne-on rain
    Search-ing for a mid-night flame
    """
"#;
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(!program.body.is_empty(), "Program must parse: {program:?}");

    let has_count_mismatch = parser
        .diagnostics
        .iter()
        .any(|d| d.code == Some(DiagnosticCode::LyricCountMismatch));
    let has_lyric_without_voice = parser
        .diagnostics
        .iter()
        .any(|d| d.code == Some(DiagnosticCode::LyricWithoutVoice));

    assert!(
        !has_count_mismatch,
        "Matching syllables and notes must not emit LyricCountMismatch: {:?}",
        parser.diagnostics
    );
    assert!(
        !has_lyric_without_voice,
        "Voice track must not emit LyricWithoutVoice: {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_voice_lyric_count_mismatch_emits_diagnostic() {
    let source = r#"
bpm: 124
root: F3
scale: #minor
lead = Voice(voice: #nova)
lead [Ab3:2 C4:2 C4:2 Bb3:2  Ab3:2 F3:2 Ab3:4
    | Ab3:2 C4:2 Db4:2 C4:2  Ab3:4 Ab3:4]
    """
    Walk-ing through the ne-on rain
    Search-ing for a mid-night flame
    """
"#;
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");
    let mut parser = Parser::new(tokens);
    drop(parser.parse());

    let mismatch = parser
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::LyricCountMismatch));
    assert!(
        mismatch.is_some(),
        "Expected LyricCountMismatch diagnostic when bar 2 has 6 notes but 7 syllables. Found: {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_lyric_without_voice_emits_diagnostic() {
    let source = r#"
bpm: 120
bass = Saw()
bass [C3:4 E3:4 G3:4 C4:4] "la la la la"
"#;
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");
    let mut parser = Parser::new(tokens);
    drop(parser.parse());

    let diag = parser
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::LyricWithoutVoice));
    assert!(
        diag.is_some(),
        "Expected LyricWithoutVoice when lyric follows a Saw track. Found: {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_voice_model_flm_missing_emits_model_not_installed() {
    // SAFETY: Test-scoped environment variable override to simulate an absent model directory.
    unsafe {
        std::env::set_var("FLM_MODEL_DIR", "target/nonexistent_flm_model_dir_12345");
    }

    let source = r#"
lead = Voice(voice: #nova, model: #flm)
"#;
    let res = compile(source);

    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::ModelNotInstalled));

    assert!(
        diag.is_some(),
        "Expected ModelNotInstalled diagnostic when FLM_MODEL_DIR holds no model. Diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_sung_by_construction_note_lyric_pairing_renders_exact_pitches_within_15_cents() {
    use audio_engine::pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin};
    use tonalang::runtime::AudioRuntime;

    let source = r#"
bpm: 120
root: F3
scale: #minor
vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.01)

#verse 2bars {
    vox [F3:4 Ab3:4 C4:4 Bb3:4 | Ab3:4 G3:4 F3:4 C4:4]
        """
        Walk-ing through rain
        Hold the sig-nal
        """
}

song {
    #verse
}
"#;
    let res = compile(source);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = res.graph.expect("Graph must compile");
    let vox_node = graph.nodes.get("vox").expect("vox node must exist");
    assert_eq!(
        vox_node
            .params
            .get("voice_base_midi")
            .and_then(|v| v.as_f64()),
        Some(-1.0),
        "vox node must be marked pre-pitched (voice_base_midi == -1.0)"
    );

    let sr = 44_100.0f32;
    let mut rt = AudioRuntime::new(sr);
    rt.load_graph(graph, false);
    let (mono, _) = rt.render_offline(4.0);

    let expected_notes = [
        (0.0f32, 0.50f32, 53u8, "Walk"),
        (0.50, 1.00, 56, "ing"),
        (1.00, 1.50, 60, "through"),
        (1.50, 2.00, 58, "rain"),
        (2.00, 2.50, 56, "Hold"),
        (2.50, 3.00, 55, "the"),
        (3.00, 3.50, 53, "sig"),
    ];
    for &(start_s, end_s, midi, label) in &expected_notes {
        let target_hz = 440.0 * 2.0f32.powf((f32::from(midi) - 69.0) / 12.0);
        let w0 = ((start_s + 0.10) * sr) as usize;
        let w1 = ((end_s - 0.08) * sr) as usize;
        let seg = &mono[w0..w1];
        let rms = (seg.iter().map(|&x| x * x).sum::<f32>() / seg.len() as f32).sqrt();
        assert!(
            rms > 0.01,
            "Expected audible sung syllable '{label}', rms={rms}"
        );
        let detected = detect_pitch_yin(seg, sr, 70.0, 600.0, DEFAULT_YIN_THRESHOLD)
            .expect("YIN should detect sung pitch");
        let cents_err = (1200.0 * (detected / target_hz).log2()).abs();
        assert!(
            cents_err <= 15.0,
            "Syllable '{label}' expected {target_hz:.2} Hz (±15 cents), got {detected:.2} Hz ({cents_err:.2} cents)"
        );
    }
}
