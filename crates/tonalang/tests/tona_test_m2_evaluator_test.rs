//! Integration tests for Milestone 2: Evaluator Runtime & Test Framework Primitives.

use tonalang::{TestFileReport, TestRunner, TestRunnerConfig, compile};

#[test]
fn test_assert_boolean_truthiness_pass() {
    let source = r#"
        test "truthiness checks pass" {
            assert(true)
            assert(1)
            assert(42.5)
            assert("hello")
            assert([1, 2, 3])
            assert(10 > 5)
            assert(4 <= 4)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_truthiness.tona", source);

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 0);
    assert!(report.tests[0].passed);
    assert!(report.tests[0].failure_message.is_none());
}

#[test]
fn test_assert_boolean_truthiness_fail() {
    let source = r#"
        test "falsy condition fails" {
            assert(false, "expected true condition")
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_falsy.tona", source);

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.passed, 0);
    assert_eq!(report.failed, 1);
    assert!(!report.tests[0].passed);
    let msg = report.tests[0].failure_message.as_deref().unwrap();
    assert!(msg.contains("Assertion failed: expected true condition"));
}

#[test]
fn test_assert_eq_and_assert_ne_scalars() {
    let source = r#"
        test "equality and inequality assertions" {
            assert_eq(42, 42)
            assert_eq(2.5 + 2.5, 5.0)
            assert_eq("major", "major")
            assert_eq(true, true)
            assert_eq(false, false)

            assert_ne(42, 99)
            assert_ne("major", "minor")
            assert_ne(true, false)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_scalars.tona", source);

    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 0);
    assert!(report.is_success());
}

