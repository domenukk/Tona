//! Empirical Challenger 1 Stress Tests for Milestone M1 (Frontend: Lexer, AST Types & Parser).
//!
//! Covers:
//! 1. Nested modules at multiple depth levels with internal declarations, presets, macros, pipes.
//! 2. Complex imports: selective aliases, trailing commas, path imports, symbol imports, renaming.
//! 3. Sample pack directives: multiple URL schemes (https, http, github, s3, file, local, @user), keys (from, url, source, path), bare identifiers.
//! 4. Chained aliases: long chains (10+ aliases), tag variations, bare names, whitespace invariance.
//! 5. Struct overrides on member access: `Pack.Preset { ... }`, multi-hop `A.B.C.Preset { ... }`, pipe chains, inside let declarations.
//! 6. Keyword collisions: `from`, `as`, `module`, `use`, `alias`, `sample_pack` in let bindings, function parameters, object keys, expressions.
//! 7. Rejection of invalid syntax: notes/roman numerals as module names, missing alias targets, unclosed blocks, invalid `sample_pack` keys.
//! 8. Lexer token fidelity and location tracking for all new tokens.
//! 9. AST serialization and deserialization integrity for all new AST constructs.
//! 10. Robustness and fuzzing: zero-panic guarantee on malformed inputs.

use tonalang::{
    lexer::Lexer,
    parser::Parser,
    types::{Expression, Program, Statement, TokenType, UseItem},
};

fn parse_strictly(input: &str) -> (Program, Parser) {
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed unexpectedly");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    let non_warning_diagnostics: Vec<_> = parser
        .diagnostics
        .iter()
        .filter(|d| d.severity != tonalang::types::constants::SEVERITY_WARNING)
        .collect();
    assert!(
        non_warning_diagnostics.is_empty(),
        "Expected clean parse with 0 errors, got: {non_warning_diagnostics:?}"
    );
    (program, parser)
}

fn parse_leniently(input: &str) -> (Program, Parser) {
    let mut lexer = Lexer::new(input);
    let tokens = lexer
        .tokenize()
        .unwrap_or_else(|e| panic!("Expected valid tokens for parser test '{input:?}', got: {e}"));
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    (program, parser)
}

// =========================================================================
// 1. Nested Modules
// =========================================================================

