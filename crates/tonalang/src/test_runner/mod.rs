//! `Tona` test runner and assertion framework.
//!
//! Provides in-language unit testing, assertion primitives (`assert`, `assert_eq`, `assert_ne`, `assert_audio`),
//! isolated test block execution, DSP metric analysis reporting, and file-level test orchestration.

pub mod assertions;
pub mod config;
pub mod execution;
pub mod report;

pub use assertions::AudioAssertCriteria;
pub use config::TestRunnerConfig;
pub use execution::TestRunner;
pub use report::{TestCaseResult, TestFileReport};
