use bevy::prelude::*;
use tonarack::{
    audio::music::Transport,
    ui::tape_transport::{MetronomeLight, handle_tape_interactions},
};
use vut::Interaction;

#[test]
fn test_metronome_flash_on_beat() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(bevy::input::InputPlugin)
        .add_plugins(bevy::window::WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        });
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Add transport
    let transport = Transport {
        is_playing: true,
        current_step: 1, // Start at 1
        ..Default::default()
    };
    app.insert_resource(transport);

    // Spawn metronome light
    let metronome_entity = app
        .world_mut()
        .spawn((
            MetronomeLight,
            BackgroundColor(Color::BLACK),
            Interaction::default(),
        ))
        .id();

    // Setup system
    app.add_systems(Update, handle_tape_interactions);

    // Initial update to set last_step = 1
    app.update();

    // Now set current_step = 0 to trigger downbeat flash
    {
        let mut transport = app.world_mut().resource_mut::<Transport>();
        transport.current_step = 0;
    }
    app.update();

    let bg = app
        .world()
        .get::<BackgroundColor>(metronome_entity)
        .unwrap();
    assert!(bg.0.to_srgba().green > 0.5, "Downbeat should be green-ish");

    // 2nd update: increment step to offset (current_step 1)
    {
        let mut transport = app.world_mut().resource_mut::<Transport>();
        transport.current_step = 1;
    }
    app.update();

    let bg = app
        .world()
        .get::<BackgroundColor>(metronome_entity)
        .unwrap();
    assert!(
        bg.0.to_srgba().red > 0.5,
        "Offset beat should be bright-ish (grey/white)"
    );
}