#[test]
fn test_nested_modules_with_rich_statements() {
    let input = r#"
        module Studio {
            use { Comp, Reverb } from DSP;
            alias #main_synth = #lead = #lead_synth;

            module Synths {
                preset Lead = Saw(voices: 8, detune: 12cents).compress().reverb();
                macro Bright = 0.85 { lead.cutoff: 200hz..4khz };

                module Analog {
                    preset Bass = Saw(pitch: 36).lpf(400hz, type: #ladder);
                    fn make_sub(freq) {
                        return Sine(hz: freq);
                    }
                }
            }

            module Drums {
                use sample_pack "linn", from: "https://packs.io/linn9000.tar.gz";
                preset Kick = Sample("@linn/kick_01.wav");
            }
        }
    "#;
    let (prog, _) = parse_strictly(input);
    assert_eq!(prog.body.len(), 1);

    match &prog.body[0] {
        Statement::ModuleDef { name, body, .. } => {
            assert_eq!(name, "Studio");
            assert_eq!(body.len(), 4);

            assert!(matches!(body[0], Statement::Use { .. }));
            assert!(matches!(body[1], Statement::AliasDirective { .. }));

            // Check Synths module
            if let Statement::ModuleDef {
                name: synth_name,
                body: synth_body,
                ..
            } = &body[2]
            {
                assert_eq!(synth_name, "Synths");
                assert_eq!(synth_body.len(), 3);
                assert!(matches!(synth_body[0], Statement::PresetDef { .. }));
                assert!(matches!(
                    synth_body[1],
                    Statement::LegacyMacroDef { .. } | Statement::MacroDef(..)
                ));

                // Check Analog inner module
                if let Statement::ModuleDef {
                    name: analog_name,
                    body: analog_body,
                    ..
                } = &synth_body[2]
                {
                    assert_eq!(analog_name, "Analog");
                    assert_eq!(analog_body.len(), 2);
                    assert!(matches!(analog_body[0], Statement::PresetDef { .. }));
                    assert!(matches!(analog_body[1], Statement::FunctionDef { .. }));
                } else {
                    panic!("Expected Analog ModuleDef");
                }
            } else {
                panic!("Expected Synths ModuleDef");
            }

            // Check Drums module
            if let Statement::ModuleDef {
                name: drums_name,
                body: drums_body,
                ..
            } = &body[3]
            {
                assert_eq!(drums_name, "Drums");
                assert_eq!(drums_body.len(), 2);
                assert!(matches!(drums_body[0], Statement::UseSamplePack { .. }));
                assert!(matches!(drums_body[1], Statement::PresetDef { .. }));
            } else {
                panic!("Expected Drums ModuleDef");
            }
        }
        other => panic!("Expected Studio ModuleDef, got {other:?}"),
    }
}

#[test]
fn test_ten_level_nested_modules() {
    let input = r"
        module L1 {
            module L2 {
                module L3 {
                    module L4 {
                        module L5 {
                            module L6 {
                                module L7 {
                                    module L8 {
                                        module L9 {
                                            module L10 {
                                                preset Deep = Sine();
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    ";
    let (prog, _) = parse_strictly(input);
    assert_eq!(prog.body.len(), 1);

    let mut current_stmt = &prog.body[0];
    for level in 1..=10 {
        if let Statement::ModuleDef { name, body, .. } = current_stmt {
            let expected_name = format!("L{level}");
            assert_eq!(name, &expected_name);
            assert_eq!(body.len(), 1);
            if level < 10 {
                current_stmt = &body[0];
            } else {
                assert!(matches!(body[0], Statement::PresetDef { .. }));
            }
        } else {
            panic!("Expected ModuleDef at level {level}");
        }
    }
}

// =========================================================================
// 2. Complex Imports & Variations
// =========================================================================

#[test]
fn test_complex_use_forms() {
    let input = r#"
        use StandardDrums;
        use StandardDrums as SD;
        use "path/to/my_module.tona";
        use "path/to/my_module.tona" as LocalMod;
        use #genre_trap;
        use { kick, snare as s, hihat as hh, perc, clap as clp } from StandardDrums;
        use { lead as l, bass as b } from "synths/analog.tona";
        use { item_one, item_two as i2, } from TrailingCommaModule;
    "#;
    let (prog, _) = parse_strictly(input);
    assert_eq!(prog.body.len(), 8);

    // 1. use StandardDrums
    match &prog.body[0] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::Identifier {
                    name: "StandardDrums".into(),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert!(alias.is_none());
        }
        other => panic!("Expected Use, got {other:?}"),
    }

    // 2. use StandardDrums as SD
    match &prog.body[1] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::Identifier {
                    name: "StandardDrums".into(),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert_eq!(alias.as_deref(), Some("SD"));
        }
        other => panic!("Expected Use with alias, got {other:?}"),
    }

    // 3. use "path/to/my_module.tona"
    match &prog.body[2] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::StringLiteral {
                    value: "path/to/my_module.tona".into(),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert!(alias.is_none());
        }
        other => panic!("Expected Use with string path, got {other:?}"),
    }

    // 4. use "path/to/my_module.tona" as LocalMod
    match &prog.body[3] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::StringLiteral {
                    value: "path/to/my_module.tona".into(),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert_eq!(alias.as_deref(), Some("LocalMod"));
        }
        other => panic!("Expected Use with string path and alias, got {other:?}"),
    }

    // 5. use #genre_trap
    match &prog.body[4] {
        Statement::Use {
            source,
            items,
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::SymbolTag {
                    tag: "#genre_trap".into(),
                    loc: source.location().clone()
                }
            );
            assert!(items.is_none());
            assert!(alias.is_none());
        }
        other => panic!("Expected Use with symbol tag, got {other:?}"),
    }

    // 6. use { kick, snare as s, hihat as hh, perc, clap as clp } from StandardDrums
    match &prog.body[5] {
        Statement::Use {
            source,
            items: Some(items),
            alias,
            ..
        } => {
            assert_eq!(
                *source,
                Expression::Identifier {
                    name: "StandardDrums".into(),
                    loc: source.location().clone()
                }
            );
            assert!(alias.is_none());
            assert_eq!(
                items[0],
                UseItem {
                    name: "kick".into(),
                    alias: None,
                    loc: items[0].loc.clone(),
                }
            );
            assert_eq!(
                items[1],
                UseItem {
                    name: "snare".into(),
                    alias: Some("s".into()),
                    loc: items[1].loc.clone(),
                }
            );
            assert_eq!(
                items[2],
                UseItem {
                    name: "hihat".into(),
                    alias: Some("hh".into()),
                    loc: items[2].loc.clone(),
                }
            );
            assert_eq!(
                items[3],
                UseItem {
                    name: "perc".into(),
                    alias: None,
                    loc: items[3].loc.clone(),
                }
            );
            assert_eq!(
                items[4],
                UseItem {
                    name: "clap".into(),
                    alias: Some("clp".into()),
                    loc: items[4].loc.clone(),
                }
            );
        }
        other => panic!("Expected selective Use, got {other:?}"),
    }

    // 7. use { lead as l, bass as b } from "synths/analog.tona"
    match &prog.body[6] {
        Statement::Use {
            source,
            items: Some(items),
            ..
        } => {
            assert_eq!(
                *source,
                Expression::StringLiteral {
                    value: "synths/analog.tona".into(),
                    loc: source.location().clone()
                }
            );
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].name, "lead");
            assert_eq!(items[0].alias.as_deref(), Some("l"));
            assert_eq!(items[1].name, "bass");
            assert_eq!(items[1].alias.as_deref(), Some("b"));
        }
        other => panic!("Expected selective Use from string, got {other:?}"),
    }

    // 8. Trailing comma in import list
    match &prog.body[7] {
        Statement::Use {
            items: Some(items), ..
        } => {
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].name, "item_one");
            assert_eq!(items[1].name, "item_two");
            assert_eq!(items[1].alias.as_deref(), Some("i2"));
        }
        other => panic!("Expected selective Use with trailing comma, got {other:?}"),
    }
}

// =========================================================================
// 3. Sample Pack Directives
// =========================================================================

#[test]
fn test_sample_pack_schemes_and_key_variations() {
    let input = r#"
        use sample_pack "pack_https", from: "https://cdn.samples.audio/pack-v1.zip";
        use sample_pack "pack_http", from: "http://insecure.samples.audio/pack.tar";
        use sample_pack "pack_github", source: "github:producer/lofi-crate@v2.1.0";
        use sample_pack "pack_s3", url: "s3://my-audio-bucket/packs/dnb_breaks";
        use sample_pack "pack_file", path: "file:///usr/share/sounds/sf2/vintage.sf2";
        use sample_pack "pack_user", from: "@user/808_essentials";
        use sample_pack "pack_with-dash.and_dot", from: "local/samples/hiphop";
        use sample_pack bare_pack_identifier, from: "https://example.com/bare.zip";
    "#;
    let (prog, _) = parse_strictly(input);
    assert_eq!(prog.body.len(), 8);

    let expected = [
        ("pack_https", "https://cdn.samples.audio/pack-v1.zip"),
        ("pack_http", "http://insecure.samples.audio/pack.tar"),
        ("pack_github", "github:producer/lofi-crate@v2.1.0"),
        ("pack_s3", "s3://my-audio-bucket/packs/dnb_breaks"),
        ("pack_file", "file:///usr/share/sounds/sf2/vintage.sf2"),
        ("pack_user", "@user/808_essentials"),
        ("pack_with-dash.and_dot", "local/samples/hiphop"),
        ("bare_pack_identifier", "https://example.com/bare.zip"),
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
// 4. Chained Aliases
// =========================================================================

#[test]
fn test_chained_aliases_comprehensive() {
    let input = r"
        alias #canonical = #syn1 = #syn2 = #syn3;
        alias #uber_chain = #a1 = #a2 = #a3 = #a4 = #a5 = #a6 = #a7 = #a8 = #a9 = #a10 = #a11 = #a12;
        alias #drum_909 = #tr909 = #roland_909 = #techno_909;
        alias #single_syn = #only_syn;
    ";
    let (prog, _) = parse_strictly(input);
    assert_eq!(prog.body.len(), 4);

    // 1. #canonical = #syn1 = #syn2 = #syn3
    match &prog.body[0] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "canonical");
            assert_eq!(aliases, &["syn1", "syn2", "syn3"]);
        }
        other => panic!("Expected AliasDirective, got {other:?}"),
    }

    // 2. 12-link chain
    match &prog.body[1] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "uber_chain");
            assert_eq!(aliases.len(), 12);
            assert_eq!(aliases[0], "a1");
            assert_eq!(aliases[11], "a12");
        }
        other => panic!("Expected AliasDirective with 12 aliases, got {other:?}"),
    }

    // 3. 909 aliases
    match &prog.body[2] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "drum_909");
            assert_eq!(aliases, &["tr909", "roland_909", "techno_909"]);
        }
        other => panic!("Expected AliasDirective, got {other:?}"),
    }

    // 4. Single alias
    match &prog.body[3] {
        Statement::AliasDirective {
            canonical, aliases, ..
        } => {
            assert_eq!(canonical, "single_syn");
            assert_eq!(aliases, &["only_syn"]);
        }
        other => panic!("Expected AliasDirective, got {other:?}"),
    }
}

