//! Milestone 1 Integration Test Suite: Lexer, Parser & AST Foundations for `vibe test`.

use tonalang::{
    compile,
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

fn parse_str(input: &str) -> Vec<Statement> {
    let (program, parser) = parse_program(input);
    assert!(
        parser.diagnostics.is_empty(),
        "Parser diagnostics: {:?}",
        parser.diagnostics
    );
    program.body
}

/// Verifies recursive test discovery across top-level and nested module scopes.
#[test]
fn test_program_discover_tests_hierarchical() {
    let script = r#"
        test "top_level_1" {
            x = 1;
        }

        module AudioDSP {
            test "module_test_1" {
                y = 2;
            }

            module SubFilters {
                test "deep_test_1" {
                    z = 3;
                }
            }
        }

        test "top_level_2" {
            w = 4;
        }
    "#;

    let (program, parser) = parse_program(script);
    assert!(
        parser.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        parser.diagnostics
    );

    let discovered = program.discover_tests();
    assert_eq!(discovered.len(), 4);

    assert_eq!(discovered[0].full_name, "top_level_1");
    assert_eq!(discovered[0].name, "top_level_1");

    assert_eq!(discovered[1].full_name, "AudioDSP::module_test_1");
    assert_eq!(discovered[1].name, "module_test_1");

    assert_eq!(discovered[2].full_name, "AudioDSP::SubFilters::deep_test_1");
    assert_eq!(discovered[2].name, "deep_test_1");

    assert_eq!(discovered[3].full_name, "top_level_2");
    assert_eq!(discovered[3].name, "top_level_2");
}

/// Verifies that in normal compilation/render mode, `test` blocks are skipped
/// and do not cause errors or pollute the audio graph.
#[test]
fn test_normal_compilation_ignores_test_blocks() {
    let script = r#"
        bpm: 120
        lead = Saw(cutoff: 1khz)

        test "lead cutoff validation" {
            assert(lead.cutoff == 1000)
        }

        #main 2bars {
            lead [C3 E3 G3 B3]
        }

        test "tempo check" {
            assert(bpm == 120)
        }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should be generated");
    assert!(graph.nodes.contains_key("lead"));
    assert_ne!(graph.events.len(), 0);
}

/// Verifies Serde serialization and deserialization roundtrip for `Statement::TestBlock`.
#[test]
fn test_ast_serde_roundtrip_test_block() {
    let script = r#"
        test "serde roundtrip" {
            a = 10;
            assert(a > 5);
        }
    "#;

    let (program, parser) = parse_program(script);
    assert_eq!(parser.diagnostics.len(), 0);

    let json = serde_json::to_string(&program).expect("Serialization failed");
    let deserialized: Program = serde_json::from_str(&json).expect("Deserialization failed");

    assert_eq!(program, deserialized);
}

/// Verifies source location tracking in `Statement::TestBlock`.
#[test]
fn test_source_location_tracking_in_test_block() {
    let script = "\n\n  test \"located test\" {\n    val = 42;\n  }\n";
    let (program, parser) = parse_program(script);
    assert_eq!(parser.diagnostics.len(), 0);

    assert_eq!(program.body.len(), 1);
    match &program.body[0] {
        Statement::TestBlock { loc, body, .. } => {
            assert_eq!(loc.line, 3);
            assert_eq!(loc.column, 3);

            assert_eq!(body.len(), 1);
            match &body[0] {
                Statement::Declaration { loc: decl_loc, .. }
                | Statement::Assignment { loc: decl_loc, .. } => {
                    assert_eq!(decl_loc.line, 4);
                }
                other => panic!("Expected Declaration/Assignment, got {other:?}"),
            }
        }
        other => panic!("Expected TestBlock, got {other:?}"),
    }
}

/// Verifies parsing a standard top-level test block with a string literal name.
#[test]
fn test_parse_top_level_test_block_string_name() {
    let input = r#"
        test "808 sub kick tuning" {
            kick_freq = 45;
            assert(kick_freq > 30);
        }
    "#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::TestBlock { name, body, loc } => {
            assert_eq!(name, "808 sub kick tuning");
            assert_eq!(body.len(), 2);
            assert_eq!(loc.line, 2);

            match &body[0] {
                Statement::Declaration { name, .. } => assert_eq!(name, "kick_freq"),
                Statement::Assignment {
                    target: Expression::Identifier { name, .. },
                    ..
                } => assert_eq!(name, "kick_freq"),
                other => panic!("Expected Declaration/Assignment, got {other:?}"),
            }

            match &body[1] {
                Statement::ExpressionStatement { expression, .. } => match expression {
                    Expression::FunctionCall { callee, args, .. } => {
                        assert_eq!(callee, "assert");
                        assert_eq!(args.len(), 1);
                    }
                    other => panic!("Expected FunctionCall, got {other:?}"),
                },
                other => panic!("Expected ExpressionStatement, got {other:?}"),
            }
        }
        other => panic!("Expected TestBlock, got {other:?}"),
    }
}

