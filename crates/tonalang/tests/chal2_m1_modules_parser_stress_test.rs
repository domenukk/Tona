//! Adversarial Stress Tests for Milestone M1 (Frontend: Lexer, AST Types & Parser).
//!
//! Empirically validates:
//! 1. Parser error recovery and synchronization.
//! 2. Boundary conditions (empty constructs, deep nesting, multiple modules, chained aliases).
//! 3. Whitespace, newline, and semicolon variations (dense packing, no semicolons, single-line comments).
//! 4. Contextual keyword elasticity and binding name safety (note/roman-numeral rejection).
//! 5. Struct-override syntax on member access (`Module.Preset { ... }`).
//! 6. AST node structures and source location tracking.
//! 7. Fuzz / robustness stress testing (zero panic guarantee).
//! 8. AST serde serialization/deserialization roundtrip.

use tonalang::{
    lexer::Lexer,
    parser::Parser,
    types::{Expression, Program, Statement, TokenType, UseItem},
};

fn parse_program_strict(input: &str) -> (Program, Parser) {
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(
        parser.diagnostics.is_empty(),
        "Expected zero diagnostics for valid input, got: {:?}",
        parser.diagnostics
    );
    (program, parser)
}

fn parse_program_lenient(input: &str) -> (Program, Parser) {
    let mut lexer = Lexer::new(input);
    let tokens = lexer
        .tokenize()
        .unwrap_or_else(|e| panic!("Expected valid tokens for parser test '{input:?}', got: {e}"));
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    (program, parser)
}

// =========================================================================
// Category 1: Parser Error Recovery & Resiliency
// =========================================================================

#[test]
fn test_adversarial_error_recovery_module_eof_and_missing_braces() {
    let inputs = [
        "module",
        "module Foo",
        "module Foo ;",
        "module Foo {",
        "module Foo { let x = 1",
        "module Foo { preset P = Saw()",
        "module { let x = 1; }",
        "module ;",
    ];

    for input in &inputs {
        let (_prog, parser) = parse_program_lenient(input);
        // None of these should panic; all must record diagnostic errors
        assert!(
            !parser.diagnostics.is_empty(),
            "Expected diagnostic error for malformed input: '{input}'"
        );
    }
}

#[test]
fn test_adversarial_error_recovery_inside_module_body() {
    // Parser encounters an error inside the module, records it, and continues
    let input = r"
        module M {
            x = ;
            preset Good = Saw();
        }
        after = Square();
    ";
    let (prog, parser) = parse_program_lenient(input);
    assert!(
        !parser.diagnostics.is_empty(),
        "Expected error diagnostics for broken statement inside module"
    );
    // Ensure subsequent top-level declaration outside module is still recovered
    let has_after = prog.body.iter().any(|stmt| match stmt {
        Statement::Declaration { name, .. } => name == "after",
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            ..
        } => name == "after",
        _ => false,
    });
    assert!(
        has_after,
        "Parser synchronization should have recovered top-level 'after' declaration"
    );
}

#[test]
fn test_adversarial_error_recovery_use_statements() {
    let malformed_use_inputs = [
        "use ;",
        "use { }",
        "use { a, }",
        "use { a as } from M;",
        "use { a as 123 } from M;",
        "use sample_pack",
        "use sample_pack ;",
        "use sample_pack \"pack\"",
        "use sample_pack \"pack\", bad_keyword: \"url\";",
        "use sample_pack \"pack\", from: ;",
        "use sample_pack \"pack\", from: 123;",
    ];

    for input in &malformed_use_inputs {
        let (_prog, parser) = parse_program_lenient(input);
        assert!(
            !parser.diagnostics.is_empty(),
            "Expected diagnostic error for malformed use statement: '{input}'"
        );
    }
}

#[test]
fn test_adversarial_error_recovery_alias_directives() {
    let malformed_alias_inputs = [
        "alias ;",
        "alias #lofi;",
        "alias #lofi = ;",
        "alias #lofi = 123;",
        "alias #lofi = #chill = ;",
    ];

    for input in &malformed_alias_inputs {
        let (_prog, parser) = parse_program_lenient(input);
        assert!(
            !parser.diagnostics.is_empty(),
            "Expected diagnostic error for malformed alias directive: '{input}'"
        );
    }
}