// =========================================================================
// 5. Struct Overrides on Member Access
// =========================================================================

#[test]
fn test_struct_overrides_on_member_access() {
    let input = r"
        Pack.Preset { cutoff: 1khz, drive: 0.5 };
        Vendor.SynthPack.ModularLead { voices: 16, spread: 0.8, detune: 15cents };
        custom_kick = VintageDrums.Kick909 { snap: 0.99, decay: 500ms };
        routed = Pack.Synth { filter: #ladder } > Distortion(drive: 0.4) > master;
        Drums.Snare {};
    ";
    let (prog, _) = parse_strictly(input);
    assert_eq!(prog.body.len(), 5);

    // 1. Pack.Preset { cutoff: 1.khz, drive: 0.5 }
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
                    name: "Pack".into(),
                    loc: object.location().clone()
                }
            );
            assert_eq!(method, "Preset");
            assert_eq!(args.len(), 0);
            assert_eq!(named.len(), 2);
            assert!(named.contains_key("cutoff"));
            assert!(named.contains_key("drive"));
        }
        other => panic!("Expected MethodCall with struct override, got {other:?}"),
    }

    // 2. Multi-hop Vendor.SynthPack.ModularLead { ... }
    match &prog.body[1] {
        Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    object,
                    method,
                    named_args: Some(named),
                    ..
                },
            ..
        } => {
            assert_eq!(method, "ModularLead");
            assert_eq!(named.len(), 3);
            assert!(matches!(object.as_ref(), Expression::MemberAccess { .. }));
        }
        other => panic!("Expected MethodCall on nested MemberAccess, got {other:?}"),
    }

    // 3. Inside binding: custom_kick = VintageDrums.Kick909 { ... }
    match &prog.body[2] {
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            value:
                Expression::MethodCall {
                    object,
                    method,
                    named_args: Some(named),
                    ..
                },
            ..
        } => {
            assert_eq!(name, "custom_kick");
            assert_eq!(
                object.as_ref(),
                &Expression::Identifier {
                    name: "VintageDrums".into(),
                    loc: object.location().clone()
                }
            );
            assert_eq!(method, "Kick909");
            assert_eq!(named.len(), 2);
        }
        other => panic!("Expected Assignment with MethodCall init, got {other:?}"),
    }

    // 4. In pipe chain: routed = Pack.Synth { filter: #ladder } > Distortion(drive: 0.4) > master;
    match &prog.body[3] {
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            value: Expression::BinaryExpression { operator, .. },
            ..
        } => {
            assert_eq!(name, "routed");
            assert_eq!(operator, ">");
        }
        other => panic!("Expected Assignment with BinaryExpression init, got {other:?}"),
    }

    // 5. Empty override Drums.Snare {}
    match &prog.body[4] {
        Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    method,
                    named_args: Some(named),
                    ..
                },
            ..
        } => {
            assert_eq!(method, "Snare");
            assert_eq!(named.len(), 0);
        }
        other => panic!("Expected MethodCall with empty named_args, got {other:?}"),
    }
}

