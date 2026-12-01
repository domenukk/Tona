use tonband::pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin};

#[test]
fn diff_yin_silence_bug() {
    // A silent track
    let silence = vec![0.0; 10_000];

    // Choose parameters where truncating doesn't push freq out of bounds
    // min_tau = 44_100 / 22_050 = 2
    let detected = detect_pitch_yin(&silence, 44_100.0, 20.0, 22_050.0, DEFAULT_YIN_THRESHOLD);

    // It should be None, but because of 0.0 / 0.0 = NaN, it might return Some!
    assert!(
        detected.is_none(),
        "Yin returned a pitch for silence! {}",
        detected.unwrap()
    );
}