// =========================================================================
// Category 2: Boundary & Edge Cases
// =========================================================================

#[test]
fn test_empty_module_and_nested_modules() {
    let input = r"
        module Empty {}
        module Deep1 {
            module Deep2 {
                module Deep3 {
                    module Deep4 {
                        module Deep5 {
                            preset DeepLead = Saw();
                        }
                    }
                }
            }
        }
    ";
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 2);

    // Verify Deep nesting
    if let Statement::ModuleDef { name, body, .. } = &prog.body[1] {
        assert_eq!(name, "Deep1");
        assert_eq!(body.len(), 1);
        if let Statement::ModuleDef {
            name: n2, body: b2, ..
        } = &body[0]
        {
            assert_eq!(n2, "Deep2");
            assert_eq!(b2.len(), 1);
            if let Statement::ModuleDef {
                name: n3, body: b3, ..
            } = &b2[0]
            {
                assert_eq!(n3, "Deep3");
                assert_eq!(b3.len(), 1);
                if let Statement::ModuleDef {
                    name: n4, body: b4, ..
                } = &b3[0]
                {
                    assert_eq!(n4, "Deep4");
                    assert_eq!(b4.len(), 1);
                    if let Statement::ModuleDef {
                        name: n5, body: b5, ..
                    } = &b4[0]
                    {
                        assert_eq!(n5, "Deep5");
                        assert_eq!(b5.len(), 1);
                        assert!(matches!(b5[0], Statement::PresetDef { .. }));
                    } else {
                        panic!("Expected Deep5 ModuleDef");
                    }
                } else {
                    panic!("Expected Deep4 ModuleDef");
                }
            } else {
                panic!("Expected Deep3 ModuleDef");
            }
        } else {
            panic!("Expected Deep2 ModuleDef");
        }
    } else {
        panic!("Expected Deep1 ModuleDef");
    }
}

#[test]
fn test_chained_aliases_and_symbol_variations() {
    let input = r"
        alias #canon = #syn1 = #syn2 = #syn3 = #syn4 = #syn5 = #syn6 = #syn7 = #syn8;
        alias #drum_kit = #drums = #kit = #percussion;
        alias bare_canon = bare_syn1 = bare_syn2;
    ";
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 3);

    match &prog.body[0] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "canon");
            assert_eq!(
                aliases,
                &[
                    "syn1", "syn2", "syn3", "syn4", "syn5", "syn6", "syn7", "syn8"
                ]
            );
        }
        other => panic!("Expected AliasDirective, got {other:?}"),
    }

    match &prog.body[1] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "drum_kit");
            assert_eq!(aliases, &["drums", "kit", "percussion"]);
        }
        other => panic!("Expected AliasDirective, got {other:?}"),
    }

    match &prog.body[2] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "bare_canon");
            assert_eq!(aliases, &["bare_syn1", "bare_syn2"]);
        }
        other => panic!("Expected AliasDirective, got {other:?}"),
    }
}

#[test]
fn test_sample_pack_url_variations() {
    let input = r#"
        use sample_pack "pack_http", from: "https://example.com/audio/trap.zip";
        use sample_pack "pack_local", url: "samples/drums/808";
        use sample_pack "pack_path", path: "/var/audio/samples";
        use sample_pack "pack_src", source: "github:user/repo/pack";
        use sample_pack bare_name, from: "file://localhost/pack";
        use sample_pack "no_comma" from: "relative/path";
    "#;
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 6);

    let expected = [
        ("pack_http", "https://example.com/audio/trap.zip"),
        ("pack_local", "samples/drums/808"),
        ("pack_path", "/var/audio/samples"),
        ("pack_src", "github:user/repo/pack"),
        ("bare_name", "file://localhost/pack"),
        ("no_comma", "relative/path"),
    ];

    for (i, (exp_name, exp_src)) in expected.iter().enumerate() {
        match &prog.body[i] {
            Statement::UseSamplePack { name, source, .. } => {
                assert_eq!(name, exp_name);
                assert_eq!(source, exp_src);
            }
            other => panic!("Expected UseSamplePack at index {i}, got {other:?}"),
        }
    }
}

