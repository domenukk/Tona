//! Isolated test execution harness for `Tona` test suites.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use crate::{
    evaluator::{Evaluator, values::Environment},
    lexer::Lexer,
    parser::Parser,
    test_runner::{
        config::TestRunnerConfig,
        report::{TestCaseResult, TestFileReport},
    },
    types::{Statement, constants::SEVERITY_ERROR},
};

/// Test execution engine.
#[derive(Debug, Clone)]
pub struct TestRunner {
    pub config: TestRunnerConfig,
}

impl TestRunner {
    /// Creates a new `TestRunner` with the specified configuration.
    #[must_use]
    pub const fn new(config: TestRunnerConfig) -> Self {
        Self { config }
    }

    /// Executes all discovered test cases in the provided source code string.
    #[must_use]
    pub fn run_source(&self, path: &str, source: &str) -> TestFileReport {
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let start_time = std::time::Instant::now();

        let mut lexer = Lexer::new(source);
        let tokens = match lexer.tokenize() {
            Ok(t) => t,
            Err(err_msg) => {
                let fail_result = TestCaseResult {
                    name: "<tokenize>".to_string(),
                    passed: false,
                    failure_message: Some(format!("Lexer error: {err_msg}")),
                    audio_metrics: None,
                    duration_ms: 0,
                };
                return TestFileReport {
                    path: path.to_string(),
                    tests: alloc::vec![fail_result],
                    passed: 0,
                    failed: 1,
                    duration_ms: 0,
                };
            }
        };

        let mut parser = Parser::new(tokens);
        let program = parser.parse();

        let parse_errors: Vec<_> = parser
            .diagnostics
            .iter()
            .chain(lexer.diagnostics.iter())
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();

        if !parse_errors.is_empty() {
            let error_msgs: Vec<String> = parse_errors
                .iter()
                .map(|d| format!("Line {}:{}: {}", d.line, d.column, d.message))
                .collect();
            let fail_result = TestCaseResult {
                name: "<syntax>".to_string(),
                passed: false,
                failure_message: Some(error_msgs.join("\n")),
                audio_metrics: None,
                duration_ms: 0,
            };
            return TestFileReport {
                path: path.to_string(),
                tests: alloc::vec![fail_result],
                passed: 0,
                failed: 1,
                duration_ms: 0,
            };
        }

        let mut discovered = program.discover_tests();

        if let Some(ref filter_str) = self.config.filter {
            discovered.retain(|t| t.full_name.contains(filter_str));
        }

        // Build base environment from non-test top-level statements
        let mut base_evaluator = Evaluator::new();
        base_evaluator.scan_opt_out_directives(&program);

        let mut base_env = Environment::new();
        base_env.set(
            crate::types::constants::NODE_MASTER.to_string(),
            crate::evaluator::values::RuntimeValue::NodeRef(
                crate::types::constants::NODE_MASTER.to_string(),
            ),
        );
        base_env.set(
            "master".to_string(),
            crate::evaluator::values::RuntimeValue::NodeRef(
                crate::types::constants::NODE_MASTER.to_string(),
            ),
        );
        for &name in crate::evaluator::constants::STANDARD_ENVIRONMENT_NODES {
            base_env.set(
                name.to_string(),
                crate::evaluator::values::RuntimeValue::NodeRef(name.to_string()),
            );
        }

        base_evaluator.load_stdlib(&mut base_env);

        for stmt in &program.body {
            if !matches!(stmt, Statement::TestBlock { .. }) {
                base_evaluator.eval_statement(stmt, &mut base_env);
            }
        }

        let mut test_results = Vec::new();
        let mut passed_count = 0;
        let mut failed_count = 0;

        for test_case in discovered {
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            let test_start = std::time::Instant::now();

            let mut test_evaluator = base_evaluator.clone();
            let mut test_env = base_env.clone();

            // Import enclosing module scope if this test is nested in module(s)
            let module_parts: Vec<&str> = test_case.full_name.split("::").collect();
            if module_parts.len() > 1 {
                let mut current_env = &base_env;
                for &mod_name in &module_parts[..module_parts.len() - 1] {
                    if let Some(crate::evaluator::values::RuntimeValue::Module(m_env)) =
                        current_env.get(mod_name)
                    {
                        test_env.import_all(m_env);
                        current_env = m_env;
                    }
                }
            }

            // Evaluate test block statements
            for stmt in test_case.body {
                test_evaluator.eval_statement(stmt, &mut test_env);
            }

            let errors: Vec<String> = test_evaluator
                .diagnostics
                .iter()
                .filter(|d| d.severity == SEVERITY_ERROR)
                .map(|d| d.message.to_string())
                .collect();

            let passed = errors.is_empty();
            let failure_message = if passed {
                None
            } else {
                Some(errors.join("\n"))
            };

            let audio_metrics = test_evaluator.last_audio_report.take();

            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            let duration_ms = test_start.elapsed().as_millis() as u64;
            #[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
            let duration_ms = 0;

            if passed {
                passed_count += 1;
            } else {
                failed_count += 1;
            }

            test_results.push(TestCaseResult {
                name: test_case.full_name,
                passed,
                failure_message,
                audio_metrics,
                duration_ms,
            });

            if !passed && self.config.fail_fast {
                break;
            }
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let total_duration_ms = start_time.elapsed().as_millis() as u64;
        #[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
        let total_duration_ms = 0;

        TestFileReport {
            path: path.to_string(),
            tests: test_results,
            passed: passed_count,
            failed: failed_count,
            duration_ms: total_duration_ms,
        }
    }

    /// Reads and executes all discovered test cases in the file at `path`.
    ///
    /// # Errors
    ///
    /// Returns an [`std::io::Error`] if the file cannot be read.
    #[cfg(feature = "std")]
    pub fn run_file(&self, path: &str) -> std::io::Result<TestFileReport> {
        let source = std::fs::read_to_string(path)?;
        Ok(self.run_source(path, &source))
    }
}
