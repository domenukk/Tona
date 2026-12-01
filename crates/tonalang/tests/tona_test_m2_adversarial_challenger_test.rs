//! M2 Challenger 1 Empirical Adversarial Stress Test Suite.
//!
//! Thoroughly stress-tests Milestone 2:
//! 1. Truthiness edge cases in assertions (`assert`, `assert_eq`, `assert_ne`).
//! 2. Strict variable and environment isolation across consecutive test executions.
//! 3. Multi-tier module hierarchy inheritance, scope shadowing, and module-level test blocks.
//! 4. Fail-fast short-circuit execution semantics and test runner configuration.
//! 5. Audio assertion criteria, DSP metrics analysis, and silence/clipping detection.
//! 6. Complete isolation of test blocks from normal compilation (`compile`).

use tonalang::{
    AudioAssertCriteria, TestRunner, TestRunnerConfig, compile, types::constants::SEVERITY_ERROR,
};

// =========================================================================
// 1. Truthiness Edge Cases in Assertions
// =========================================================================

#[test]
fn test_adversarial_truthiness_all_falsy_variants() {
    // Each falsy value should fail assert() individually
    let falsy_snippets = [
        ("false literal", "false"),
        ("zero integer", "0"),
        ("zero float", "0.0"),
        ("negative zero", "-0.0"),
        ("empty string", r#""""#),
        ("string zero", r#""0""#),
        ("string false", r#""false""#),
        ("empty array", "[]"),
        ("empty object", "{}"),
    ];

    let runner = TestRunner::new(TestRunnerConfig::default());

    for (desc, val) in falsy_snippets {
        let source = format!(
            r#"
            test "falsy test: {desc}" {{
                assert({val}, "expected falsy failure for {desc}")
            }}
            "#
        );
        let report = runner.run_source("falsy_test.tona", &source);
        assert_eq!(
            report.failed, 1,
            "Expected failure for falsy case '{desc}', but passed: assert({val})"
        );
        assert_eq!(report.passed, 0);
        let failure_msg = report.tests[0].failure_message.as_deref().unwrap_or("");
        assert!(
            failure_msg.contains("Assertion failed"),
            "Error message should indicate assertion failure for '{desc}', got: {failure_msg}"
        );
    }
}

#[test]
fn test_adversarial_truthiness_all_truthy_variants() {
    let source = r#"
        test "all truthy variants" {
            assert(true)
            assert(1)
            assert(-1)
            assert(0.00001)
            assert(-999.5)
            assert("true")
            assert("hello")
            assert("1")
            assert(" ")
            assert([0])
            assert([""])
            assert([false])
            assert([[ ]])
            assert({ a: 0 })
            assert({ "false": false })
            assert(1 == 1)
            assert(2.5 * 2 == 5.0)
            assert(10 >= 2)
            assert(-5 <= 0)
            assert(10 != 5)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("truthy_test.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Expected all truthy assertions to pass, but failed with: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
    assert!(report.is_success());
}

#[test]
fn test_adversarial_truthiness_named_arguments() {
    let source = r#"
        test "named argument assertions" {
            assert(cond: true, msg: "should pass")
            assert(condition: true, message: "should pass")
            assert_eq(actual: 42, expected: 42, msg: "integers match")
            assert_eq(left: "synth", right: "synth", msg: "strings match")
            assert_eq(a: [1, 2], b: [1, 2], msg: "arrays match")
            assert_ne(actual: 100, expected: 200, msg: "different numbers")
            assert_ne(left: "saw", right: "sine", msg: "different wave names")
            assert_ne(a: true, b: false, msg: "different booleans")
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("named_args_test.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Failed named args with: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
}

#[test]
fn test_adversarial_assert_missing_arguments_error() {
    let source = r#"
        test "missing assert args" {
            assert()
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("missing_args.tona", source);

    assert_eq!(report.failed, 1);
    let msg = report.tests[0].failure_message.as_deref().unwrap_or("");
    assert!(msg.contains("requires at least 1 argument"));
}

#[test]
fn test_adversarial_assert_eq_and_ne_missing_args_error() {
    let source_eq = r#"
        test "missing assert_eq args" {
            assert_eq(42)
        }
    "#;
    let runner = TestRunner::new(TestRunnerConfig::default());
    let report_eq = runner.run_source("missing_eq.tona", source_eq);
    assert_eq!(report_eq.failed, 1);
    let msg_eq = report_eq.tests[0].failure_message.as_deref().unwrap_or("");
    assert!(msg_eq.contains("requires 2 arguments"));

    let source_ne = r#"
        test "missing assert_ne args" {
            assert_ne(42)
        }
    "#;
    let report_ne = runner.run_source("missing_ne.tona", source_ne);
    assert_eq!(report_ne.failed, 1);
    let msg_ne = report_ne.tests[0].failure_message.as_deref().unwrap_or("");
    assert!(msg_ne.contains("requires 2 arguments"));
}

// =========================================================================
// 2. Equality, Enharmonics & Complex Types (`assert_eq`, `assert_ne`)
// =========================================================================

#[test]
fn test_adversarial_assert_eq_enharmonics_and_units() {
    let source = r#"
        test "enharmonics and unit equivalents" {
            // Enharmonic notes
            assert_eq(C#4, Db4)
            assert_eq(F#3, Gb3)
            assert_eq(D#5, Eb5)
            assert_eq(G#2, Ab2)
            assert_eq(A#4, Bb4)
            assert_eq(B#3, C4)
            assert_eq(Cb4, B3)
            assert_eq(E#4, F4)
            assert_eq(Fb4, E4)

            // Note to MIDI number equivalents
            assert_eq(C4, 60)
            assert_eq(A4, 69)
            assert_eq(C0, 12)
            assert_eq(G9, 127)

            // Frequency units
            assert_eq(440hz, 440)
            assert_eq(1khz, 1000)
            assert_eq(2.5khz, 2500)

            // Time units
            assert_eq(500ms, 0.5)
            assert_eq(250ms, 0.25)
            assert_eq(2s, 2.0)
            assert_eq(1.5s, 1.5)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("enharmonics.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Enharmonics test failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
}

#[test]
fn test_adversarial_assert_eq_nested_structures() {
    let source = r#"
        test "nested collections comparison" {
            // Nested arrays
            assert_eq([[1, 2], [3, 4]], [[1, 2], [3, 4]])
            assert_ne([[1, 2], [3, 4]], [[1, 2], [3, 99]])
            assert_ne([[1, 2]], [[1, 2], [3, 4]])

            // Nested objects
            assert_eq({ config: { gain: 0.8, cutoff: 1000 } }, { config: { gain: 0.8, cutoff: 1000 } })
            assert_ne({ config: { gain: 0.8 } }, { config: { gain: 0.5 } })
            assert_ne({ a: 1 }, { a: 1, b: 2 })

            // Mixed structures
            assert_eq({ notes: [60, 64, 67] }, { notes: [C4, E4, G4] })
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("nested_structures.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Nested structures failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
}

// =========================================================================
// 3. Variable & Environment Isolation Across Consecutive Tests
// =========================================================================

#[test]
fn test_adversarial_strict_variable_isolation_between_tests() {
    let source = r#"
        base_global = 100
        shared_array = [1, 2, 3]

        test "test_1_mutates_environment" {
            assert_eq(base_global, 100)
            base_global = 999
            assert_eq(base_global, 999)

            local_test_1 = "secret_value_1"
            assert_eq(local_test_1, "secret_value_1")
        }

        test "test_2_verifies_isolation_from_test_1" {
            // base_global must be restored to 100, not 999
            assert_eq(base_global, 100)

            // Mutate base_global differently in test 2
            base_global = 555
            assert_eq(base_global, 555)

            local_test_2 = "secret_value_2"
            assert_eq(local_test_2, "secret_value_2")
        }

        test "test_3_verifies_isolation_from_test_2" {
            // base_global must still be 100
            assert_eq(base_global, 100)
            assert_eq(shared_array, [1, 2, 3])
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("isolation.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Isolation test failed with: {:?}",
        report
            .tests
            .iter()
            .filter_map(|t| t.failure_message.as_ref())
            .collect::<Vec<_>>()
    );
    assert_eq!(report.passed, 3);
    assert_eq!(report.tests.len(), 3);
}

#[test]
fn test_adversarial_synth_and_track_declaration_isolation() {
    let source = r#"
        bpm: 128
        lead = PolySynth(waveform: #saw, gain: 0.5)

        test "test_track_redefinition_1" {
            lead = PolySynth(waveform: #square, gain: 0.9)
            lead [C4 E4 G4]
            assert(true)
        }

        test "test_track_redefinition_2" {
            // Should see original lead with gain 0.5
            lead [A4 C5 E5]
            assert(true)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("track_isolation.tona", source);

    assert_eq!(report.failed, 0);
    assert_eq!(report.passed, 2);
}

// =========================================================================
// 4. Multi-Tier Module Hierarchy, Scoping & Module Test Blocks
// =========================================================================

#[test]
fn test_adversarial_multi_tier_module_hierarchy_test_scoping() {
    let source = r#"
        root_val = "root"

        module Level1 {
            l1_val = 10
            shadow_val = "level1"

            test "unit_level1" {
                assert_eq(root_val, "root")
                assert_eq(l1_val, 10)
                assert_eq(shadow_val, "level1")
            }

            module Level2 {
                l2_val = 20
                shadow_val = "level2"

                test "unit_level2" {
                    assert_eq(root_val, "root")
                    assert_eq(l1_val, 10)
                    assert_eq(l2_val, 20)
                    assert_eq(shadow_val, "level2")
                }

                module Level3 {
                    l3_val = 30
                    shadow_val = "level3"

                    test "unit_level3" {
                        assert_eq(root_val, "root")
                        assert_eq(l1_val, 10)
                        assert_eq(l2_val, 20)
                        assert_eq(l3_val, 30)
                        assert_eq(shadow_val, "level3")
                    }
                }
            }
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("multi_tier.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Multi-tier scoping failed: {:?}",
        report
            .tests
            .iter()
            .filter_map(|t| t.failure_message.as_ref())
            .collect::<Vec<_>>()
    );
    assert_eq!(report.passed, 3);
    assert_eq!(report.tests.len(), 3);
    assert_eq!(report.tests[0].name, "Level1::unit_level1");
    assert_eq!(report.tests[1].name, "Level1::Level2::unit_level2");
    assert_eq!(report.tests[2].name, "Level1::Level2::Level3::unit_level3");
}

#[test]
fn test_adversarial_module_variable_mutation_isolation() {
    let source = r#"
        module SynthEngine {
            filter_cutoff = 1000hz

            test "test_mutate_module_var" {
                assert_eq(filter_cutoff, 1000)
                filter_cutoff = 2500hz
                assert_eq(filter_cutoff, 2500)
            }

            test "test_verify_module_var_isolated" {
                // Must be reset to original 1000hz
                assert_eq(filter_cutoff, 1000)
            }
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("mod_isolation.tona", source);

    assert_eq!(report.failed, 0);
    assert_eq!(report.passed, 2);
}

// =========================================================================
// 5. Fail-Fast Short-Circuit Semantics & Filtering
// =========================================================================

#[test]
fn test_adversarial_fail_fast_short_circuit_behavior() {
    let source = r#"
        test "test_step_1_passes" {
            assert(true)
        }

        test "test_step_2_passes" {
            assert_eq(2 + 2, 4)
        }

        test "test_step_3_FAILS" {
            assert(false, "critical failure at step 3")
        }

        test "test_step_4_should_be_skipped" {
            assert(true)
        }

        test "test_step_5_should_be_skipped" {
            assert(true)
        }
    "#;

    // 1. With fail_fast = true
    let config_fast = TestRunnerConfig {
        fail_fast: true,
        ..TestRunnerConfig::default()
    };
    let runner_fast = TestRunner::new(config_fast);
    let report_fast = runner_fast.run_source("fail_fast.tona", source);

    // Exactly 3 tests run: 2 passed, 1 failed. Steps 4 and 5 were NOT executed.
    assert_eq!(report_fast.tests.len(), 3);
    assert_eq!(report_fast.passed, 2);
    assert_eq!(report_fast.failed, 1);
    assert_eq!(report_fast.tests[2].name, "test_step_3_FAILS");
    assert!(!report_fast.tests[2].passed);

    // 2. With fail_fast = false
    let config_all = TestRunnerConfig {
        fail_fast: false,
        ..TestRunnerConfig::default()
    };
    let runner_all = TestRunner::new(config_all);
    let report_all = runner_all.run_source("fail_fast.tona", source);

    // All 5 tests run: 4 passed, 1 failed.
    assert_eq!(report_all.tests.len(), 5);
    assert_eq!(report_all.passed, 4);
    assert_eq!(report_all.failed, 1);
}

#[test]
fn test_adversarial_filtering_combinations() {
    let source = r#"
        module Audio {
            test "dsp::sine" { assert(true) }
            test "dsp::saw" { assert(true) }
            test "fx::reverb" { assert(true) }
        }

        module MIDI {
            test "midi::chords" { assert(true) }
            test "midi::scales" { assert(true) }
        }

        test "root::benchmark" { assert(true) }
    "#;

    // Filter "dsp"
    let runner_dsp = TestRunner::new(TestRunnerConfig {
        filter: Some("dsp".to_string()),
        ..TestRunnerConfig::default()
    });
    let report_dsp = runner_dsp.run_source("suite.tona", source);
    assert_eq!(report_dsp.tests.len(), 2);
    assert_eq!(report_dsp.passed, 2);

    // Filter "MIDI::"
    let runner_midi = TestRunner::new(TestRunnerConfig {
        filter: Some("MIDI::".to_string()),
        ..TestRunnerConfig::default()
    });
    let report_midi = runner_midi.run_source("suite.tona", source);
    assert_eq!(report_midi.tests.len(), 2);
    assert_eq!(report_midi.passed, 2);

    // Filter "nonexistent_pattern"
    let runner_none = TestRunner::new(TestRunnerConfig {
        filter: Some("nonexistent_pattern".to_string()),
        ..TestRunnerConfig::default()
    });
    let report_none = runner_none.run_source("suite.tona", source);
    assert_eq!(report_none.tests.len(), 0);
    assert_eq!(report_none.passed, 0);
    assert_eq!(report_none.failed, 0);
}

#[test]
fn test_adversarial_syntax_and_tokenize_errors() {
    // Malformed syntax: unclosed brace / invalid expression
    let syntax_err_source = r#"
        test "broken syntax" {
            x = + * 123;
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report_syntax = runner.run_source("broken.tona", syntax_err_source);

    assert_eq!(report_syntax.failed, 1);
    assert_eq!(report_syntax.passed, 0);
    assert_eq!(report_syntax.tests[0].name, "<syntax>");
    assert!(!report_syntax.tests[0].passed);
}

// =========================================================================
// 6. Audio Assertions & Signal Analysis Edge Cases
// =========================================================================

#[test]
fn test_adversarial_assert_audio_pass_and_fail_metrics() {
    let source = r#"
        bpm: 120
        lead = PolySynth(waveform: #saw, gain: 0.7)

        test "audio_active_lead_passes" {
            lead [C4 E4 G4 B4]
            assert_audio(lead, dur: 0.5, non_silent: true, peak_min: -40.0, peak_max: 0.0, clipping: false)
        }

        test "audio_impossible_centroid_fails" {
            lead [C4]
            // Centroid min 30000 Hz is impossible for 44.1kHz audio (Nyquist is 22050 Hz)
            assert_audio(lead, dur: 0.5, centroid_min: 30000)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("audio_metrics.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);
    assert!(report.tests[0].passed);
    assert!(!report.tests[1].passed);
    let msg = report.tests[1].failure_message.as_deref().unwrap_or("");
    assert!(msg.contains("Spectral centroid"));
}

#[test]
fn test_adversarial_assert_audio_criteria_builder() {
    let criteria = AudioAssertCriteria {
        target: Some("lead".to_string()),
        duration_seconds: 1.5,
        rms_min: Some(-30.0),
        rms_max: Some(-10.0),
        peak_min: Some(-20.0),
        peak_max: Some(-0.1),
        true_peak_max: Some(0.0),
        centroid_min: Some(500.0),
        centroid_max: Some(5000.0),
        rolloff_min: Some(1000.0),
        rolloff_max: Some(15000.0),
        dc_offset_max: Some(0.01),
        allow_clipping: false,
        clipping_max: Some(0),
        lufs_min: Some(-24.0),
        lufs_max: Some(-12.0),
        crest_factor_min: Some(3.0),
        crest_factor_max: Some(20.0),
        max_discontinuities: Some(0),
        phase_correlation_min: Some(0.0),
        allow_nan_inf: false,
        non_silent: true,
        custom_message: Some("Master bus validation".to_string()),
    };

    assert_eq!(criteria.duration_seconds, 1.5);
    assert_eq!(criteria.target.as_deref(), Some("lead"));
    assert!(!criteria.allow_clipping);
}

// =========================================================================
// 7. Normal Mode Compilation No-Op Verification
// =========================================================================

#[test]
fn test_adversarial_normal_compilation_completely_ignores_all_test_blocks() {
    let source = r#"
        bpm: 140
        root: D3
        scale: #minor

        lead = PolySynth(waveform: #saw, gain: 0.6)
        lead [D3 F3 A3 C4]

        test "failing test 1 in normal mode" {
            assert(false, "must not execute")
            assert_eq(1, 2)
            assert_audio(lead, dur: 1.0, peak_max: -100.0)
        }

        module SubModule {
            bass = PolySynth(waveform: #sine, gain: 0.8)

            test "failing test 2 in submodule" {
                assert(false, "submodule test must not execute")
            }
        }
    "#;

    let res = compile(source);

    // Compilation must succeed with zero errors
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Compile produced unexpected errors from test blocks: {errors:?}"
    );

    assert!(res.ast.is_some());
    assert!(res.graph.is_some());
    let graph = res.graph.unwrap();
    assert_eq!(graph.bpm, 140.0);
    assert!(graph.nodes.contains_key("lead"));
}
