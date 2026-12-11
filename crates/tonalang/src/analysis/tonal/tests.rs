use alloc::{vec, vec::Vec};

use super::*;

const SAMPLE_RATE_HZ: f64 = 44_100.0;
const FFT_SIZE: usize = 1024;
const WIDE_STEREO: f32 = 0.5;
const MONO: f32 = 0.0;
const SLOPE_TOLERANCE_DB: f32 = 0.6;

fn freq_per_bin() -> f64 {
    SAMPLE_RATE_HZ / FFT_SIZE as f64
}

/// Per-bin power of a spectrum whose power density follows `f^exponent` (pink = -1).
fn power_law_spectrum(exponent: f64) -> Vec<f64> {
    let mut bins = vec![0.0; FFT_SIZE / 2];
    for (k, bin) in bins.iter_mut().enumerate().skip(1) {
        *bin = (k as f64 * freq_per_bin()).powf(exponent);
    }
    bins
}

#[test]
fn pink_spectrum_is_balanced() {
    let tonal = measure_tonal_balance(&power_law_spectrum(-1.0), freq_per_bin(), WIDE_STEREO);
    assert!(
        tonal.hf_slope_db_per_oct.abs() < SLOPE_TOLERANCE_DB,
        "{tonal:?}"
    );
    assert!(tonal.air_rel_db.abs() < SLOPE_TOLERANCE_DB, "{tonal:?}");
    assert!(tonal.passed(), "{tonal:?}");
}

#[test]
fn steep_rolloff_is_dull_and_airless() {
    // -7.5 dB/oct relative to pink: 16 kHz lands 30 dB under 1 kHz.
    let tonal = measure_tonal_balance(&power_law_spectrum(-3.5), freq_per_bin(), WIDE_STEREO);
    assert!(tonal.issues.contains(&TonalIssue::Dull), "{tonal:?}");
    assert!(tonal.issues.contains(&TonalIssue::NoAir), "{tonal:?}");
}

#[test]
fn rising_spectrum_is_harsh() {
    let tonal = measure_tonal_balance(&power_law_spectrum(1.0), freq_per_bin(), WIDE_STEREO);
    assert_eq!(tonal.issues, vec![TonalIssue::Harsh], "{tonal:?}");
}

#[test]
fn low_mid_bump_is_muddy() {
    let mut bins = power_law_spectrum(-1.0);
    let bump_gain = 100.0; // +20 dB
    for (k, bin) in bins.iter_mut().enumerate() {
        let freq = k as f64 * freq_per_bin();
        if (180.0..700.0).contains(&freq) {
            *bin *= bump_gain;
        }
    }
    let tonal = measure_tonal_balance(&bins, freq_per_bin(), WIDE_STEREO);
    assert!(tonal.issues.contains(&TonalIssue::Muddy), "{tonal:?}");
}

#[test]
fn mono_mix_is_narrow() {
    let tonal = measure_tonal_balance(&power_law_spectrum(-1.0), freq_per_bin(), MONO);
    assert_eq!(tonal.issues, vec![TonalIssue::Narrow]);
    let lines = tonal.issue_lines(MONO);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("TONAL: narrow:"), "{lines:?}");
}

#[test]
fn silence_is_unmeasurable() {
    let tonal = measure_tonal_balance(&[], freq_per_bin(), WIDE_STEREO);
    assert!(!tonal.passed());
    assert_eq!(tonal, TonalBalance::unmeasurable());
}

