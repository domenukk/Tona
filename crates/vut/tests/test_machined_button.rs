use vut::{
    testing::VutTestHarness,
    widgets::machined_button::{MachinedButton, MachinedButtonState},
};

#[test]
fn test_machined_button_creation() {
    let mut harness = VutTestHarness::new_full();
    let bind_sig = harness.create_signal(false);

    let button = MachinedButton::new("Test Button")
        .start_on(true)
        .bind(bind_sig);

    let button_entity = harness.spawn(button);

    let state = harness.get::<MachinedButtonState>(button_entity);
    assert!(state.is_on);

    // Simulate a click
    harness.simulate_click(button_entity);
    let state = harness.get::<MachinedButtonState>(button_entity);
    assert!(!state.is_on, "Button state should toggle on click");
}
