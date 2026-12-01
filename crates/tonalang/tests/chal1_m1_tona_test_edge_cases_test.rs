//! Empirical Edge Case Challenge Suite for Milestone 1:
//! Lexer, Parser, and AST Foundations for `test` and `assert`.

use tonalang::{
    lexer::Lexer,
    parser::Parser,
    types::{Expression, Program, Statement, TokenType},
};

fn parse_program(input: &str) -> (Program, Parser) {
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    (program, parser)
}

fn parse_valid(input: &str) -> Program {
    let (program, parser) = parse_program(input);
    assert!(
        parser.diagnostics.is_empty(),
        "Unexpected parser diagnostics for input:\n{}\nDiagnostics: {:?}",
        input,
        parser.diagnostics
    );
    program
}

/// 1. Verifies duplicate test names across distinct modules resolve unique hierarchical paths.
#[test]
fn test_duplicate_test_names_in_different_module_namespaces() {
    let script = r#"
        module FilterA {
            test "frequency_response" {
                fc = 1000;
                assert(fc == 1000);
            }
        }

        module FilterB {
            test "frequency_response" {
                fc = 2000;
                assert(fc == 2000);
            }
        }

        test "frequency_response" {
            fc = 500;
            assert(fc == 500);
        }
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();

    assert_eq!(tests.len(), 3);
    assert_eq!(tests[0].full_name, "FilterA::frequency_response");
    assert_eq!(tests[0].name, "frequency_response");

    assert_eq!(tests[1].full_name, "FilterB::frequency_response");
    assert_eq!(tests[1].name, "frequency_response");

    assert_eq!(tests[2].full_name, "frequency_response");
    assert_eq!(tests[2].name, "frequency_response");
}

/// 2. Verifies module names with underscores, numbers, and mixed case with test blocks.
#[test]
fn test_complex_module_identifiers_with_tests() {
    let script = r#"
        module DSP_Core_v2_1 {
            module Sub_Osc_303 {
                test "saw_shape_validation" {
                    freq = 110;
                    assert(freq == 110);
                }
            }
        }
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();

    assert_eq!(tests.len(), 1);
    assert_eq!(
        tests[0].full_name,
        "DSP_Core_v2_1::Sub_Osc_303::saw_shape_validation"
    );
}

/// 3. Verifies `assert` and `assert_audio` function calls and argument parsing.
#[test]
fn test_assertion_call_argument_structures() {
    let script = r#"
        test "assertion syntax" {
            // Positional condition only
            assert(x == 10);

            // Positional condition + failure message string
            assert(y >= 20, "y must be at least 20");

            // Positional condition + dynamic failure message
            msg = "dynamic error";
            assert(z != 0, msg);

            // assert_audio with positional track and multiple named DSP metric arguments
            synth = Saw();
            assert_audio(synth, rms: -18db, peak: -0.5db, centroid: 2.5khz);
        }
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].body.len(), 6);

    match &tests[0].body[0] {
        Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args,
                    ..
                },
            ..
        } => {
            assert_eq!(callee, "assert");
            assert_eq!(args.len(), 1);
            assert!(named_args.is_none());
        }
        other => panic!("Expected assert FunctionCall, got {other:?}"),
    }

    match &tests[0].body[1] {
        Statement::ExpressionStatement {
            expression: Expression::FunctionCall { callee, args, .. },
            ..
        } => {
            assert_eq!(callee, "assert");
            assert_eq!(args.len(), 2);
        }
        other => panic!("Expected assert FunctionCall with msg, got {other:?}"),
    }

    match &tests[0].body[5] {
        Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args: Some(named),
                    ..
                },
            ..
        } => {
            assert_eq!(callee, "assert_audio");
            assert_eq!(args.len(), 1);
            assert_eq!(named.len(), 3);
            assert!(named.contains_key("rms"));
            assert!(named.contains_key("peak"));
            assert!(named.contains_key("centroid"));
        }
        other => panic!("Expected assert_audio FunctionCall, got {other:?}"),
    }
}

/// 4. Verifies statement recovery across malformed and valid test blocks.
#[test]
fn test_recovery_across_test_blocks() {
    let script = r#"
        test "broken_block" {
            let = ;
        }
        test "valid_recovered_block" {
            valid_a = 100;
            assert(valid_a == 100);
        }
        top_level = 500;
    "#;

    let mut lexer = Lexer::new(script);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    assert_ne!(parser.diagnostics.len(), 0);

    let tests = program.discover_tests();
    let has_recovered = tests.iter().any(|t| t.name == "valid_recovered_block");
    assert!(
        has_recovered,
        "Should discover valid_recovered_block after synchronization"
    );

    let has_top_level = program.body.iter().any(|s| match s {
        Statement::Declaration { name, .. } => name == "top_level",
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            ..
        } => name == "top_level",
        _ => false,
    });
    assert!(has_top_level, "Should discover top-level declaration");
}

/// 5. Verifies AST exact source location for nested test blocks.
#[test]
fn test_source_locations_nested_tests() {
    let script = "\n\nmodule Outer {\n  test \"inner_test\" {\n    val = 1;\n  }\n}\n";
    let program = parse_valid(script);

    let tests = program.discover_tests();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].loc.line, 4);
    assert_eq!(tests[0].loc.column, 3);
}

