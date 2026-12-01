use alloc::{string::ToString, vec, vec::Vec};

use crate::{
    lexer::Lexer,
    parser::{Parser, TIE_GLYPH},
    types::{CompactIdent, Expression, Statement},
};

fn parse_str(input: &str) -> Vec<Statement> {
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(
        parser.diagnostics.is_empty(),
        "Parser diagnostics: {:?}",
        parser.diagnostics
    );
    program.body
}

/// Asserts `stmt` is a bare `name = value` binding, which parses as an `Assignment` to an identifier.
fn assert_bare_binding<'a>(stmt: &'a Statement, expected: &str) -> &'a Expression {
    match stmt {
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            value,
            ..
        } => {
            assert_eq!(name, expected);
            value
        }
        other => panic!("Expected bare binding `{expected} = ...`, got {other:?}"),
    }
}

#[test]
fn test_parse_module_def() {
    let input = "module Drums { preset Kick = Saw(); }";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::ModuleDef { name, body, .. } => {
            assert_eq!(name, "Drums");
            assert_eq!(body.len(), 1);
            assert!(matches!(body[0], Statement::PresetDef { .. }));
        }
        other => panic!("Expected ModuleDef, got {other:?}"),
    }
}

#[test]
fn test_parse_nested_modules() {
    let input = r"
            module Audio {
                module Synth {
                    preset Lead = Saw();
                }
            }
        ";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::ModuleDef { name, body, .. } => {
            assert_eq!(name, "Audio");
            assert_eq!(body.len(), 1);
            match &body[0] {
                Statement::ModuleDef {
                    name: inner_name,
                    body: inner_body,
                    ..
                } => {
                    assert_eq!(inner_name, "Synth");
                    assert_eq!(inner_body.len(), 1);
                }
                other => panic!("Expected inner ModuleDef, got {other:?}"),
            }
        }
        other => panic!("Expected outer ModuleDef, got {other:?}"),
    }
}

#[test]
fn test_parse_use_statements() {
    // use Module
    let stmts = parse_str("use Drums;");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::Identifier {
                    name: CompactIdent::new("Drums"),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert!(alias.is_none());
        }
        other => panic!("Expected Use, got {other:?}"),
    }

    // use Module as D
    let stmts = parse_str("use Drums as D;");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::Identifier {
                    name: CompactIdent::new("Drums"),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert_eq!(alias.as_deref(), Some("D"));
        }
        other => panic!("Expected Use, got {other:?}"),
    }

    // use "path/to/mod.tona" as M
    let stmts = parse_str(r#"use "path/to/mod.tona" as M;"#);
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::StringLiteral {
                    value: "path/to/mod.tona".to_string(),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert_eq!(alias.as_deref(), Some("M"));
        }
        other => panic!("Expected Use, got {other:?}"),
    }

    // use #lofi
    let stmts = parse_str("use #lofi;");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::Use { source, .. } => {
            assert_eq!(
                *source,
                Expression::SymbolTag {
                    tag: "#lofi".to_string(),
                    loc: source.location().clone()
                }
            );
        }
        other => panic!("Expected Use, got {other:?}"),
    }
}

#[test]
fn test_parse_use_selective_imports() {
    let input = "use { kick, snare as s, hihat } from Drums;";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::Use {
            source,
            items: Some(items),
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::Identifier {
                    name: CompactIdent::new("Drums"),
                    loc: source.location().clone()
                }
            );
            assert!(alias.is_none());
            assert_eq!(items.len(), 3);
            assert_eq!(items[0].name, "kick");
            assert_eq!(items[0].alias, None);
            assert_eq!(items[1].name, "snare");
            assert_eq!(items[1].alias.as_deref(), Some("s"));
            assert_eq!(items[2].name, "hihat");
            assert_eq!(items[2].alias, None);
        }
        other => panic!("Expected Use with items, got {other:?}"),
    }

    // Selective import from path string
    let input2 = r#"use { a, b as c } from "lib.tona";"#;
    let stmts2 = parse_str(input2);
    assert_eq!(stmts2.len(), 1);
    match &stmts2[0] {
        Statement::Use {
            source,
            items: Some(items),
            ..
        } => {
            assert_eq!(
                *source,
                Expression::StringLiteral {
                    value: "lib.tona".to_string(),
                    loc: source.location().clone()
                }
            );
            assert_eq!(items.len(), 2);
        }
        other => panic!("Expected Use from string, got {other:?}"),
    }
}

