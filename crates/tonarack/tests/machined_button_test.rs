use bevy::prelude::*;
use vut::{
    Interaction,
    animations::{AnimationTracks, InteractionSpring, VutAnimationPlugin},
    widgets::machined_button::MachinedButtonState,
};

#[test]
fn test_machined_button_press_animation() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    // InteractionSpring now drives transform changes via VutAnimationPlugin.
    app.add_plugins(VutAnimationPlugin);

    let button_entity = app
        .world_mut()
        .spawn((
            MachinedButtonState { is_on: false },
            AnimationTracks::default(),
            Interaction::None,
            Transform::default(),
            InteractionSpring::default(),
        ))
        .id();

    app.update();

    // Change interaction to Pressed
    app.world_mut()
        .entity_mut(button_entity)
        .insert(Interaction::Pressed);

    // Provide some delta time for lerping
    let mut time: Time<()> = Time::default();
    time.advance_by(std::time::Duration::from_millis(16));
    app.insert_resource(time);

    app.update();

    let transform = app.world().get::<Transform>(button_entity).unwrap();
    assert!(transform.scale.x < 1.0, "Should scale down on press");
    assert!(
        transform.translation.y > 0.0,
        "Should translate down on press"
    );
}

#[test]
fn test_machined_button_release_animation() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    app.add_plugins(VutAnimationPlugin);

    let button_entity = app
        .world_mut()
        .spawn((
            MachinedButtonState { is_on: false },
            AnimationTracks::default(),
            Interaction::Pressed,
            Transform::from_scale(Vec3::splat(0.92)).with_translation(Vec3::new(0.0, 3.0, 0.0)),
            InteractionSpring::default(),
        ))
        .id();

    app.update();

    // Change interaction to None
    app.world_mut()
        .entity_mut(button_entity)
        .insert(Interaction::None);

    let mut time: Time<()> = Time::default();
    time.advance_by(std::time::Duration::from_millis(16));
    app.insert_resource(time);

    app.update();

    let transform = app.world().get::<Transform>(button_entity).unwrap();
    assert!(transform.scale.x > 0.92, "Should scale up on release");
    assert!(
        transform.translation.y < 3.0,
        "Should translate up on release"
    );
}
