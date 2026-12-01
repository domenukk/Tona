//! Verification test suite for `examples/fade_to_grey_tube_odyssey.tona`.
//!
//! Validates that the 1980s Visage-style New Romantic / Synth-Pop composition:
//! 1. Compiles with zero parser or evaluator diagnostics.
//! 2. Passes static graph linting (`AudioAnalyzer::lint_graph`) with zero mix/routing warnings.
//! 3. Renders studio-grade audio with zero NaNs/clipping, clean DC offset, controlled low-end
//!    energy (`low_pct < 35%`), and bright analog synth-pop spectral centroid (`> 900 Hz`).

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

const SAMPLE_RATE_HZ: f32 = 44100.0;
const RENDER_DURATION_SECS: f32 = 16.0;
const COMPOSITION_BPM: f64 = 115.0;
const MAX_PEAK_CEILING_DB: f32 = -1.0;
const MIN_RMS_LOUDNESS_DB: f32 = -24.0;
const MAX_LOW_BAND_ENERGY_PCT: f32 = 35.0;
const MIN_SPECTRAL_CENTROID_HZ: f32 = 900.0;
const MAX_DC_OFFSET: f32 = 0.005;
const MIN_PHASE_CORRELATION: f32 = 0.10;

#[test]
fn test_fade_to_grey_tube_odyssey_compilation_and_studio_mastering() {
    let script = include_str!("../../../examples/fade_to_grey_tube_odyssey.tona");

    let compiled_res = compile(script);
    assert!(
        compiled_res.diagnostics.is_empty(),
        "Expected zero compilation diagnostics for fade_to_grey_tube_odyssey.tona, got: {:?}",
        compiled_res.diagnostics
    );

    let graph = compiled_res
        .graph
        .expect("Expected compiled graph for fade_to_grey_tube_odyssey.tona");

    let analyzer = AudioAnalyzer::new(SAMPLE_RATE_HZ);
    let lint_warnings = analyzer.lint_graph(&graph);
    assert!(
        lint_warnings.is_empty(),
        "Expected zero mix/routing lint warnings, got: {lint_warnings:?}"
    );

    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(RENDER_DURATION_SECS);
    assert!(!left.is_empty(), "Rendered audio buffer must not be empty");
    assert_eq!(left.len(), right.len(), "Stereo channels must match length");

    let report = analyzer.analyze(&left, &right, COMPOSITION_BPM);

    assert_eq!(
        report.nan_inf_count, 0,
        "Rendered audio must contain zero NaNs/Infs"
    );
    assert_eq!(
        report.clipping_samples_count, 0,
        "Master limiter must prevent digital clipping"
    );
    assert!(
        report.peak_db_l <= MAX_PEAK_CEILING_DB && report.peak_db_r <= MAX_PEAK_CEILING_DB,
        "True peak must stay within ceiling ({MAX_PEAK_CEILING_DB} dBFS): L={:.2}, R={:.2}",
        report.peak_db_l,
        report.peak_db_r
    );
    assert!(
        report.rms_db_l >= MIN_RMS_LOUDNESS_DB && report.rms_db_r >= MIN_RMS_LOUDNESS_DB,
        "RMS loudness must meet studio floor ({MIN_RMS_LOUDNESS_DB} dBFS): L={:.2}, R={:.2}",
        report.rms_db_l,
        report.rms_db_r
    );
    assert!(
        report.dc_offset_l.abs() < MAX_DC_OFFSET && report.dc_offset_r.abs() < MAX_DC_OFFSET,
        "Tube and tape saturation DC blockers must keep DC offset < {MAX_DC_OFFSET}: L={:.5}, R={:.5}",
        report.dc_offset_l,
        report.dc_offset_r
    );
    assert!(
        report.spectral.low_pct < MAX_LOW_BAND_ENERGY_PCT,
        "Low-band (60-250 Hz) energy share ({:.1}%) must stay below {MAX_LOW_BAND_ENERGY_PCT}% to prevent bass mud",
        report.spectral.low_pct
    );
    assert!(
        report.spectral_centroid_hz >= MIN_SPECTRAL_CENTROID_HZ,
        "Spectral centroid ({:.1} Hz) must exceed {MIN_SPECTRAL_CENTROID_HZ} Hz for 1980s synth-pop clarity",
        report.spectral_centroid_hz
    );
    assert!(
        report.phase_correlation >= MIN_PHASE_CORRELATION,
        "Stereo phase correlation ({:.3}) must remain mono-compatible (>= {MIN_PHASE_CORRELATION})",
        report.phase_correlation
    );
}
