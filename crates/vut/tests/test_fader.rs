use bevy::prelude::Vec2;
use vut::{
    Interaction,
    testing::VutTestHarness,
    widgets::fader::{Fader, FaderState},
};

#[test]
fn test_fader_creation() {
    let mut harness = VutTestHarness::new_full();
    let bind_sig = harness.create_signal(0.5f32);

    let fader = Fader::new("Test Fader").min(0.0).max(1.0).bind(bind_sig);

    let fader_entity = harness.spawn(fader);

    let state = harness.get::<FaderState>(fader_entity);
    assert!((state.min - 0.0).abs() < f32::EPSILON);
    assert!((state.max - 1.0).abs() < f32::EPSILON);
    assert!((state.current - 0.0).abs() < f32::EPSILON);
}

#[test]
fn test_fader_a11y() {
    let mut harness = VutTestHarness::new_full();
    let fader = Fader::new("Test Fader").min(0.0).max(1.0);
    let fader_entity = harness.spawn(fader);

    let a11y = harness.get::<vut::accessibility::A11yNode>(fader_entity);
    assert_eq!(a11y.role, vut::accessibility::A11yRole::Slider);
    assert_eq!(a11y.label.as_deref(), Some("Test Fader"));

    let bind_sig = harness.create_signal(0.5f32);
    let fader2 = Fader::new("Test Fader 2").bind(bind_sig);
    let fader_entity2 = harness.spawn(fader2);

    harness.set_signal(bind_sig, 0.8f32);
    harness.tick(1); // Run systems to process observers

    let a11y2 = harness.get::<vut::accessibility::A11yNode>(fader_entity2);
    assert_eq!(a11y2.value_now, Some(0.8));
    assert_eq!(a11y2.value.as_deref(), Some("0.8"));
}

#[test]
fn test_fader_momentum() {
    let mut harness = VutTestHarness::new_full();
    let fader = Fader::new("Test Fader").min(0.0).max(10.0);
    let fader_entity = harness.spawn(fader);

    harness.tick(1);

    // Simulate a drag to build velocity (moving up increases value)
    // Delta -0.2 results in velocity 12.5 (if dt=0.016), which is > 10.0.
    harness.simulate_drag(fader_entity, Vec2::new(0.0, -0.2));
    harness.tick(1);

    let val_after_drag = harness.get::<FaderState>(fader_entity).current;
    println!("val_after_drag: {val_after_drag}");

    // Stop dragging by setting interaction to None
    harness
        .app
        .world_mut()
        .entity_mut(fader_entity)
        .insert(Interaction::None);

    // Tick again to let momentum apply
    harness.tick(1);

    let val_after_momentum = harness.get::<FaderState>(fader_entity).current;
    println!("val_after_momentum: {val_after_momentum}");

    // Value should have increased further due to momentum
    assert!(val_after_momentum > val_after_drag);
}
