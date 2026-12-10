use bevy::prelude::*;
use vut::Interaction;

use super::{
    KeyboardCloseButton, KeyboardOctaveButton, KeyboardOctaveText, PIANO_BLACK_NOTE_BASE,
    PIANO_WHITE_NOTE_BASE, VirtualKey, VirtualKeyboardMode, VirtualKeyboardRoot,
    handle_keyboard_performance_controls, handle_keyboard_toggle, resting_key_colors,
    spawn_virtual_keyboard, update_virtual_keyboard,
};
use crate::ui::theme::{WorkspaceThemeMode, apply_workspace_theme_system};

#[test]
fn test_update_virtual_keyboard_skips_idle_and_display_none_mutations() {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.add_message::<bevy::input::keyboard::KeyboardInput>();
    app.add_systems(Update, update_virtual_keyboard);

    let root = app
        .world_mut()
        .spawn((
            Node {
                display: Display::Flex,
                ..default()
            },
            VirtualKeyboardRoot,
        ))
        .id();
    let vkey = VirtualKey {
        key_code: KeyCode::KeyZ,
        note_index: PIANO_WHITE_NOTE_BASE,
        color: Srgba::new(1.0, 0.64, 0.16, 1.0),
    };
    let (rest_bg, rest_border) = resting_key_colors(&vkey);
    let key_ent = app
        .world_mut()
        .spawn((
            vkey,
            BackgroundColor(rest_bg),
            BorderColor::from(rest_border),
            Interaction::None,
        ))
        .id();

    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update);
    assert!(
        !app.world()
            .entity(key_ent)
            .get_ref::<BackgroundColor>()
            .unwrap()
            .is_changed(),
        "Idle key at resting color must not dirty BackgroundColor"
    );
    assert!(
        !app.world()
            .entity(key_ent)
            .get_ref::<BorderColor>()
            .unwrap()
            .is_changed(),
        "Idle key at resting border must not dirty BorderColor"
    );

    // Hide root with Display::None and press KeyZ: visual colors must not mutate.
    app.world_mut().get_mut::<Node>(root).unwrap().display = Display::None;
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyZ);
    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update);
    assert!(
        !app.world()
            .entity(key_ent)
            .get_ref::<BackgroundColor>()
            .unwrap()
            .is_changed(),
        "Display::None VirtualKeyboardRoot must skip mutating key BackgroundColor"
    );
}

#[test]
fn test_octave_shift_updates_header_and_piano_key_labels() {
    let mut app = App::new();
    app.init_resource::<crate::modules::keyboard_input::logic::KeyboardMidiMap>();
    app.add_systems(Update, handle_keyboard_performance_controls);

    let oct_up = app
        .world_mut()
        .spawn((KeyboardOctaveButton { delta: 1 }, Interaction::Pressed))
        .id();
    let header_oct = app
        .world_mut()
        .spawn((Text::new("C4"), KeyboardOctaveText))
        .id();

    let mut c4_text = Entity::PLACEHOLDER;
    app.world_mut()
        .spawn(VirtualKey {
            key_code: KeyCode::KeyZ,
            note_index: PIANO_WHITE_NOTE_BASE,
            color: Srgba::WHITE,
        })
        .with_children(|p| {
            c4_text = p.spawn(Text::new("C4\nZ")).id();
        });
    let mut c6_text = Entity::PLACEHOLDER;
    app.world_mut()
        .spawn(VirtualKey {
            key_code: KeyCode::KeyI,
            note_index: PIANO_WHITE_NOTE_BASE + 14,
            color: Srgba::WHITE,
        })
        .with_children(|p| {
            c6_text = p.spawn(Text::new("C6\nI")).id();
        });

    app.update();

    assert_eq!(app.world().get::<Text>(header_oct).unwrap().as_str(), "C5");
    assert_eq!(app.world().get::<Text>(c4_text).unwrap().as_str(), "C5\nZ");
    assert_eq!(app.world().get::<Text>(c6_text).unwrap().as_str(), "C7\nI");
    assert!(app.world().get::<KeyboardOctaveButton>(oct_up).is_some());
}