/// Verifies parsing a test block with a bare identifier name.
#[test]
fn test_parse_top_level_test_block_identifier_name() {
    let input = r"
        test basic_filter_resonance {
            res = 0.85;
        }
    ";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::TestBlock { name, body, .. } => {
            assert_eq!(name, "basic_filter_resonance");
            assert_eq!(body.len(), 1);
        }
        other => panic!("Expected TestBlock, got {other:?}"),
    }
}

/// Verifies optional trailing semicolon after test block.
#[test]
fn test_parse_test_block_trailing_semicolon() {
    let input = r#"test "trailing semi" { let x = 1; };"#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::TestBlock { name, body, .. } => {
            assert_eq!(name, "trailing semi");
            assert_eq!(body.len(), 1);
        }
        other => panic!("Expected TestBlock, got {other:?}"),
    }
}

/// Verifies parsing empty test blocks with and without semicolons.
#[test]
fn test_parse_empty_test_blocks() {
    let input = r#"
        test "empty 1" {}
        test "empty 2" {};
        test empty_ident {}
    "#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 3);

    for (i, stmt) in stmts.iter().enumerate() {
        match stmt {
            Statement::TestBlock { body, .. } => {
                assert!(body.is_empty(), "Test block {i} should be empty");
            }
            other => panic!("Expected TestBlock at {i}, got {other:?}"),
        }
    }
}

/// Verifies parsing multiple top-level test blocks sequentially.
#[test]
fn test_parse_multiple_test_blocks() {
    let input = r#"
        test "unit 1" { let a = 1; }
        test "unit 2" { let b = 2; }
        test "unit 3" { let c = 3; }
    "#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 3);
    let names: Vec<&str> = stmts
        .iter()
        .filter_map(|s| match s {
            Statement::TestBlock { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, vec!["unit 1", "unit 2", "unit 3"]);
}

/// Verifies parsing test blocks nested inside `module Name { ... }`.
#[test]
fn test_parse_module_nested_test_block() {
    let input = r#"
        module SoundDSP {
            base_freq = 440;
            test "sub_osc_phase" {
                phase = 0.0;
                assert(phase == 0.0);
            }
        }
    "#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::ModuleDef { name, body, .. } => {
            assert_eq!(name, "SoundDSP");
            assert_eq!(body.len(), 2);
            match &body[1] {
                Statement::TestBlock { name, body, .. } => {
                    assert_eq!(name, "sub_osc_phase");
                    assert_eq!(body.len(), 2);
                }
                other => panic!("Expected nested TestBlock, got {other:?}"),
            }
        }
        other => panic!("Expected ModuleDef, got {other:?}"),
    }
}

/// Verifies multi-level module hierarchy with nested test blocks.
#[test]
fn test_parse_deeply_nested_module_test_blocks() {
    let input = r#"
        module Studio {
            module Effects {
                module Reverb {
                    test "rt60 decay" {
                        decay = 2.5;
                    }
                }
            }
        }
    "#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::ModuleDef { name, body, .. } => {
            assert_eq!(name, "Studio");
            match &body[0] {
                Statement::ModuleDef { name, body, .. } => {
                    assert_eq!(name, "Effects");
                    match &body[0] {
                        Statement::ModuleDef { name, body, .. } => {
                            assert_eq!(name, "Reverb");
                            match &body[0] {
                                Statement::TestBlock { name, body, .. } => {
                                    assert_eq!(name, "rt60 decay");
                                    assert_eq!(body.len(), 1);
                                }
                                other => panic!("Expected TestBlock, got {other:?}"),
                            }
                        }
                        other => panic!("Expected ModuleDef, got {other:?}"),
                    }
                }
                other => panic!("Expected ModuleDef, got {other:?}"),
            }
        }
        other => panic!("Expected ModuleDef, got {other:?}"),
    }
}

