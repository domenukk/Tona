use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
    },
    prelude::*,
};
use vut::{
    focus::FocusManager,
    testing::VutTestHarness,
    widgets::text_input::{TextInput, TextInputState},
};

#[test]
fn test_text_input_creation() {
    let mut harness = VutTestHarness::new_full();
    let bind_sig = harness.create_signal(String::new());

    let input = TextInput::new()
        .placeholder("Test Placeholder")
        .initial_value("Hello")
        .bind(bind_sig);

    let input_entity = harness.spawn(input);

    let state = harness.get::<TextInputState>(input_entity);
    assert_eq!(state.value, "Hello");
    assert_eq!(state.placeholder, "Test Placeholder");
}

#[test]
fn test_text_input_parsing() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();
    harness.app.add_message::<KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();

    let input = TextInput::new().initial_value("Hi");
    let input_entity = harness.spawn(input);

    harness.tick(1);

    if let Some(mut fm) = harness.app.world_mut().get_resource_mut::<FocusManager>() {
        fm.focused_entity = Some(input_entity);
    }

    harness
        .app
        .world_mut()
        .resource_mut::<bevy::ecs::message::Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::Digit1,
            logical_key: Key::Character("!".into()),
            text: Some("!".into()),
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
            repeat: false,
        });

    harness.tick(1);

    let state = harness.get::<TextInputState>(input_entity);
    assert_eq!(state.value, "Hi!");
    assert_eq!(state.cursor_byte_index, 3);

    // Test backspace
    harness
        .app
        .world_mut()
        .resource_mut::<bevy::ecs::message::Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::Backspace,
            logical_key: Key::Backspace,
            text: None,
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
            repeat: false,
        });

    harness.tick(1);

    let state = harness.get::<TextInputState>(input_entity);
    assert_eq!(state.value, "Hi");
    assert_eq!(state.cursor_byte_index, 2);
}
