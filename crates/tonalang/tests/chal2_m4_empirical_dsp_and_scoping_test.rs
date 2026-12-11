//! Milestone 4 Empirical Challenger 2 Test Suite: DSP Audio Assertions and Nested Module Scoping.
//!
//! Empirically validates:
//! 1. Synth Generators (`PolySynth`, `DrumMachine`, `Sampler`, and multi-stem arrangements) with `assert_audio`.
//! 2. DSP Metrics Thresholds (clipping, DC offset, spectral centroid, RMS, silence, true peak) and diagnostic messages.
//! 3. Module-private variables and multi-tier module test isolation across 1-tier, 2-tier, and 3-tier module hierarchies.
//! 4. Test execution state isolation (mutations in one test do not leak to sibling tests).
//! 5. Normal compilation (`compile()`) non-interference with nested module test blocks.

use tonalang::{
    TestRunner, TestRunnerConfig,
    analysis::{AudioAnalysisReport, DeliveryTarget, FrequencyBandAnalysis, TonalBalance},
    compile,
    runtime::AudioRuntime,
    test_runner::AudioAssertCriteria,
    types::constants::SEVERITY_ERROR,
};

const SAMPLE_RATE: f32 = 44100.0;

// ============================================================================
// 1. Synth Generators (`PolySynth`, `DrumMachine`, `Sampler`) with `assert_audio`
// ============================================================================

