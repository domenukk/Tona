//! Integration test suite for `tona_test` CLI tool.
//!
//! Tests CLI argument parsing, file/glob discovery, test execution,
//! `--filter`, `--fail-fast`, `--json`, `--verbose`, exit codes, and ANSI reporting.

use std::{fs, path::PathBuf, process::Command};

use tempfile::TempDir;
use tonalang::test_runner::TestFileReport;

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

#[test]
fn test_cli_help_flag() {
    let bin = find_tona_test_binary();

    // Test --help
    let output = Command::new(&bin)
        .arg("--help")
        .output()
        .expect("Failed to execute tona_test --help");

    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("tona_test - Tona Test Suite Runner"));
    assert!(stdout.contains("USAGE:"));
    assert!(stdout.contains("--filter"));
    assert!(stdout.contains("--fail-fast"));
    assert!(stdout.contains("--json"));

    // Test -h
    let output_short = Command::new(&bin)
        .arg("-h")
        .output()
        .expect("Failed to execute tona_test -h");

    assert_eq!(output_short.status.code(), Some(0));
    let stdout_short = String::from_utf8_lossy(&output_short.stdout);
    assert!(stdout_short.contains("tona_test - Tona Test Suite Runner"));
}

#[test]
fn test_cli_invalid_arguments_exit_code_2() {
    let bin = find_tona_test_binary();

    // Unknown option
    let output = Command::new(&bin)
        .arg("--unknown-flag-xyz")
        .output()
        .expect("Failed to execute tona_test with unknown flag");

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Unknown option '--unknown-flag-xyz'"));

    // Missing argument for --filter
    let output_filter_missing = Command::new(&bin)
        .arg("--filter")
        .output()
        .expect("Failed to execute tona_test with missing filter value");

    assert_eq!(output_filter_missing.status.code(), Some(2));
    let stderr_filter = String::from_utf8_lossy(&output_filter_missing.stderr);
    assert!(stderr_filter.contains("`--filter` requires a pattern argument"));
}

#[test]
fn test_cli_no_files_found_exit_code_2() {
    let bin = find_tona_test_binary();

    let output = Command::new(&bin)
        .arg("/non/existent/path/never_found_xyz_123.tona")
        .output()
        .expect("Failed to execute tona_test on non-existent path");

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("No valid .tona test files found"));
}

#[test]
fn test_cli_passing_test_scripts_exit_code_0() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let test_file = temp_dir.path().join("passing_suite.tona");

    let source = r#"
        bpm: 120
        test "arithmetic assertion checks" {
            assert(10 > 2)
            assert_eq(2 + 2, 4)
            assert_ne("synth", "drum")
        }

        test "note and scale checks" {
            assert_eq(C4, 60)
            assert_eq(C#4, Db4)
        }
    "#;

    fs::write(&test_file, source).expect("Failed to write test file");

    let output = Command::new(&bin)
        .arg(test_file.to_str().unwrap())
        .output()
        .expect("Failed to execute tona_test on passing script");

    assert_eq!(
        output.status.code(),
        Some(0),
        "Expected exit 0 for passing tests. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("arithmetic assertion checks"));
    assert!(stdout.contains("note and scale checks"));
    assert!(stdout.contains("All tests passed!"));
    assert!(stdout.contains("2 passed across 1 file"));
}

#[test]
fn test_cli_failing_test_scripts_exit_code_1() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let test_file = temp_dir.path().join("failing_suite.tona");

    let source = r#"
        test "passing test" {
            assert(true)
        }

        test "failing test with custom message" {
            assert(false, "custom oscillator failure message")
        }
    "#;

    fs::write(&test_file, source).expect("Failed to write test file");

    let output = Command::new(&bin)
        .arg(test_file.to_str().unwrap())
        .output()
        .expect("Failed to execute tona_test on failing script");

    assert_eq!(
        output.status.code(),
        Some(1),
        "Expected exit 1 for failing tests"
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("passing test"));
    assert!(stdout.contains("failing test with custom message"));
    assert!(stdout.contains("custom oscillator failure message"));
    assert!(stdout.contains("Test run failed:"));
    assert!(stdout.contains("1 passed, 1 failed"));
}

#[test]
fn test_cli_filter_flag() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let test_file = temp_dir.path().join("filter_suite.tona");

    let source = r#"
        test "dsp::filters::lowpass" {
            assert(true)
        }

        test "dsp::filters::highpass" {
            assert(true)
        }

        test "dsp::oscillators::saw" {
            assert(false, "this failing test should be excluded by filter")
        }
    "#;

    fs::write(&test_file, source).expect("Failed to write test file");

    let output = Command::new(&bin)
        .arg(test_file.to_str().unwrap())
        .arg("--filter")
        .arg("filters")
        .output()
        .expect("Failed to execute tona_test with --filter");

    assert_eq!(
        output.status.code(),
        Some(0),
        "Expected exit 0 when filter excludes failing test. Output: {}",
        String::from_utf8_lossy(&output.stdout)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("dsp::filters::lowpass"));
    assert!(stdout.contains("dsp::filters::highpass"));
    assert!(!stdout.contains("dsp::oscillators::saw"));
    assert!(stdout.contains("2 passed across 1 file"));
}

