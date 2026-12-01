//! Configuration options for the `Tona` test runner.

use alloc::string::String;

use serde::{Deserialize, Serialize};

/// Configuration options for executing `Tona` test suites.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TestRunnerConfig {
    /// Optional substring filter matched against fully-qualified test names.
    pub filter: Option<String>,
    /// When true, halts test execution in the file immediately upon the first failure.
    pub fail_fast: bool,
    /// When true, enables verbose diagnostic and metric logging.
    pub verbose: bool,
    /// When true, outputs reports formatted as JSON.
    pub json: bool,
}
