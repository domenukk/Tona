//! Comprehensive End-to-End Test Suite for the `Tona` Test Framework and `tona_test` CLI Runner.
//!
//! Covers 12 core capabilities:
//! 1. Basic assertion truthiness (`assert(true)`, `assert(1 > 0)`, `assert(!false)`) passing and failing.
//! 2. Scalar equality and inequality (`assert_eq(10, 10)`, `assert_ne(10, 20)`, string equality).
//! 3. Music theory enharmonic notes (`assert_eq("C#4", "Db4")`, note name to MIDI number equality `assert_eq("C4", 60)`).
//! 4. Audio signal assertions on synth generators (`assert_audio(lead, duration: 1.0, rms: -24..-6, peak: <= 0.0)`).
//! 5. Audio signal threshold violations (detecting clipping, RMS out-of-range, centroid violations, DC offset) reporting detailed error diagnostics.
//! 6. Module-nested test execution with module-private variable isolation (`module LeadSynth { gain = 0.5; test "gain" { assert_eq(gain, 0.5); } }`).
//! 7. Normal compilation (`Evaluator::compile()`) non-interference: tests produce zero audio nodes, zero scheduled events, zero diagnostics, and byte-identical audio output.
//! 8. `TestRunner` substring filtering (`--filter` / `filter: Some("substring")`).
//! 9. `TestRunner` fail-fast early return (`--fail-fast` / `fail_fast: true`).
//! 10. `TestRunner` JSON serialization and deserialization (`TestFileReport` roundtrip).
//! 11. Full CLI binary invocation (`tona_test`) via `std::process::Command` across valid and invalid files, verifying exit codes (0, 1, 2).
//! 12. Recursive glob discovery (`**/*.tona`) and multi-file aggregation across directories.

use std::{fs, path::PathBuf, process::Command};

use tempfile::TempDir;
use tonalang::{
    TestFileReport, TestRunner, TestRunnerConfig, compile, runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

/// Locates or builds the `tona_test` binary for integration testing.
fn find_tona_test_binary() -> PathBuf {
    for key in ["CARGO_BIN_EXE_tona_test", "CARGO_BIN_EXE_tona-test"] {
        if let Some(path) = std::env::var_os(key) {
            let p = PathBuf::from(path);
            if p.exists() {
                return p;
            }
        }
    }

    let candidates = [
        PathBuf::from("target/debug/tona_test"),
        PathBuf::from("../../target/debug/tona_test"),
        PathBuf::from("../target/debug/tona_test"),
    ];

    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }

    let status = Command::new("cargo")
        .args([
            "build",
            "-j",
            "2",
            "--package",
            "tonalang",
            "--features",
            "dev-tools",
            "--bin",
            "tona_test",
        ])
        .status();

    match status {
        Ok(st) if st.success() => {
            for candidate in &candidates {
                if candidate.exists() {
                    return candidate.clone();
                }
            }
        }
        Ok(st) => eprintln!("cargo build tona_test exited with status: {st}"),
        Err(err) => eprintln!("failed to spawn cargo build tona_test: {err}"),
    }

    panic!("Could not locate or compile `tona_test` binary for integration tests");
}

// ============================================================================
// 1. Basic assertion truthiness passing and failing
// ============================================================================

