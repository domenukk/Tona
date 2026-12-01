//! Empirical Challenge Test Suite for Milestone 1:
//! 1. Non-interference verification on audio song compilation and playback graphs.
//! 2. Hierarchical test discovery accuracy and robustness in `Program::discover_tests()`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use tonalang::{
    compile,
    lexer::Lexer,
    parser::Parser,
    types::{CompiledGraph, Program, Statement},
};

fn parse_strict(input: &str) -> Program {
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    assert!(
        parser.diagnostics.is_empty(),
        "Unexpected parser diagnostics on valid input: {:?}",
        parser.diagnostics
    );
    program
}

fn assert_graphs_identical(desc: &str, orig: &CompiledGraph, injected: &CompiledGraph) {
    assert_eq!(
        orig.bpm, injected.bpm,
        "[{desc}] BPM mismatch: {} vs {}",
        orig.bpm, injected.bpm
    );
    assert_eq!(
        orig.root, injected.root,
        "[{desc}] Root note mismatch: {} vs {}",
        orig.root, injected.root
    );
    assert_eq!(
        orig.scale, injected.scale,
        "[{desc}] Scale mismatch: {} vs {}",
        orig.scale, injected.scale
    );
    assert_eq!(
        orig.loop_length_beats, injected.loop_length_beats,
        "[{desc}] Loop length mismatch: {} vs {}",
        orig.loop_length_beats, injected.loop_length_beats
    );

    // Assert exact node keys and parameter values
    let mut orig_node_keys: Vec<_> = orig.nodes.keys().collect();
    let mut inj_node_keys: Vec<_> = injected.nodes.keys().collect();
    orig_node_keys.sort();
    inj_node_keys.sort();
    assert_eq!(
        orig_node_keys, inj_node_keys,
        "[{desc}] Node set mismatch.\nOrig: {orig_node_keys:?}\nInj: {inj_node_keys:?}"
    );

    for (k, orig_node) in &orig.nodes {
        let inj_node = injected
            .nodes
            .get(k)
            .unwrap_or_else(|| panic!("[{desc}] Node {k} missing in injected graph"));
        assert_eq!(
            orig_node.module_type, inj_node.module_type,
            "[{desc}] Module type mismatch for node {k}"
        );
        assert_eq!(
            orig_node.params, inj_node.params,
            "[{desc}] Parameters mismatch for node {k}"
        );
    }

    // Assert exact audio and modulation connections
    assert_eq!(
        orig.connections.len(),
        injected.connections.len(),
        "[{desc}] Connection count mismatch: {} vs {}",
        orig.connections.len(),
        injected.connections.len()
    );
    for conn in &orig.connections {
        let matching = injected.connections.iter().any(|c| {
            c.source_id == conn.source_id
                && c.target_id == conn.target_id
                && c.is_modulation == conn.is_modulation
                && c.target_param == conn.target_param
        });
        assert!(
            matching,
            "[{desc}] Missing connection in injected graph: {conn:?}"
        );
    }

    // Assert scheduled audio events
    assert_eq!(
        orig.events.len(),
        injected.events.len(),
        "[{desc}] Scheduled event count mismatch: {} vs {}",
        orig.events.len(),
        injected.events.len()
    );
    for (i, (oe, ie)) in orig.events.iter().zip(&injected.events).enumerate() {
        assert_eq!(
            oe.time_in_beats, ie.time_in_beats,
            "[{desc}] Event {i} time mismatch: {} vs {}",
            oe.time_in_beats, ie.time_in_beats
        );
        assert_eq!(
            oe.target_id, ie.target_id,
            "[{desc}] Event {i} target mismatch: {} vs {}",
            oe.target_id, ie.target_id
        );
        assert_eq!(
            oe.event_type, ie.event_type,
            "[{desc}] Event {i} event_type mismatch: {} vs {}",
            oe.event_type, ie.event_type
        );
        assert_eq!(oe.params, ie.params, "[{desc}] Event {i} params mismatch");
    }

    // Assert sections
    assert_eq!(
        orig.sections, injected.sections,
        "[{desc}] Sections map mismatch"
    );
}

// =========================================================================
// SECTION 1: Non-Interference Corpus Challenge across all 43 .tona Songs
// =========================================================================