// =========================================================================
// 6. Keyword Collisions in Bindings & Function Parameters
// =========================================================================

#[test]
fn test_keyword_elasticity_in_bindings_and_parameters() {
    let input = r"
        from = 10;
        as = 20;
        module = 30;
        use = 40;
        alias = 50;
        sample_pack = 60;

        fn compute(module, use, as, alias, from, sample_pack) {
            return from + as + module + use + alias + sample_pack;
        }

        result = compute(1, 2, 3, 4, 5, 6);
    ";
    let (prog, _) = parse_strictly(input);
    assert_eq!(prog.body.len(), 8);

    let expected_names = ["from", "as", "module", "use", "alias", "sample_pack"];
    for (i, expected_name) in expected_names.iter().enumerate() {
        match &prog.body[i] {
            Statement::Declaration { name, .. } => {
                assert_eq!(name, expected_name);
            }
            Statement::Assignment {
                target: Expression::Identifier { name, .. },
                ..
            } => {
                assert_eq!(name, expected_name);
            }
            other => panic!("Expected Declaration/Assignment at index {i}, got {other:?}"),
        }
    }

    if let Statement::FunctionDef { name, params, .. } = &prog.body[6] {
        assert_eq!(name, "compute");
        assert_eq!(
            params,
            &["module", "use", "as", "alias", "from", "sample_pack"]
        );
    } else {
        panic!("Expected FunctionDef at index 6");
    }
}

