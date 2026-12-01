use tonband::stem_separation;

#[test]
#[cfg(feature = "tract-onnx")]
fn test_separate_stems_missing_model() {
    let result = stem_separation::separate_stems("non_existent_model.onnx", &[0.0; 100], 2);
    assert!(result.is_err());
}

#[test]
#[cfg(all(feature = "tract-onnx", feature = "symphonia"))]
fn test_separate_stems_from_file_missing_file() {
    let result = stem_separation::separate_stems_from_file(
        "non_existent_file.wav",
        "non_existent_model.onnx",
    );
    assert!(result.is_err());
}

#[test]
#[cfg(all(feature = "tract-onnx", feature = "symphonia"))]
fn test_separate_stems_from_file_invalid_model() {
    let path = "../../assets/audio/rock_sub_beat_120bpm.mp3";
    if std::path::Path::new(path).exists() {
        let result = stem_separation::separate_stems_from_file(path, "non_existent_model.onnx");
        assert!(result.is_err());
    }
}

// Added comprehensive test to verify API shape, ensuring we pass a mock valid length.
#[test]
#[cfg(feature = "tract-onnx")]
fn test_separate_stems_valid_api_call_with_invalid_onnx_model_graceful_fail() {
    // If we pass an invalid model, it should fail gracefully, but the API should accept valid f32 slice.
    let input_audio = vec![0.0f32; 44_100 * 2]; // 1 second of stereo
    let result =
        stem_separation::separate_stems("crates/tonband/tests/assets/dummy.onnx", &input_audio, 2);
    assert!(
        result.is_err(),
        "Should return error since the dummy model is not a valid ONNX tract model"
    );
}

#[test]
#[cfg(not(feature = "tract-onnx"))]
fn test_separate_stems_fallback_integration() {
    // When tract-onnx is disabled, separate_stems should return the fallback basic splitting implementation.
    let input_audio = vec![0.5f32; 100];
    let result = stem_separation::separate_stems("dummy.onnx", &input_audio, 2);
    assert!(
        result.is_ok(),
        "Fallback DSP stem separation should succeed even without tract-onnx"
    );
    let stems = result.unwrap();
    assert_eq!(stems.vocals.len(), 100);
    assert_eq!(stems.drums.len(), 100);
    assert_eq!(stems.bass.len(), 100);
    assert_eq!(stems.other.len(), 100);
}