// =========================================================================
// Category 3: Whitespace, Newline & Semicolon Variations
// =========================================================================

#[test]
fn test_newline_separated_statements_without_semicolons() {
    let input = r#"
module SynthKit {
    use FilterModule as FM
    use { MoogLadder, LowPass as LP } from DSP
    preset Lead = Saw(voices: 4) > chorus > reverb
    preset Bass = Sine(pitch: 36)
    macro Punchy = 0.95 { lead.cutoff: 200hz..4khz }
}
use SynthKit as SK
use sample_pack "lofi", from: "packs/lofi"
alias #lofi = #chill = #tape
"#;
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 4);

    match &prog.body[0] {
        Statement::ModuleDef { name, body, .. } => {
            assert_eq!(name, "SynthKit");
            assert_eq!(body.len(), 5);
        }
        other => panic!("Expected ModuleDef, got {other:?}"),
    }
    assert!(matches!(&prog.body[1], Statement::Use { .. }));
    assert!(matches!(&prog.body[2], Statement::UseSamplePack { .. }));
    assert!(matches!(&prog.body[3], Statement::AliasDirective { .. }));
}

#[test]
fn test_dense_packing() {
    let dense_input = "module M{preset P=Saw();use A;alias#x=#y;}use{a,b as c}from M;alias#a=#b;";
    let (prog_dense, _) = parse_program_strict(dense_input);
    assert_eq!(prog_dense.body.len(), 3);
}

#[test]
fn test_comments_interspersed_with_single_line_comments() {
    let input = r#"
        // Top level comment
        module MyModule {
            // Inside comment 1
            use { a as b, c } from "source.tona";
            // Inside comment 2
            alias #lofi = #chill = #tape;
            // Inside comment 3
            use sample_pack "trap", from: "https://url.com";
        }
    "#;
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 1);
    if let Statement::ModuleDef { name, body, .. } = &prog.body[0] {
        assert_eq!(name, "MyModule");
        assert_eq!(body.len(), 3);
    } else {
        panic!("Expected ModuleDef");
    }
}

// =========================================================================
// Category 4: Contextual Keyword Elasticity & Binding Name Safety
// =========================================================================

#[test]
fn test_keywords_as_identifiers_in_function_parameters_and_calls() {
    let input = r"
        fn transform(from, as, module, use, alias, sample_pack) {
            return from + as;
        }

        Audio.Preset { from: 100, as: 200, module: 300, use: 400, alias: 500, sample_pack: 600 };
    ";
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 2);

    if let Statement::FunctionDef { name, params, .. } = &prog.body[0] {
        assert_eq!(name, "transform");
        assert_eq!(
            params,
            &["from", "as", "module", "use", "alias", "sample_pack"]
        );
    } else {
        panic!("Expected FunctionDef at index 0");
    }
}

#[test]
fn test_case_insensitive_keyword_parsing() {
    let input = r#"
        MODULE Drums {
            PRESET Kick = Saw();
        }
        USE Drums AS D;
        USE { Kick AS K } FROM Drums;
        USE SAMPLE_PACK "lofi", FROM: "packs/lofi";
        ALIAS #lofi = #chill;
    "#;
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 5);

    assert!(matches!(&prog.body[0], Statement::ModuleDef { .. }));
    assert!(matches!(&prog.body[1], Statement::Use { .. }));
    assert!(matches!(&prog.body[2], Statement::Use { .. }));
    assert!(matches!(&prog.body[3], Statement::UseSamplePack { .. }));
    assert!(matches!(&prog.body[4], Statement::AliasDirective { .. }));
}

#[test]
fn test_binding_safety_rejects_musical_notes_and_numerals() {
    let illegal_bindings = [
        "module C3 {}",
        "module Eb4 {}",
        "module IV {}",
        "module vi {}",
        "preset C3 = Saw()",
        "macro C3 = 0.5",
        "synth C3 { }",
        "C3 = Saw()",
        "fn C3() { return 1; }",
    ];

    for input in &illegal_bindings {
        let (_prog, parser) = parse_program_lenient(input);
        assert!(
            !parser.diagnostics.is_empty(),
            "Expected rejection diagnostic for musical literal binding name in: '{input}'"
        );
    }
}

// =========================================================================
// Category 5: Struct Overrides on Member Access
// =========================================================================

