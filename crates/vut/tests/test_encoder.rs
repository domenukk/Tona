use bevy::prelude::{Time, Vec2};
use vut::{
    testing::VutTestHarness,
    widgets::encoder::{Encoder, EncoderState},
};

#[test]
fn test_encoder_creation() {
    let mut harness = VutTestHarness::new_full();
    let bind_sig = harness.create_signal(0.5f32);

    let encoder = Encoder::new("Test Encoder")
        .min(0.0)
        .max(10.0)
        .bind(bind_sig);

    let encoder_entity = harness.spawn(encoder);

    let state = harness.get::<EncoderState>(encoder_entity);
    assert!((state.min - 0.0).abs() < f32::EPSILON);
    assert!((state.max - 10.0).abs() < f32::EPSILON);
    assert!((state.current - 0.0).abs() < f32::EPSILON);
}

#[test]
fn test_encoder_a11y() {
    let mut harness = VutTestHarness::new_full();
    let encoder = Encoder::new("Test Encoder").min(0.0).max(10.0);
    let encoder_entity = harness.spawn(encoder);

    let a11y = harness.get::<vut::accessibility::A11yNode>(encoder_entity);
    assert_eq!(a11y.role, vut::accessibility::A11yRole::SpinButton);
    assert_eq!(a11y.label.as_deref(), Some("Test Encoder"));

    let bind_sig = harness.create_signal(0.5f32);
    let encoder2 = Encoder::new("Test Encoder 2").bind(bind_sig);
    let encoder_entity2 = harness.spawn(encoder2);

    harness.set_signal(bind_sig, 2.0f32);
    harness.tick(1); // Run systems to process observers

    let a11y2 = harness.get::<vut::accessibility::A11yNode>(encoder_entity2);
    assert_eq!(a11y2.value_now, Some(2.0));
    assert_eq!(a11y2.value.as_deref(), Some("2.0"));
}

#[test]
fn test_encoder_acceleration() {
    let mut harness = VutTestHarness::new_full();
    let bind_sig = harness.create_signal(0.0f32);
    let encoder = Encoder::new("Test Encoder")
        .min(0.0)
        .max(10.0)
        .bind(bind_sig);
    let encoder_entity = harness.spawn(encoder);

    harness.tick(1);

    // Slow drag (moving up increases value)
    harness.simulate_drag(encoder_entity, Vec2::new(0.0, -0.01));
    harness.tick(1);
    let val1 = harness.get::<EncoderState>(encoder_entity).current;

    // Reset
    harness.set_signal(bind_sig, 0.0f32);
    harness.tick(1);

    // Fast drag: set small dt to simulate fast movement
    // Observer runs immediately during trigger, so it will see this delta.
    harness
        .app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_secs_f32(0.0001));
    harness.simulate_drag(encoder_entity, Vec2::new(0.0, -0.5));
    harness.tick(1);
    let val2 = harness.get::<EncoderState>(encoder_entity).current;

    println!("val1: {val1}, val2: {val2}");
    // val1 should be small.
    // val2 should be significantly larger than 5 * val1 (since delta is 5x and acceleration is active).
    assert!(val2 > 5.0 * val1);
}
