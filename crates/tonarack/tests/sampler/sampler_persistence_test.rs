use tonarack::{core::state::NodeState, modules::sampler::SamplerModuleState};

#[test]
fn test_sampler_state_roundtrip() {
    let mut state = SamplerModuleState::default();
    state.set_string_parameter("sample_path", "test.wav");

    assert_eq!(state.sample_path, Some("test.wav".to_string()));

    // Test cloning
    let cloned = state.clone_box();
    let cast = cloned
        .as_any()
        .downcast_ref::<SamplerModuleState>()
        .unwrap();
    assert_eq!(cast.sample_path, Some("test.wav".to_string()));
}

#[test]
fn test_sampler_serde() {
    let state = SamplerModuleState {
        sample_path: Some("foo/bar.wav".to_string()),
        ..Default::default()
    };

    let json = serde_json::to_string(&state).unwrap();
    let deserialized: SamplerModuleState = serde_json::from_str(&json).unwrap();

    assert_eq!(deserialized.sample_path, Some("foo/bar.wav".to_string()));
}
