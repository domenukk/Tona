use bevy::{
    prelude::*,
    window::{PrimaryWindow, Window},
};
use tonarack::{
    audio::{
        music::Transport,
        persistence::{
            ClearGraphEvent, CollectAndSaveEvent, ExportEvent, LoadGraphEvent, SaveGraphEvent,
        },
    },
    ui::{
        library::LoadPresetEvent,
        top_panel::{BpmDisplay, handle_top_panel_interactions},
        undo::{RedoEvent, UndoEvent},
    },
};
use vut::Interaction;

#[test]
fn test_bpm_drag_interaction() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Minimal Plugins
    app.add_plugins(MinimalPlugins)
        .add_plugins(bevy::input::InputPlugin)
        .add_plugins(bevy::window::WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        });

    // Events (Messages)
    app.add_message::<SaveGraphEvent>()
        .add_message::<CollectAndSaveEvent>()
        .add_message::<LoadGraphEvent>()
        .add_message::<ClearGraphEvent>()
        .add_message::<ExportEvent>()
        .add_message::<UndoEvent>()
        .add_message::<RedoEvent>()
        .add_message::<LoadPresetEvent>();

    // Resources
    app.init_resource::<Transport>();
    app.init_resource::<tonarack::ui::top_panel::ClearConfirmState>();

    // Add System
    app.add_systems(Update, handle_top_panel_interactions);

    // Spawn Entities
    let bpm_entity = app
        .world_mut()
        .spawn((
            BpmDisplay,
            Text::default(),
            Interaction::None,
            Node::default(),
        ))
        .id();

    // Spawn Window (Primary)
    let window_entity = app
        .world_mut()
        .spawn((
            Window {
                title: "Test Window".to_string(),
                ..default()
            },
            PrimaryWindow,
        ))
        .id();

    // Helper to set cursor
    let set_cursor = move |app: &mut App, x: f32, y: f32| {
        let mut window = app.world_mut().get_mut::<Window>(window_entity).unwrap();
        window.set_cursor_position(Some(Vec2::new(x, y)));
    };

    // 1. Verify Initial State
    set_cursor(&mut app, 100.0, 100.0);
    app.update();
    let bpm = app.world().resource::<Transport>().bpm;
    assert_eq!(bpm, 120.0);

    // 2. Start Drag (Press)
    *app.world_mut().get_mut::<Interaction>(bpm_entity).unwrap() = Interaction::Pressed;

    // Simulate Mouse Down (Global)
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.world_mut()
        .write_message(bevy::input::mouse::MouseButtonInput {
            button: MouseButton::Left,
            state: bevy::input::ButtonState::Pressed,
            window: window_entity,
        });

    // Initial update to capture start pos
    app.update();

    // Move Cursor
    set_cursor(&mut app, 120.0, 100.0); // +20.0 X
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    app.update();

    // Verify BPM increased
    // delta = 20.0, scale = 0.5 -> +10.0 BPM
    let bpm_after = app.world().resource::<Transport>().bpm;
    assert!(
        bpm_after > 120.0,
        "BPM should increase after drag. Got {bpm_after}"
    );
    assert_eq!(bpm_after, 120.0 + 10.0);

    // 3. Move Mouse OUT (Interaction -> None) but Keep Button Pressed (Drag Capture)
    *app.world_mut().get_mut::<Interaction>(bpm_entity).unwrap() = Interaction::None;

    // Move Cursor further
    set_cursor(&mut app, 140.0, 100.0); // Another +20.0 X
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    app.update();

    // Verify BPM increased AGAIN
    let bpm_capture = app.world().resource::<Transport>().bpm;
    assert!(
        bpm_capture > bpm_after,
        "BPM should increase during capture even if Interaction is None. Got {bpm_capture}"
    );
    assert_eq!(bpm_capture, 120.0 + 10.0 + 10.0);

    // 4. Release Mouse
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);

    // Move Cursor (Should be ignored now)
    set_cursor(&mut app, 300.0, 100.0);

    app.update();

    let bpm_final = app.world().resource::<Transport>().bpm;
    assert_eq!(
        bpm_final, bpm_capture,
        "BPM should NOT change after release"
    );
}