#[test]
fn test_m4_polysynth_audio_assertions() {
    let source = r#"
        bpm: 128
        lead = PolySynth(
            waveform: #saw,
            cutoff: 2.5khz,
            res: 0.3,
            attack: 10ms,
            decay: 100ms,
            sustain: 0.7,
            release: 200ms,
            gain: 0.6
        )
        lead [C4 E4 G4 B4]

        test "polysynth signal characteristics" {
            assert_audio(
                lead,
                dur: 0.8,
                rms_min: -32.0,
                rms_max: -6.0,
                peak_min: -20.0,
                peak_max: 0.0,
                centroid_min: 200.0,
                non_silent: true,
                clipping: false
            )
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("polysynth_test.tona", source);

    assert_eq!(
        report.failed,
        0,
        "PolySynth assertion failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
    let metrics = report.tests[0]
        .audio_metrics
        .as_ref()
        .expect("Expected audio metrics");
    assert!(metrics.peak_db_l > -30.0 && metrics.peak_db_l <= 0.0);
    assert_eq!(metrics.clipping_samples_count, 0);
    assert!(metrics.spectral_centroid_hz > 200.0);
}

#[test]
fn test_m4_drum_machine_audio_assertions() {
    let source = r#"
        bpm: 120
        kick = Drum(#kick, punch: 0.85, decay: 300ms, gain: 0.8)
        snare = Drum(#snare, snap: 0.7, decay: 200ms, gain: 0.7)
        hat = Drum(#hat_closed, decay: 50ms, gain: 0.5)

        kick  [X _ _ _  X _ _ _]
        snare [_ _ X _  _ _ X _]
        hat   [x x x x  x x x x]

        test "drum kit audio metrics" {
            assert_audio(
                kick,
                dur: 1.0,
                rms_min: -40.0,
                rms_max: -8.0,
                peak_max: 0.0,
                non_silent: true,
                clipping: false
            )
            assert_audio(
                snare,
                dur: 1.0,
                rms_min: -45.0,
                rms_max: -10.0,
                non_silent: true
            )
            assert_audio(
                master,
                dur: 1.0,
                rms_min: -30.0,
                rms_max: -4.0,
                peak_max: 0.0,
                non_silent: true,
                clipping: false
            )
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("drums_test.tona", source);

    assert_eq!(
        report.failed,
        0,
        "DrumMachine assertion failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
    assert!(report.is_success());
}

#[test]
fn test_m4_sampler_audio_assertions() {
    let source = r#"
        bpm: 120
        smp = Sample("@drums/snare.wav", gain: 0.75)
        smp [C4:2beats]

        test "sampler audio rendering" {
            assert_audio(
                smp,
                dur: 0.5,
                peak_max: 0.0,
                clipping: false
            )
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("sampler_test.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Sampler assertion failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
}

#[test]
fn test_m4_multi_generator_stem_isolation() {
    let source = r#"
        bpm: 128
        lead_synth = PolySynth(waveform: #saw, cutoff: 3khz, gain: 0.8)
        sub_bass = PolySynth(waveform: #sine, cutoff: 200hz, gain: 0.8)
        silent_aux = PolySynth(waveform: #sine, gain: 0.0)

        lead_synth [C5 E5 G5]
        sub_bass [C1 C1]

        test "stem isolated metrics" {
            // lead_synth should have higher centroid than sub_bass
            assert_audio(lead_synth, dur: 0.5, centroid_min: 400.0, non_silent: true)
            assert_audio(sub_bass, dur: 0.5, centroid_max: 400.0, non_silent: true)
            // silent_aux should fail non_silent check if enabled, or pass with non_silent false
            assert_audio(silent_aux, dur: 0.5, peak_max: -80.0)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("multi_generator_stem.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Multi-generator stem isolation test failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
}

// ============================================================================
// 2. DSP Metrics Thresholds (Clipping, DC Offset, Spectral Centroid, RMS, Silence)
// ============================================================================

#[test]
fn test_m4_dsp_metrics_clipping_thresholds() {
    // 2A. Direct criteria evaluation with clipping=false fails when clipping detected
    let criteria_disallowed = AudioAssertCriteria {
        allow_clipping: false,
        ..AudioAssertCriteria::default()
    };
    let clipped_report = AudioAnalysisReport {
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
        clipping_samples_count: 342,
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
    let result = criteria_disallowed.evaluate(&clipped_report, "hot_lead");
    assert!(result.is_err());
    let msg = result.err().unwrap();
    assert!(msg.contains("Detected 342 clipped samples at 0 dBFS ceiling"));

    // 2B. Direct criteria evaluation with clipping=true passes
    let criteria_allowed = AudioAssertCriteria {
        allow_clipping: true,
        ..AudioAssertCriteria::default()
    };
    assert!(
        criteria_allowed
            .evaluate(&clipped_report, "hot_lead")
            .is_ok()
    );

    // 2C. Direct criteria evaluation with clipping_max >= 342 passes
    let criteria_max = AudioAssertCriteria {
        clipping_max: Some(500),
        ..AudioAssertCriteria::default()
    };
    assert!(criteria_max.evaluate(&clipped_report, "hot_lead").is_ok());

    // 2D. Tona script execution with clipping explicitly configured
    let runner = TestRunner::new(TestRunnerConfig::default());
    let source = r#"
        bpm: 120
        hot_lead = PolySynth(waveform: #saw, gain: 1.5)
        hot_lead [C3 E3 G3 C4]

        test "clipping explicitly allowed passes" {
            assert_audio(hot_lead, dur: 0.5, clipping: true)
        }
        test "clipping max tolerance passes" {
            assert_audio(hot_lead, dur: 0.5, clipping_max: 50000)
        }
    "#;
    let report = runner.run_source("clipping_script.tona", source);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
}

#[test]
fn test_m4_dsp_metrics_spectral_centroid_thresholds() {
    let runner = TestRunner::new(TestRunnerConfig::default());

    // 2D. Dark synth (cutoff 120Hz) fails centroid_min: 3000Hz
    let source_dark = r#"
        bpm: 120
        dark_bass = PolySynth(waveform: #saw, cutoff: 120hz, gain: 0.8)
        dark_bass [C1 C2]

        test "centroid min violation" {
            assert_audio(dark_bass, dur: 0.5, centroid_min: 3000.0)
        }
    "#;
    let report_dark = runner.run_source("dark_fail.tona", source_dark);
    assert_eq!(report_dark.failed, 1);
    let msg_dark = report_dark.tests[0].failure_message.as_deref().unwrap();
    assert!(
        msg_dark.contains("Spectral centroid")
            && msg_dark.contains("is below minimum threshold 3000 Hz")
    );

    // 2E. Bright synth (high notes, open filter) fails centroid_max: 200Hz
    let source_bright = r#"
        bpm: 120
        bright_lead = PolySynth(waveform: #saw, cutoff: 12khz, gain: 0.8)
        bright_lead [C5 E5 G5]

        test "centroid max violation" {
            assert_audio(bright_lead, dur: 0.5, centroid_max: 200.0)
        }
    "#;
    let report_bright = runner.run_source("bright_fail.tona", source_bright);
    assert_eq!(report_bright.failed, 1);
    let msg_bright = report_bright.tests[0].failure_message.as_deref().unwrap();
    assert!(
        msg_bright.contains("Spectral centroid")
            && msg_bright.contains("exceeds maximum threshold 200 Hz")
    );
}

#[test]
fn test_m4_dsp_metrics_rms_and_peak_thresholds() {
    let runner = TestRunner::new(TestRunnerConfig::default());

    // 2F. Low RMS violation
    let source_rms_low = r#"
        bpm: 120
        soft_tone = PolySynth(waveform: #sine, gain: 0.01)
        soft_tone [C4]

        test "rms min violation" {
            assert_audio(soft_tone, dur: 0.5, rms_min: -15.0)
        }
    "#;
    let report_rms_low = runner.run_source("rms_low.tona", source_rms_low);
    assert_eq!(report_rms_low.failed, 1);
    let msg_rms_low = report_rms_low.tests[0].failure_message.as_deref().unwrap();
    assert!(
        msg_rms_low.contains("RMS level")
            && msg_rms_low.contains("is below minimum threshold -15.0 dBFS")
    );

    // 2G. High RMS violation
    let source_rms_high = r#"
        bpm: 120
        loud_tone = PolySynth(waveform: #saw, gain: 0.9)
        loud_tone [C4 E4 G4]

        test "rms max violation" {
            assert_audio(loud_tone, dur: 0.5, rms_max: -35.0)
        }
    "#;
    let report_rms_high = runner.run_source("rms_high.tona", source_rms_high);
    assert_eq!(report_rms_high.failed, 1);
    let msg_rms_high = report_rms_high.tests[0].failure_message.as_deref().unwrap();
    assert!(
        msg_rms_high.contains("RMS level")
            && msg_rms_high.contains("exceeds maximum threshold -35.0 dBFS")
    );

    // 2H. Peak max violation
    let source_peak = r#"
        bpm: 120
        peak_tone = PolySynth(waveform: #saw, gain: 0.8)
        peak_tone [C4]

        test "peak max violation" {
            assert_audio(peak_tone, dur: 0.5, peak_max: -25.0)
        }
    "#;
    let report_peak = runner.run_source("peak_fail.tona", source_peak);
    assert_eq!(report_peak.failed, 1);
    let msg_peak = report_peak.tests[0].failure_message.as_deref().unwrap();
    assert!(
        msg_peak.contains("Peak level")
            && msg_peak.contains("exceeds maximum threshold -25.0 dBFS")
    );
}

#[test]
fn test_m4_dsp_metrics_silence_detection() {
    let runner = TestRunner::new(TestRunnerConfig::default());

    // 2I. Silent synth fails non_silent check
    let source_silent = r#"
        bpm: 120
        muted_inst = PolySynth(waveform: #sine, gain: 0.0)

        test "silence detection fails on inactive track" {
            assert_audio(muted_inst, dur: 0.5, non_silent: true)
        }
    "#;
    let report_silent = runner.run_source("silent_fail.tona", source_silent);
    assert_eq!(report_silent.failed, 1);
    let msg_silent = report_silent.tests[0].failure_message.as_deref().unwrap();
    assert!(msg_silent.contains("Signal is silent or inactive"));
}

#[test]
fn test_m4_dsp_metrics_multiple_violations_aggregated() {
    let runner = TestRunner::new(TestRunnerConfig::default());

    let source = r#"
        bpm: 120
        dark_soft = PolySynth(waveform: #sine, cutoff: 100hz, gain: 0.01)
        dark_soft [C2]

        test "multiple violations aggregation" {
            assert_audio(
                dark_soft,
                dur: 0.5,
                rms_min: -10.0,
                centroid_min: 3000.0,
                peak_min: -5.0,
                message: "Acoustic envelope out of bounds"
            )
        }
    "#;
    let report = runner.run_source("multi_violation.tona", source);
    assert_eq!(report.failed, 1);
    let msg = report.tests[0].failure_message.as_deref().unwrap();
    assert!(msg.contains("Acoustic envelope out of bounds"));
    assert!(msg.contains("RMS level"));
    assert!(msg.contains("Peak level"));
    assert!(msg.contains("Spectral centroid"));
}

// ============================================================================
// 3. Module-Private Variables & Multi-Tier Module Test Isolation
// ============================================================================

#[test]
fn test_m4_single_tier_module_scoping_and_private_variables() {
    let source = r#"
        module SynthEngine {
            internal_gain = 0.65
            filter_resonance = 0.45

            test "private variables access" {
                assert_eq(internal_gain, 0.65)
                assert_eq(filter_resonance, 0.45)
            }
        }

        module DrumEngine {
            internal_gain = 0.85
            tuning_semitones = -2

            test "private variables access" {
                assert_eq(internal_gain, 0.85)
                assert_eq(tuning_semitones, -2)
            }
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("module_scope.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert_eq!(
        report.tests[0].name,
        "SynthEngine::private variables access"
    );
    assert_eq!(report.tests[1].name, "DrumEngine::private variables access");
}

#[test]
fn test_m4_multi_tier_module_hierarchy_scoping() {
    let source = r#"
        global_bpm = 135

        module AudioCore {
            core_sample_rate = 48000

            module Oscillators {
                osc_type = "supersaw"

                module Modulation {
                    lfo_rate_hz = 4.5

                    test "deeply nested scope resolves outer variables" {
                        assert_eq(global_bpm, 135)
                        assert_eq(core_sample_rate, 48000)
                        assert_eq(osc_type, "supersaw")
                        assert_eq(lfo_rate_hz, 4.5)
                    }
                }
            }
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("nested_tiers.tona", source);

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 0);
    assert_eq!(
        report.tests[0].name,
        "AudioCore::Oscillators::Modulation::deeply nested scope resolves outer variables"
    );
}

#[test]
fn test_m4_test_block_execution_isolation_mutations_do_not_leak() {
    let source = r#"
        module StateTest {
            counter = 10

            test "test 1 increments local copy" {
                assert_eq(counter, 10)
                counter = counter + 5
                assert_eq(counter, 15)
            }

            test "test 2 sees clean pristine original state" {
                assert_eq(counter, 10)
            }
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("isolation.tona", source);

    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
}

#[test]
fn test_m4_normal_compilation_non_interference_with_modules_and_tests() {
    let clean_script = r"
        bpm: 130
        module LeadSection {
            synth_inst = PolySynth(waveform: #saw, gain: 0.7)
            synth_inst [C4 E4 G4]
        }
    ";

    let script_with_tests = r#"
        bpm: 130
        module LeadSection {
            synth_inst = PolySynth(waveform: #saw, gain: 0.7)
            synth_inst [C4 E4 G4]

            test "inner unit test" {
                assert_eq(1, 1)
                assert_audio(synth_inst, dur: 0.5, rms_min: -30.0)
            }
        }

        test "outer unit test with failing assert ignored in compile" {
            assert(false, "this assertion must be ignored by compile()")
        }
    "#;

    let res_clean = compile(clean_script);
    let res_with_tests = compile(script_with_tests);

    assert!(
        res_clean
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Clean script had errors: {:?}",
        res_clean.diagnostics
    );
    assert!(
        res_with_tests
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Script with tests had errors in normal compile: {:?}",
        res_with_tests.diagnostics
    );

    let graph_clean = res_clean.graph.expect("Clean graph");
    let graph_with_tests = res_with_tests.graph.expect("Graph with tests");

    let mut rt_clean = AudioRuntime::new(SAMPLE_RATE);
    rt_clean.load_graph(graph_clean, false);
    let (l_clean, r_clean) = rt_clean.render_offline(1.0);

    let mut rt_with_tests = AudioRuntime::new(SAMPLE_RATE);
    rt_with_tests.load_graph(graph_with_tests, false);
    let (l_test, r_test) = rt_with_tests.render_offline(1.0);

    assert_eq!(l_clean.len(), l_test.len());
    assert_eq!(r_clean.len(), r_test.len());
    assert_eq!(
        l_clean, l_test,
        "Left channel audio output diverged between clean and test-annotated script"
    );
    assert_eq!(
        r_clean, r_test,
        "Right channel audio output diverged between clean and test-annotated script"
    );
}
