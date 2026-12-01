use vut_audio::widgets::custom_envelope::{CustomEnvelope, CustomEnvelopeState, EnvelopePointView};

#[test]
fn test_custom_envelope_spawns_successfully() {
    let mut harness = vut_audio::new_audio_test_harness();
    let envelope_id = harness.spawn(CustomEnvelope::new());

    // Verify state exists
    let state = harness.get::<CustomEnvelopeState>(envelope_id);
    assert_eq!(state.points.len(), 4);
    assert_eq!(state.tensions.len(), 3);
    assert_eq!(state.loop_start, Some(1));
    assert_eq!(state.loop_end, Some(2));

    // Tick to let systems run and spawn children
    harness.tick(1);

    // Verify points are spawned as children
    let point_entities = harness.query_entities::<EnvelopePointView>();
    assert_eq!(point_entities.len(), 4);
}