#[test]
fn test_assert_eq_string_mismatch_fails() {
    let source = r#"
        test "string equality failure" {
            assert_eq("major", "minor", "scale mismatch")
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_str_fail.tona", source);

    assert_eq!(report.failed, 1);
    assert!(!report.tests[0].passed);
    let msg = report.tests[0].failure_message.as_deref().unwrap();
    assert!(msg.contains("assert_eq failed: left 'major' != right 'minor'"));
    assert!(msg.contains("scale mismatch"));
}

#[test]
fn test_assert_eq_notes_and_enharmonics() {
    let source = r#"
        test "musical note equality" {
            assert_eq(C#4, Db4)
            assert_eq(C4, 60)
            assert_eq(A4, 69)
            assert_ne(C4, D4)
            assert_ne(Eb4, E4)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_notes.tona", source);

    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 0);
}

#[test]
fn test_assert_audio_sine_wave_pass() {
    let source = r#"
        bpm: 120
        tone = PolySynth(waveform: #sine, gain: 0.8)

        test "sine wave audio check" {
            tone [C4]
            assert_audio(tone, dur: 0.5, rms_min: -35.0, rms_max: -3.0, peak_max: 0.0, clipping: false)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_audio_sine.tona", source);

    assert_eq!(
        report.failed, 0,
        "Test failed with: {:?}",
        report.tests[0].failure_message
    );
    assert_eq!(report.passed, 1);
    assert!(report.tests[0].passed);
    assert!(report.tests[0].audio_metrics.is_some());
    let metrics = report.tests[0].audio_metrics.as_ref().unwrap();
    assert!(metrics.peak_db_l > -40.0);
    assert_eq!(metrics.clipping_samples_count, 0);
}

#[test]
fn test_assert_audio_spectral_centroid_filters() {
    let source = r#"
        bpm: 120
        bright = PolySynth(waveform: #saw, gain: 0.8)
        dark = PolySynth(waveform: #saw, cutoff: 350hz, gain: 0.8)

        test "bright saw centroid" {
            bright [C4]
            assert_audio(bright, dur: 0.5, centroid_min: 550)
        }

        test "dark filtered saw centroid" {
            dark [C4]
            assert_audio(dark, dur: 0.5, centroid_max: 500)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_centroid.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
}

#[test]
fn test_assert_audio_peak_threshold_fails() {
    let source = r#"
        bpm: 120
        loud = PolySynth(waveform: #saw, gain: 0.8)

        test "peak threshold assertion failure" {
            loud [C4]
            assert_audio(loud, dur: 0.5, peak_max: -10.0)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_peak_fail.tona", source);

    assert_eq!(report.failed, 1);
    assert!(!report.tests[0].passed);
    let msg = report.tests[0].failure_message.as_deref().unwrap();
    assert!(msg.contains("Peak level"));
}

#[test]
fn test_module_nested_unit_tests() {
    let source = r#"
        module Bassline {
            sub_freq = 40hz
            tempo_bpm = 140

            test "sub bass frequency value" {
                assert_eq(sub_freq, 40)
                assert_eq(tempo_bpm, 140)
            }
        }

        module AudioEffects {
            delay_time = 250ms

            test "delay parameter timing" {
                assert_eq(delay_time, 0.25)
            }
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_modules.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert_eq!(report.tests[0].name, "Bassline::sub bass frequency value");
    assert_eq!(report.tests[1].name, "AudioEffects::delay parameter timing");
}

#[test]
fn test_normal_compilation_skips_test_blocks() {
    let source = r#"
        bpm: 130
        lead = PolySynth(waveform: #saw)
        lead [C4 E4 G4]

        test "failing assertion that should not execute during compile" {
            assert(false, "this must not trigger during compile()")
            assert_eq(1, 9999)
        }
    "#;

    let compile_result = compile(source);

    assert!(compile_result.ast.is_some());
    assert!(compile_result.graph.is_some());

    // Zero error diagnostics
    let error_count = compile_result
        .diagnostics
        .iter()
        .filter(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR)
        .count();
    assert_eq!(error_count, 0);

    let graph = compile_result.graph.unwrap();
    assert_eq!(graph.bpm, 130.0);
    assert!(graph.nodes.contains_key("lead"));
}

#[test]
fn test_test_runner_filtering() {
    let source = r#"
        test "suite::core_1" {
            assert(true)
        }

        test "suite::special_case" {
            assert(true)
        }

        test "other::core_2" {
            assert(true)
        }
    "#;

    let config = TestRunnerConfig {
        filter: Some("special".to_string()),
        ..TestRunnerConfig::default()
    };
    let runner = TestRunner::new(config);
    let report = runner.run_source("test_filter.tona", source);

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].name, "suite::special_case");
    assert_eq!(report.passed, 1);
}

#[test]
fn test_test_runner_fail_fast() {
    let source = r#"
        test "test_one_fails" {
            assert(false, "first test fails")
        }

        test "test_two_skipped" {
            assert(true)
        }

        test "test_three_skipped" {
            assert(true)
        }
    "#;

    let config = TestRunnerConfig {
        fail_fast: true,
        ..TestRunnerConfig::default()
    };
    let runner = TestRunner::new(config);
    let report = runner.run_source("test_fail_fast.tona", source);

    // Only test 1 should have run before halting
    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.passed, 0);
    assert_eq!(report.failed, 1);
    assert_eq!(report.tests[0].name, "test_one_fails");
}

#[test]
fn test_test_file_report_serde_json() {
    let source = r#"
        test "json report test" {
            assert_eq(1 + 1, 2)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig {
        json: true,
        ..TestRunnerConfig::default()
    });
    let report = runner.run_source("test_json.tona", source);

    let json_str =
        serde_json::to_string(&report).expect("Failed to serialize TestFileReport to JSON");
    assert!(json_str.contains("\"path\":\"test_json.tona\""));
    assert!(json_str.contains("\"passed\":1"));
    assert!(json_str.contains("\"failed\":0"));

    let deserialized: TestFileReport =
        serde_json::from_str(&json_str).expect("Failed to deserialize JSON to TestFileReport");
    assert_eq!(deserialized.path, "test_json.tona");
    assert_eq!(deserialized.passed, 1);
    assert_eq!(deserialized.failed, 0);
    assert!(deserialized.is_success());
}
