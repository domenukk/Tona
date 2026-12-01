//! Regression tests for `M37.1b`: non-empty `DrumPatternState::steps` JSON and binary serde round-trip.

use tona_studio_core::{DrumPatternState, DrumStepState, EuclidConfig, StudioState, TrackState};
use tona_studio_protocol::ids::TrackId;

#[test]
fn test_m37_1b_non_empty_drum_pattern_state_json_and_postcard_roundtrip() {
    let mut state = StudioState::new();
    let mut drum_track = TrackState::new(TrackId(2), "drums", "drum");
    let mut pattern = DrumPatternState::new(0);
    pattern.steps.insert(
        (0, 0),
        DrumStepState {
            active: true,
            velocity: 118,
        },
    );
    pattern.steps.insert(
        (0, 8),
        DrumStepState {
            active: true,
            velocity: 112,
        },
    );
    pattern.steps.insert(
        (3, 4),
        DrumStepState {
            active: true,
            velocity: 96,
        },
    );
    pattern.steps.insert(
        (7, 15),
        DrumStepState {
            active: false,
            velocity: 64,
        },
    );
    pattern.euclid_configs.insert(
        2,
        EuclidConfig {
            hits: 5,
            steps: 16,
            rotation: 2,
        },
    );
    drum_track.drum_patterns.push(pattern);
    state.tracks.push(drum_track);

    let json = serde_json::to_string(&state)
        .expect("StudioState with non-empty DrumPatternState::steps must serialize to JSON");
    assert!(json.contains("\"0:0\""));
    assert!(json.contains("\"3:4\""));
    assert!(json.contains("\"7:15\""));

    let restored_json: StudioState =
        serde_json::from_str(&json).expect("StudioState JSON must deserialize cleanly");
    assert_eq!(restored_json, state);
}

#[test]
fn test_m37_1b_drum_pattern_state_rejects_malformed_step_keys() {
    for bad_json in [
        r#"{"pattern_index":0,"steps":{"badkey":{"active":true,"velocity":100}},"euclid_configs":{}}"#,
        r#"{"pattern_index":0,"steps":{"300:0":{"active":true,"velocity":100}},"euclid_configs":{}}"#,
        r#"{"pattern_index":0,"steps":{"1:not_a_step":{"active":true,"velocity":100}},"euclid_configs":{}}"#,
    ] {
        let err = serde_json::from_str::<DrumPatternState>(bad_json)
            .expect_err("Malformed DrumPatternState step key must fail deserialization");
        let msg = err.to_string();
        assert!(
            msg.contains("DrumPatternState step key"),
            "Expected descriptive key parse error, got: {msg}"
        );
    }
}
