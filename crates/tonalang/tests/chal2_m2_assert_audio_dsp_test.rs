//! Empirical Challenger 2 Test Suite: DSP & Audio Assertions for Milestone 2.
//!
//! Validates:
//! 1. Clipping detection (peak >= 0 dBFS / 1.0) and clipping tolerances.
//! 2. RMS range bounds (`rms_min`, `rms_max`) and violation diagnostics.
//! 3. Spectral centroid bounds (`centroid_min`, `centroid_max`) for tone characterization.
//! 4. DC offset threshold checks and diagnostic accuracy.
//! 5. Comprehensive multi-criteria failure diagnostics and custom messages.
//! 6. Non-interference: Bit-identical audio rendering for normal song compilation with vs without embedded test blocks.
//! 7. Advanced DSP signal metrics: True Peak, LUFS, Crest Factor, Rolloff, Non-silence, and Stem Isolation.

use tonalang::{
    TestRunner, TestRunnerConfig,
    analysis::{AudioAnalysisReport, DeliveryTarget, FrequencyBandAnalysis, TonalBalance},
    compile,
    runtime::AudioRuntime,
    test_runner::AudioAssertCriteria,
};

const SAMPLE_RATE: f32 = 44100.0;

// Helper to render a script to raw stereo buffers
fn render_script(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let compile_result = compile(script);
    assert!(
        compile_result
            .diagnostics
            .iter()
            .all(|d| d.severity != tonalang::types::constants::SEVERITY_ERROR),
        "Compilation failed for script:\n{}\nDiagnostics: {:?}",
        script,
        compile_result.diagnostics
    );
    let graph = compile_result
        .graph
        .expect("Expected compiled graph from valid script");
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(duration_secs)
}

// =========================================================================
// 1. Clipping Detection & Tolerance Tests
// =========================================================================

#[test]
fn test_assert_audio_catches_clipping_in_evaluator() {
    // 1. Direct evaluation test on AudioAssertCriteria
    let mut criteria = AudioAssertCriteria {
        allow_clipping: false,
        ..AudioAssertCriteria::default()
    };

    let report = AudioAnalysisReport {
        duration_seconds: 1.0,
        total_samples: 44100,
        sample_rate: 44100.0,
        peak_db_l: 3.5,
        peak_db_r: 3.5,
        true_peak_db_l: 3.8,
        true_peak_db_r: 3.8,
        true_peak_dbtp: 3.8,
        rms_db_l: -6.0,
        rms_db_r: -6.0,
        crest_factor_db: 9.5,
        integrated_lufs: -8.0,
        dynamic_range_db: 10.0,
        clipping_samples_count: 342, // Detected clipping
        nan_inf_count: 0,
        dc_offset_l: 0.0,
        dc_offset_r: 0.0,
        discontinuities_count: 0,
        top_octave_excess_db: tonalang::analysis::digital_artifacts::NO_TOP_OCTAVE_ENERGY_DB,
        isolated_clicks_per_minute: 0.0,
        zipper_sharpness: 0.0,
        hf_spur_count: 0,
        phase_correlation: 0.95,
        mid_rms_db: -6.0,
        side_rms_db: -30.0,
        stereo_width: 0.5,
        spectral: FrequencyBandAnalysis {
            sub_db: -20.0,
            low_db: -15.0,
            low_mid_db: -12.0,
            high_mid_db: -15.0,
            high_db: -25.0,
            air_db: -35.0,
            sub_pct: 10.0,
            low_pct: 20.0,
            mid_pct: 40.0,
            high_pct: 20.0,
            air_pct: 10.0,
        },
        spectral_centroid_hz: 1000.0,
        spectral_rolloff_hz: 3000.0,
        detected_transients_count: 4,
        transients_per_sec: 4.0,
        rhythm_grid_accuracy: 0.99,
        all_checks_passed: false,
        tonal: TonalBalance::unmeasurable(),
        diagnostics: vec!["Clipping detected".to_string()],
        processing_budget_warnings: Vec::new(),
        limiter_load_db: None,
        device_translation: None,
        delivery_target: DeliveryTarget::default(),
    };

    let result = criteria.evaluate(&report, "hot_lead");
    assert!(result.is_err());
    let err_msg = result.err().unwrap();
    assert!(err_msg.contains("Detected 342 clipped samples at 0 dBFS ceiling (max allowed: 0)"));
    assert!(err_msg.contains("assert_audio failed for track 'hot_lead'"));

    // When clipping allowed with clipping_max >= 342, passes
    criteria.clipping_max = Some(500);
    assert!(criteria.evaluate(&report, "hot_lead").is_ok());

    // When clipping allowed with allow_clipping = true, passes
    criteria.clipping_max = None;
    criteria.allow_clipping = true;
    assert!(criteria.evaluate(&report, "hot_lead").is_ok());
}

