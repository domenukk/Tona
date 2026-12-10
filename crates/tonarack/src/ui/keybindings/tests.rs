use super::*;

#[test]
fn test_default_keybindings_have_all_common_actions() {
    let manager = KeybindingManager::default();
    let expected_actions = [
        Action::Undo,
        Action::Redo,
        Action::SaveProject,
        Action::LoadProject,
        Action::ToggleCommandPalette,
        Action::ToggleTheme,
        Action::PlayPause,
        Action::Record,
    ];
    for action in expected_actions {
        assert!(
            manager.bindings.contains_key(&action),
            "default bindings should include {action:?}"
        );
    }
}

#[test]
fn test_undo_chord_is_ctrl_z() {
    let manager = KeybindingManager::default();
    let chord = &manager.bindings[&Action::Undo];
    assert_eq!(chord.key, KeyCode::KeyZ);
    assert!(chord.ctrl);
    assert!(!chord.shift);
    assert!(!chord.alt);
}

#[test]
fn test_play_pause_has_no_modifiers() {
    let manager = KeybindingManager::default();
    let chord = &manager.bindings[&Action::PlayPause];
    assert_eq!(chord.key, KeyCode::Space);
    assert!(!chord.ctrl);
    assert!(!chord.shift);
    assert!(!chord.alt);
}

#[test]
fn test_no_duplicate_chords_in_default_bindings() {
    let manager = KeybindingManager::default();
    let chords: Vec<&KeyChord> = manager.bindings.values().collect();
    for (i, a) in chords.iter().enumerate() {
        for (j, b) in chords.iter().enumerate() {
            if i != j {
                assert_ne!(a, b, "actions at index {i} and {j} share the same keychord");
            }
        }
    }
}

#[test]
fn test_theme_toggle_state_default() {
    let state = ThemeToggleState::default();
    assert_eq!(state.current_index, 0);
}

#[test]
fn test_command_palette_state_default() {
    let state = CommandPaletteState::default();
    assert!(state.entity.is_none());
}

#[test]
fn test_action_event_debug() {
    let event = ActionEvent(Action::Undo);
    let debug = format!("{event:?}");
    assert!(debug.contains("Undo"));
}

#[test]
fn test_spacebar_play_pause_suppressed_while_modal_open() {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<KeybindingManager>()
        .init_resource::<crate::ui::context_menu::ContextMenuState>()
        .add_message::<ActionEvent>()
        .add_systems(Update, handle_keybindings);

    app.world_mut()
        .resource_mut::<crate::ui::context_menu::ContextMenuState>()
        .is_open = true;
    tap_space(&mut app);

    let count_open = app
        .world()
        .resource::<Messages<ActionEvent>>()
        .iter_current_update_messages()
        .count();
    assert_eq!(
        count_open, 0,
        "Spacebar while Add-Module / Preset modal is open must not toggle PlayPause"
    );

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<crate::ui::context_menu::ContextMenuState>()
        .is_open = false;
    tap_space(&mut app);

    let count_closed = app
        .world()
        .resource::<Messages<ActionEvent>>()
        .iter_current_update_messages()
        .count();
    assert_eq!(
        count_closed, 1,
        "Spacebar when modals are closed must emit PlayPause"
    );
}

/// Presses and releases Space within one frame, then runs the schedule.
fn tap_space(app: &mut App) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.press(KeyCode::Space);
    keys.release(KeyCode::Space);
    app.update();
}

#[test]
fn test_space_drag_pan_does_not_toggle_play_pause() {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<KeybindingManager>()
        .init_resource::<crate::ui::context_menu::ContextMenuState>()
        .add_message::<ActionEvent>()
        .add_systems(Update, handle_keybindings);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Space);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .reset_all();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.clear();
    keys.release(KeyCode::Space);
    app.update();
    let emitted = app
        .world()
        .resource::<Messages<ActionEvent>>()
        .iter_current_update_messages()
        .count();
    assert_eq!(
        emitted, 0,
        "Space+drag pans the canvas and must not emit PlayPause"
    );
}

fn setup_keybindings_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<crate::audio::music::Transport>()
        .init_resource::<crate::core::state::TonaRackState>()
        .init_resource::<crate::ui::context_menu::ContextMenuState>()
        .init_resource::<crate::ui::interaction::InteractionState>()
        .init_resource::<vut::FocusManager>()
        .add_plugins(KeybindingsPlugin)
        .add_systems(Update, crate::ui::sync::sync_global_settings);
    app
}

#[test]
fn test_play_pause_survives_sync_global_settings_after_state_mutation() {
    let mut app = setup_keybindings_test_app();
    app.update();

    assert!(
        !app.world()
            .resource::<crate::audio::music::Transport>()
            .is_playing
    );

    tap_space(&mut app);

    assert!(
        app.world()
            .resource::<crate::audio::music::Transport>()
            .is_playing,
        "Space must toggle Transport.is_playing to true"
    );
    let timeline_playing = app
        .world()
        .resource::<crate::core::state::TonaRackState>()
        .get_global::<audio_engine::modules::timeline::TimelineState>()
        .expect("TimelineState exists")
        .playing;
    assert!(
        timeline_playing,
        "PlayPause must persist playing=true into TimelineState"
    );

    // Simulate an unrelated TonaRackState mutation (e.g., touching a knob).
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<crate::core::state::TonaRackState>()
        .view
        .translation
        .y = 18.0;
    app.update();

    assert!(
        app.world()
            .resource::<crate::audio::music::Transport>()
            .is_playing,
        "sync_global_settings must NOT revert playback after unrelated TonaRackState mutation"
    );
}