/// Verifies recursive test blocks (test inside test).
#[test]
fn test_parse_nested_test_blocks() {
    let input = r#"
        test "outer suite" {
            test "inner case" {
                val = 10;
            }
        }
    "#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::TestBlock { name, body, .. } => {
            assert_eq!(name, "outer suite");
            assert_eq!(body.len(), 1);
            match &body[0] {
                Statement::TestBlock { name, body, .. } => {
                    assert_eq!(name, "inner case");
                    assert_eq!(body.len(), 1);
                }
                other => panic!("Expected inner TestBlock, got {other:?}"),
            }
        }
        other => panic!("Expected TestBlock, got {other:?}"),
    }
}

/// Verifies identifier elasticity: `test` and `assert` can be used as variable names,
/// function parameters, and in arithmetic expressions without colliding with keywords.
#[test]
fn test_identifier_collision_avoidance_test_and_assert() {
    let input = r"
        test = 100;
        assert = 200;
        check = test + assert;
        fn calculate(test, assert) {
            return test * assert;
        }
    ";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 4);

    match &stmts[0] {
        Statement::Declaration { name, .. } => assert_eq!(name, "test"),
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            ..
        } => assert_eq!(name, "test"),
        other => panic!("Expected Declaration/Assignment, got {other:?}"),
    }

    match &stmts[1] {
        Statement::Declaration { name, .. } => assert_eq!(name, "assert"),
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            ..
        } => assert_eq!(name, "assert"),
        other => panic!("Expected Declaration/Assignment, got {other:?}"),
    }

    match &stmts[2] {
        Statement::Declaration {
            name,
            init: Some(Expression::BinaryExpression { left, right, .. }),
            ..
        } => {
            assert_eq!(name, "check");
            match (left.as_ref(), right.as_ref()) {
                (
                    Expression::Identifier {
                        name: left_name, ..
                    },
                    Expression::Identifier {
                        name: right_name, ..
                    },
                ) => {
                    assert_eq!(left_name, "test");
                    assert_eq!(right_name, "assert");
                }
                other => panic!("Expected Identifier references, got {other:?}"),
            }
        }
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            value: Expression::BinaryExpression { left, right, .. },
            ..
        } => {
            assert_eq!(name, "check");
            match (left.as_ref(), right.as_ref()) {
                (
                    Expression::Identifier {
                        name: left_name, ..
                    },
                    Expression::Identifier {
                        name: right_name, ..
                    },
                ) => {
                    assert_eq!(left_name, "test");
                    assert_eq!(right_name, "assert");
                }
                other => panic!("Expected Identifier references, got {other:?}"),
            }
        }
        other => panic!("Expected Declaration/Assignment with BinaryExpression, got {other:?}"),
    }

    match &stmts[3] {
        Statement::FunctionDef { name, params, .. } => {
            assert_eq!(name, "calculate");
            assert_eq!(params, &["test", "assert"]);
        }
        other => panic!("Expected FunctionDef, got {other:?}"),
    }
}

/// Verifies member access, method calls, and object literal keys using `test` and `assert`.
#[test]
fn test_member_access_and_object_literal_elasticity() {
    let input = r"
        cfg = { test: 1, assert: 2 };
        val1 = synth.test;
        val2 = synth.assert();
    ";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 3);
}

/// Verifies parsing assertion function calls (`assert` and `assert_audio`).
#[test]
fn test_parse_assertion_calls() {
    let input = r#"
        assert(x > 0)
        assert(x == 10, "value must be 10")
        assert_audio(lead, rms: -18db, centroid: 2khz)
    "#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 3);

    match &stmts[0] {
        Statement::ExpressionStatement {
            expression: Expression::FunctionCall { callee, args, .. },
            ..
        } => {
            assert_eq!(callee, "assert");
            assert_eq!(args.len(), 1);
        }
        other => panic!("Expected assert FunctionCall, got {other:?}"),
    }

    match &stmts[1] {
        Statement::ExpressionStatement {
            expression: Expression::FunctionCall { callee, args, .. },
            ..
        } => {
            assert_eq!(callee, "assert");
            assert_eq!(args.len(), 2);
        }
        other => panic!("Expected assert FunctionCall with message, got {other:?}"),
    }

    match &stmts[2] {
        Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args: Some(named_args),
                    ..
                },
            ..
        } => {
            assert_eq!(callee, "assert_audio");
            assert_eq!(args.len(), 1);
            assert_eq!(named_args.len(), 2);
            assert!(named_args.contains_key("rms"));
            assert!(named_args.contains_key("centroid"));
        }
        other => panic!("Expected assert_audio FunctionCall with named_args, got {other:?}"),
    }
}

/// Verifies error diagnostic when test name is missing.
fn tokenize_lenient(input: &str) -> Vec<tonalang::types::Token> {
    let mut lexer = Lexer::new(input);
    lexer.tokenize().expect("tokenization must succeed")
}

