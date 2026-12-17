//! Unit tests for multi-stem DSP separation and enriched bar-aligned comparison.

use alloc::vec::Vec;
use core::f32::consts::TAU;

use super::*;

const TEST_SAMPLE_RATE: f32 = 44100.0;
const TEST_BPM: f64 = 120.0;
const FREQ_A1_BASS_HZ: f32 = 55.0;
const FREQ_E2_BASS_HZ: f32 = 82.41;
const FREQ_DS2_TRITONE_BASS_HZ: f32 = 77.78;
const FREQ_A4_LEAD_HZ: f32 = 440.0;
const FREQ_E5_LEAD_HZ: f32 = 659.25;
const FREQ_DS5_TRITONE_LEAD_HZ: f32 = 622.25;
const FREQ_C4_PAD_HZ: f32 = 261.63;
const FREQ_E4_PAD_HZ: f32 = 329.63;
const EXPECTED_NOTE_A: &str = "A";
const EXPECTED_NOTE_DS: &str = "D#";
#[cfg(not(feature = "tract-onnx"))]
const DUMMY_ONNX_PATH: &str = "dummy.onnx";

#[derive(Clone, Copy)]
enum Bar1Drums {
    Silent,
    Active,
}

#[test]
#[cfg(not(feature = "tract-onnx"))]
fn test_separate_stems_fallback() {
    let stems = separate_stems(DUMMY_ONNX_PATH, &[0.5; 100], 2)
        .expect("separate_stems fallback must succeed");
    assert_eq!(stems.vocals.len(), 100);
    assert_eq!(stems.drums.len(), 100);
    assert_eq!(stems.bass.len(), 100);
    assert_eq!(stems.other.len(), 100);
}

/// Synthesizes a 2-bar analytical stereo buffer directly from trigonometric sines without
/// touching any engine synth module so no common-mode engine bug can hide.
fn synth_analytical_two_bars(
    bar2_bass_hz: f32,
    bar2_lead_hz: f32,
    bar1_drums: Bar1Drums,
) -> (Vec<f32>, Vec<f32>) {
    let bar_samples = (2.0 * TEST_SAMPLE_RATE) as usize;
    let total = 2 * bar_samples;
    let mut left = Vec::with_capacity(total);
    let mut right = Vec::with_capacity(total);

    for i in 0..total {
        let t = (i as f32) / TEST_SAMPLE_RATE;
        let in_bar_2 = i >= bar_samples;
        let bass_f = if in_bar_2 {
            bar2_bass_hz
        } else {
            FREQ_A1_BASS_HZ
        };
        let lead_f = if in_bar_2 {
            bar2_lead_hz
        } else {
            FREQ_A4_LEAD_HZ
        };

        let bass_sig = 0.35 * libm::sinf(TAU * bass_f * t);
        let lead_sig = 0.25 * libm::sinf(TAU * lead_f * t);
        let pad_sig =
            0.18 * (libm::sinf(TAU * FREQ_C4_PAD_HZ * t) + libm::sinf(TAU * FREQ_E4_PAD_HZ * t));

        let beat_phase = t % 0.5;
        let drum_active = in_bar_2 || matches!(bar1_drums, Bar1Drums::Active);
        let drum_sig = if drum_active && beat_phase < 0.015 {
            0.45 * libm::sinf(TAU * 1800.0 * t) * (1.0 - beat_phase / 0.015)
        } else {
            0.0
        };

        let sample = bass_sig + lead_sig + pad_sig + drum_sig;
        left.push(sample);
        right.push(sample);
    }
    (left, right)
}

#[test]
fn test_identical_analytical_stems_score_near_100_and_detect_exact_roots() {
    let (ref_l, ref_r) =
        synth_analytical_two_bars(FREQ_A1_BASS_HZ, FREQ_A4_LEAD_HZ, Bar1Drums::Silent);
    let report = compare_master_buffers_by_bar(
        &ref_l,
        &ref_r,
        &ref_l,
        &ref_r,
        TEST_SAMPLE_RATE,
        TEST_BPM,
        0.0,
    );
    assert_eq!(report.bars_compared, 2);
    assert!(report.overall_score_100 >= 99.0);
    assert!(report.mean_harmonic_similarity >= 0.99);
    assert!(report.mean_bass_similarity >= 0.99);
    assert!(report.mean_lead_similarity >= 0.99);
    assert!(report.mean_drum_error_db <= 0.01);
    assert!(report.octave_spectral_mae_db < 0.01);
    assert!((report.bass_eighth_note_match - 1.0).abs() < 1e-5);
    assert!((report.lead_eighth_note_match - 1.0).abs() < 1e-5);
    assert!((report.lead_active_bar_coverage - 1.0).abs() < 1e-5);
    assert!((report.drum_envelope_correlation - 1.0).abs() < 1e-4);
    assert!((report.bass_envelope_correlation - 1.0).abs() < 1e-4);
    assert!((report.lead_envelope_correlation - 1.0).abs() < 1e-4);
    assert!((report.pad_envelope_correlation - 1.0).abs() < 1e-4);
    assert_eq!(report.worst_bars[0].ref_bass_root, EXPECTED_NOTE_A);
}