fn collect_all_corpus_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = if manifest_dir.ends_with("tonalang") {
        manifest_dir
            .parent()
            .and_then(Path::parent)
            .unwrap_or(&manifest_dir)
    } else {
        manifest_dir.as_path()
    };

    let roots = [
        workspace_root.join("examples"),
        workspace_root.join("crates/tonalang/examples"),
    ];
    for root in &roots {
        if root.is_dir() {
            let entries = fs::read_dir(root).expect("Failed to read corpus directory");
            for entry in entries {
                let entry = entry.expect("Failed to read corpus directory entry");
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "tona") {
                    files.push(path);
                }
            }
        }
    }
    files.sort();
    files
}

#[test]
fn test_corpus_non_interference_header_and_footer_injections() {
    let files = collect_all_corpus_files();
    assert!(
        files.len() >= 30,
        "Expected at least 30 corpus files, found {}",
        files.len()
    );

    let test_header = r#"
        test "pre_flight_check" {
            sample_rate = 48000;
            nyquist = sample_rate / 2;
            assert(nyquist == 24000, "Nyquist frequency check");
        }
    "#;

    let test_footer = r#"
        test "post_flight_check" {
            buffer_size = 512;
            assert(buffer_size > 0);
            check_val = buffer_size * 2;
            assert(check_val == 1024);
        }
    "#;

    for path in &files {
        let path_str = path.display().to_string();
        let content =
            fs::read_to_string(path).unwrap_or_else(|e| panic!("Failed to read {path_str}: {e}"));

        let orig_res = compile(&content);
        if orig_res.graph.is_none() {
            continue; // Skip files that don't produce audio graphs
        }
        let orig_graph = orig_res.graph.unwrap();

        // 1. Inject at header
        let injected_header = format!("{test_header}\n{content}");
        let header_res = compile(&injected_header);
        let header_graph = header_res
            .graph
            .unwrap_or_else(|| panic!("Failed to compile header-injected {path_str}"));
        assert_graphs_identical(
            &format!("Header injected: {path_str}"),
            &orig_graph,
            &header_graph,
        );

        // 2. Inject at footer
        let injected_footer = format!("{content}\n{test_footer}");
        let footer_res = compile(&injected_footer);
        let footer_graph = footer_res
            .graph
            .unwrap_or_else(|| panic!("Failed to compile footer-injected {path_str}"));
        assert_graphs_identical(
            &format!("Footer injected: {path_str}"),
            &orig_graph,
            &footer_graph,
        );

        // 3. Inject both header and footer and nested module tests
        let injected_both = format!(
            "{test_header}\n\
             module SongQualitySuite {{\n\
                 test \"sub_harmonic_audit\" {{\n\
                     freq = 55.0\n\
                     assert(freq > 20.0)\n\
                 }}\n\
             }}\n\
             {content}\n\
             {test_footer}"
        );
        let both_res = compile(&injected_both);
        let both_graph = both_res
            .graph
            .unwrap_or_else(|| panic!("Failed to compile both-injected {path_str}"));
        assert_graphs_identical(
            &format!("Both injected: {path_str}"),
            &orig_graph,
            &both_graph,
        );
    }
}

// =========================================================================
// SECTION 2: Adversarial Identifier & Scope Shadowing Challenge
// =========================================================================

