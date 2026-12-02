//! Fast integration test verifying all example `.tona` files compile and render audio cleanly.

use std::{fs, path::Path};

use tonalang::{
    analysis::AudioAnalyzer, compile, runtime::AudioRuntime, types::constants::SEVERITY_ERROR,
};

#[test]
fn test_all_example_vs_scripts_compile_and_render() {
    tonalang_test_support::ensure_flm_voice_cache_for_tests();
    let examples_dir = Path::new("../../examples");
    let fallback_dir = Path::new("examples");
    let actual_dir = if examples_dir.exists() {
        examples_dir
    } else if fallback_dir.exists() {
        fallback_dir
    } else {
        Path::new("../examples")
    };

    assert!(
        actual_dir.exists(),
        "Examples directory not found at {}",
        actual_dir.display()
    );

    let entries = fs::read_dir(actual_dir).expect("Failed to read examples directory");
    let mut tested_count = 0;

    for entry in entries {
        let entry = entry.expect("Directory entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("tona") {
            let script_content = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("Failed to read {}: {e}", path.display()));

            println!("Testing example .tona file: {}", path.display());
            let comp_res = compile(&script_content);

            let mut errs = Vec::new();
            for diag in &comp_res.diagnostics {
                // Diagnostics use lowercase severities; the old capital "Error" never matched.
                if diag.severity == SEVERITY_ERROR {
                    errs.push(diag.message.clone());
                }
            }

            assert!(
                errs.is_empty(),
                "Compilation errors in {}: {:?}",
                path.display(),
                errs
            );

            let graph = comp_res
                .graph
                .unwrap_or_else(|| panic!("No graph produced for {}", path.display()));

            assert!(
                !graph.nodes.is_empty(),
                "Graph must have nodes in {}",
                path.display()
            );

            // Fast diagnostic render: 1.0 second
            let sample_rate = 44100.0_f32;
            let mut runtime = AudioRuntime::new(sample_rate);
            runtime.load_graph(graph, false);

            let (left, right) = runtime.render_offline(1.0);
            assert_eq!(
                left.len(),
                right.len(),
                "Channel length mismatch in {}",
                path.display()
            );
            assert_eq!(
                left.len(),
                44100,
                "Expected 44100 samples in {}",
                path.display()
            );

            let analyzer = AudioAnalyzer::new(sample_rate);
            let report = analyzer.analyze(&left, &right, 120.0);

            assert_eq!(
                report.nan_inf_count,
                0,
                "NaN/Inf detected in audio render of {}",
                path.display()
            );
            assert_eq!(
                report.clipping_samples_count,
                0,
                "Digital clipping detected in {}",
                path.display()
            );

            tested_count += 1;
        }
    }

    assert!(
        tested_count >= 10,
        "Expected at least 10 example files tested, found {tested_count}"
    );
    println!("Successfully validated all {tested_count} example Tona files!");
}
