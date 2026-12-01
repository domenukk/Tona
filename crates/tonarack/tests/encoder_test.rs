use bevy::prelude::*;
use vut::{
    testing::VutTestHarness,
    widgets::encoder::{Encoder, EncoderState},
};

#[test]
fn test_encoder_acceleration() {
    let mut harness = VutTestHarness::new_full();

    let widget = Encoder::new("Test Encoder").min(0.0).max(100.0);
    let entity = harness.spawn(widget);

    // Verify initial state
    let state = harness.get::<EncoderState>(entity);
    assert_eq!(state.current, 0.0);

    // Simulate drag up to increase value
    harness.simulate_drag(entity, Vec2::new(0.0, -50.0));

    // Verify state updated
    let updated_state = harness.get::<EncoderState>(entity);
    assert!(updated_state.current > 0.0);
}