#[test]
fn test_parse_negative_missing_test_name() {
    let inputs = ["test { let x = 1; }", "test ;", "test"];

    for input in &inputs {
        let tokens = tokenize_lenient(input);
        let mut parser = Parser::new(tokens);
        drop(parser.parse());

        assert!(
            !parser.diagnostics.is_empty(),
            "Expected diagnostic error for missing test name in '{input}'"
        );
        let has_expected_msg = parser.diagnostics.iter().any(|d| {
            d.message
                .contains("Expected test name string or identifier")
        });
        assert!(
            has_expected_msg,
            "Diagnostic should mention expected test name: {:?}",
            parser.diagnostics
        );
    }
}

/// Verifies error diagnostic when opening '{' is missing.
#[test]
fn test_parse_negative_missing_opening_brace() {
    let input = "test \"missing lbrace\" let x = 1; }";
    let tokens = tokenize_lenient(input);
    let mut parser = Parser::new(tokens);
    drop(parser.parse());

    assert!(
        !parser.diagnostics.is_empty(),
        "Expected diagnostic error for missing '{{'"
    );
    let has_expected_msg = parser
        .diagnostics
        .iter()
        .any(|d| d.message.contains("Expected '{' before test body"));
    assert!(
        has_expected_msg,
        "Diagnostic should mention expected '{{': {:?}",
        parser.diagnostics
    );
}

/// Verifies error diagnostic when closing '}' is missing.
#[test]
fn test_parse_negative_unclosed_brace() {
    let input = "test \"unclosed test\" { let x = 1;";
    let tokens = tokenize_lenient(input);
    let mut parser = Parser::new(tokens);
    drop(parser.parse());

    assert!(
        !parser.diagnostics.is_empty(),
        "Expected diagnostic error for unclosed test block"
    );
    let has_expected_msg = parser
        .diagnostics
        .iter()
        .any(|d| d.message.contains("Expected '}' after test body"));
    assert!(
        has_expected_msg,
        "Diagnostic should mention expected '}}': {:?}",
        parser.diagnostics
    );
}

/// Verifies parser synchronization when statements inside test body are malformed,
/// recovering to parse subsequent test blocks and top-level statements.
#[test]
fn test_parse_negative_malformed_statement_inside_test_body() {
    let input = r#"
        test "broken_test" {
            let = 5;
        }
        test "recovered_test" {
            z = 100;
        }
        top_level_valid = 200;
    "#;
    let tokens = tokenize_lenient(input);
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    assert!(
        !parser.diagnostics.is_empty(),
        "Expected diagnostic error for 'let = 5;'"
    );

    let has_recovered_test = program.body.iter().any(|s| match s {
        Statement::TestBlock { name, .. } => name == "recovered_test",
        _ => false,
    });
    assert!(
        has_recovered_test,
        "Parser should recover and parse 'recovered_test'"
    );

    let has_top_level = program.body.iter().any(|s| match s {
        Statement::Declaration { name, .. } => name == "top_level_valid",
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            ..
        } => name == "top_level_valid",
        _ => false,
    });
    assert!(
        has_top_level,
        "Parser should recover and parse 'top_level_valid'"
    );
}

/// Verifies parser synchronization with multiple malformed statements and zero panics.
#[test]
fn test_parse_negative_multiple_malformed_statements_no_panic() {
    let input = r#"
        test "bad syntax 1" {
            let = ;
            !!! invalid tokens !!!;
            a = 1;
        }
        test "bad syntax 2" {
            module { }
            b = 2;
        }
        test "good test" {
            c = 3;
        }
    "#;
    let tokens = tokenize_lenient(input);
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    assert_ne!(parser.diagnostics.len(), 0);
    assert_ne!(program.body.len(), 0);
}

/// Verifies lexical tokenization of `test` and `assert` keywords across various casings.
#[test]
fn test_lexer_tokenization_of_test_and_assert() {
    let input = "test TEST assert ASSERT Test Assert";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Tokenize failed");

    assert_eq!(tokens.len(), 7); // 6 tokens + EOF
    assert_eq!(tokens[0].token_type, TokenType::Test);
    assert_eq!(tokens[1].token_type, TokenType::Test);
    assert_eq!(tokens[2].token_type, TokenType::Assert);
    assert_eq!(tokens[3].token_type, TokenType::Assert);
    assert_eq!(tokens[4].token_type, TokenType::Test);
    assert_eq!(tokens[5].token_type, TokenType::Assert);
    assert_eq!(tokens[6].token_type, TokenType::Eof);
}