#[test]
fn test_parse_use_sample_pack() {
    let input = r#"use sample_pack "trap", from: "https://packs.io/trap.zip";"#;
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::UseSamplePack { name, source, .. } => {
            assert_eq!(name, "trap");
            assert_eq!(source, "https://packs.io/trap.zip");
        }
        other => panic!("Expected UseSamplePack, got {other:?}"),
    }

    // with url: keyword
    let input2 = r#"use sample_pack "lofi", url: "packs/lofi";"#;
    let stmts2 = parse_str(input2);
    assert_eq!(stmts2.len(), 1);
    match &stmts2[0] {
        Statement::UseSamplePack { name, source, .. } => {
            assert_eq!(name, "lofi");
            assert_eq!(source, "packs/lofi");
        }
        other => panic!("Expected UseSamplePack, got {other:?}"),
    }
}

#[test]
fn test_parse_alias_directive() {
    let input = "alias #lofi = #lofi_hiphop = #chillhop = #boombap;";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "lofi");
            assert_eq!(aliases, &["lofi_hiphop", "chillhop", "boombap"]);
        }
        other => panic!("Expected AliasDirective, got {other:?}"),
    }
}

#[test]
fn test_parse_struct_override_member_access() {
    let input = "Drums.Kick { snap: 0.9, tune: 45.0 };";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);

    match &stmts[0] {
        Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    object,
                    method,
                    named_args: Some(named_args),
                    ..
                },
            ..
        } => {
            assert_eq!(
                object.as_ref(),
                &Expression::Identifier {
                    name: "Drums".into(),
                    loc: object.location().clone()
                }
            );
            assert_eq!(method, "Kick");
            assert_eq!(named_args.len(), 2);
            assert!(named_args.contains_key("snap"));
            assert!(named_args.contains_key("tune"));
        }
        other => panic!("Expected MethodCall with named_args, got {other:?}"),
    }
}

#[test]
fn test_identifier_elasticity() {
    let input = "fn setup(from, as, module, use, alias, sample_pack) { return from; }";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::FunctionDef { name, params, .. } => {
            assert_eq!(name, "setup");
            assert_eq!(
                params,
                &["from", "as", "module", "use", "alias", "sample_pack"]
            );
        }
        other => panic!("Expected FunctionDef, got {other:?}"),
    }
}

#[test]
fn test_module_rejects_musical_note_name() {
    let input = "module C3 { }";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert_eq!(program.body.len(), 0);
    assert!(
        !parser.diagnostics.is_empty(),
        "Expected diagnostic error for note name as module name"
    );
}

#[test]
fn test_binding_name_elasticity_declarations_and_drums() {
    let input = r"
            from = 10;
            as = 20;
            module = 30;
            use = 40;
            alias = 50;
            sample_pack = 60;
            seq = 70;
            drums {
                from #kick;
                as #snare;
            }
        ";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 9);
}

#[test]
fn test_empty_tokens_parser_safety() {
    let mut parser = Parser::new(Vec::new());
    let program = parser.parse();
    assert_eq!(program.body.len(), 0);
    assert_eq!(parser.diagnostics.len(), 0);
}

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

            assert_bare_binding(&body[0], "kick_freq");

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

    assert_bare_binding(&stmts[0], "test");
    assert_bare_binding(&stmts[1], "assert");

    match assert_bare_binding(&stmts[2], "check") {
        Expression::BinaryExpression { left, right, .. } => match (left.as_ref(), right.as_ref()) {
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
        },
        other => panic!("Expected BinaryExpression, got {other:?}"),
    }

    match &stmts[3] {
        Statement::FunctionDef { name, params, .. } => {
            assert_eq!(name, "calculate");
            assert_eq!(params, &["test", "assert"]);
        }
        other => panic!("Expected FunctionDef, got {other:?}"),
    }
}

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

#[test]
fn test_parse_assertion_calls() {
    let input = r#"
            assert(x > 0);
            assert(x == 10, "value must be 10");
            assert_audio(lead, rms: -18db, centroid: 2khz);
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

/// Parses a single pattern-array expression statement and returns its step glyph names.
fn pattern_step_glyphs(input: &str) -> Vec<alloc::string::String> {
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1, "expected one statement for {input}");
    match &stmts[0] {
        Statement::ExpressionStatement {
            expression: Expression::ArrayLiteral { elements, .. },
            ..
        } => elements
            .iter()
            .map(|step| match step {
                Expression::Identifier { name, .. } => name.to_string(),
                other => panic!("Expected glyph identifier step, got {other:?}"),
            })
            .collect(),
        other => panic!("Expected ArrayLiteral statement, got {other:?}"),
    }
}