#[test]
fn test_pure_gain_offset_yields_zero_octave_spectral_mae() {
    let (ref_l, ref_r) =
        synth_analytical_two_bars(FREQ_E2_BASS_HZ, FREQ_E5_LEAD_HZ, Bar1Drums::Active);
    let gain = 0.5_f32;
    let gen_l: Vec<f32> = ref_l.iter().map(|&s| s * gain).collect();
    let gen_r: Vec<f32> = ref_r.iter().map(|&s| s * gain).collect();
    let report = compare_master_buffers_by_bar_with_config(
        &ref_l,
        &ref_r,
        &gen_l,
        &gen_r,
        TEST_SAMPLE_RATE,
        StemCompareConfig::new(TEST_BPM),
    );
    assert!(
        report.octave_spectral_mae_db < 0.02,
        "pure -6 dB gain shift must produce ~0 dB octave MAE, got {}",
        report.octave_spectral_mae_db
    );
    assert!((report.lead_active_bar_coverage - 1.0).abs() < 1e-5);
    assert!((report.bass_eighth_note_match - 1.0).abs() < 1e-5);
}

#[test]
fn test_wrong_bar2_pitch_and_false_bar1_drums_flagged_in_worst_bars() {
    let (ref_l, ref_r) =
        synth_analytical_two_bars(FREQ_A1_BASS_HZ, FREQ_A4_LEAD_HZ, Bar1Drums::Silent);
    let (bad_l, bad_r) = synth_analytical_two_bars(
        FREQ_DS2_TRITONE_BASS_HZ,
        FREQ_DS5_TRITONE_LEAD_HZ,
        Bar1Drums::Active,
    );
    let report = compare_master_buffers_by_bar(
        &ref_l,
        &ref_r,
        &bad_l,
        &bad_r,
        TEST_SAMPLE_RATE,
        TEST_BPM,
        0.0,
    );
    assert_eq!(report.bars_compared, 2);
    assert!(report.overall_score_100 < 82.0);
    assert!(report.mean_drum_error_db > 4.0);
    assert!(
        report.bass_eighth_note_match < 0.65,
        "bar-2 tritone bass error must drop 8th-note match, got {}",
        report.bass_eighth_note_match
    );
    assert!(
        report.lead_eighth_note_match < 0.65,
        "bar-2 tritone lead error must drop 8th-note match, got {}",
        report.lead_eighth_note_match
    );
    let bar2 = report
        .worst_bars
        .iter()
        .find(|b| b.bar_number == 2)
        .expect("bar 2 must be in worst_bars");
    assert_eq!(bar2.ref_bass_root, EXPECTED_NOTE_A);
    assert_eq!(bar2.gen_bass_root, EXPECTED_NOTE_DS);
    assert!(bar2.bass_similarity < 0.25);
    assert!(bar2.lead_similarity < 0.25);
}

#[test]
fn test_sxs_windows_pinpoint_lowest_scoring_span_and_anchors() {
    let bar_samples = (1.5 * TEST_SAMPLE_RATE) as usize; // 3/4 at 120 BPM = 1.5s/bar
    let total_bars = 8_usize;
    let total = total_bars * bar_samples;
    let mut ref_sig = Vec::with_capacity(total);
    let mut gen_sig = Vec::with_capacity(total);

    for i in 0..total {
        let t = (i as f32) / TEST_SAMPLE_RATE;
        let bar = i / bar_samples;
        let r_bass = 0.35 * libm::sinf(TAU * FREQ_A1_BASS_HZ * t);
        let r_lead = if bar >= 2 {
            0.28 * libm::sinf(TAU * FREQ_A4_LEAD_HZ * t)
        } else {
            0.0
        };
        // Corrupt bars 5 and 6 (0-based 4 and 5): wrong bass + missing lead.
        let (g_bass, g_lead) = if bar == 4 || bar == 5 {
            (0.35 * libm::sinf(TAU * FREQ_DS2_TRITONE_BASS_HZ * t), 0.0)
        } else {
            (r_bass, r_lead)
        };
        ref_sig.push(r_bass + r_lead);
        gen_sig.push(g_bass + g_lead);
    }

    let cfg = StemCompareConfig::new(TEST_BPM)
        .with_beats_per_bar(3.0)
        .with_sxs_window_bars(2)
        .with_max_sxs_windows(4);
    let report = compare_master_buffers_by_bar_with_config(
        &ref_sig,
        &ref_sig,
        &gen_sig,
        &gen_sig,
        TEST_SAMPLE_RATE,
        cfg,
    );
    assert_eq!(report.bars_compared, 8);
    assert!((report.lead_active_bar_coverage - (4.0 / 6.0)).abs() < 0.05);
    assert_eq!(report.suggested_sxs_windows.len(), 4);
    let worst = report
        .suggested_sxs_windows
        .iter()
        .find(|w| w.label == SXS_LABEL_LOWEST_SCORING)
        .expect("must contain lowest_scoring window");
    assert_eq!(worst.start_bar, 5);
    assert_eq!(worst.end_bar, 6);
    assert!((worst.ref_start_secs - 6.0).abs() < 0.01);
    assert!((worst.duration_secs - 3.0).abs() < 0.01);
}

#[test]
fn sliding_median_perc_computes_exact_window_median_without_heap_sort() {
    assert!((sliding_median_perc(&[], 0) - 0.0).abs() < f32::EPSILON);
    let values = [9.0, 1.0, 5.0, 3.0, 7.0, 2.0, 8.0, 4.0, 6.0, 100.0];
    assert!((sliding_median_perc(&values, 4) - 5.0).abs() < f32::EPSILON);
    assert!((sliding_median_perc(&values, 0) - 5.0).abs() < f32::EPSILON);
    assert!((sliding_median_perc(&values, 9) - 6.0).abs() < f32::EPSILON);
    let with_nan = [1.0, f32::NAN, 2.0, 3.0, 4.0];
    assert!((sliding_median_perc(&with_nan, 0) - 3.0).abs() < f32::EPSILON);
}
