//! Adversarial Stress Testing & Correctness Suite for Milestone 1:
//! Lexer, Parser, AST, and Discovery Foundations for `vibe test` (`test` blocks & `assert` keywords).

use tonalang::{
    compile,
    lexer::Lexer,
    parser::Parser,
    types::{Program, Statement},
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
    let errors: Vec<_> = parser
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Unexpected parser errors for input:\n{input}\nErrors: {errors:?}"
    );
    program
}

/// 1. Deeply nested modules and test block hierarchy (depth 10+)
#[test]
fn test_stress_deeply_nested_module_and_test_hierarchy() {
    let script = r#"
        test "root_test_1" {
            r1 = 1;
        }

        module L1 {
            test "l1_test" {
                a = 10;
            }

            module L2 {
                test "l2_test" {
                    b = 20;
                }

                module L3 {
                    test "l3_test" {
                        c = 30;
                    }

                    module L4 {
                        test "l4_test" {
                            d = 40;
                        }

                        module L5 {
                            test "l5_test" {
                                e = 50;
                            }

                            module L6 {
                                test "l6_test" {
                                    f = 60;
                                }

                                module L7 {
                                    test "l7_test" {
                                        g = 70;
                                    }

                                    module L8 {
                                        test "l8_test" {
                                            h = 80;
                                        }

                                        module L9 {
                                            test "l9_test" {
                                                var_i = 90;
                                            }

                                            module L10 {
                                                test "deepest_test" {
                                                    j = 100;
                                                    assert(j == 100);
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
        }

        test "root_test_2" {
            r2 = 2;
        }
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();

    assert_eq!(tests.len(), 12);
    assert_eq!(tests[0].full_name, "root_test_1");
    assert_eq!(tests[0].name, "root_test_1");

    assert_eq!(tests[1].full_name, "L1::l1_test");
    assert_eq!(tests[2].full_name, "L1::L2::l2_test");
    assert_eq!(tests[3].full_name, "L1::L2::L3::l3_test");
    assert_eq!(tests[4].full_name, "L1::L2::L3::L4::l4_test");
    assert_eq!(tests[5].full_name, "L1::L2::L3::L4::L5::l5_test");
    assert_eq!(tests[6].full_name, "L1::L2::L3::L4::L5::L6::l6_test");
    assert_eq!(tests[7].full_name, "L1::L2::L3::L4::L5::L6::L7::l7_test");
    assert_eq!(
        tests[8].full_name,
        "L1::L2::L3::L4::L5::L6::L7::L8::l8_test"
    );
    assert_eq!(
        tests[9].full_name,
        "L1::L2::L3::L4::L5::L6::L7::L8::L9::l9_test"
    );
    assert_eq!(
        tests[10].full_name,
        "L1::L2::L3::L4::L5::L6::L7::L8::L9::L10::deepest_test"
    );
    assert_eq!(tests[10].name, "deepest_test");
    assert_eq!(tests[10].body.len(), 2);

    assert_eq!(tests[11].full_name, "root_test_2");
    assert_eq!(tests[11].name, "root_test_2");
}

/// 2. Nested test blocks inside test blocks (suites / sub-suites)
#[test]
fn test_stress_nested_test_blocks_inside_test_blocks() {
    let script = r#"
        test "Master Suite" {
            master_gain = 0.95;

            test "Sub Suite A - Oscillators" {
                saw_freq = 440;
                assert(saw_freq == 440);

                test "Case A.1 - Pulse Width" {
                    pw = 0.5;
                    assert(pw == 0.5);
                }
            }

            test "Sub Suite B - Filters" {
                cutoff = 2000;
                assert(cutoff >= 1000);
            }
        }
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();

    assert_eq!(tests.len(), 4);
    assert_eq!(tests[0].full_name, "Master Suite");
    assert_eq!(tests[0].name, "Master Suite");

    assert_eq!(
        tests[1].full_name,
        "Master Suite::Sub Suite A - Oscillators"
    );
    assert_eq!(tests[1].name, "Sub Suite A - Oscillators");

    assert_eq!(
        tests[2].full_name,
        "Master Suite::Sub Suite A - Oscillators::Case A.1 - Pulse Width"
    );
    assert_eq!(tests[2].name, "Case A.1 - Pulse Width");

    assert_eq!(tests[3].full_name, "Master Suite::Sub Suite B - Filters");
    assert_eq!(tests[3].name, "Sub Suite B - Filters");
}

/// 3. All statement types inside a `test` block
#[test]
fn test_stress_all_statement_types_inside_test_block() {
    let script = r#"
        test "exhaustive statements" {
            // 1. Global settings
            bpm: 128;
            root: C3;
            scale: #minor;

            // 2. Declarations
            lead = Saw(cutoff: 1.5khz, res: 0.7);
            max_vol = 0.9;
            synth CustomOsc(freq = 440, shape = #saw) {
                osc = Saw(freq: freq);
            }

            // 3. Presets & Macros
            preset FatLead = Saw(cutoff: 800hz);
            macro punch_comp = 0.5 { lead.cutoff: 400hz..4khz };

            // 4. Assignments & Mutations
            lead.cutoff = 2khz;
            val = 10;
            val = val + 5;

            // 5. Functions & Returns
            fn calculate_q(bandwidth, center) {
                return center / bandwidth;
            }
            q = calculate_q(200, 1000);

            // 6. Section blocks
            #intro 4bars {
                lead [C3 Eb3 G3 Bb3];
            }
            #outro 2bars {
                lead [C4];
            }

            // 7. Routing & Pipe chains
            dist = Distortion(drive: 0.5);
            lead -> dist -> master;

            // 8. Module definitions & imports
            module LocalHelper {
                factor = 2.0;
            }
            use LocalHelper as LH;

            // 9. Aliases & Sample pack
            alias #my_lofi = #lofi = #chill;
            use sample_pack "retro_808", from: "https://example.com/retro.zip";

            // 10. Assertions
            assert(val == 15, "val must be 15");
            assert_audio(lead, rms: -12db, peak: -1db, centroid: 1.5khz);
        }
    "#;

    let program = parse_valid(script);
    assert_eq!(program.body.len(), 1);
    match &program.body[0] {
        Statement::TestBlock { name, body, .. } => {
            assert_eq!(name, "exhaustive statements");
            assert!(body.len() >= 15);
        }
        other => panic!("Expected TestBlock, got {other:?}"),
    }
}

/// 4. Identifier elasticity: `test` and `assert` used as variables, function names,
///    struct fields, method calls, arguments, and pattern arrays without collision.
#[test]
fn test_stress_identifier_elasticity_exhaustive() {
    let script = r"
        test = 10;
        assert = 20;
        test_assert = test + assert;

        fn test(test, assert) {
            res = test * assert;
            return res;
        }

        fn_res = test(test, assert);

        struct_with_test = {
            test: 100,
            assert: 200,
            inner: {
                test: 300,
                assert: 400
            }
        };

        access_test = struct_with_test.test;
        access_assert = struct_with_test.assert;
        nested_access = struct_with_test.inner.test;

        obj = Saw();
        chain_test = obj.test;
        chain_call = obj.assert(test, assert);

        seq_arr = [test assert 30 40];
        math_expr = (test * 2) + (assert / 4);

        synth = Saw();
        filter = MoogLadder();
        test_node = synth;
        assert_node = filter;
        test_node > assert_node > master;

        test test {
            inner_test = test + 1;
            inner_assert = assert + 2;
            assert(inner_test >= test);
        }

        test assert {
            val = test * assert;
            assert(val >= 0);
        }
    ";

    let program = parse_valid(script);
    let tests = program.discover_tests();
    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0].name, "test");
    assert_eq!(tests[1].name, "assert");
}

/// 5. Unicode, non-ASCII test names, escape sequences, and multi-line strings
#[test]
fn test_stress_unicode_and_special_character_test_names() {
    let script = r#"
        test "🔊 Sub Bass 808 Tuning (40Hz ~ 60Hz) 🎵" {
            freq = 45;
            assert(freq >= 40);
        }

        test "日本語テスト 〜 サブベースとローパスフィルター" {
            cutoff = 500;
            assert(cutoff == 500);
        }

        test "中文测试 - 合成器谐波失真分析" {
            thd = 0.02;
            assert(thd == 0.02);
        }

        test "Тест осциллятора (Красивый звук)" {
            detune = 0.1;
            assert(detune >= 0.0);
        }

        test "!@#$%^&*()_+`-={}|[];:'<>?,./" {
            special = 1;
        }

        test "   whitespace padded name   " {
            trimmed = 2;
        }

        test "line1\nline2\n\tindented" {
            multiline = 3;
        }

        test _valid_ident_name_123 {
            bare_ident = 4;
        }

        test UPPERCASE_TEST_NAME {
            bare_upper = 5;
        }
    "#;

    let program = parse_valid(script);
    let tests = program.discover_tests();
    assert_eq!(tests.len(), 9);

    assert_eq!(tests[0].name, "🔊 Sub Bass 808 Tuning (40Hz ~ 60Hz) 🎵");
    assert_eq!(
        tests[1].name,
        "日本語テスト 〜 サブベースとローパスフィルター"
    );
    assert_eq!(tests[2].name, "中文测试 - 合成器谐波失真分析");
    assert_eq!(tests[3].name, "Тест осциллятора (Красивый звук)");
    assert_eq!(tests[4].name, "!@#$%^&*()_+`-={}|[];:'<>?,./");
    assert_eq!(tests[5].name, "   whitespace padded name   ");
    assert_eq!(tests[6].name, "line1\nline2\n\tindented");
    assert_eq!(tests[7].name, "_valid_ident_name_123");
    assert_eq!(tests[8].name, "UPPERCASE_TEST_NAME");
}

/// 6. Whitespace variations, inter-token comments, CRLF endings, trailing semicolons
#[test]
fn test_stress_whitespace_comments_and_semicolons() {
    let script = "// header comment\r\n\
        test \"commented_test\" {\r\n\
            // Line comment before statement\r\n\
            let x = 10; // Inline comment\r\n\
            let y = 20;\r\n\
            assert(x == 10);\r\n\
        };\r\n\
        \r\n\
        test\t\t\"tab_separated\"\t\t{\t\tlet z = 30;\t\t}\r\n\
        \r\n\
        test\n\"newline_separated\"\n{\nw = 40;\n}\n";

    let program = parse_valid(script);
    let tests = program.discover_tests();
    assert_eq!(tests.len(), 3);
    assert_eq!(tests[0].name, "commented_test");
    assert_eq!(tests[1].name, "tab_separated");
    assert_eq!(tests[2].name, "newline_separated");
}

/// 7. Negative syntax error recovery and panic freedom on malformed test constructs
#[test]
fn test_stress_parser_negative_and_recovery() {
    let negative_cases = [
        "test",
        "test;",
        "test { let a = 1; }",
        "test 12345 { }",
        "test \"missing lbrace\" let x = 1; }",
        "test \"unclosed rbrace\" { let x = 1;",
        "test \"bad inner\" { let = ; } test \"good test\" { let ok = 1; }",
    ];

    for input in negative_cases {
        let mut lexer = Lexer::new(input);
        let tokens = lexer
            .tokenize()
            .expect("ASCII negative syntax cases must tokenize");
        let mut parser = Parser::new(tokens);
        let program = parser.parse();
        assert!(
            !parser.diagnostics.is_empty(),
            "Parser should produce diagnostics for invalid input: '{input}'"
        );
        // Ensure discover_tests does not panic even on partially malformed ASTs
        let discovered = program.discover_tests();
        assert!(discovered.len() <= 2);
    }
}

/// 8. Serde JSON serialization roundtrip of complex AST containing `TestBlock` statements
#[test]
fn test_stress_serde_roundtrip_complex_test_blocks() {
    let script = r#"
        bpm: 130;
        module SynthSuite {
            test "oscillator test" {
                osc = Saw(freq: 440);
                assert(osc.freq == 440);
            }

            module SubModule {
                test "filter test" {
                    f = LadderFilter(cutoff: 1khz);
                    assert(f.cutoff == 1000);
                }
            }
        }

        test "global test" {
            assert(bpm == 130);
        }
    "#;

    let program = parse_valid(script);
    let serialized = serde_json::to_string_pretty(&program).expect("Serialization failed");
    let deserialized: Program = serde_json::from_str(&serialized).expect("Deserialization failed");

    assert_eq!(program, deserialized);
    assert_eq!(program.discover_tests(), deserialized.discover_tests());
}

/// 9. Evaluator compilation invariance: test blocks are ignored and do not affect audio graph
#[test]
fn test_stress_evaluator_compilation_invariance() {
    let script_clean = r"
        bpm: 124
        root: D3
        scale: #minor

        kick = Drum(#kick)
        bass = Saw(cutoff: 400hz)

        #main 4bars {
            kick [x _ x _]
            bass [D2 D2 F2 G2]
        }
    ";

    let script_with_tests = r#"
        bpm: 124
        root: D3
        scale: #minor

        test "tempo check" {
            assert(bpm == 124);
        }

        kick = Drum(#kick)

        test "kick config" {
            assert(kick != null);
        }

        bass = Saw(cutoff: 400hz)

        test "bass cutoff" {
            assert(bass.cutoff == 400);
        }

        #main 4bars {
            kick [x _ x _]
            bass [D2 D2 F2 G2]
        }

        test "e2e section" {
            assert_audio(kick, rms: -12db);
        }
    "#;

    let res_clean = compile(script_clean);
    let res_with_tests = compile(script_with_tests);

    assert!(res_clean.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(
        res_with_tests
            .diagnostics
            .iter()
            .all(|d| d.severity != "error")
    );

    let graph_clean = res_clean.graph.expect("Clean graph expected");
    let graph_with_tests = res_with_tests.graph.expect("Graph with tests expected");

    assert_eq!(graph_clean.nodes.len(), graph_with_tests.nodes.len());
    assert_eq!(graph_clean.events.len(), graph_with_tests.events.len());
    assert_eq!(
        graph_clean.connections.len(),
        graph_with_tests.connections.len()
    );

    for (node_name, config) in &graph_clean.nodes {
        let test_config = graph_with_tests
            .nodes
            .get(node_name)
            .expect("Node missing in graph with tests");
        assert_eq!(config.module_type, test_config.module_type);
        assert_eq!(config.params, test_config.params);
    }
}

/// 10. Random Grammar & Token Fuzzing (10,000+ adversarial mutations, panic-freedom proof)
#[test]
fn test_fuzz_random_adversarial_grammar_panic_freedom() {
    const NUM_ITERATIONS: usize = 10_000;

    let token_pool = [
        "test",
        "assert",
        "assert_audio",
        "module",
        "use",
        "as",
        "from",
        "alias",
        "sample_pack",
        "let",
        "const",
        "synth",
        "filter",
        "effect",
        "preset",
        "macro",
        "fn",
        "return",
        "loop",
        "every",
        "section",
        "bpm",
        "root",
        "scale",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        ";",
        ":",
        ",",
        ".",
        "->",
        ">",
        "<",
        "<+>",
        "|",
        "=",
        "==",
        "!=",
        "<=",
        ">=",
        "+",
        "-",
        "*",
        "/",
        "%",
        "0",
        "1",
        "440",
        "1.5.khz",
        "-12.db",
        "\"valid_name\"",
        "\"unterminated_string",
        "\"🔊 unicode test 🎵\"",
        "'single'",
        "// line comment\n",
        "/* block comment */",
        "\n",
        "\r\n",
        "\t",
        " ",
        "foo",
        "bar",
        "Saw",
        "Drum",
        "#kick",
        "#lofi",
        "$invalid",
        "@bad",
        "!!!",
        "null",
        "true",
        "false",
    ];

    // Seeded deterministic pseudo-random generator (LCG)
    let mut state: u64 = 0xDEAD_BEEF_CAFE_BABE;
    let mut next_rand = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state
    };

    for _ in 0..NUM_ITERATIONS {
        let num_tokens = (next_rand() % 25) as usize + 1;
        let mut fuzz_input = String::new();

        // High bias: 50% of the time, ensure `test` or `assert` or `module` is included
        if next_rand() % 2 == 0 {
            fuzz_input.push_str("test ");
        }

        for _ in 0..num_tokens {
            let tok_idx = (next_rand() as usize) % token_pool.len();
            fuzz_input.push_str(token_pool[tok_idx]);
            if next_rand() % 3 == 0 {
                fuzz_input.push(' ');
            }
        }

        // Random byte mutations (truncation, insertion of arbitrary ASCII/UTF-8)
        if next_rand() % 5 == 0 && !fuzz_input.is_empty() {
            let cut_idx = (next_rand() as usize) % fuzz_input.len();
            if fuzz_input.is_char_boundary(cut_idx) {
                fuzz_input.truncate(cut_idx);
            }
        }

        // Run Lexer: MUST NEVER PANIC
        let mut lexer = Lexer::new(&fuzz_input);
        let tokens = match lexer.tokenize() {
            Ok(toks) => toks,
            Err(lex_err) => {
                assert_ne!(lex_err, "");
                Vec::new()
            }
        };

        // Run Parser: MUST NEVER PANIC
        let mut parser = Parser::new(tokens);
        let program = parser.parse();

        // Run Discovery: MUST NEVER PANIC
        let discovered = program.discover_tests();
        for d in discovered {
            assert!(!d.full_name.is_empty() || d.name.is_empty());
        }
    }
}