/// 6. Verifies lexer token classification across casing and prefixes.
#[test]
fn test_lexer_token_variants_for_test_and_assert() {
    let script = "test TEST Test assert ASSERT Assert test_case assert_eq let_test";
    let mut lexer = Lexer::new(script);
    let tokens = lexer.tokenize().expect("Lexing failed");

    assert_eq!(tokens[0].token_type, TokenType::Test);
    assert_eq!(tokens[1].token_type, TokenType::Test);
    assert_eq!(tokens[2].token_type, TokenType::Test);

    assert_eq!(tokens[3].token_type, TokenType::Assert);
    assert_eq!(tokens[4].token_type, TokenType::Assert);
    assert_eq!(tokens[5].token_type, TokenType::Assert);

    assert_eq!(tokens[6].token_type, TokenType::Ident);
    assert_eq!(tokens[6].value, "test_case");

    assert_eq!(tokens[7].token_type, TokenType::Ident);
    assert_eq!(tokens[7].value, "assert_eq");

    assert_eq!(tokens[8].token_type, TokenType::Ident);
    assert_eq!(tokens[8].value, "let_test");
}

/// 7. Verifies relational `<`, `>`, `<=`, `>=` inside `assert(...)` parse as `BinaryExpression`
///    rather than top-level `Pipe` / `PipeRev` routing operators.
#[test]
fn test_relational_operators_inside_assert_calls() {
    let script = r#"
        test "relational comparisons" {
            low = 80;
            high = 12000;
            assert(low < high, "low must be below high");
            assert(high > low, "high must exceed low");
            assert(low <= 80 && high >= 12000);
        }
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].body.len(), 5);

    for (idx, stmt) in tests[0].body.iter().enumerate().take(5).skip(2) {
        match stmt {
            Statement::ExpressionStatement {
                expression: Expression::FunctionCall { callee, args, .. },
                ..
            } => {
                assert_eq!(callee, "assert");
                assert!(
                    matches!(args[0], Expression::BinaryExpression { .. }),
                    "Argument 0 at statement {idx} should be BinaryExpression, got {:?}",
                    args[0]
                );
            }
            other => panic!("Expected assert FunctionCall at {idx}, got {other:?}"),
        }
    }
}

/// 8. Verifies inner-block error recovery preserves subsequent valid statements inside the SAME test block.
#[test]
fn test_inner_statement_recovery_within_same_test_block() {
    let script = r#"
        test "partial_recovery_suite" {
            before_err = 10;
            let = ;
            after_err = 42;
            assert(after_err == 42);
        }
    "#;

    let (program, parser) = parse_program(script);
    assert!(
        !parser.diagnostics.is_empty(),
        "Malformed statement inside test block must emit diagnostics"
    );

    let tests = program.discover_tests();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "partial_recovery_suite");
    assert!(
        tests[0].body.len() >= 3,
        "Expected valid statements before and after syntax error to be preserved, got {:?}",
        tests[0].body
    );
}

/// 9. Verifies interleaved Unicode `//` line comments between `test` signature tokens
///    and graceful non-panicking rejection of unsupported `/* ... */` block comments.
#[test]
fn test_interleaved_comments_and_unicode_in_test_signature() {
    let script = r#"
        // pre-comment 🎹 日本語
        test
        // mid-comment 1 🔊
        "line_comment_suite"
        // mid-comment 2 🎵
        {
            // inside body
            x = 99; // inline comment
            assert(
                // arg comment
                x == 99
            );
        } // post-brace
        ;
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "line_comment_suite");
    assert_eq!(tests[0].body.len(), 2);

    // Unsupported C-style block comments with non-ASCII characters must return Err cleanly without panic
    let mut bad_lexer = Lexer::new("/* 🎹 */ test \"x\" {}");
    assert!(bad_lexer.tokenize().is_err());

    // ASCII `/* ... */` lexes as operators and must be rejected by parser diagnostics without panic
    let (_, bad_parser) = parse_program("test /* ascii */ \"x\" {}");
    assert!(
        !bad_parser.diagnostics.is_empty(),
        "ASCII /* ... */ between test and name must emit parser diagnostics"
    );
}

/// 10. Verifies deep expression nesting inside a `test` block hits the parser's depth guard cleanly without panicking.
#[test]
fn test_deep_expression_nesting_inside_test_block_no_panic() {
    let open_parens = "(".repeat(80);
    let close_parens = ")".repeat(80);
    let script = format!("test \"deep_expr\" {{ assert({open_parens}1 == 1{close_parens}); }}");

    let (program, parser) = parse_program(&script);
    assert!(
        !parser.diagnostics.is_empty(),
        "Deeply nested parenthesized expression (>32) should report nesting diagnostic"
    );
    let discovered = program.discover_tests();
    assert_eq!(discovered.len(), 1);
}

/// 11. Verifies `tona_fmt` preserves top-level `test` blocks and their discoverability upon re-parse.
#[test]
fn test_formatter_roundtrip_preserves_test_blocks() {
    let script = r#"
bpm: 126

lead = Saw(cutoff: 1.2khz)

test "lead synth validation" {
    cutoff_hz = 1200;
    assert(cutoff_hz == 1200, "cutoff matches 1.2kHz");
}
"#;

    let formatted = tonalang::formatter::tona_fmt(script);
    let program = parse_valid(&formatted);
    let tests = program.discover_tests();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "lead synth validation");
}