#[test]
fn test_struct_override_member_access_variations() {
    let input = r#"
        Drums.Kick { snap: 0.95, decay: 400ms };
        Audio.Drums.Snare { tone: 0.8, snap: 0.7 };
        Drums.HiHat {};
        Synth.Lead { "cutoff": 2.5khz, "res": 0.6 };
        Drums.Clap { snap: 0.9; decay: 150ms; };
        Drums.Kick { snap: 0.9 } > reverb > master;
        my_kick = Drums.Kick { snap: 0.99 };
    "#;
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 7);

    // 1. Drums.Kick { snap: 0.95, decay: 400.ms }
    match &prog.body[0] {
        Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    object,
                    method,
                    args,
                    named_args: Some(named),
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
            assert_eq!(args.len(), 0);
            assert_eq!(named.len(), 2);
            assert!(named.contains_key("snap"));
            assert!(named.contains_key("decay"));
        }
        other => panic!("Expected MethodCall for struct override, got {other:?}"),
    }

    // 2. Audio.Drums.Snare { tone: 0.8, snap: 0.7 }
    match &prog.body[1] {
        Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    object,
                    method,
                    args,
                    named_args: Some(named),
                    ..
                },
            ..
        } => {
            assert!(matches!(object.as_ref(), Expression::MemberAccess { .. }));
            if let Expression::MemberAccess {
                object: inner_obj,
                property: inner_prop,
                ..
            } = object.as_ref()
            {
                assert_eq!(
                    inner_obj.as_ref(),
                    &Expression::Identifier {
                        name: "Audio".into(),
                        loc: inner_obj.location().clone()
                    }
                );
                assert_eq!(inner_prop, "Drums");
            }
            assert_eq!(method, "Snare");
            assert_eq!(args.len(), 0);
            assert_eq!(named.len(), 2);
        }
        other => panic!("Expected MethodCall on nested MemberAccess, got {other:?}"),
    }

    // 3. Drums.HiHat {} (empty override)
    match &prog.body[2] {
        Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    method,
                    named_args: Some(named),
                    ..
                },
            ..
        } => {
            assert_eq!(method, "HiHat");
            assert_eq!(named.len(), 0);
        }
        other => panic!("Expected MethodCall with empty named_args, got {other:?}"),
    }

    // 6. Drums.Kick { snap: 0.9 } > reverb > master
    match &prog.body[5] {
        Statement::PipeStatement {
            source,
            operator,
            destination,
            chain,
            ..
        } => {
            assert_eq!(operator, ">");
            assert_eq!(chain.len(), 2);
            assert!(matches!(source, Expression::MethodCall { .. }));
            assert_eq!(
                *destination,
                Expression::Identifier {
                    name: "master".into(),
                    loc: destination.location().clone()
                }
            );
        }
        other => panic!("Expected PipeStatement, got {other:?}"),
    }

    // 7. my_kick = Drums.Kick { snap: 0.99 }
    match &prog.body[6] {
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            value:
                Expression::MethodCall {
                    method,
                    named_args: Some(named),
                    ..
                },
            ..
        } => {
            assert_eq!(name, "my_kick");
            assert_eq!(method, "Kick");
            assert_eq!(named.len(), 1);
            assert!(named.contains_key("snap"));
        }
        other => panic!("Expected Assignment with MethodCall init, got {other:?}"),
    }
}

// =========================================================================
// Category 6: AST Node Fidelity and Source Locations
// =========================================================================