#[test]
fn test_multitouch_chords_sharp_priority_glissando_and_clean_release() {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::input::keyboard::KeyboardInput>();
    app.add_systems(PreUpdate, bevy::input::touch::touch_screen_input_system);
    app.add_systems(Update, update_virtual_keyboard);

    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    app.world_mut().spawn((
        Node {
            display: Display::Flex,
            ..default()
        },
        Visibility::Visible,
        VirtualKeyboardMode::Piano,
        VirtualKeyboardRoot,
    ));

    let spawn_test_key =
        |world: &mut World, key_code: KeyCode, note_index: usize, center: Vec2, size: Vec2| {
            let vkey = VirtualKey {
                key_code,
                note_index,
                color: Srgba::new(1.0, 0.31, 0.0, 1.0),
            };
            let (bg, border) = resting_key_colors(&vkey);
            world.spawn((
                vkey,
                BackgroundColor(bg),
                BorderColor::from(border),
                Interaction::None,
                bevy::ui::UiGlobalTransform::from_translation(center),
                ComputedNode {
                    size,
                    inverse_scale_factor: 1.0,
                    ..default()
                },
            ));
        };

    let touch_ev = |phase: bevy::input::touch::TouchPhase, id: u64, pos: Vec2| {
        bevy::input::touch::TouchInput {
            phase,
            position: pos,
            window: Entity::PLACEHOLDER,
            force: None,
            id,
        }
    };

    // Drum pad 0 (KCK) at (50, 400), White C4 at (200, 420), White D4 at (232, 420),
    // Overhanging Black C#4 at (216, 396) overlapping C4 & D4.
    spawn_test_key(
        app.world_mut(),
        KeyCode::F1,
        0,
        Vec2::new(50.0, 400.0),
        Vec2::new(28.0, 28.0),
    );
    spawn_test_key(
        app.world_mut(),
        KeyCode::KeyZ,
        PIANO_WHITE_NOTE_BASE,
        Vec2::new(200.0, 420.0),
        Vec2::new(30.0, 120.0),
    );
    spawn_test_key(
        app.world_mut(),
        KeyCode::KeyX,
        PIANO_WHITE_NOTE_BASE + 1,
        Vec2::new(232.0, 420.0),
        Vec2::new(30.0, 120.0),
    );
    spawn_test_key(
        app.world_mut(),
        KeyCode::KeyS,
        PIANO_BLACK_NOTE_BASE,
        Vec2::new(216.0, 396.0),
        Vec2::new(20.0, 76.0),
    );

    // Frame 1: Simultaneous touches on overhanging C#4 (212, 400) + KCK pad (50, 400).
    app.world_mut().write_message(touch_ev(
        bevy::input::touch::TouchPhase::Started,
        1,
        Vec2::new(212.0, 400.0),
    ));
    app.world_mut().write_message(touch_ev(
        bevy::input::touch::TouchPhase::Started,
        2,
        Vec2::new(50.0, 400.0),
    ));
    app.update();
    let events_f1: Vec<_> = app
        .world_mut()
        .resource_mut::<Messages<bevy::input::keyboard::KeyboardInput>>()
        .drain()
        .collect();
    assert!(
        events_f1
            .iter()
            .any(|e| e.key_code == KeyCode::KeyS && e.state == bevy::input::ButtonState::Pressed)
    );
    assert!(
        events_f1
            .iter()
            .any(|e| e.key_code == KeyCode::F1 && e.state == bevy::input::ButtonState::Pressed)
    );
    assert!(!events_f1.iter().any(|e| e.key_code == KeyCode::KeyZ));

    // Frame 2: Slide Finger 1 onto lower D4 white key (232, 460) -> C#4 releases, D4 triggers.
    app.world_mut().write_message(touch_ev(
        bevy::input::touch::TouchPhase::Moved,
        1,
        Vec2::new(232.0, 460.0),
    ));
    app.update();
    let events_f2: Vec<_> = app
        .world_mut()
        .resource_mut::<Messages<bevy::input::keyboard::KeyboardInput>>()
        .drain()
        .collect();
    assert!(
        events_f2
            .iter()
            .any(|e| e.key_code == KeyCode::KeyS && e.state == bevy::input::ButtonState::Released)
    );
    assert!(
        events_f2
            .iter()
            .any(|e| e.key_code == KeyCode::KeyX && e.state == bevy::input::ButtonState::Pressed)
    );

    // Frame 3: Lift both fingers -> zero stuck notes.
    app.world_mut().write_message(touch_ev(
        bevy::input::touch::TouchPhase::Ended,
        1,
        Vec2::ZERO,
    ));
    app.world_mut().write_message(touch_ev(
        bevy::input::touch::TouchPhase::Ended,
        2,
        Vec2::ZERO,
    ));
    app.update();
    let events_f3: Vec<_> = app
        .world_mut()
        .resource_mut::<Messages<bevy::input::keyboard::KeyboardInput>>()
        .drain()
        .collect();
    assert!(
        events_f3
            .iter()
            .any(|e| e.key_code == KeyCode::KeyX && e.state == bevy::input::ButtonState::Released)
    );
    assert!(
        events_f3
            .iter()
            .any(|e| e.key_code == KeyCode::F1 && e.state == bevy::input::ButtonState::Released)
    );
}