#[test]
fn test_adversarial_identifier_shadowing_inside_test_blocks() {
    // We create a song that declares standard instruments: `lead`, `bass`, `kick`, `master`, `space`, `echo`.
    // Inside multiple `test` blocks, we intentionally shadow those names with different values,
    // mutate them, define conflicting functions, or create fake notes.
    // In normal compilation mode, none of these should leak into the song environment or audio graph.
    let song = r#"
        bpm: 140
        root: F3
        scale: #minor

        kick = Drum(#kick, punch: 0.9)
        bass = AnalogMono(cutoff: 350hz, res: 0.7)
        lead = PolySynth(waveform: #saw, cutoff: 2.2khz)

        test "adversarial shadow lead and bass" {
            lead = 999999
            bass = "not_a_synth"
            kick = false
            master = 0.0
            space = [1 2 3 4]
            out = "fake_output"
            fn compute_lead(lead) { return lead * 2 }
            assert(lead == 999999)
        }

        #main 4bars {
            kick [x _ x _]
            bass [F1 _ _ F1]
            lead [F3 Ab3 C4 Eb4]
        }

        test "adversarial shadow routing and events" {
            kick = 123
            lead = Saw()
            lead -> master
            assert(kick == 123)
        }
    "#;

    let baseline_clean = r#"
        bpm: 140
        root: F3
        scale: #minor

        kick = Drum(#kick, punch: 0.9)
        bass = AnalogMono(cutoff: 350hz, res: 0.7)
        lead = PolySynth(waveform: #saw, cutoff: 2.2khz)

        #main 4bars {
            kick [x _ x _]
            bass [F1 _ _ F1]
            lead [F3 Ab3 C4 Eb4]
        }
    "#;

    let orig_graph = compile(baseline_clean).graph.expect("Clean song compile");
    let test_graph = compile(song).graph.expect("Shadowed song compile");

    assert_graphs_identical("Adversarial Identifier Shadowing", &orig_graph, &test_graph);
}

// =========================================================================
// SECTION 3: Opt-Out Directives & Master Chain Non-Interference
// =========================================================================

#[test]
fn test_opt_out_directives_non_interference_with_test_blocks() {
    let scripts = [
        // automix: off
        (
            "automix: off\nbpm: 120\nlead = Saw()\n#a 2bars { lead [C3] }",
            "test \"audit automix\" { automix = 1 }\nautomix: off\ntest \"mid\" { x = 2 }\nbpm: 120\nlead = Saw()\n#a 2bars { lead [C3] }\ntest \"end\" { y = 3 }",
        ),
        // mastering: #raw
        (
            "mastering: #raw\nbpm: 128\nbass = SubBass\n#a 2bars { bass [C2] }",
            "mastering: #raw\ntest \"audit mastering\" { mastering = #raw }\nbpm: 128\nbass = SubBass\n#a 2bars { bass [C2] }",
        ),
    ];

    for (i, (base, with_tests)) in scripts.iter().enumerate() {
        let orig = compile(base).graph.expect("base graph");
        let inj = compile(with_tests).graph.expect("injected graph");
        assert_graphs_identical(&format!("Opt-out case {i}"), &orig, &inj);
    }
}

// =========================================================================
// SECTION 4: Exhaustive Hierarchical Test Discovery Oracle & Fuzzing
// =========================================================================

/// Reference Oracle for Test Discovery:
/// A simple, independent visitor that recursively collects test blocks with full namespace paths.
#[derive(Debug, PartialEq, Eq)]
struct OracleTestResult {
    full_name: String,
    name: String,
    loc_line: usize,
    loc_col: usize,
}

fn oracle_collect_tests(program: &Program) -> Vec<OracleTestResult> {
    let mut results = Vec::new();
    oracle_walk_statements(&program.body, "", &mut results);
    results
}

fn oracle_walk_statements(stmts: &[Statement], current_ns: &str, out: &mut Vec<OracleTestResult>) {
    for stmt in stmts {
        match stmt {
            Statement::TestBlock { name, body, loc } => {
                let full = if current_ns.is_empty() {
                    name.clone()
                } else {
                    format!("{current_ns}::{name}")
                };
                out.push(OracleTestResult {
                    full_name: full.clone(),
                    name: name.clone(),
                    loc_line: loc.line,
                    loc_col: loc.column,
                });
                // Recurse into nested test blocks if any
                oracle_walk_statements(body, &full, out);
            }
            Statement::ModuleDef { name, body, .. } => {
                let full = if current_ns.is_empty() {
                    name.clone()
                } else {
                    format!("{current_ns}::{name}")
                };
                oracle_walk_statements(body, &full, out);
            }
            _ => {}
        }
    }
}

#[test]
fn test_hierarchical_discovery_deep_nesting_25_levels() {
    use std::fmt::Write as _;
    let mut script = String::new();
    let depth = 25;
    for i in 1..=depth {
        writeln!(script, "module Level{i} {{").expect("infallible String write");
        writeln!(script, "test \"test_at_level_{i}\" {{ let x = {i}; }}")
            .expect("infallible String write");
    }
    for _ in 1..=depth {
        script.push_str("}\n");
    }

    let program = parse_strict(&script);
    let discovered = program.discover_tests();
    let oracle = oracle_collect_tests(&program);

    assert_eq!(discovered.len(), depth);
    assert_eq!(discovered.len(), oracle.len());

    for (i, (d, o)) in discovered.iter().zip(&oracle).enumerate() {
        assert_eq!(d.full_name, o.full_name, "Mismatch at depth {i}");
        assert_eq!(d.name, o.name);
        assert_eq!(d.loc.line, o.loc_line);
        assert_eq!(d.loc.column, o.loc_col);
    }

    // Verify deepest test full_name
    let mut expected_deep = String::new();
    for i in 1..=depth {
        if i > 1 {
            expected_deep.push_str("::");
        }
        write!(expected_deep, "Level{i}").expect("infallible String write");
    }
    write!(expected_deep, "::test_at_level_{depth}").expect("infallible String write");
    assert_eq!(discovered[depth - 1].full_name, expected_deep);
}

#[test]
fn test_hierarchical_discovery_wide_50_sibling_modules() {
    use std::fmt::Write as _;
    let mut script = String::new();
    let count = 50;
    for i in 1..=count {
        write!(
            script,
            "module Package{i:02} {{\n\
                 test \"unit_alpha\" {{ let a = 1; }}\n\
                 test \"unit_beta\" {{ let b = 2; }}\n\
             }}\n"
        )
        .expect("infallible String write");
    }

    let program = parse_strict(&script);
    let discovered = program.discover_tests();
    let oracle = oracle_collect_tests(&program);

    assert_eq!(discovered.len(), count * 2);
    assert_eq!(discovered.len(), oracle.len());

    for (d, o) in discovered.iter().zip(&oracle) {
        assert_eq!(d.full_name, o.full_name);
        assert_eq!(d.name, o.name);
    }
}

#[test]
fn test_hierarchical_discovery_recursive_and_mixed_constructs() {
    let script = r#"
        test "root_1" {
            let a = 1;
        }

        module AudioCore {
            let base_freq = 440;

            test "oscillator_phase" {
                let p = 0.0;
            }

            module InternalFilters {
                test "ladder_24db_cutoff" {
                    let cutoff = 1000;
                    test "nested_resonance_edge_case" {
                        let res = 0.99;
                    }
                }
            }

            test "amplifier_gain" {
                let g = 1.0;
            }
        }

        test "root_2" {
            let b = 2;
        }
    "#;

    let program = parse_strict(script);
    let discovered = program.discover_tests();
    let oracle = oracle_collect_tests(&program);

    assert_eq!(discovered.len(), 6);
    assert_eq!(discovered.len(), oracle.len());

    let names: Vec<_> = discovered.iter().map(|d| d.full_name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "root_1",
            "AudioCore::oscillator_phase",
            "AudioCore::InternalFilters::ladder_24db_cutoff",
            "AudioCore::InternalFilters::ladder_24db_cutoff::nested_resonance_edge_case",
            "AudioCore::amplifier_gain",
            "root_2",
        ]
    );

    for (d, o) in discovered.iter().zip(&oracle) {
        assert_eq!(d.full_name, o.full_name);
        assert_eq!(d.name, o.name);
        assert_eq!(d.loc.line, o.loc_line);
        assert_eq!(d.loc.column, o.loc_col);
    }
}

#[test]
fn test_hierarchical_discovery_special_names_and_unicode() {
    let script = r#"
        test "test with spaces and symbols !@#$%^&*()_+" {
            let s = 1;
        }

        test "🎵 PolySynth Russian Rave 808 🔥" {
            let rave = 100;
        }

        module Special_Names_123 {
            test "hyphenated-name-and.dots" {
                let x = 1;
            }
            test bare_identifier_name {
                let y = 2;
            }
        }
    "#;

    let program = parse_strict(script);
    let discovered = program.discover_tests();
    let oracle = oracle_collect_tests(&program);

    assert_eq!(discovered.len(), 4);
    assert_eq!(discovered.len(), oracle.len());

    assert_eq!(
        discovered[0].full_name,
        "test with spaces and symbols !@#$%^&*()_+"
    );
    assert_eq!(discovered[1].full_name, "🎵 PolySynth Russian Rave 808 🔥");
    assert_eq!(
        discovered[2].full_name,
        "Special_Names_123::hyphenated-name-and.dots"
    );
    assert_eq!(
        discovered[3].full_name,
        "Special_Names_123::bare_identifier_name"
    );
}

// =========================================================================
// SECTION 5: Differential Tree Fuzzing with Randomly Generated Hierarchies
// =========================================================================

#[derive(Default)]
struct SimpleRng(u64);

impl SimpleRng {
    const fn new(seed: u64) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }
    const fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 32) as u32
    }
    const fn gen_range(&mut self, min: usize, max: usize) -> usize {
        if min >= max {
            return min;
        }
        min + (self.next_u32() as usize % (max - min + 1))
    }
}

