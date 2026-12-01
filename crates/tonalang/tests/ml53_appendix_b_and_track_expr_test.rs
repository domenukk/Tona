//! Conformance tests for M15.5 (ML.53 & ML.54): Appendix B rewrites and track (expression) content statements.

use tonalang::{
    formatter::tona_fmt_fix,
    lexer::Lexer,
    parser::Parser,
    types::{Expression, Statement},
};

#[test]
fn test_fix_velocity_tuples() {
    let input = "lead [[C3, 0.8] ~]";
    let fixed = tona_fmt_fix(input);
    assert!(
        fixed.contains("C3@0.8"),
        "Velocity tuple [[C3, 0.8] ~] must rewrite to C3@0.8, got:\n{fixed}"
    );

    let input2 = "lead [C3, 0.8]";
    let fixed2 = tona_fmt_fix(input2);
    assert!(
        fixed2.contains("C3@0.8"),
        "Single velocity tuple [C3, 0.8] must rewrite to C3@0.8, got:\n{fixed2}"
    );
}

#[test]
fn test_fix_hold_parameter() {
    let input = "lead [pat, hold: 2bars]";
    let fixed = tona_fmt_fix(input);
    assert!(
        fixed.contains("pat * 2"),
        "[pat, hold: 2bars] must rewrite to pat * 2, got:\n{fixed}"
    );

    let input2 = "lead [F4, hold: 3]";
    let fixed2 = tona_fmt_fix(input2);
    assert!(
        fixed2.contains("F4:3"),
        "[F4, hold: 3] must rewrite to F4:3, got:\n{fixed2}"
    );
}

#[test]
fn test_fix_track_play_and_chords() {
    let input = "lead.play(riff)";
    let fixed = tona_fmt_fix(input);
    assert!(
        fixed.contains("lead riff"),
        "lead.play(riff) must rewrite to lead riff, got:\n{fixed}"
    );

    let input2 = "keys.chords(prog)";
    let fixed2 = tona_fmt_fix(input2);
    assert!(
        fixed2.contains("keys prog"),
        "keys.chords(prog) must rewrite to keys prog, got:\n{fixed2}"
    );

    let input3 = "lead.play([C3 E3 G3])";
    let fixed3 = tona_fmt_fix(input3);
    assert!(
        fixed3.contains("lead [C3 E3 G3]"),
        "lead.play([C3 E3 G3]) must rewrite to lead [C3 E3 G3], got:\n{fixed3}"
    );
}

#[test]
fn test_fix_voice_and_tts() {
    let input = r#"lead = Voice("words", voice: #nova, model: #tts)"#;
    let fixed = tona_fmt_fix(input);
    assert!(
        !fixed.contains("\"words\""),
        "Legacy text inside Voice(...) constructor must be stripped, got:\n{fixed}"
    );
    assert!(
        fixed.contains("#flm"),
        "Legacy model: #tts must rewrite to #flm, got:\n{fixed}"
    );
}

#[test]
fn test_fix_pitch_lock_pipeline() {
    let input = "lead > PitchLock(#scale)";
    let fixed = tona_fmt_fix(input);
    assert!(
        fixed.contains("lead.pitch_lock(#scale)"),
        "lead > PitchLock(#scale) must rewrite to lead.pitch_lock(#scale), got:\n{fixed}"
    );
}

#[test]
fn test_track_expression_content_statement() {
    let source = r#"
lead = Saw()
riff = [C3 _ Eb3 G3]
lead (riff + 1octave).reverse().every(4, riff.fast(2))
"#;
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(
        parser.diagnostics.is_empty(),
        "parse diagnostics: {:?}",
        parser.diagnostics
    );

    // The third statement should desugar to a MethodCall on 'lead' calling 'play' with the parenthesized expression
    let has_lead_play = program.body.iter().any(|stmt| match stmt {
        Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    object,
                    method,
                    args,
                    ..
                },
            ..
        } => {
            method == "play"
                && matches!(object.as_ref(), Expression::Identifier { name, .. } if name == "lead")
                && !args.is_empty()
        }
        _ => false,
    });

    assert!(
        has_lead_play,
        "track (expression) must parse as lead.play(...) call. AST: {:?}",
        program.body
    );
}
