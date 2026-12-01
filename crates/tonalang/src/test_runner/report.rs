//! Test reporting structures for test suite and individual test case execution.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::analysis::AudioAnalysisReport;

/// Execution outcome for a single `test "name" { ... }` block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestCaseResult {
    /// Fully-qualified name of the test case (e.g., `"AudioDSP::SubFilters::cutoff_sweep"`).
    pub name: String,
    /// Whether all assertions in the test block evaluated to true and zero errors occurred.
    pub passed: bool,
    /// Formatted error explanation if the test failed; `None` if passed.
    pub failure_message: Option<String>,
    /// Detailed DSP audio metrics if `assert_audio(...)` was executed during the test.
    pub audio_metrics: Option<AudioAnalysisReport>,
    /// Test execution duration in milliseconds.
    pub duration_ms: u64,
}

/// Aggregate test report for a single `.tona` source file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestFileReport {
    /// Source file path or identifier (e.g., `"tests/dsp/filter_test.tona"` or `"<inline>"`).
    pub path: String,
    /// Detailed results for each executed test case.
    pub tests: Vec<TestCaseResult>,
    /// Total count of passed test cases.
    pub passed: usize,
    /// Total count of failed test cases.
    pub failed: usize,
    /// Total duration of test execution in milliseconds.
    pub duration_ms: u64,
}

impl TestFileReport {
    /// Returns true if all tests in the file passed and at least zero failures occurred.
    #[must_use]
    pub const fn is_success(&self) -> bool {
        self.failed == 0
    }
}