#[test]
fn test_parse_glyph_run_with_underscore_rests_spec_0_2() {
    // SPEC §0.2: `[____x___]` ≡ `[_ _ _ _ x _ _ _]` — eight steps, the hit at index 4. Before the
    // fix the lexer folded the whole run into one identifier and the pattern scheduled nothing.
    const HIT_INDEX: usize = 4;
    const STEP_COUNT: usize = 8;
    let glyphs = pattern_step_glyphs("[____x___]");
    assert_eq!(glyphs.len(), STEP_COUNT, "steps: {glyphs:?}");
    for (index, glyph) in glyphs.iter().enumerate() {
        let expected = if index == HIT_INDEX { "x" } else { "_" };
        assert_eq!(glyph, expected, "step {index} of {glyphs:?}");
    }
}

#[test]
fn test_parse_multiple_glyph_runs_with_rests_concatenate() {
    // Two space-separated runs concatenate into one 16-step grid with hits at 4 and 10.
    const HIT_INDICES: [usize; 2] = [4, 10];
    const STEP_COUNT: usize = 16;
    let glyphs = pattern_step_glyphs("[____x___ __x_____]");
    assert_eq!(glyphs.len(), STEP_COUNT, "steps: {glyphs:?}");
    let hits: Vec<usize> = glyphs
        .iter()
        .enumerate()
        .filter(|(_, glyph)| glyph.as_str() == "x")
        .map(|(index, _)| index)
        .collect();
    assert_eq!(hits, HIT_INDICES);
}

#[test]
fn test_parse_negative_missing_test_name() {
    for input in ["test { let x = 1; }", "test ;", "test"] {
        let mut parser = Parser::new(Lexer::new(input).tokenize().expect("lex"));
        parser.parse();
        assert!(
            parser.diagnostics.iter().any(|d| d
                .message
                .contains("Expected test name string or identifier")),
            "Diagnostic should mention expected test name: {:?}",
            parser.diagnostics
        );
    }
}

#[test]
fn test_parse_negative_missing_opening_brace() {
    let mut parser = Parser::new(
        Lexer::new("test \"missing lbrace\" let x = 1; }")
            .tokenize()
            .expect("lex"),
    );
    parser.parse();
    assert!(
        parser
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Expected '{' before test body")),
        "Diagnostic should mention expected '{{': {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_parse_negative_unclosed_brace() {
    let mut parser = Parser::new(
        Lexer::new("test \"unclosed test\" { let x = 1;")
            .tokenize()
            .expect("lex"),
    );
    parser.parse();
    assert!(
        parser
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Expected '}' after test body")),
        "Diagnostic should mention expected '}}': {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_parse_relative_scale_prefix_only_starts_an_operand() {
    const NESTED_SCALE_MESSAGE: &str = "Relative scale operator '*' must start an operand";
    for legacy_bpm_scale in ["bpm *2\n", "bpm =*2\n", "bpm /2\n", "bpm *1.05\n"] {
        let mut parser = Parser::new(Lexer::new(legacy_bpm_scale).tokenize().expect("lex"));
        let prog = parser.parse();
        assert_eq!(prog.body.len(), 1);
        assert!(
            parser
                .diagnostics
                .iter()
                .any(|d| d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)),
            "`{legacy_bpm_scale}` must emit RemovedSpelling: {:?}",
            parser.diagnostics
        );
    }
    let mut parser = Parser::new(Lexer::new("x = + * 123;").tokenize().expect("lex"));
    parser.parse();
    assert!(
        parser
            .diagnostics
            .iter()
            .any(|d| d.message.contains(NESTED_SCALE_MESSAGE)),
        "nested relative scale must be rejected: {:?}",
        parser.diagnostics
    );
}

#[test]
fn test_parse_negative_malformed_statement_before_test_block() {
    let input = r#"
            x = ;
            test "valid_test" {
                y = 10;
            }
        "#;
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("tokenize input");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    // 1. Errors were recorded
    assert!(
        !parser.diagnostics.is_empty(),
        "Expected diagnostic error for 'x = ;'"
    );

    // 2. Parser recovered and parsed the test block
    assert_eq!(program.body.len(), 1);

    // Check test block was preserved
    match &program.body[0] {
        Statement::TestBlock { name, body, .. } => {
            assert_eq!(name, "valid_test");
            assert_eq!(body.len(), 1);
            assert_bare_binding(&body[0], "y");
        }
        other => panic!("Expected TestBlock, got {other:?}"),
    }
}

#[test]
fn test_parse_negative_malformed_test_body_recovers_next_test() {
    let input = r#"
            test "broken_test" {
                let = 5;
            }
            test "recovered_test" {
                z = 100;
            }
        "#;
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("tokenize input");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    assert_ne!(parser.diagnostics.len(), 0);
    let has_recovered_test = program.body.iter().any(|s| match s {
        Statement::TestBlock { name, .. } => name == "recovered_test",
        _ => false,
    });
    assert!(
        has_recovered_test,
        "Parser should recover and parse 'recovered_test'"
    );
}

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
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    assert_ne!(parser.diagnostics.len(), 0);
    assert_ne!(program.body.len(), 0);
}

