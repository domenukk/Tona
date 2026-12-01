//! `tona_test`: Command-line test runner for `Tona` (`.tona`) test suites.
//!
//! Provides file/glob discovery, test execution isolation, DSP metric reporting,
//! ANSI colored outputs, `--fail-fast`, `--filter`, and `--json` serialization.

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use tonalang::{
    analysis::AudioAnalysisReport,
    test_runner::{TestCaseResult, TestFileReport, TestRunner, TestRunnerConfig},
};

/// Parsed command-line options for `tona_test`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    /// Optional substring filter for test names.
    pub filter: Option<String>,
    /// Halts execution upon encountering the first failed test.
    pub fail_fast: bool,
    /// Detailed diagnostic and DSP audio metric reporting.
    pub verbose: bool,
    /// Machine-readable JSON output format.
    pub json: bool,
    /// Explicit target file paths, directories, or glob patterns.
    pub paths: Vec<String>,
}

/// Prints help and usage information for `tona_test`.
fn print_help() {
    println!(
        r"tona_test - Tona Test Suite Runner

USAGE:
    tona_test [OPTIONS] [PATH/GLOB ...]

ARGUMENTS:
    [PATH/GLOB ...]         File paths, directory paths, or glob patterns (e.g. tests/**/*.tona, examples/*.tona).
                            Defaults to scanning tests/ or current directory for .tona files if omitted.

OPTIONS:
    --filter <PATTERN>      Only run tests matching the specified name pattern
    --fail-fast             Abort execution immediately on the first test failure
    --json                  Output test results as a JSON array of TestFileReport
    -v, --verbose           Enable verbose output including detailed DSP audio metrics
    -h, --help              Print help information

EXIT CODES:
    0                       All test suites passed successfully
    1                       One or more tests failed
    2                       CLI argument syntax error or no valid .tona files found
"
    );
}

/// Parses CLI arguments from an iterator of strings.
///
/// # Errors
///
/// Returns an error message if an unknown option or missing option argument is supplied.
pub fn parse_cli_args<I>(args: I) -> Result<Option<CliOptions>, String>
where
    I: IntoIterator<Item = String>,
{
    let mut args_iter = args.into_iter().skip(1);
    let mut filter = None;
    let mut fail_fast = false;
    let mut verbose = false;
    let mut json = false;
    let mut paths = Vec::new();

    while let Some(arg) = args_iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "-v" | "--verbose" => {
                verbose = true;
            }
            "--fail-fast" => {
                fail_fast = true;
            }
            "--json" => {
                json = true;
            }
            "--filter" => {
                if let Some(val) = args_iter.next() {
                    filter = Some(val);
                } else {
                    return Err("Error: `--filter` requires a pattern argument".to_string());
                }
            }
            arg if arg.starts_with("--filter=") => {
                let val = &arg["--filter=".len()..];
                filter = Some(val.to_string());
            }
            arg if arg.starts_with('-') => {
                return Err(format!("Error: Unknown option '{arg}'"));
            }
            _ => {
                paths.push(arg);
            }
        }
    }

    Ok(Some(CliOptions {
        filter,
        fail_fast,
        verbose,
        json,
        paths,
    }))
}

/// Matches a glob pattern against a normalized file path string.
///
/// Supports `*` (matching within a directory segment), `**` (matching across directories),
/// and `?` (matching single non-separator character).
#[must_use]
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pat = pattern.replace('\\', "/");
    let target = path.replace('\\', "/");

    let pat_clean = pat.strip_prefix("./").unwrap_or(&pat);
    let target_clean = target.strip_prefix("./").unwrap_or(&target);

    glob_match_chars(
        &pat_clean.chars().collect::<Vec<_>>(),
        &target_clean.chars().collect::<Vec<_>>(),
    )
}

fn glob_match_chars(pat: &[char], s: &[char]) -> bool {
    if pat.is_empty() {
        return s.is_empty();
    }

    if pat.starts_with(&['*', '*', '/']) {
        if glob_match_chars(&pat[3..], s) {
            return true;
        }
        for i in 1..=s.len() {
            if glob_match_chars(&pat[3..], &s[i..]) {
                return true;
            }
        }
        return false;
    }

    if pat.starts_with(&['*', '*']) {
        if pat.len() == 2 {
            return true;
        }
        for i in 0..=s.len() {
            if glob_match_chars(&pat[2..], &s[i..]) {
                return true;
            }
        }
        return false;
    }

    if pat[0] == '*' {
        let slash_pos = s.iter().position(|&c| c == '/').unwrap_or(s.len());
        for i in 0..=slash_pos {
            if glob_match_chars(&pat[1..], &s[i..]) {
                return true;
            }
        }
        return false;
    }

    if pat[0] == '?' {
        if !s.is_empty() && s[0] != '/' {
            return glob_match_chars(&pat[1..], &s[1..]);
        }
        return false;
    }

    if !s.is_empty() && pat[0] == s[0] {
        return glob_match_chars(&pat[1..], &s[1..]);
    }

    false
}

/// Recursively scans a directory collecting all files with extension `.tona`.
fn walk_dir_recursive(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && (name.starts_with('.') || name == "target" || name == "node_modules")
            {
                continue;
            }
            walk_dir_recursive(&path, files);
        } else if path.is_file()
            && let Some(ext) = path.extension().and_then(|e| e.to_str())
            && (ext == "tona" || ext == "vs")
        {
            files.push(path);
        }
    }
}

/// Collects and expands all `.tona` test files based on CLI inputs.
///
/// # Errors
///
/// Returns an error message if no valid `.tona` test files are discovered.
pub fn collect_test_files(inputs: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();

    if inputs.is_empty() {
        let tests_dir = Path::new("tests");
        if tests_dir.is_dir() {
            walk_dir_recursive(tests_dir, &mut files);
        }
        if files.is_empty() {
            let cur_dir = Path::new(".");
            walk_dir_recursive(cur_dir, &mut files);
        }
    } else {
        for input in inputs {
            if input.contains('*') || input.contains('?') {
                let normalized_input = input.replace('\\', "/");
                let first_wildcard = normalized_input
                    .find(['*', '?'])
                    .unwrap_or(normalized_input.len());
                let base_dir_str = match normalized_input[..first_wildcard].rfind('/') {
                    Some(idx) => &normalized_input[..idx],
                    None => ".",
                };
                let base_dir = Path::new(base_dir_str);
                let mut candidates = Vec::new();
                if base_dir.is_dir() {
                    walk_dir_recursive(base_dir, &mut candidates);
                }
                for candidate in candidates {
                    let cand_str = candidate.to_string_lossy();
                    if glob_match(input, &cand_str) {
                        files.push(candidate);
                    }
                }
            } else {
                let path = Path::new(input);
                if path.is_file() {
                    files.push(path.to_path_buf());
                } else if path.is_dir() {
                    walk_dir_recursive(path, &mut files);
                }
            }
        }
    }

    files.sort();
    files.dedup();

    if files.is_empty() {
        return Err("No valid .tona test files found".to_string());
    }

    Ok(files)
}

/// Formats DSP audio analysis metrics for CLI console output.
fn format_audio_metrics(metrics: &AudioAnalysisReport) -> String {
    let peak = metrics.peak_db_l.max(metrics.peak_db_r);
    let rms = f32::midpoint(metrics.rms_db_l, metrics.rms_db_r);
    let dc = metrics.dc_offset_l.abs().max(metrics.dc_offset_r.abs());
    let clipping_info = if metrics.clipping_samples_count > 0 {
        format!("{} samples", metrics.clipping_samples_count)
    } else {
        "none".to_string()
    };
    format!(
        "RMS: {rms:.1} dBFS | Peak: {peak:.1} dBFS | Centroid: {:.0} Hz | DC: {dc:.4} | Clipping: {clipping_info}",
        metrics.spectral_centroid_hz
    )
}

/// Executes all discovered tests across collected files and reports progress.
#[must_use]
pub fn run_test_suite(files: &[PathBuf], opts: &CliOptions) -> (Vec<TestFileReport>, usize, usize) {
    let runner_config = TestRunnerConfig {
        filter: opts.filter.clone(),
        fail_fast: opts.fail_fast,
        verbose: opts.verbose,
        json: opts.json,
    };

    let runner = TestRunner::new(runner_config);
    let mut file_reports = Vec::new();
    let mut total_passed = 0;
    let mut total_failed = 0;

    for file_path in files {
        let path_str = file_path.to_string_lossy().to_string();

        if !opts.json {
            println!("Running tests in {path_str}...");
        }

        let report = match std::fs::read_to_string(file_path) {
            Ok(content) => runner.run_source(&path_str, &content),
            Err(err) => TestFileReport {
                path: path_str,
                tests: vec![TestCaseResult {
                    name: "<file_read>".to_string(),
                    passed: false,
                    failure_message: Some(format!("Failed to read file: {err}")),
                    audio_metrics: None,
                    duration_ms: 0,
                }],
                passed: 0,
                failed: 1,
                duration_ms: 0,
            },
        };

        total_passed += report.passed;
        total_failed += report.failed;

        if !opts.json {
            for test in &report.tests {
                if test.passed {
                    println!(
                        "  \x1b[32m✓\x1b[0m {} \x1b[90m({}ms)\x1b[0m",
                        test.name, test.duration_ms
                    );
                } else {
                    println!(
                        "  \x1b[31m✗\x1b[0m {} \x1b[90m({}ms)\x1b[0m",
                        test.name, test.duration_ms
                    );
                    if let Some(ref msg) = test.failure_message {
                        for line in msg.lines() {
                            println!("    \x1b[31m{line}\x1b[0m");
                        }
                    }
                }

                if (opts.verbose || !test.passed)
                    && let Some(ref metrics) = test.audio_metrics
                {
                    let metrics_str = format_audio_metrics(metrics);
                    println!("    \x1b[36m[audio]\x1b[0m {metrics_str}");
                }
            }
        }

        let has_failures = report.failed > 0;
        file_reports.push(report);

        if opts.fail_fast && has_failures {
            if !opts.json {
                println!(
                    "\n\x1b[33m--fail-fast enabled: aborting remaining test files after failure\x1b[0m"
                );
            }
            break;
        }
    }

    (file_reports, total_passed, total_failed)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let opts = match parse_cli_args(args) {
        Ok(Some(opts)) => opts,
        Ok(None) => return ExitCode::from(0),
        Err(err) => {
            eprintln!("{err}\n");
            eprintln!("For usage information, try 'tona_test --help'");
            return ExitCode::from(2);
        }
    };

    let files = match collect_test_files(&opts.paths) {
        Ok(f) => f,
        Err(err) => {
            eprintln!("Error: {err}");
            return ExitCode::from(2);
        }
    };

    let start_instant = Instant::now();
    let (file_reports, total_passed, total_failed) = run_test_suite(&files, &opts);
    let elapsed_ms = start_instant.elapsed().as_millis() as u64;

    if opts.json {
        match serde_json::to_string_pretty(&file_reports) {
            Ok(json_output) => println!("{json_output}"),
            Err(err) => {
                eprintln!("Error serializing JSON test report: {err}");
                return ExitCode::from(1);
            }
        }
    } else {
        println!();
        let total_files = file_reports.len();
        let file_suffix = if total_files == 1 { "" } else { "s" };
        if total_failed == 0 {
            println!(
                "\x1b[32;1m✓ All tests passed!\x1b[0m ({total_passed} passed across {total_files} file{file_suffix} in {elapsed_ms}ms)"
            );
        } else {
            println!(
                "\x1b[31;1m✗ Test run failed:\x1b[0m {total_passed} passed, {total_failed} failed across {total_files} file{file_suffix} in {elapsed_ms}ms"
            );
        }
    }

    if total_failed > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::from(0)
    }
}