#[test]
fn test_space_does_not_toggle_transport_while_context_menu_open_or_text_input_focused() {
    let mut app = setup_keybindings_test_app();
    app.update();

    // 1. Context menu open -> Space must NOT toggle transport.
    app.world_mut()
        .resource_mut::<crate::ui::context_menu::ContextMenuState>()
        .is_open = true;
    tap_space(&mut app);
    assert!(
        !app.world()
            .resource::<crate::audio::music::Transport>()
            .is_playing,
        "Space must not toggle transport while ContextMenuState is open"
    );

    // Reset Space and close context menu.
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<crate::ui::context_menu::ContextMenuState>()
        .is_open = false;
    app.update();

    // 2. TextInput focused -> Space must NOT toggle transport.
    let text_input = app.world_mut().spawn(vut::TextInputState::default()).id();
    app.world_mut()
        .resource_mut::<vut::FocusManager>()
        .focused_entity = Some(text_input);
    tap_space(&mut app);
    assert!(
        !app.world()
            .resource::<crate::audio::music::Transport>()
            .is_playing,
        "Space must not toggle transport while a TextInput is focused"
    );
}

#[test]
fn test_ctrl_p_toggles_global_context_menu() {
    let mut app = setup_keybindings_test_app();
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1000, 600),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    app.update();

    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.press(KeyCode::ControlLeft);
        kb.press(KeyCode::KeyP);
    }
    app.update();

    {
        let cm = app
            .world()
            .resource::<crate::ui::context_menu::ContextMenuState>();
        assert!(cm.is_open, "Ctrl+P must open Global ContextMenuState");
        assert_eq!(cm.context, crate::ui::context_menu::MenuContext::Global);
        assert_eq!(cm.position, Vec2::new(500.0, 300.0));
    }

    // Pressing Ctrl+P again while open must toggle it closed.
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.press(KeyCode::ControlLeft);
        kb.press(KeyCode::KeyP);
    }
    app.update();

    assert!(
        !app.world()
            .resource::<crate::ui::context_menu::ContextMenuState>()
            .is_open,
        "Second Ctrl+P press must close Global ContextMenuState"
    );
}

#[test]
fn test_modal_and_outside_click_dismiss_knob_direct_entry_and_unblock_ctrl_z() {
    let mut app = setup_keybindings_test_app();
    app.init_resource::<ButtonInput<MouseButton>>()
        .add_message::<bevy::input::keyboard::KeyboardInput>()
        .add_plugins(crate::ui::undo::UndoPlugin)
        .add_systems(
            Update,
            vut::widgets::input_control::handle_fader_and_encoder_keyboard_and_direct_entry,
        );
    app.update();

    // Spawn a focused Encoder with DirectNumericEntry.
    let knob = app
        .world_mut()
        .spawn((
            vut::EncoderState {
                min: 0.0,
                max: 5.0,
                current: 0.25,
                state_key: None,
            },
            vut::widgets::input_control::DirectNumericEntry::default(),
            vut::Interaction::None,
        ))
        .id();
    app.world_mut()
        .resource_mut::<vut::FocusManager>()
        .focused_entity = Some(knob);

    // 1. Opening Add Module (`ContextMenuState::is_open = true`) and pressing `Enter`
    //    must NOT activate `DirectNumericEntry` on the previously focused knob.
    app.world_mut()
        .resource_mut::<crate::ui::context_menu::ContextMenuState>()
        .is_open = true;
    app.world_mut()
        .write_message(bevy::input::keyboard::KeyboardInput {
            key_code: KeyCode::Enter,
            logical_key: bevy::input::keyboard::Key::Enter,
            state: bevy::input::ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    app.update();

    assert!(
        !app.world()
            .get::<vut::widgets::input_control::DirectNumericEntry>(knob)
            .expect("entry exists")
            .active,
        "Modal Enter must never activate DirectNumericEntry on a background knob"
    );
    assert_eq!(
        app.world().resource::<vut::FocusManager>().focused_entity,
        None,
        "Opening a modal must clear background knob focus"
    );

    // 2. If DirectNumericEntry was actively open, clicking outside the knob dismisses it
    //    immediately so Ctrl+Z fires UndoStack::undo on the next chord.
    app.world_mut()
        .resource_mut::<crate::ui::context_menu::ContextMenuState>()
        .is_open = false;
    {
        let mut entry = app
            .world_mut()
            .get_mut::<vut::widgets::input_control::DirectNumericEntry>(knob)
            .expect("entry exists");
        entry.active = true;
        entry.buffer = "1.2".to_string();
    }
    app.world_mut()
        .resource_mut::<vut::FocusManager>()
        .focused_entity = Some(knob);
    let target_node = NodeId::new();
    app.world_mut()
        .resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.push(
                crate::ui::undo::UpdateParamCommand::new(target_node, "release".into(), 0.1, 0.9),
                world,
            );
        });
    assert_eq!(app.world().resource::<UndoStack>().cursor, 1);
    // Advance one frame so `entry.is_changed()` reflects a settled pre-existing inline edit.
    app.update();

    // Click outside the knob (`vut::Interaction::None`).
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();
    assert!(
        !app.world()
            .get::<vut::widgets::input_control::DirectNumericEntry>(knob)
            .expect("entry exists")
            .active,
        "Clicking outside an active DirectNumericEntry knob must dismiss inline edit mode"
    );

    // Press Ctrl+Z -> must undo the queued command immediately.
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .reset_all();
    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.press(KeyCode::ControlLeft);
        kb.press(KeyCode::KeyZ);
    }
    app.update();
    app.update();
    assert_eq!(
        app.world().resource::<UndoStack>().cursor,
        0,
        "Ctrl+Z must execute UndoStack::undo after modal or outside-click dismisses knob entry"
    );
}