/// Describes each pattern step: glyph/tie identifiers and notes by name, anything else as `expr`.
fn pattern_step_kinds(input: &str) -> Vec<alloc::string::String> {
    const OTHER_STEP: &str = "expr";
    let stmts = parse_str(input);
    assert_eq!(stmts.len(), 1, "expected one statement for {input}");
    let Statement::ExpressionStatement {
        expression: Expression::ArrayLiteral { elements, .. },
        ..
    } = &stmts[0]
    else {
        panic!("Expected ArrayLiteral statement, got {:?}", stmts[0]);
    };
    elements
        .iter()
        .map(|step| match step {
            Expression::Identifier { name, .. } => name.to_string(),
            Expression::NoteLiteral { note, .. } => note.clone(),
            _ => OTHER_STEP.to_string(),
        })
        .collect()
}

#[test]
fn test_parse_whitespace_tie_before_note_keeps_the_note() {
    // SPEC §5.1: a whitespace-separated `~` is always a tie.
    assert_eq!(
        pattern_step_kinds("[D2 ~ ~ ~ F2 ~ ~ ~]"),
        ["D2", "~", "~", "~", "F2", "~", "~", "~"]
    );
    assert_eq!(pattern_step_kinds("[A2 ~ A1 _]"), ["A2", "~", "A1", "_"]);
}

#[test]
fn test_parse_glued_signed_numbers_stay_relative_walk_steps() {
    // SPEC §0.6: `-1` / `+2` glued to their number are relative-walk steps, never ties.
    let kinds = pattern_step_kinds("[C3 -1 +2]");
    assert_eq!(kinds.len(), 3, "steps: {kinds:?}");
    assert_eq!(kinds[0], "C3");
    assert!(
        kinds[1..].iter().all(|kind| kind != TIE_GLYPH),
        "relative-walk steps must not be ties: {kinds:?}"
    );
}

#[test]
fn test_parse_legacy_dash_tie_is_rejected_not_misparsed() {
    // Before SPEC §5.1 made `~` the tie, `[C4 - E4 -]` held each note. A spaced `-` used to
    // silently parse as `C4 - (E4)` arithmetic (playing C4 twice); it must now be an error.
    for source in [
        "lead.play([[C4, 0.8] - [E4, 0.8] -])",
        "lead.play([C4 - E4 _])",
        "lead.play([C4 -])",
    ] {
        let tokens = Lexer::new(source).tokenize().expect("lexing succeeded");
        let mut parser = Parser::new(tokens);
        parser.parse();
        assert!(
            parser
                .diagnostics
                .iter()
                .any(|d| d.message.contains("no longer a pattern tie")),
            "legacy `-` tie in {source:?} must be diagnosed, got {:?}",
            parser.diagnostics
        );
    }
    assert_eq!(
        pattern_step_kinds("[C4 ~ E4 ~]"),
        ["C4", TIE_GLYPH, "E4", TIE_GLYPH]
    );
}