// =========================================================================
// 7. Rejection of Invalid Syntax
// =========================================================================

#[test]
fn test_reject_alias_without_synonyms() {
    let invalid_inputs = [
        "alias #only_one;",
        "alias #only_one",
        "alias single_word;",
        "alias #canon = ;",
    ];
    for input in &invalid_inputs {
        let (_prog, parser) = parse_leniently(input);
        assert!(
            !parser.diagnostics.is_empty(),
            "Expected syntax rejection for alias without synonyms: '{input}'"
        );
    }
}

#[test]
fn test_reject_musical_note_and_roman_literal_names_in_modules() {
    let invalid_modules = [
        "module C4 { }",
        "module Eb3 { preset P = Saw(); }",
        "module F#2 { }",
        "module IV { }",
        "module vii { }",
        "module ii { }",
    ];
    for input in &invalid_modules {
        let (_prog, parser) = parse_leniently(input);
        assert!(
            !parser.diagnostics.is_empty(),
            "Expected rejection for module named after musical literal: '{input}'"
        );
    }
}

#[test]
fn test_reject_malformed_use_and_sample_pack() {
    let malformed_inputs = [
        "use { a as } from MyModule;",
        "use { a, b as } from MyModule;",
        "use { a, b } from ;",
        "use sample_pack ;",
        "use sample_pack \"pack\", invalid_key: \"url\";",
        "use sample_pack \"pack\", from: ;",
        "module ;",
        "module MissingBrace",
    ];
    for input in &malformed_inputs {
        let (_prog, parser) = parse_leniently(input);
        assert!(
            !parser.diagnostics.is_empty(),
            "Expected diagnostic error for malformed input: '{input}'"
        );
    }
}