fn generate_random_ast_node(rng: &mut SimpleRng, depth: usize, max_depth: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let num_items = rng.gen_range(1, 4);

    for idx in 0..num_items {
        let choice = rng.gen_range(0, 4);
        match choice {
            0 if depth < max_depth => {
                // Nested module
                let mod_name = format!("Mod_{depth}_{idx}_{}", rng.next_u32() % 1000);
                writeln!(out, "module {mod_name} {{").expect("infallible String write");
                out.push_str(&generate_random_ast_node(rng, depth + 1, max_depth));
                out.push_str("}\n");
            }
            1 => {
                // Test with string name
                let test_name = format!("test_str_{depth}_{idx}_{}", rng.next_u32() % 1000);
                writeln!(
                    out,
                    "test \"{test_name}\" {{\n  val = 42;\n  assert(val == 42);\n}}"
                )
                .expect("infallible String write");
            }
            2 => {
                // Test with ident name
                let test_name = format!("test_ident_{depth}_{idx}_{}", rng.next_u32() % 1000);
                writeln!(out, "test {test_name} {{\n  flag = true;\n}}")
                    .expect("infallible String write");
            }
            _ => {
                // Regular statement (preset, let, etc.)
                let var_name = format!("var_{depth}_{idx}_{}", rng.next_u32() % 1000);
                writeln!(out, "let {var_name} = {};", rng.next_u32() % 100)
                    .expect("infallible String write");
            }
        }
    }
    out
}