#[test]
fn test_arrow_operator_disambiguation_sweep_lambda_pipe() {
    // 1. Statement-level modulation pipe: `lfo -> synth.cutoff;`
    let stmts = parse_str("lfo -> synth.cutoff;");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::PipeStatement {
            source,
            operator,
            destination,
            chain,
            ..
        } => {
            assert!(matches!(source, Expression::Identifier { name, .. } if name == "lfo"));
            assert_eq!(operator, "->");
            assert!(
                matches!(destination, Expression::MemberAccess { property, .. } if property == "cutoff")
            );
            assert_eq!(chain.len(), 1);
            assert_eq!(chain[0].operator, "->");
        }
        other => panic!("Expected PipeStatement, got {other:?}"),
    }

    // 2. Binary expression modulation source: `lfo * 0.5 -> vst.param(12);`
    let stmts = parse_str("lfo * 0.5 -> vst.param(12);");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::PipeStatement {
            source,
            operator,
            destination,
            chain,
            ..
        } => {
            assert!(
                matches!(source, Expression::BinaryExpression { operator: op, .. } if op == "*")
            );
            assert_eq!(operator, "->");
            assert!(
                matches!(destination, Expression::MethodCall { method, .. } if method == "param")
            );
            assert_eq!(chain.len(), 1);
        }
        other => panic!("Expected PipeStatement, got {other:?}"),
    }

    // 3. Arrow sweep in call arguments: `filter.cutoff(400hz -> 2000hz over 4bars);`
    let stmts = parse_str("filter.cutoff(400hz -> 2000hz over 4bars);");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::ExpressionStatement {
            expression: Expression::MethodCall { method, args, .. },
            ..
        } => {
            assert_eq!(method, "cutoff");
            assert_eq!(args.len(), 1);
            match &args[0] {
                Expression::Sweep {
                    from,
                    to,
                    dur: Some(dur_expr),
                    curve: None,
                    ..
                } => {
                    assert!(
                        matches!(from.as_ref(), Expression::NumberLiteral { value, unit: Some(u), .. }
                            if (*value - 400.0).abs() < f64::EPSILON && u == "hz")
                    );
                    assert!(
                        matches!(to.as_ref(), Expression::NumberLiteral { value, unit: Some(u), .. }
                            if (*value - 2000.0).abs() < f64::EPSILON && u == "hz")
                    );
                    assert!(
                        matches!(dur_expr.as_ref(), Expression::NumberLiteral { value, unit: Some(u), .. }
                            if (*value - 4.0).abs() < f64::EPSILON && u == "bars")
                    );
                }
                other => panic!("Expected Sweep, got {other:?}"),
            }
        }
        other => panic!("Expected ExpressionStatement with MethodCall, got {other:?}"),
    }

    // 4. Single-argument lambda in call arguments: `arp.map(n => n + 12);`
    let stmts = parse_str("arp.map(n => n + 12);");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::ExpressionStatement {
            expression: Expression::MethodCall { method, args, .. },
            ..
        } => {
            assert_eq!(method, "map");
            assert_eq!(args.len(), 1);
            match &args[0] {
                Expression::Lambda { params, body, .. } => {
                    assert_eq!(params, &["n"]);
                    assert!(
                        matches!(body.as_ref(), Expression::BinaryExpression { operator: op, .. } if op == "+")
                    );
                }
                other => panic!("Expected Lambda, got {other:?}"),
            }
        }
        other => panic!("Expected ExpressionStatement with MethodCall, got {other:?}"),
    }

    // 5. Note glide: `C4 -> G4;`
    let stmts = parse_str("C4 -> G4;");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::ExpressionStatement {
            expression:
                Expression::BinaryExpression {
                    operator,
                    left,
                    right,
                    ..
                },
            ..
        } => {
            assert_eq!(operator, "->");
            assert!(matches!(left.as_ref(), Expression::NoteLiteral { note, .. } if note == "C4"));
            assert!(matches!(right.as_ref(), Expression::NoteLiteral { note, .. } if note == "G4"));
        }
        other => panic!("Expected ExpressionStatement with BinaryExpression, got {other:?}"),
    }

    // 6. Mixed multi-hop pipe chain: `lfo -> synth.cutoff > delay > out;`
    let stmts = parse_str("lfo -> synth.cutoff > delay > out;");
    assert_eq!(stmts.len(), 1);
    match &stmts[0] {
        Statement::PipeStatement {
            source,
            operator,
            destination,
            chain,
            ..
        } => {
            assert!(matches!(source, Expression::Identifier { name, .. } if name == "lfo"));
            assert_eq!(operator, "->");
            assert!(matches!(destination, Expression::Identifier { name, .. } if name == "out"));
            assert_eq!(chain.len(), 3);
            assert_eq!(chain[0].operator, "->");
            assert_eq!(chain[1].operator, ">");
            assert_eq!(chain[2].operator, ">");
        }
        other => panic!("Expected PipeStatement, got {other:?}"),
    }
}
