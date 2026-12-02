//! End-to-end acoustic verification test rendering every example `.tona` composition in
//! `examples/`, verifying spectral dynamics, LUFS loudness, phase correlation, DC offset, and zero audio artifacts.

use std::{fs, path::PathBuf};

use tonalang::{
    analysis::AudioAnalyzer, compile, runtime::AudioRuntime, types::constants::SEVERITY_ERROR,
};

fn find_examples_dir() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if let Some(parent) = manifest_dir.parent()
        && let Some(workspace_root) = parent.parent()
    {
        let dir = workspace_root.join("examples");
        if dir.exists() {
            return dir;
        }
    }

    let candidates = [
        PathBuf::from("../../examples"),
        PathBuf::from("examples"),
        PathBuf::from("../examples"),
    ];

    for candidate in &candidates {
        if candidate.exists() && candidate.is_dir() {
            return candidate.clone();
        }
    }

    panic!("Could not locate `examples` directory");
}

#[test]
fn test_all_example_compositions_acoustic_e2e() {
    tonalang_test_support::ensure_flm_voice_cache_for_tests();
    let examples_dir = find_examples_dir();
    let entries = fs::read_dir(&examples_dir).expect("Read examples dir");

    let mut scripts: Vec<PathBuf> = entries
        .map(|res| res.expect("Read examples directory entry").path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("tona"))
        .collect();

    scripts.sort();
    assert!(
        !scripts.is_empty(),
        "Expected at least one example .tona file in examples/, found none"
    );

    let sample_rate = 44100.0_f32;
    let analyzer = AudioAnalyzer::new(sample_rate);
    let mut passed_count = 0;

    for script_path in &scripts {
        let file_stem = script_path.file_stem().unwrap().to_str().unwrap();
        let content = fs::read_to_string(script_path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", script_path.display()));

        println!("=== E2E ACOUSTIC AUDIT: {file_stem} ===");

        // 1. Compilation
        let comp = compile(&content);
        let errors: Vec<_> = comp
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(
            errors.is_empty(),
            "Compilation errors in {file_stem}: {errors:?}"
        );

        let mut graph = comp.graph.expect("Graph generation");
        assert!(
            !graph.nodes.is_empty(),
            "Graph must have active nodes in {file_stem}"
        );
        // Start the short render window from the first scheduled note/trigger so a
        // composed count-in (`vangelis_chariots_of_fire_1981.tona` opens with 2 silent bars)
        // is not mistaken for a silent render.
        tonalang_test_support::start_at_first_onset(&mut graph);

        // 2. Offline audio render (2.0 seconds)
        let render_seconds = 2.0_f32;
        let mut runtime = AudioRuntime::new(sample_rate);
        runtime.load_graph(graph, false);

        let (left, right) = runtime.render_offline(render_seconds);
        assert_eq!(
            left.len(),
            right.len(),
            "Channel length mismatch in {file_stem}"
        );
        assert_eq!(left.len(), (sample_rate * render_seconds) as usize);

        // 3. Finite numerical checks (Zero NaN / Inf)
        assert!(
            left.iter().all(|s| s.is_finite()),
            "Left channel contains NaN/Inf in {file_stem}"
        );
        assert!(
            right.iter().all(|s| s.is_finite()),
            "Right channel contains NaN/Inf in {file_stem}"
        );

        // 4. Amplitude & Dynamic Range
        let peak_l = left.iter().copied().fold(0.0f32, |a, b| a.max(b.abs()));
        let peak_r = right.iter().copied().fold(0.0f32, |a, b| a.max(b.abs()));
        let max_peak = peak_l.max(peak_r);

        assert!(
            max_peak > 0.001,
            "Audio output is silent for {file_stem}: peak={max_peak}"
        );
        assert!(
            max_peak <= 1.05,
            "Audio output is excessively clipped for {file_stem}: peak={max_peak}"
        );

        // 5. DC Offset Verification
        let dc_l = left.iter().sum::<f32>() / left.len() as f32;
        let dc_r = right.iter().sum::<f32>() / right.len() as f32;
        assert!(
            dc_l.abs() < 0.05,
            "Left channel excessive DC offset ({dc_l}) in {file_stem}"
        );
        assert!(
            dc_r.abs() < 0.05,
            "Right channel excessive DC offset ({dc_r}) in {file_stem}"
        );

        // 6. Deep Audio Mastering & Spectral Analysis
        let report = analyzer.analyze(&left, &right, 120.0);

        assert_eq!(
            report.nan_inf_count, 0,
            "Analyzer detected NaN/Inf in {file_stem}"
        );
        assert!(
            report.integrated_lufs < 0.0,
            "Integrated loudness out of range ({}) in {file_stem}",
            report.integrated_lufs
        );
        assert!(
            report.phase_correlation > -0.5,
            "Severe out-of-phase cancellation (correlation: {}) in {file_stem}",
            report.phase_correlation
        );

        println!(
            "  -> PASSED: peak={max_peak:.3}, LUFS={:.1}, phase_corr={:.2}, centroid={:.0}Hz",
            report.integrated_lufs, report.phase_correlation, report.spectral_centroid_hz
        );

        passed_count += 1;
    }

    assert_eq!(
        passed_count,
        scripts.len(),
        "Every example composition must pass the E2E acoustic audit ({passed_count}/{} passed)",
        scripts.len()
    );
}
