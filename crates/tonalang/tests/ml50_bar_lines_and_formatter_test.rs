//! Conformance tests for M15.2 (`ML.50`): Bar lines `'|'`, `BarLineMisplaced`, and canonical layout.

use tonalang::{
    formatter::tona_fmt,
    lexer::Lexer,
    parser::Parser,
    types::{DiagnosticCode, TokenType},
};

#[test]
fn test_lexer_emits_bar_line_only_inside_brackets() {
    let source = "lead [x x | x x] > reverb | other";
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");

    let bar_line_count = tokens
        .iter()
        .filter(|t| t.token_type == TokenType::BarLine)
        .count();
    let pipe_char_count = tokens
        .iter()
        .filter(|t| t.token_type == TokenType::PipeChar)
        .count();

    assert_eq!(bar_line_count, 1, "Expected 1 BarLine inside brackets");
    assert_eq!(pipe_char_count, 1, "Expected 1 PipeChar outside brackets");
}

#[test]
fn test_parser_accepts_valid_bar_lines_in_pattern() {
    let source = r#"
bpm: 120
root: C3
scale: #minor
bass = Saw()
bass [F1 ~ _ F1  _ _ C2 _  F1 ~ _ F1  _ _ Eb2 _
    | Db1 ~ _ Db1  _ _ Ab1 _  Db1 ~ _ Db1  _ _ F1 _]
"#;
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(
        !program.body.is_empty(),
        "Valid bar lines must parse into statements: {program:?}"
    );

    let misplaced = parser
        .diagnostics
        .iter()
        .any(|d| d.code == Some(DiagnosticCode::BarLineMisplaced));
    assert!(
        !misplaced,
        "Valid 16-step bars must not emit BarLineMisplaced: {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_parser_accepts_chord_duration_bar_lines() {
    let source = r#"
bpm: 120
pad = Saw()
pad [Fm:1bar | Db:1bar | Ab:1bar | Eb:1bar]
"#;
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(!program.body.is_empty(), "expected non-empty");

    let misplaced = parser
        .diagnostics
        .iter()
        .any(|d| d.code == Some(DiagnosticCode::BarLineMisplaced));
    assert!(
        !misplaced,
        "1bar duration steps must not emit BarLineMisplaced"
    );
}

#[test]
fn test_parser_emits_bar_line_misplaced_when_steps_do_not_sum_to_whole_bars() {
    let source = r#"
bpm: 120
bass = Saw()
bass [F1 ~ _ F1 | Db1 ~ _ Db1]
"#;
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenization must succeed");
    let mut parser = Parser::new(tokens);
    drop(parser.parse());

    let misplaced = parser
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::BarLineMisplaced));
    assert!(
        misplaced.is_some(),
        "Expected BarLineMisplaced diagnostic when steps do not sum to whole bars. Diagnostics: {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_formatter_multi_bar_layout_and_idempotence() {
    let unformatted = "bass [F1 ~ _ F1  _ _ C2 _  F1 ~ _ F1  _ _ Eb2 _ | Db1 ~ _ Db1  _ _ Ab1 _  Db1 ~ _ Db1  _ _ F1 _]";
    let formatted_pass1 = tona_fmt(unformatted);

    // Continuation line must start with | and be aligned under [
    assert!(
        formatted_pass1
            .lines()
            .any(|l| l.trim_start().starts_with('|')),
        "Multi-bar pattern must place second bar on a continuation line starting with '|':\n{formatted_pass1}"
    );

    // Formatter must be idempotent
    let formatted_pass2 = tona_fmt(&formatted_pass1);
    assert_eq!(
        formatted_pass1, formatted_pass2,
        "tona_fmt must be idempotent for multi-bar patterns"
    );
}