#[test]
fn test_differential_fuzzing_random_hierarchies_100_iterations() {
    let mut rng = SimpleRng::new(0xDEAD_BEEF_CAFE_1234_u64);

    for iteration in 1..=100 {
        let max_depth = rng.gen_range(2, 6);
        let script = generate_random_ast_node(&mut rng, 0, max_depth);

        let mut lexer = Lexer::new(&script);
        let tokens = match lexer.tokenize() {
            Ok(toks) => toks,
            Err(lex_err) => {
                panic!("Generated AST failed to tokenize on iter {iteration}: {lex_err}")
            }
        };
        let mut parser = Parser::new(tokens);
        let program = parser.parse();

        if !parser.diagnostics.is_empty() {
            continue;
        }

        let discovered = program.discover_tests();
        let oracle = oracle_collect_tests(&program);

        assert_eq!(
            discovered.len(),
            oracle.len(),
            "Mismatch in iteration {iteration} test counts"
        );

        for (d, o) in discovered.iter().zip(&oracle) {
            assert_eq!(
                d.full_name, o.full_name,
                "Mismatch in iteration {iteration} full_name"
            );
            assert_eq!(d.name, o.name, "Mismatch in iteration {iteration} name");
        }
    }
}

// =========================================================================
// SECTION 6: Serde Roundtrip & Discover Tests Parity
// =========================================================================

#[test]
fn test_serde_roundtrip_preserves_discover_tests() {
    let script = r#"
        test "top_test" {
            x = 10;
        }

        module DSP {
            test "dsp_unit" {
                y = 20;
            }
            module Filter {
                test "filter_unit" {
                    z = 30;
                }
            }
        }
    "#;

    let original_prog = parse_strict(script);
    let original_discovered = original_prog.discover_tests();

    let json = serde_json::to_string(&original_prog).expect("JSON serialization failed");
    let deserialized_prog: Program =
        serde_json::from_str(&json).expect("JSON deserialization failed");
    let deserialized_discovered = deserialized_prog.discover_tests();

    assert_eq!(original_discovered.len(), deserialized_discovered.len());
    for (orig, de) in original_discovered.iter().zip(&deserialized_discovered) {
        assert_eq!(orig.full_name, de.full_name);
        assert_eq!(orig.name, de.name);
        assert_eq!(orig.body, de.body);
        assert_eq!(orig.loc, de.loc);
    }
}