#[test]
fn test_keyboard_deck_preserves_physical_materials_across_dark_light_roundtrip_and_closes() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(WorkspaceThemeMode::Light)
        .add_systems(Startup, spawn_virtual_keyboard)
        .add_systems(Update, handle_keyboard_toggle)
        .add_systems(PostUpdate, apply_workspace_theme_system);
    app.world_mut()
        .spawn((Camera2d, crate::ui::editor::OverlayCamera));

    app.update();

    // Ensure no duplicate floating toggle button was spawned by spawn_virtual_keyboard.
    let toggle_count = app
        .world_mut()
        .query_filtered::<Entity, With<super::KeyboardToggleButton>>()
        .iter(app.world())
        .count();
    assert_eq!(toggle_count, 0);

    // Toggle Light -> Dark -> Light and verify outer chassis switches while keys/pads stay crisp.
    *app.world_mut().resource_mut::<WorkspaceThemeMode>() = WorkspaceThemeMode::Dark;
    app.update();

    let dark_root_bg = app
        .world_mut()
        .query_filtered::<&BackgroundColor, With<VirtualKeyboardRoot>>()
        .single(app.world())
        .unwrap()
        .0;
    assert_eq!(
        dark_root_bg,
        WorkspaceThemeMode::Dark.palette().chassis_surface
    );

    for (vk, bg) in app
        .world_mut()
        .query::<(&VirtualKey, &BackgroundColor)>()
        .iter(app.world())
    {
        let (expected_bg, _) = resting_key_colors(vk);
        assert_eq!(
            bg.0, expected_bg,
            "VirtualKey {} must keep authentic physical material in Dark Mode",
            vk.note_index
        );
    }

    *app.world_mut().resource_mut::<WorkspaceThemeMode>() = WorkspaceThemeMode::Light;
    app.update();
    for (vk, bg) in app
        .world_mut()
        .query::<(&VirtualKey, &BackgroundColor)>()
        .iter(app.world())
    {
        let (expected_bg, _) = resting_key_colors(vk);
        assert_eq!(
            bg.0, expected_bg,
            "VirtualKey {} must never wash out after Dark -> Light roundtrip",
            vk.note_index
        );
    }

    // Pressing the header close button hides the visible deck.
    let root_ent = app
        .world_mut()
        .query_filtered::<Entity, With<VirtualKeyboardRoot>>()
        .single(app.world())
        .unwrap();
    *app.world_mut().get_mut::<Visibility>(root_ent).unwrap() = Visibility::Visible;
    let close_ent = app
        .world_mut()
        .query_filtered::<Entity, With<KeyboardCloseButton>>()
        .single(app.world())
        .unwrap();
    *app.world_mut().get_mut::<Interaction>(close_ent).unwrap() = Interaction::Pressed;
    app.update();
    assert_eq!(
        *app.world().get::<Visibility>(root_ent).unwrap(),
        Visibility::Hidden
    );
}

#[test]
fn test_mouse_drag_glissando_starts_on_frame_zero_and_slides_across_keys() {
    use bevy::input::ButtonState;

    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<ButtonInput<MouseButton>>();
    app.add_message::<bevy::input::keyboard::KeyboardInput>();
    app.add_systems(Update, update_virtual_keyboard);

    let win = app
        .world_mut()
        .spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(800, 600),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ))
        .id();
    app.world_mut().spawn((
        Node {
            display: Display::Flex,
            ..default()
        },
        Visibility::Visible,
        VirtualKeyboardMode::Piano,
        VirtualKeyboardRoot,
    ));

    let spawn_key = |world: &mut World, key_code: KeyCode, note_index: usize, center: Vec2| {
        let vkey = VirtualKey {
            key_code,
            note_index,
            color: Srgba::new(1.0, 0.31, 0.0, 1.0),
        };
        let (bg, border) = resting_key_colors(&vkey);
        world.spawn((
            vkey,
            BackgroundColor(bg),
            BorderColor::from(border),
            // Deliberately keep Interaction::None to verify frame-0 mouse_just_pressed glissando.
            Interaction::None,
            bevy::ui::UiGlobalTransform::from_translation(center),
            ComputedNode {
                size: Vec2::new(30.0, 100.0),
                inverse_scale_factor: 1.0,
                ..default()
            },
        ));
    };

    spawn_key(
        app.world_mut(),
        KeyCode::KeyZ,
        PIANO_WHITE_NOTE_BASE,
        Vec2::new(200.0, 420.0),
    );
    spawn_key(
        app.world_mut(),
        KeyCode::KeyX,
        PIANO_WHITE_NOTE_BASE + 1,
        Vec2::new(232.0, 420.0),
    );

    let drain_events = |world: &mut World| -> Vec<(KeyCode, ButtonState)> {
        let mut msgs = world.resource_mut::<Messages<bevy::input::keyboard::KeyboardInput>>();
        msgs.drain().map(|e| (e.key_code, e.state)).collect()
    };

    // Frame 1: Mouse left just-pressed over C4 (KeyZ) before Interaction updates.
    app.world_mut()
        .get_mut::<Window>(win)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(200.0, 420.0)));
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();
    assert_eq!(
        drain_events(app.world_mut()),
        vec![(KeyCode::KeyZ, ButtonState::Pressed)]
    );

    // Frame 2: Clear just_pressed, keep button held, slide onto D4 (KeyX).
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
    app.world_mut()
        .get_mut::<Window>(win)
        .unwrap()
        .set_cursor_position(Some(Vec2::new(232.0, 420.0)));
    app.update();
    let slide = drain_events(app.world_mut());
    assert!(slide.contains(&(KeyCode::KeyX, ButtonState::Pressed)));
    assert!(slide.contains(&(KeyCode::KeyZ, ButtonState::Released)));

    // Frame 3: Release mouse button -> D4 releases cleanly.
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.update();
    assert_eq!(
        drain_events(app.world_mut()),
        vec![(KeyCode::KeyX, ButtonState::Released)]
    );
}