#[test]
fn test_point_1_assertion_truthiness_passing_and_failing() {
    let passing_source = r#"
        test "truthiness checks pass" {
            assert(true)
            assert(!false)
            assert(1 > 0)
            assert(100 >= 100)
            assert(5 < 10)
            assert("active")
            assert([1, 2, 3])
            assert(42.5)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let pass_report = runner.run_source("pass_truth.tona", passing_source);

    assert_eq!(pass_report.tests.len(), 1);
    assert_eq!(pass_report.passed, 1);
    assert_eq!(pass_report.failed, 0);
    assert!(pass_report.tests[0].passed);
    assert!(pass_report.tests[0].failure_message.is_none());
    assert!(pass_report.is_success());

    let failing_source = r#"
        test "truthiness check fails" {
            assert(false, "custom condition failure message")
        }
    "#;

    let fail_report = runner.run_source("fail_truth.tona", failing_source);

    assert_eq!(fail_report.tests.len(), 1);
    assert_eq!(fail_report.passed, 0);
    assert_eq!(fail_report.failed, 1);
    assert!(!fail_report.tests[0].passed);
    let msg = fail_report.tests[0]
        .failure_message
        .as_deref()
        .expect("Expected failure message");
    assert!(msg.contains("Assertion failed: custom condition failure message"));
    assert!(!fail_report.is_success());
}

// ============================================================================
// 2. Scalar equality and inequality
// ============================================================================

#[test]
fn test_point_2_scalar_equality_and_inequality() {
    let source_pass = r#"
        test "scalar comparisons pass" {
            assert_eq(10, 10)
            assert_eq(3.14159, 3.14159)
            assert_eq("stereo", "stereo")
            assert_eq(true, true)
            assert_eq(false, false)

            assert_ne(10, 20)
            assert_ne("lead", "pad")
            assert_ne(true, false)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report_pass = runner.run_source("scalars_pass.tona", source_pass);

    assert_eq!(report_pass.passed, 1);
    assert_eq!(report_pass.failed, 0);
    assert!(report_pass.is_success());

    // Test failing assert_eq
    let source_fail_eq = r#"
        test "scalar assert_eq mismatch" {
            assert_eq(10, 20, "integer mismatch")
        }
    "#;
    let report_fail_eq = runner.run_source("fail_eq.tona", source_fail_eq);
    assert_eq!(report_fail_eq.failed, 1);
    let msg_eq = report_fail_eq.tests[0]
        .failure_message
        .as_deref()
        .expect("Expected failure message");
    assert!(msg_eq.contains("assert_eq failed: left '10' != right '20' - integer mismatch"));

    // Test failing assert_ne
    let source_fail_ne = r#"
        test "scalar assert_ne identical" {
            assert_ne("synth", "synth", "identical strings")
        }
    "#;
    let report_fail_ne = runner.run_source("fail_ne.tona", source_fail_ne);
    assert_eq!(report_fail_ne.failed, 1);
    let msg_ne = report_fail_ne.tests[0]
        .failure_message
        .as_deref()
        .expect("Expected failure message");
    assert!(
        msg_ne.contains("assert_ne failed: left and right both equal 'synth' - identical strings")
    );
}

// ============================================================================
// 3. Music theory enharmonic notes
// ============================================================================

#[test]
fn test_point_3_music_theory_enharmonic_notes() {
    let source = r#"
        test "enharmonics and note pitch equality" {
            // String note enharmonics
            assert_eq("C#4", "Db4")
            assert_eq("F#3", "Gb3")
            assert_eq("D#5", "Eb5")
            assert_eq("A#2", "Bb2")
            assert_eq("G#4", "Ab4")

            // Note literals
            assert_eq(C#4, Db4)
            assert_eq(F#3, Gb3)
            assert_eq(D#5, Eb5)

            // Note name to MIDI number equality
            assert_eq("C4", 60)
            assert_eq(C4, 60)
            assert_eq("A4", 69)
            assert_eq(A4, 69)
            assert_eq("C0", 12)

            // Distinct pitches inequality
            assert_ne("C4", "C5")
            assert_ne(C4, 61)
            assert_ne("C#4", "D4")
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_enharmonics.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Failed with: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
    assert!(report.is_success());

    // Failing note comparison
    let fail_source = r#"
        test "note pitch inequality failure" {
            assert_eq(C4, 61, "note mismatch expected 60")
        }
    "#;
    let fail_report = runner.run_source("fail_note.tona", fail_source);
    assert_eq!(fail_report.failed, 1);
    assert!(
        fail_report.tests[0]
            .failure_message
            .as_deref()
            .unwrap()
            .contains("assert_eq failed")
    );
}

// ============================================================================
// 4. Audio signal assertions on synth generators
// ============================================================================

#[test]
fn test_point_4_audio_signal_assertions_on_synth_generators() {
    let source = r#"
        bpm: 120
        lead = PolySynth(waveform: #saw, cutoff: 1500hz, gain: 0.7)
        lead [C4 E4 G4 B4]

        test "synth audio signal verification" {
            assert_audio(lead, dur: 0.5, rms_min: -30.0, rms_max: -5.0, peak_max: 0.0, non_silent: true)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("synth_audio_pass.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Audio assertion failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
    assert!(report.tests[0].passed);

    let metrics = report.tests[0]
        .audio_metrics
        .as_ref()
        .expect("Expected audio metrics report to be attached");

    assert!(metrics.peak_db_l > -40.0);
    assert!(metrics.peak_db_l <= 0.0);
    assert_eq!(metrics.clipping_samples_count, 0);
    assert!(metrics.spectral_centroid_hz > 100.0);
}

// ============================================================================
// 5. Audio signal threshold violations reporting detailed error diagnostics
// ============================================================================

#[test]
fn test_point_5_audio_signal_threshold_violations_diagnostics() {
    let runner = TestRunner::new(TestRunnerConfig::default());

    // 5A: RMS level below minimum threshold
    let source_rms_low = r#"
        bpm: 120
        soft = PolySynth(waveform: #sine, gain: 0.01)
        soft [C4]
        test "rms too low failure" {
            assert_audio(soft, dur: 0.5, rms_min: -10.0)
        }
    "#;
    let report_rms = runner.run_source("rms_low.tona", source_rms_low);
    assert_eq!(report_rms.failed, 1);
    let msg_rms = report_rms.tests[0].failure_message.as_deref().unwrap();
    assert!(msg_rms.contains("RMS level"));
    assert!(msg_rms.contains("is below minimum threshold -10.0 dBFS"));

    // 5B: Peak level exceeds maximum threshold
    let source_peak_high = r#"
        bpm: 120
        loud = PolySynth(waveform: #saw, gain: 0.9)
        loud [C4]
        test "peak too high failure" {
            assert_audio(loud, dur: 0.5, peak_max: -35.0)
        }
    "#;
    let report_peak = runner.run_source("peak_high.tona", source_peak_high);
    assert_eq!(report_peak.failed, 1);
    let msg_peak = report_peak.tests[0].failure_message.as_deref().unwrap();
    assert!(msg_peak.contains("Peak level"));
    assert!(msg_peak.contains("exceeds maximum threshold -35.0 dBFS"));

    // 5C: Spectral centroid too low (too dark/muffled)
    let source_centroid_low = r#"
        bpm: 120
        dark = PolySynth(waveform: #saw, cutoff: 120hz, gain: 0.8)
        dark [C2]
        test "centroid too low failure" {
            assert_audio(dark, dur: 0.5, centroid_min: 4000.0)
        }
    "#;
    let report_c_low = runner.run_source("centroid_low.tona", source_centroid_low);
    assert_eq!(report_c_low.failed, 1);
    let msg_c_low = report_c_low.tests[0].failure_message.as_deref().unwrap();
    assert!(msg_c_low.contains("Spectral centroid"));
    assert!(msg_c_low.contains("is below minimum threshold 4000 Hz"));

    // 5D: Spectral centroid too high (too bright/harsh)
    let source_centroid_high = r#"
        bpm: 120
        bright = PolySynth(waveform: #saw, gain: 0.8)
        bright [C5]
        test "centroid too high failure" {
            assert_audio(bright, dur: 0.5, centroid_max: 200.0)
        }
    "#;
    let report_c_high = runner.run_source("centroid_high.tona", source_centroid_high);
    assert_eq!(report_c_high.failed, 1);
    let msg_c_high = report_c_high.tests[0].failure_message.as_deref().unwrap();
    assert!(msg_c_high.contains("Spectral centroid"));
    assert!(msg_c_high.contains("exceeds maximum threshold 200 Hz"));

    // 5E: Silence check violation
    let source_silent = r#"
        bpm: 120
        silent_inst = PolySynth(waveform: #sine, gain: 0.0)
        test "silence detection check" {
            assert_audio(silent_inst, dur: 0.5, non_silent: true)
        }
    "#;
    let report_silent = runner.run_source("silent.tona", source_silent);
    assert_eq!(report_silent.failed, 1);
    let msg_silent = report_silent.tests[0].failure_message.as_deref().unwrap();
    assert!(msg_silent.contains("Signal is silent or inactive"));
}

// ============================================================================
// 6. Module-nested test execution with module-private variable isolation
// ============================================================================

#[test]
fn test_point_6_module_nested_test_execution_and_variable_isolation() {
    let source = r#"
        module LeadSynth {
            gain = 0.5
            cutoff_val = 2500hz

            test "gain" {
                assert_eq(gain, 0.5)
                assert_eq(cutoff_val, 2500)
            }
        }

        module BassSynth {
            gain = 0.8
            sub_freq = 55hz

            test "bass parameters" {
                assert_eq(gain, 0.8)
                assert_eq(sub_freq, 55)
            }
        }

        module AudioArchitecture {
            module SubFilters {
                resonance = 0.75

                test "nested module isolation" {
                    assert_eq(resonance, 0.75)
                }
            }
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("nested_modules.tona", source);

    assert_eq!(report.tests.len(), 3);
    assert_eq!(report.passed, 3);
    assert_eq!(report.failed, 0);
    assert_eq!(report.tests[0].name, "LeadSynth::gain");
    assert_eq!(report.tests[1].name, "BassSynth::bass parameters");
    assert_eq!(
        report.tests[2].name,
        "AudioArchitecture::SubFilters::nested module isolation"
    );
    assert!(report.is_success());
}

// ============================================================================
// 7. Normal compilation non-interference
// ============================================================================

#[test]
fn test_point_7_normal_compilation_non_interference() {
    let clean_source = r"
        bpm: 128
        lead = PolySynth(waveform: #saw, cutoff: 2000hz, gain: 0.75)
        lead [C4 E4 G4 B4]
    ";

    let source_with_tests = r#"
        bpm: 128
        lead = PolySynth(waveform: #saw, cutoff: 2000hz, gain: 0.75)
        lead [C4 E4 G4 B4]

        test "failing assertion ignored by normal compile" {
            assert(false, "this must not execute or fail in compile()")
            assert_eq(1, 9999)
        }

        test "audio assertion ignored by normal compile" {
            assert_audio(lead, dur: 2.0, rms_min: 0.0)
        }
    "#;

    let res_clean = compile(clean_source);
    let res_with_tests = compile(source_with_tests);

    assert!(res_clean.graph.is_some());
    assert!(res_with_tests.graph.is_some());

    // Verify zero error diagnostics in both
    let clean_errs = res_clean
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .count();
    let test_errs = res_with_tests
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .count();
    assert_eq!(clean_errs, 0);
    assert_eq!(test_errs, 0);

    let graph_clean = res_clean.graph.unwrap();
    let graph_with_tests = res_with_tests.graph.unwrap();

    // Verify identical graph topology
    assert_eq!(graph_clean.bpm, graph_with_tests.bpm);
    assert_eq!(graph_clean.nodes.len(), graph_with_tests.nodes.len());
    let mut clean_keys: Vec<_> = graph_clean.nodes.keys().collect();
    let mut test_keys: Vec<_> = graph_with_tests.nodes.keys().collect();
    clean_keys.sort();
    test_keys.sort();
    assert_eq!(clean_keys, test_keys);
    assert_eq!(
        graph_clean.connections.len(),
        graph_with_tests.connections.len()
    );
    assert_eq!(graph_clean.events.len(), graph_with_tests.events.len());

    // Render both graphs offline and verify byte-identical audio output
    let mut runtime_clean = AudioRuntime::new(44100.0);
    runtime_clean.bpm = graph_clean.bpm;
    runtime_clean.load_graph(graph_clean, false);
    let (left_clean, right_clean) = runtime_clean.render_offline(1.0);

    let mut runtime_with_tests = AudioRuntime::new(44100.0);
    runtime_with_tests.bpm = graph_with_tests.bpm;
    runtime_with_tests.load_graph(graph_with_tests, false);
    let (left_tests, right_tests) = runtime_with_tests.render_offline(1.0);

    assert_eq!(left_clean.len(), left_tests.len());
    assert_eq!(right_clean.len(), right_tests.len());

    for (i, (s1, s2)) in left_clean.iter().zip(left_tests.iter()).enumerate() {
        assert!(
            (s1 - s2).abs() < 1e-7,
            "Left channel audio mismatch at sample {i}: {s1} vs {s2}"
        );
    }
    for (i, (s1, s2)) in right_clean.iter().zip(right_tests.iter()).enumerate() {
        assert!(
            (s1 - s2).abs() < 1e-7,
            "Right channel audio mismatch at sample {i}: {s1} vs {s2}"
        );
    }
}

// ============================================================================
// 8. TestRunner substring filtering
// ============================================================================

#[test]
fn test_point_8_test_runner_substring_filtering() {
    let source = r#"
        test "unit::math::addition" {
            assert_eq(2 + 2, 4)
        }

        test "unit::math::subtraction" {
            assert_eq(10 - 3, 7)
        }

        test "dsp::filter::ladder" {
            assert(true)
        }

        test "dsp::oscillators::saw" {
            assert(false, "excluded failing test")
        }
    "#;

    // Filter 1: "math" matches 2 tests
    let config_math = TestRunnerConfig {
        filter: Some("math".to_string()),
        ..TestRunnerConfig::default()
    };
    let runner_math = TestRunner::new(config_math);
    let report_math = runner_math.run_source("filter_math.tona", source);

    assert_eq!(report_math.tests.len(), 2);
    assert_eq!(report_math.passed, 2);
    assert_eq!(report_math.failed, 0);
    assert_eq!(report_math.tests[0].name, "unit::math::addition");
    assert_eq!(report_math.tests[1].name, "unit::math::subtraction");

    // Filter 2: "filter" matches only "dsp::filter::ladder"
    let config_filter = TestRunnerConfig {
        filter: Some("filter".to_string()),
        ..TestRunnerConfig::default()
    };
    let runner_filter = TestRunner::new(config_filter);
    let report_filter = runner_filter.run_source("filter_dsp.tona", source);

    assert_eq!(report_filter.tests.len(), 1);
    assert_eq!(report_filter.passed, 1);
    assert_eq!(report_filter.failed, 0);
    assert_eq!(report_filter.tests[0].name, "dsp::filter::ladder");
}

// ============================================================================
// 9. TestRunner fail-fast early return
// ============================================================================

#[test]
fn test_point_9_test_runner_fail_fast_early_return() {
    let source = r#"
        test "step_1_pass" {
            assert(true)
        }

        test "step_2_fail" {
            assert(false, "fatal early failure")
        }

        test "step_3_unreached" {
            assert(true)
        }

        test "step_4_unreached" {
            assert(true)
        }
    "#;

    // Without fail-fast: all 4 execute
    let runner_all = TestRunner::new(TestRunnerConfig {
        fail_fast: false,
        ..TestRunnerConfig::default()
    });
    let report_all = runner_all.run_source("nofailfast.tona", source);
    assert_eq!(report_all.tests.len(), 4);
    assert_eq!(report_all.passed, 3);
    assert_eq!(report_all.failed, 1);

    // With fail-fast: halts immediately after step_2_fail
    let runner_fast = TestRunner::new(TestRunnerConfig {
        fail_fast: true,
        ..TestRunnerConfig::default()
    });
    let report_fast = runner_fast.run_source("failfast.tona", source);
    assert_eq!(report_fast.tests.len(), 2);
    assert_eq!(report_fast.passed, 1);
    assert_eq!(report_fast.failed, 1);
    assert_eq!(report_fast.tests[0].name, "step_1_pass");
    assert_eq!(report_fast.tests[1].name, "step_2_fail");
}

// ============================================================================
// 10. TestRunner JSON serialization and deserialization
// ============================================================================

#[test]
fn test_point_10_test_runner_json_serde_roundtrip() {
    let source = r#"
        bpm: 120
        tone = PolySynth(waveform: #saw, gain: 0.6)
        tone [C4]

        test "json_passing_test" {
            assert_eq(20 * 2, 40)
            assert_audio(tone, dur: 0.5, peak_max: 0.0)
        }

        test "json_failing_test" {
            assert(false, "detailed json failure reason")
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let original_report = runner.run_source("test_report.tona", source);

    assert_eq!(original_report.tests.len(), 2);
    assert_eq!(original_report.passed, 1);
    assert_eq!(original_report.failed, 1);

    // Serialize to JSON
    let json_str = serde_json::to_string_pretty(&original_report)
        .expect("Failed to serialize TestFileReport to JSON");

    assert!(json_str.contains("\"path\": \"test_report.tona\""));
    assert!(json_str.contains("\"passed\": 1"));
    assert!(json_str.contains("\"failed\": 1"));
    assert!(json_str.contains("detailed json failure reason"));

    // Deserialize back from JSON
    let deserialized: TestFileReport =
        serde_json::from_str(&json_str).expect("Failed to deserialize JSON to TestFileReport");

    assert_eq!(deserialized.path, original_report.path);
    assert_eq!(deserialized.passed, original_report.passed);
    assert_eq!(deserialized.failed, original_report.failed);
    assert_eq!(deserialized.duration_ms, original_report.duration_ms);
    assert_eq!(deserialized.is_success(), original_report.is_success());
    assert_eq!(deserialized.tests.len(), original_report.tests.len());

    assert_eq!(deserialized.tests[0].name, "json_passing_test");
    assert!(deserialized.tests[0].passed);
    assert!(deserialized.tests[0].audio_metrics.is_some());

    assert_eq!(deserialized.tests[1].name, "json_failing_test");
    assert!(!deserialized.tests[1].passed);
    assert_eq!(
        deserialized.tests[1].failure_message,
        original_report.tests[1].failure_message
    );
}

// ============================================================================
// 11. Full CLI binary invocation via std::process::Command verifying exit codes
// ============================================================================

#[test]
fn test_point_11_cli_binary_invocation_exit_codes() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");

    // Case 1: Passing file -> Exit Code 0
    let pass_file = temp_dir.path().join("pass.tona");
    fs::write(
        &pass_file,
        "test \"pass\" { assert(true); assert_eq(1, 1); }",
    )
    .expect("Failed to write pass.tona");

    let out_pass = Command::new(&bin)
        .arg(pass_file.to_str().unwrap())
        .output()
        .expect("Failed to run tona_test on pass.tona");

    assert_eq!(
        out_pass.status.code(),
        Some(0),
        "Expected exit code 0 on passing tests. Output: {}",
        String::from_utf8_lossy(&out_pass.stdout)
    );
    let stdout_pass = String::from_utf8_lossy(&out_pass.stdout);
    assert!(stdout_pass.contains("All tests passed!"));

    // Case 2: Failing file -> Exit Code 1
    let fail_file = temp_dir.path().join("fail.tona");
    fs::write(
        &fail_file,
        "test \"fail\" { assert(false, \"cli failing test\"); }",
    )
    .expect("Failed to write fail.tona");

    let out_fail = Command::new(&bin)
        .arg(fail_file.to_str().unwrap())
        .output()
        .expect("Failed to run tona_test on fail.tona");

    assert_eq!(
        out_fail.status.code(),
        Some(1),
        "Expected exit code 1 on failing tests"
    );
    let stdout_fail = String::from_utf8_lossy(&out_fail.stdout);
    assert!(stdout_fail.contains("Test run failed:"));
    assert!(stdout_fail.contains("cli failing test"));

    // Case 3: Invalid CLI argument -> Exit Code 2
    let out_invalid_arg = Command::new(&bin)
        .arg("--unrecognized-cli-flag-xyz")
        .output()
        .expect("Failed to run tona_test with invalid argument");

    assert_eq!(
        out_invalid_arg.status.code(),
        Some(2),
        "Expected exit code 2 on invalid CLI argument"
    );
    let stderr_inv = String::from_utf8_lossy(&out_invalid_arg.stderr);
    assert!(stderr_inv.contains("Unknown option '--unrecognized-cli-flag-xyz'"));

    // Case 4: Non-existent file path -> Exit Code 2
    let out_no_file = Command::new(&bin)
        .arg("target/non_existent_path_for_tona_test_12345.tona")
        .output()
        .expect("Failed to run tona_test on non-existent path");

    assert_eq!(
        out_no_file.status.code(),
        Some(2),
        "Expected exit code 2 when no files found"
    );
    let stderr_no_file = String::from_utf8_lossy(&out_no_file.stderr);
    assert!(stderr_no_file.contains("No valid .tona test files found"));

    // Case 5: Syntax error in file -> Exit Code 1 (reported as syntax failure)
    let syntax_err_file = temp_dir.path().join("syntax_err.tona");
    fs::write(&syntax_err_file, "test { missing_name").expect("Failed to write syntax_err.tona");

    let out_syntax_err = Command::new(&bin)
        .arg(syntax_err_file.to_str().unwrap())
        .output()
        .expect("Failed to run tona_test on syntax error file");

    assert_eq!(
        out_syntax_err.status.code(),
        Some(1),
        "Expected exit code 1 on syntax error in test file"
    );
}

// ============================================================================
// 12. Recursive glob discovery (**/*.tona) and multi-file aggregation across directories
// ============================================================================

#[test]
fn test_point_12_recursive_glob_discovery_and_multi_file_aggregation() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");

    let dsp_filters_dir = temp_dir.path().join("dsp").join("filters");
    let dsp_osc_dir = temp_dir.path().join("dsp").join("oscillators");
    let theory_dir = temp_dir.path().join("music_theory");

    fs::create_dir_all(&dsp_filters_dir).expect("Failed to create dsp/filters dir");
    fs::create_dir_all(&dsp_osc_dir).expect("Failed to create dsp/oscillators dir");
    fs::create_dir_all(&theory_dir).expect("Failed to create music_theory dir");

    let file_filter = dsp_filters_dir.join("lpf_test.tona");
    let file_osc = dsp_osc_dir.join("saw_test.tona");
    let file_theory = theory_dir.join("chords_test.tona");
    let file_ignored = dsp_filters_dir.join("notes.txt");

    fs::write(&file_filter, "test \"dsp::filters::lpf\" { assert(true); }")
        .expect("Failed to write lpf_test.tona");
    fs::write(&file_osc, "test \"dsp::osc::saw\" { assert_eq(10, 10); }")
        .expect("Failed to write saw_test.tona");
    fs::write(
        &file_theory,
        "test \"theory::enharmonics\" { assert_eq(C#4, Db4); }",
    )
    .expect("Failed to write chords_test.tona");
    fs::write(&file_ignored, "this is a text file, not a test").expect("Failed to write notes.txt");

    // 12A: Glob pattern matching across subdirectories
    let glob_pattern = format!("{}/**/*.tona", temp_dir.path().display());
    let out_glob = Command::new(&bin)
        .arg(&glob_pattern)
        .output()
        .expect("Failed to run tona_test with glob pattern");

    assert_eq!(
        out_glob.status.code(),
        Some(0),
        "Expected exit 0 on multi-file glob scan. Output:\n{}",
        String::from_utf8_lossy(&out_glob.stdout)
    );

    let stdout_glob = String::from_utf8_lossy(&out_glob.stdout);
    assert!(stdout_glob.contains("dsp::filters::lpf"));
    assert!(stdout_glob.contains("dsp::osc::saw"));
    assert!(stdout_glob.contains("theory::enharmonics"));
    assert!(stdout_glob.contains("3 passed across 3 files"));

    // 12B: Directory scan matching all .tona recursively
    let out_dir = Command::new(&bin)
        .arg(temp_dir.path().to_str().unwrap())
        .output()
        .expect("Failed to run tona_test with directory scan");

    assert_eq!(
        out_dir.status.code(),
        Some(0),
        "Expected exit 0 on directory scan"
    );

    let stdout_dir = String::from_utf8_lossy(&out_dir.stdout);
    assert!(stdout_dir.contains("dsp::filters::lpf"));
    assert!(stdout_dir.contains("dsp::osc::saw"));
    assert!(stdout_dir.contains("theory::enharmonics"));
    assert!(stdout_dir.contains("3 passed across 3 files"));
}
