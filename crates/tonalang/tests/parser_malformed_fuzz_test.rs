//! Adversarial and malformed-input resilience tests for `tonalang::parser`.
//!
//! Ensures that arbitrary, deeply nested, truncated, or syntactically invalid
//! `Tona` source strings never cause panics or stack overflows.

use tonalang::{
    compile,
    lexer::Lexer,
    parser::{MAX_EXPRESSION_NESTING_DEPTH, NESTING_LIMIT_DIAGNOSTIC, Parser},
};

fn lex_and_parse(input: &str) {
    let mut lexer = Lexer::new(input);
    match lexer.tokenize() {
        Ok(tokens) => {
            let mut parser = Parser::new(tokens);
            std::hint::black_box(parser.parse());
        }
        Err(lex_err) => {
            assert!(!lex_err.is_empty(), "Lexer error message must not be empty");
        }
    }
    std::hint::black_box(compile(input));
}

#[test]
fn test_parser_resilience_on_malformed_and_truncated_inputs() {
    let adversarial_inputs: &[&str] = &[
        "",
        "   \t\n\r  ",
        "// only a comment",
        "/* unclosed block comment",
        "let",
        "x =",
        "x = ;",
        "x = 1 +",
        "x = (1 + 2",
        "x = [1, 2, 3",
        "x = { a: 1, b:",
        "s = \"unterminated string literal",
        "s = \"escaped \\\" quote unclosed",
        "synth(",
        "synth().",
        "synth().note(",
        "synth().note(\"C4\").",
        "track \"Lead\" {",
        "track \"Lead\" { synth().out() ",
        "fn foo(a, b",
        "fn foo() {",
        "if true {",
        "if true { 1 } else {",
        "for i in 0..10 {",
        "match x {",
        "match x { 1 =>",
        ">>>",
        "<<<",
        "|||",
        "&&&",
        "=== !==",
        "1 / 0",
        "1 % 0",
        "0..0..0",
        "...",
        ":::",
        "(((((1)))))",
        "[[[[[1]]]]]",
        "{{{{{1}}}}}",
        "a = [1, [2, [3, [4, [5, [6, [7, [8]]]]]]]];",
        "synth() |> filter(1000.0) |> reverb(0.5) |>",
        "@tempo(",
        "@tempo(128.0",
        "pattern(\"c4 [e4 g4] <a4",
    ];

    for (idx, input) in adversarial_inputs.iter().enumerate() {
        let result = std::panic::catch_unwind(|| lex_and_parse(input));
        assert!(
            result.is_ok(),
            "Parser panicked on adversarial input #{idx}: {input:?}"
        );
    }
}

/// Stack size (bytes) of the thread that parses nested input: half of Rust's default 2 MiB test
/// thread stack, so the parser must keep a 2x safety margin even in unoptimized debug builds.
const REDUCED_PARSER_STACK_BYTES: usize = 1024 * 1024;

/// Nesting depth far beyond [`MAX_EXPRESSION_NESTING_DEPTH`] that must be rejected cleanly.
const ADVERSARIAL_NESTING_DEPTH: usize = MAX_EXPRESSION_NESTING_DEPTH * 4;

fn nested_parentheses(depth: usize) -> String {
    let mut nested = String::with_capacity(depth * 2 + 4);
    nested.push_str(&"(".repeat(depth));
    nested.push_str("42.0");
    nested.push_str(&")".repeat(depth));
    nested
}

fn parse_diagnostics_on_reduced_stack(input: String) -> Vec<String> {
    std::thread::Builder::new()
        .stack_size(REDUCED_PARSER_STACK_BYTES)
        .spawn(move || {
            let tokens = Lexer::new(&input)
                .tokenize()
                .expect("nested parentheses must lex");
            let mut parser = Parser::new(tokens);
            parser.parse();
            let _compiled = compile(&input);
            parser
                .diagnostics
                .iter()
                .map(|d| d.message.to_string())
                .collect()
        })
        .expect("spawn reduced-stack parser thread")
        .join()
        .expect("parser must not overflow a reduced stack")
}

#[test]
fn test_parser_resilience_on_deeply_nested_expressions() {
    // The deepest accepted nesting parses without diagnostics on half the default stack.
    let deepest_valid =
        parse_diagnostics_on_reduced_stack(nested_parentheses(MAX_EXPRESSION_NESTING_DEPTH - 1));
    assert!(
        deepest_valid.is_empty(),
        "nesting depth {} must parse cleanly, got {deepest_valid:?}",
        MAX_EXPRESSION_NESTING_DEPTH - 1
    );

    // Adversarial nesting is rejected with a diagnostic instead of overflowing the stack.
    let adversarial =
        parse_diagnostics_on_reduced_stack(nested_parentheses(ADVERSARIAL_NESTING_DEPTH));
    assert!(
        adversarial
            .iter()
            .any(|message| message.contains(NESTING_LIMIT_DIAGNOSTIC)),
        "nesting depth {ADVERSARIAL_NESTING_DEPTH} must report the nesting limit, got {adversarial:?}"
    );
}
