use tonband::data_model::arranger::ParameterId;

#[test]
fn test_serde_custom_parameter() {
    let p = ParameterId::Custom("gain0".into());
    let json = serde_json::to_string(&p).unwrap();
    assert!(
        json.contains("gain0"),
        "Custom ParameterId should serialize to contain 'gain0'"
    );

    // Round-trip deserialization
    let deserialized: ParameterId = serde_json::from_str(&json).unwrap();
    assert_eq!(
        p, deserialized,
        "ParameterId should survive round-trip serialization"
    );
}

#[test]
fn test_serde_standard_parameter() {
    let p = ParameterId::Standard(tonband::data_model::arranger::StandardParameter::Gain);
    let json = serde_json::to_string(&p).unwrap();
    assert!(
        !json.is_empty(),
        "Standard ParameterId should produce non-empty JSON"
    );

    // Round-trip deserialization
    let deserialized: ParameterId = serde_json::from_str(&json).unwrap();
    assert_eq!(
        p, deserialized,
        "Standard ParameterId should survive round-trip serialization"
    );
}