// =========================================================================
// 8. Lexer Token Fidelity & Location Tracking
// =========================================================================

#[test]
fn test_lexer_token_fidelity_and_locations() {
    let input = "module MyMod use { item as it } from Source alias #canon = #syn use sample_pack \"pack\", from: \"url\"";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed");

    let types: Vec<TokenType> = tokens.iter().map(|t| t.token_type.clone()).collect();
    assert_eq!(
        types,
        vec![
            TokenType::Module,
            TokenType::Ident, // MyMod
            TokenType::Use,
            TokenType::LBrace,
            TokenType::Ident, // item
            TokenType::As,
            TokenType::Ident, // it
            TokenType::RBrace,
            TokenType::From,
            TokenType::Ident, // Source
            TokenType::Alias,
            TokenType::SymbolTag, // #canon
            TokenType::Assign,
            TokenType::SymbolTag, // #syn
            TokenType::Use,
            TokenType::SamplePack,
            TokenType::String, // "pack"
            TokenType::Comma,
            TokenType::From,
            TokenType::Colon,
            TokenType::String, // "url"
            TokenType::Eof,
        ]
    );

    // Verify location tracking is monotonically increasing
    for window in tokens.windows(2) {
        let t1 = &window[0];
        let t2 = &window[1];
        assert!(
            t2.start.offset >= t1.start.offset,
            "Offset not monotonic: t1={t1:?}, t2={t2:?}"
        );
    }
}

// =========================================================================
// 9. AST Serde Serialization & Deserialization
// =========================================================================

#[test]
fn test_ast_serde_integrity() {
    let input = r#"
        module Production {
            use { Limiter, EQ as Equalizer } from "dsp/mastering.tona";
            use sample_pack "breaks", from: "https://example.com/breaks.zip";
            alias #amen = #amen_break = #classic_amen;
            preset MasterChain = Equalizer(low_cut: 30hz).limit(ceiling: -0.3db);
        }
    "#;
    let (prog, _) = parse_strictly(input);

    let serialized = serde_json::to_string_pretty(&prog).expect("JSON serialization failed");
    let deserialized: Program =
        serde_json::from_str(&serialized).expect("JSON deserialization failed");

    assert_eq!(prog, deserialized);
}

// =========================================================================
// 10. Robustness Fuzz Stress Testing
// =========================================================================

#[test]
fn test_adversarial_fuzz_parser_resilience() {
    let adversarial_snippets = [
        "",
        ";;;;;",
        "module",
        "module {}",
        "module { module { module {} } }",
        "use",
        "use ;;;",
        "use {}",
        "use { , , , } from M",
        "use { a as b as c } from M",
        "alias",
        "alias =",
        "alias = = =",
        "alias #a = #b = #c =",
        "use sample_pack",
        "use sample_pack \"\", from: \"\"",
        "use sample_pack \"\", url: \"\", path: \"\", source: \"\"",
        "M.P { a: 1, b: 2, c: 3 }",
        "M.P { a: 1; b: 2; c: 3; }",
        "M.P { a: , b: }",
        "module A { let x = ; fn f() { return ; } preset P = ; }",
        "module \0 null_byte { }",
        "module \u{1F980} unicode_crab { }",
    ];

    for snippet in &adversarial_snippets {
        let mut lexer = Lexer::new(snippet);
        match lexer.tokenize() {
            Ok(tokens) => {
                let mut parser = Parser::new(tokens);
                drop(parser.parse());
            }
            Err(lex_err) => {
                assert!(
                    !lex_err.is_empty(),
                    "Lexer error message must not be empty for {snippet:?}"
                );
            }
        }
    }
}
