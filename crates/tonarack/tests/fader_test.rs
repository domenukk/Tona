use bevy::prelude::*;
use vut::{
    Interaction,
    widgets::fader::{FaderMomentum, FaderState, update_fader_momentum},
};

#[test]
fn test_fader_momentum() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    app.add_systems(Update, update_fader_momentum);

    let fader_entity = app
        .world_mut()
        .spawn((
            FaderState {
                min: 0.0,
                max: 100.0,
                current: 50.0,
            },
            FaderMomentum { velocity: 100.0 },
            Interaction::None,
        ))
        .id();

    app.update();

    let momentum = app.world().get::<FaderMomentum>(fader_entity).unwrap();

    // Verify that velocity hasn't increased.
    assert!(momentum.velocity <= 100.0, "Velocity should not increase");
}