#[test]
fn ml102_tightened_slope_and_air_thresholds_catch_blanket_lpf() {
    const MUFFLED_EXPONENT: f64 = -2.5; // -4.52 dB/oct relative to pink (previously passed -5.0/-5.5)
    const AIR_CUT_GAIN: f64 = 0.003_981; // -24.0 dB above 11.3 kHz (previously passed -28.0/-30.0)
    const AIR_BAND_LOW_HZ: f64 = 11_313.7;

    let muffled = power_law_spectrum(MUFFLED_EXPONENT);
    for target in [
        DeliveryTarget::Auto,
        DeliveryTarget::Streaming,
        DeliveryTarget::Club,
        DeliveryTarget::from_optional_label(Some("edm")),
    ] {
        let rep = measure_tonal_balance_for_target(&muffled, freq_per_bin(), WIDE_STEREO, target);
        assert!(
            rep.issues.contains(&TonalIssue::Dull),
            "target={target:?} must flag -4.5 dB/oct blanket LPF as Dull: {rep:?}"
        );
    }

    let mut airless = power_law_spectrum(-1.0);
    for (k, bin) in airless.iter_mut().enumerate() {
        if (k as f64) * freq_per_bin() >= AIR_BAND_LOW_HZ {
            *bin *= AIR_CUT_GAIN;
        }
    }
    for target in [
        DeliveryTarget::Auto,
        DeliveryTarget::Streaming,
        DeliveryTarget::Club,
    ] {
        let rep = measure_tonal_balance_for_target(&airless, freq_per_bin(), WIDE_STEREO, target);
        assert!(
            rep.issues.contains(&TonalIssue::NoAir),
            "target={target:?} must flag -24 dB 16 kHz air cut as NoAir: {rep:?}"
        );
    }
    let lofi_rep = measure_tonal_balance_for_target(
        &airless,
        freq_per_bin(),
        WIDE_STEREO,
        DeliveryTarget::Lofi,
    );
    assert!(
        !lofi_rep.issues.contains(&TonalIssue::NoAir),
        "lo-fi target keeps relaxed air ceiling: {lofi_rep:?}"
    );
}

#[test]
fn genre_synonyms_resolve_to_typed_targets_with_matching_thresholds() {
    let cases = [
        ("synthwave", DeliveryTarget::Club),
        ("#vaporwave", DeliveryTarget::Lofi),
        ("chiptune", DeliveryTarget::Lofi),
        ("hip_hop", DeliveryTarget::BoomBap),
        ("cinematic", DeliveryTarget::Ambient),
        ("progressive_house", DeliveryTarget::DeepHouse),
        ("dub", DeliveryTarget::DubTechno),
        ("citypop", DeliveryTarget::Streaming),
        ("LOFI", DeliveryTarget::Lofi),
    ];
    for (label, expected) in cases {
        let parsed = DeliveryTarget::from_optional_label(Some(label));
        assert_eq!(parsed, expected, "label {label}");
        assert_eq!(
            parsed.tonal_thresholds(),
            expected.tonal_thresholds(),
            "thresholds for {label}"
        );
    }
    assert_eq!(DeliveryTarget::parse_label("not_a_genre"), None);
    assert_eq!(
        DeliveryTarget::from_optional_label(None),
        DeliveryTarget::Auto
    );
    assert_eq!(
        DeliveryTarget::Auto.tonal_thresholds(),
        TonalThresholds::STREAMING,
        "auto judges against the streaming profile"
    );
}

#[test]
fn dark_genre_targets_accept_intentionally_dark_mixes() {
    const DARK_EXPONENT: f64 = -2.8; // about -5.4 dB/oct vs pink: dull for streaming, fine for lo-fi.
    let dark = power_law_spectrum(DARK_EXPONENT);
    let streaming = measure_tonal_balance_for_target(
        &dark,
        freq_per_bin(),
        WIDE_STEREO,
        DeliveryTarget::Streaming,
    );
    assert!(
        streaming.issues.contains(&TonalIssue::Dull),
        "{streaming:?}"
    );
    for target in [
        DeliveryTarget::Lofi,
        DeliveryTarget::Ambient,
        DeliveryTarget::DubTechno,
    ] {
        let rep = measure_tonal_balance_for_target(&dark, freq_per_bin(), WIDE_STEREO, target);
        assert!(
            !rep.issues.contains(&TonalIssue::Dull),
            "{target:?} must tolerate a -5.4 dB/oct tilt: {rep:?}"
        );
    }
}