#[test]
fn test_assert_audio_allows_clipping_when_explicitly_configured() {
    let source = r#"
        bpm: 120
        loud_synth = PolySynth(waveform: #saw, gain: 2.0)

        test "clipping allowed when true" {
            loud_synth [C3]
            assert_audio(loud_synth, dur: 0.5, clipping: true)
        }

        test "clipping allowed with high clipping_max" {
            loud_synth [C3]
            assert_audio(loud_synth, dur: 0.5, clipping_max: 50000)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_clipping_allowed.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert!(report.is_success());
}

// =========================================================================
// 2. RMS Range (Min/Max) Verification Tests
// =========================================================================

#[test]
fn test_assert_audio_rms_out_of_range_failures() {
    let source = r#"
        bpm: 120
        quiet_synth = PolySynth(waveform: #sine, gain: 0.02)
        loud_synth = PolySynth(waveform: #saw, gain: 0.8)

        test "rms too quiet fails rms_min" {
            quiet_synth [A3]
            // quiet_synth RMS is around -40 to -50 dBFS, so rms_min: -15.0 must fail
            assert_audio(quiet_synth, dur: 0.5, rms_min: -15.0)
        }

        test "rms too loud fails rms_max" {
            loud_synth [A3]
            // loud_synth RMS is around -15 to -20 dBFS, so rms_max: -35.0 must fail
            assert_audio(loud_synth, dur: 0.5, rms_max: -35.0)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_rms_fail.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.failed, 2);
    assert_eq!(report.passed, 0);

    let msg0 = report.tests[0].failure_message.as_deref().unwrap();
    assert!(
        msg0.contains("is below minimum threshold -15.0 dBFS"),
        "Expected min rms failure message, got: {msg0}"
    );

    let msg1 = report.tests[1].failure_message.as_deref().unwrap();
    assert!(
        msg1.contains("exceeds maximum threshold -35.0 dBFS"),
        "Expected max rms failure message, got: {msg1}"
    );
}

#[test]
fn test_assert_audio_rms_in_range_passes() {
    let source = r#"
        bpm: 120
        balanced = PolySynth(waveform: #sine, gain: 0.6)

        test "rms within reasonable window passes" {
            balanced [C4]
            assert_audio(balanced, dur: 0.5, rms_min: -40.0, rms_max: -6.0)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_rms_pass.tona", source);

    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 0);
    assert!(report.tests[0].passed);
}

// =========================================================================
// 3. Spectral Centroid Violation Tests
// =========================================================================

#[test]
fn test_assert_audio_spectral_centroid_violations() {
    let source = r#"
        bpm: 120
        // Low cutoff makes sound very dark (< 400 Hz centroid)
        dark_bass = PolySynth(waveform: #saw, cutoff: 150hz, gain: 0.8)
        // Unfiltered saw on high note makes sound very bright (> 1500 Hz centroid)
        bright_lead = PolySynth(waveform: #saw, gain: 0.8)

        test "dark sound fails centroid_min" {
            dark_bass [C2]
            assert_audio(dark_bass, dur: 0.5, centroid_min: 1200)
        }

        test "bright sound fails centroid_max" {
            bright_lead [C5]
            assert_audio(bright_lead, dur: 0.5, centroid_max: 500)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_centroid_fail.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.failed, 2);

    let msg0 = report.tests[0].failure_message.as_deref().unwrap();
    assert!(
        msg0.contains("is below minimum threshold 1200 Hz (too dark/muffled)"),
        "Expected dark/muffled diagnostic, got: {msg0}"
    );

    let msg1 = report.tests[1].failure_message.as_deref().unwrap();
    assert!(
        msg1.contains("exceeds maximum threshold 500 Hz (too bright/harsh)"),
        "Expected bright/harsh diagnostic, got: {msg1}"
    );
}

// =========================================================================
// 4. DC Offset Detection Tests
// =========================================================================

#[test]
fn test_assert_audio_dc_offset_detection_script() {
    let source = r#"
        bpm: 120
        clean_synth = PolySynth(waveform: #sine, gain: 0.7)

        test "dc offset strict threshold pass" {
            clean_synth [C4]
            // Sine waves have near-zero DC offset (< 0.005)
            assert_audio(clean_synth, dur: 0.5, dc_offset_max: 0.05)
        }

        test "dc offset overly strict threshold fail" {
            clean_synth [C4]
            // A threshold of 0.0000000001 will catch any minor sub-sample DC or float precision
            assert_audio(clean_synth, dur: 0.5, dc_offset_max: 0.0000000001)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_dc_offset.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);

    assert!(report.tests[0].passed);
    assert!(!report.tests[1].passed);

    let msg = report.tests[1].failure_message.as_deref().unwrap();
    assert!(
        msg.contains("DC offset") && msg.contains("exceeds maximum threshold"),
        "Expected DC offset violation message, got: {msg}"
    );
}

#[test]
fn test_audio_assert_criteria_dc_offset_evaluator_direct() {
    let criteria = AudioAssertCriteria {
        dc_offset_max: Some(0.01),
        ..AudioAssertCriteria::default()
    };

    let mut report = AudioAnalysisReport {
        duration_seconds: 1.0,
        total_samples: 44100,
        sample_rate: 44100.0,
        peak_db_l: -6.0,
        peak_db_r: -6.0,
        true_peak_db_l: -5.8,
        true_peak_db_r: -5.8,
        true_peak_dbtp: -5.8,
        rms_db_l: -12.0,
        rms_db_r: -12.0,
        crest_factor_db: 6.0,
        integrated_lufs: -14.0,
        dynamic_range_db: 10.0,
        clipping_samples_count: 0,
        nan_inf_count: 0,
        dc_offset_l: 0.045, // Exceeds 0.01
        dc_offset_r: 0.002,
        discontinuities_count: 0,
        top_octave_excess_db: tonalang::analysis::digital_artifacts::NO_TOP_OCTAVE_ENERGY_DB,
        isolated_clicks_per_minute: 0.0,
        zipper_sharpness: 0.0,
        hf_spur_count: 0,
        phase_correlation: 0.95,
        mid_rms_db: -12.0,
        side_rms_db: -30.0,
        stereo_width: 0.5,
        spectral: FrequencyBandAnalysis {
            sub_db: -20.0,
            low_db: -15.0,
            low_mid_db: -12.0,
            high_mid_db: -15.0,
            high_db: -25.0,
            air_db: -35.0,
            sub_pct: 10.0,
            low_pct: 20.0,
            mid_pct: 40.0,
            high_pct: 20.0,
            air_pct: 10.0,
        },
        spectral_centroid_hz: 1000.0,
        spectral_rolloff_hz: 3000.0,
        detected_transients_count: 4,
        transients_per_sec: 4.0,
        rhythm_grid_accuracy: 0.99,
        all_checks_passed: true,
        tonal: TonalBalance::unmeasurable(),
        diagnostics: vec![],
        processing_budget_warnings: Vec::new(),
        limiter_load_db: None,
        device_translation: None,
        delivery_target: DeliveryTarget::default(),
    };

    let result = criteria.evaluate(&report, "test_track");
    assert!(result.is_err());
    let err_msg = result.err().unwrap();
    assert!(err_msg.contains("DC offset 0.04500 exceeds maximum threshold 0.01000"));

    // Fix DC offset and verify it passes
    report.dc_offset_l = 0.003;
    assert!(criteria.evaluate(&report, "test_track").is_ok());
}

// =========================================================================
// 5. Diagnostic Messages Quality & Multi-Violation Aggregation
// =========================================================================

#[test]
fn test_assert_audio_multi_violation_aggregation_and_custom_message() {
    let source = r#"
        bpm: 120
        test_synth = PolySynth(waveform: #saw, gain: 0.8)

        test "multi failure with custom message" {
            test_synth [C3]
            assert_audio(
                test_synth,
                dur: 0.5,
                rms_min: 0.0,          // Will fail (rms < 0 dBFS)
                peak_max: -30.0,       // Will fail (peak > -30 dBFS)
                centroid_min: 10000.0, // Will fail (centroid < 10 kHz)
                msg: "Lead Acoustic Signature Check"
            )
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_multi_fail.tona", source);

    assert_eq!(report.failed, 1);
    let msg = report.tests[0].failure_message.as_deref().unwrap();

    // Verify custom message prefix with target track name
    assert!(
        msg.contains("Lead Acoustic Signature Check (track 'test_synth'):"),
        "Expected custom message header, got: {msg}"
    );

    // Verify all 3 violations are aggregated
    assert!(msg.contains("RMS level"));
    assert!(msg.contains("Peak level"));
    assert!(msg.contains("Spectral centroid"));

    // Verify diagnostic summary line
    assert!(
        msg.contains("[Render: 0.50s @ 44100 Hz | RMS:"),
        "Expected render metric summary line, got: {msg}"
    );
}

// =========================================================================
// 6. Regular Song Compilation Audio Parity (With vs Without Test Blocks)
// =========================================================================

#[test]
fn test_regular_song_compilation_renders_sample_identical_audio_with_test_blocks() {
    let song_clean = r"
        bpm: 128
        root: D2
        scale: #minor

        bass = PolySynth(waveform: #saw, cutoff: 400hz, gain: 0.85)
        lead = PolySynth(waveform: #pulse, cutoff: 1.8khz, gain: 0.7)
        kick = Drum(#kick, gain: 0.9)
        snare = Drum(#snare, gain: 0.8)

        reverb_space = Reverb(mix: 0.25, room: 0.6)
        lead -> reverb_space -> master

        #intro 4bars {
            kick  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
            snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
            bass  [D2 _ D2 _ F2 _ G2 _]
            lead  [D4 F4 A4 C5]
        }

        #drop 4bars {
            kick  [x _ x _  x _ x _  x _ x _  x _ x _]
            snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
            bass  [D2 D2 F2 G2 Bb2 A2 G2 F2]
            lead  [D5 C5 A4 F4 G4 A4 F4 D4]
            lead.cutoff 1khz -> 3.5khz over 4bars
        }
    ";

    let song_with_embedded_tests = r#"
        bpm: 128
        root: D2
        scale: #minor

        test "pre-declaration unit sanity check" {
            assert(128 == 128)
            assert_eq("minor", "minor")
        }

        bass = PolySynth(waveform: #saw, cutoff: 400hz, gain: 0.85)
        lead = PolySynth(waveform: #pulse, cutoff: 1.8khz, gain: 0.7)
        kick = Drum(#kick, gain: 0.9)
        snare = Drum(#snare, gain: 0.8)

        test "module and instrument assertions" {
            assert_ne("saw", "square")
            // Even a failing assertion inside a test block must not execute during compile()
            assert(false, "this assertion failure must be skipped in song compile")
        }

        reverb_space = Reverb(mix: 0.25, room: 0.6)
        lead -> reverb_space -> master

        test "stem isolated assert_audio inside song" {
            bass [D2]
            assert_audio(bass, dur: 0.5, rms_min: -30.0)
        }

        #intro 4bars {
            kick  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
            snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
            bass  [D2 _ D2 _ F2 _ G2 _]
            lead  [D4 F4 A4 C5]
        }

        test "intermediate section test" {
            assert_eq(4 * 4, 16)
        }

        #drop 4bars {
            kick  [x _ x _  x _ x _  x _ x _  x _ x _]
            snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
            bass  [D2 D2 F2 G2 Bb2 A2 G2 F2]
            lead  [D5 C5 A4 F4 G4 A4 F4 D4]
            lead.cutoff 1khz -> 3.5khz over 4bars
        }

        test "post-section assertion" {
            assert_audio("master", dur: 1.0, non_silent: true)
        }
    "#;

    let res_clean = compile(song_clean);
    let res_tested = compile(song_with_embedded_tests);

    // Verify zero compile errors in both
    assert_eq!(
        res_clean
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .count(),
        0
    );
    assert_eq!(
        res_tested
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .count(),
        0
    );

    let graph_clean = res_clean.graph.expect("Clean graph compilation");
    let graph_tested = res_tested.graph.expect("Tested graph compilation");

    // Verify graph structure parity
    assert_eq!(graph_clean.bpm, graph_tested.bpm);
    assert_eq!(graph_clean.root, graph_tested.root);
    assert_eq!(graph_clean.scale, graph_tested.scale);
    assert_eq!(graph_clean.nodes.len(), graph_tested.nodes.len());
    assert_eq!(
        graph_clean.connections.len(),
        graph_tested.connections.len()
    );
    assert_eq!(graph_clean.events.len(), graph_tested.events.len());

    // Render both graphs and verify sample-exact identical audio
    let (left_clean, right_clean) = render_script(song_clean, 4.0);
    let (left_tested, right_tested) = render_script(song_with_embedded_tests, 4.0);

    assert_eq!(
        left_clean.len(),
        left_tested.len(),
        "Render length mismatch between clean and tested song"
    );
    assert_eq!(
        right_clean.len(),
        right_tested.len(),
        "Render length mismatch between clean and tested song"
    );

    let mut max_delta_left: f32 = 0.0;
    let mut max_delta_right: f32 = 0.0;

    for i in 0..left_clean.len() {
        let diff_l = (left_clean[i] - left_tested[i]).abs();
        let diff_r = (right_clean[i] - right_tested[i]).abs();
        if diff_l > max_delta_left {
            max_delta_left = diff_l;
        }
        if diff_r > max_delta_right {
            max_delta_right = diff_r;
        }
    }

    assert_eq!(
        max_delta_left, 0.0,
        "Audio left channel had non-zero sample delta between clean and test-embedded song: {max_delta_left}"
    );
    assert_eq!(
        max_delta_right, 0.0,
        "Audio right channel had non-zero sample delta between clean and test-embedded song: {max_delta_right}"
    );
}

// =========================================================================
// 7. Isolated Track Stem Rendering vs Master Assertions
// =========================================================================

#[test]
fn test_assert_audio_stem_isolation() {
    let source = r#"
        bpm: 120
        bass = PolySynth(waveform: #saw, cutoff: 200hz, gain: 0.8)
        lead = PolySynth(waveform: #pulse, timbre: 0.88, cutoff: 4khz, gain: 0.7)

        test "bass isolated stem check" {
            bass [C2]
            lead [C6]
            // Testing bass alone: centroid should be low (< 600 Hz) even though lead is high
            assert_audio(bass, dur: 0.5, centroid_max: 600)
        }

        test "lead isolated stem check" {
            bass [C2]
            lead [C6]
            // Testing lead alone: centroid should be high (> 1000 Hz) while bass + lead mix sits well below.
            assert_audio(lead, dur: 0.5, centroid_min: 1000)
        }

        test "master mix check" {
            bass [C2]
            lead [C6]
            assert_audio("master", dur: 0.5, non_silent: true)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_stems.tona", source);

    assert_eq!(report.tests.len(), 3);
    assert_eq!(
        report.failed,
        0,
        "Failed with: {:?}",
        report
            .tests
            .iter()
            .filter_map(|t| t.failure_message.as_ref())
            .collect::<Vec<_>>()
    );
    assert_eq!(report.passed, 3);
}

// =========================================================================
// 8. Advanced DSP Metrics Checks (True Peak, LUFS, Crest Factor, Rolloff)
// =========================================================================

#[test]
fn test_assert_audio_additional_dsp_metrics() {
    let source = r#"
        bpm: 120
        lead = PolySynth(waveform: #saw, cutoff: 1.5khz, gain: 0.8)

        test "advanced dsp metrics pass" {
            lead [C4]
            assert_audio(
                lead,
                dur: 0.5,
                true_peak_max: 3.0,
                lufs_min: -50.0,
                lufs_max: -5.0,
                crest_factor_min: 1.0,
                crest_factor_max: 30.0,
                rolloff_min: 500,
                rolloff_max: 10000,
                non_silent: true,
                allow_nan_inf: false
            )
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("test_advanced_dsp.tona", source);

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 0);
    assert!(report.tests[0].passed);
}