#[test]
fn test_cli_fail_fast_flag() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    let file1 = temp_dir.path().join("1_fail.tona");
    let file2 = temp_dir.path().join("2_pass.tona");

    let source1 = r#"
        test "first failing test" {
            assert(false, "first assertion broke")
        }

        test "unreached second test in file 1" {
            assert(true)
        }
    "#;

    let source2 = r#"
        test "unreached test in file 2" {
            assert(true)
        }
    "#;

    fs::write(&file1, source1).expect("Failed to write file 1");
    fs::write(&file2, source2).expect("Failed to write file 2");

    let output = Command::new(&bin)
        .arg(file1.to_str().unwrap())
        .arg(file2.to_str().unwrap())
        .arg("--fail-fast")
        .output()
        .expect("Failed to execute tona_test with --fail-fast");

    assert_eq!(output.status.code(), Some(1));

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("first failing test"));
    assert!(stdout.contains("first assertion broke"));
    assert!(stdout.contains("--fail-fast enabled"));
    assert!(!stdout.contains("unreached second test in file 1"));
    assert!(!stdout.contains("unreached test in file 2"));
}

#[test]
fn test_cli_json_flag_output() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let test_file = temp_dir.path().join("json_suite.tona");

    let source = r#"
        test "json pass check" {
            assert_eq(100, 100)
        }

        test "json fail check" {
            assert(false, "json fail msg")
        }
    "#;

    fs::write(&test_file, source).expect("Failed to write test file");

    let output = Command::new(&bin)
        .arg(test_file.to_str().unwrap())
        .arg("--json")
        .output()
        .expect("Failed to execute tona_test with --json");

    assert_eq!(output.status.code(), Some(1));

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Result<Vec<TestFileReport>, _> = serde_json::from_str(&stdout);
    assert!(
        parsed.is_ok(),
        "Failed to parse JSON output: {:?}\nRaw output:\n{}",
        parsed.err(),
        stdout
    );

    let reports = parsed.unwrap();
    assert_eq!(reports.len(), 1);
    let report = &reports[0];
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);
    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.tests[0].name, "json pass check");
    assert!(report.tests[0].passed);
    assert_eq!(report.tests[1].name, "json fail check");
    assert!(!report.tests[1].passed);
    assert!(
        report.tests[1]
            .failure_message
            .as_deref()
            .unwrap()
            .contains("json fail msg")
    );
}

#[test]
fn test_cli_verbose_audio_metrics() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let test_file = temp_dir.path().join("audio_suite.tona");

    let source = r#"
        test "audio synthesis verification" {
            osc = Saw(cutoff: 440hz).gain(0.7)
            osc [A4:1bar]
            assert_audio(out, peak_max: 0.0, rms_min: -40.0, non_silent: true)
        }
    "#;

    fs::write(&test_file, source).expect("Failed to write test file");

    let output = Command::new(&bin)
        .arg(test_file.to_str().unwrap())
        .arg("-v")
        .output()
        .expect("Failed to execute tona_test with -v");

    assert_eq!(
        output.status.code(),
        Some(0),
        "Expected exit 0. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("audio synthesis verification"));
    assert!(stdout.contains("[audio]"));
    assert!(stdout.contains("RMS:"));
    assert!(stdout.contains("Peak:"));
    assert!(stdout.contains("Centroid:"));
    assert!(stdout.contains("DC:"));
}

#[test]
fn test_cli_directory_and_glob_discovery() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    let sub1 = temp_dir.path().join("sub1");
    let sub2 = temp_dir.path().join("sub2");
    fs::create_dir_all(&sub1).expect("Failed to create sub1");
    fs::create_dir_all(&sub2).expect("Failed to create sub2");

    let file1 = sub1.join("test_a.tona");
    let file2 = sub2.join("test_b.tona");

    let source_a = r#"
        test "sub1::suite_a" {
            assert(true)
        }
    "#;

    let source_b = r#"
        test "sub2::suite_b" {
            assert_eq(42, 42)
        }
    "#;

    fs::write(&file1, source_a).expect("Failed to write file 1");
    fs::write(&file2, source_b).expect("Failed to write file 2");

    // 1. Directory scan
    let output_dir = Command::new(&bin)
        .arg(temp_dir.path().to_str().unwrap())
        .output()
        .expect("Failed to execute directory scan");

    assert_eq!(output_dir.status.code(), Some(0));
    let stdout_dir = String::from_utf8_lossy(&output_dir.stdout);
    assert!(stdout_dir.contains("sub1::suite_a"));
    assert!(stdout_dir.contains("sub2::suite_b"));
    assert!(stdout_dir.contains("2 passed across 2 files"));

    // 2. Glob pattern scan
    let glob_pat = format!("{}/**/*.tona", temp_dir.path().display());
    let output_glob = Command::new(&bin)
        .arg(&glob_pat)
        .output()
        .expect("Failed to execute glob scan");

    assert_eq!(output_glob.status.code(), Some(0));
    let stdout_glob = String::from_utf8_lossy(&output_glob.stdout);
    assert!(stdout_glob.contains("sub1::suite_a"));
    assert!(stdout_glob.contains("sub2::suite_b"));
}