#[test]
fn test_source_locations_and_ast_fidelity() {
    let input = r#"
module AudioGraph {
    use { Oscillator as Osc, Filter } from "dsp/synths.tona";
    alias #sub_bass = #sub = #sub808;
    use sample_pack "acoustic_drums", from: "https://packs.org/acoustic.zip";
}
"#;
    let (prog, _) = parse_program_strict(input);
    assert_eq!(prog.body.len(), 1);

    if let Statement::ModuleDef { name, body, loc } = &prog.body[0] {
        assert_eq!(name, "AudioGraph");
        assert_eq!(loc.line, 2);
        assert_eq!(body.len(), 3);

        // Statement 1: Use
        if let Statement::Use {
            source,
            items: Some(items),
            loc: use_loc,
            alias,
        } = &body[0]
        {
            assert_eq!(use_loc.line, 3);
            assert_eq!(alias, &None);
            assert_eq!(items.len(), 2);
            assert_eq!(
                items[0],
                UseItem {
                    name: "Oscillator".into(),
                    alias: Some("Osc".into()),
                    loc: items[0].loc.clone(),
                }
            );
            assert_eq!(
                items[1],
                UseItem {
                    name: "Filter".into(),
                    alias: None,
                    loc: items[1].loc.clone(),
                }
            );
            assert_eq!(
                source,
                &Expression::StringLiteral {
                    value: "dsp/synths.tona".into(),
                    loc: source.location().clone()
                }
            );
        } else {
            panic!("Expected Statement::Use with items");
        }

        // Statement 2: AliasDirective
        if let Statement::AliasDirective {
            canonical,
            aliases,
            loc: alias_loc,
        } = &body[1]
        {
            assert_eq!(alias_loc.line, 4);
            assert_eq!(canonical, "sub_bass");
            assert_eq!(aliases, &["sub", "sub808"]);
        } else {
            panic!("Expected Statement::AliasDirective");
        }

        // Statement 3: UseSamplePack
        if let Statement::UseSamplePack {
            name,
            source,
            loc: sp_loc,
        } = &body[2]
        {
            assert_eq!(sp_loc.line, 5);
            assert_eq!(name, "acoustic_drums");
            assert_eq!(source, "https://packs.org/acoustic.zip");
        } else {
            panic!("Expected Statement::UseSamplePack");
        }
    } else {
        panic!("Expected Statement::ModuleDef");
    }
}

// =========================================================================
// Category 7: Fuzz Stress Testing (Zero Panic Guarantee)
// =========================================================================

#[test]
fn test_fuzz_stress_adversarial_inputs_no_panics() {
    let seeds = [
        "module",
        "module { { {",
        "use { { {",
        "alias = = = =",
        "use sample_pack , , ,",
        "module M { use { a as b as c } from from from }",
        "module M { alias # # # = = }",
        "M.P { { { : : : } } }",
        "module M { preset P = = = > > > }",
        "use sample_pack \"\", from: \"\", url: \"\"",
        "module A { module B { module C { } } } } } }",
        "use {",
        "use { a",
        "use { a as",
        "use { a as b",
        "use { a as b }",
        "use { a as b } from",
        "alias #a",
        "alias #a =",
        "alias #a = #b =",
        "use sample_pack",
        "use sample_pack \"a\"",
        "use sample_pack \"a\",",
        "use sample_pack \"a\", from",
        "use sample_pack \"a\", from:",
    ];

    for seed in &seeds {
        let mut lexer = Lexer::new(seed);
        match lexer.tokenize() {
            Ok(tokens) => {
                let mut parser = Parser::new(tokens);
                drop(parser.parse());
            }
            Err(lex_err) => {
                assert!(
                    !lex_err.is_empty(),
                    "Lexer error message must not be empty for {seed:?}"
                );
            }
        }
    }
}

// =========================================================================
// Category 8: Serde Roundtrip for AST and Tokens
// =========================================================================

#[test]
fn test_serde_roundtrip_ast_types() {
    let input = r#"
        module Core {
            use SynthMod as SM;
            use { Saw, Square as Sq } from "dsp.tona";
            use sample_pack "drums", from: "https://url.com";
            alias #sub = #sub808 = #sub_bass;
            preset Lead = Saw(voices: 8);
        }
    "#;
    let (prog, _) = parse_program_strict(input);

    let serialized = serde_json::to_string(&prog).expect("Serialization failed");
    let deserialized: Program = serde_json::from_str(&serialized).expect("Deserialization failed");

    assert_eq!(prog, deserialized);

    // Test token serde
    let token_types = vec![
        TokenType::Module,
        TokenType::Use,
        TokenType::Alias,
        TokenType::From,
        TokenType::As,
        TokenType::SamplePack,
    ];
    let tok_json = serde_json::to_string(&token_types).expect("Token serde failed");
    let tok_deser: Vec<TokenType> = serde_json::from_str(&tok_json).expect("Token deser failed");
    assert_eq!(token_types, tok_deser);
}
