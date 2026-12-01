use bevy::prelude::*;
use vut::{
    Button,
    animations::{
        AnimationProperty, AnimationTrack, AnimationTracks, DespawnOnAnimationComplete, EaseCurve,
        PopOnMount, VutAnimationPlugin,
    },
    testing::VutTestHarness,
};

#[test]
fn test_node_spawn_animation() {
    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(VutAnimationPlugin);

    let entity = harness
        .app
        .world_mut()
        .spawn((
            Node::default(),
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 1.0)),
            PopOnMount { duration: 0.3 },
        ))
        .id();

    harness.app.update();

    // Verify that PopOnMount was removed and AnimationTracks added
    assert!(harness.app.world().get::<PopOnMount>(entity).is_none());
    assert!(harness.app.world().get::<AnimationTracks>(entity).is_some());

    // Verify it has scale and opacity tracks
    let tracks = harness.app.world().get::<AnimationTracks>(entity).unwrap();
    let has_scale = tracks
        .0
        .iter()
        .any(|t| t.property == AnimationProperty::ScaleUniform);
    let has_alpha = tracks
        .0
        .iter()
        .any(|t| t.property == AnimationProperty::BackgroundAlpha);

    assert!(has_scale, "Should have scale animation");
    assert!(has_alpha, "Should have alpha animation");
}

#[test]
fn test_node_delete_animation_trigger() {
    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(VutAnimationPlugin);

    let node_entity = harness
        .app
        .world_mut()
        .spawn((Node::default(), Transform::default()))
        .id();

    // Spawn a dummy button that simulates the delete button
    let button_entity = harness.app.world_mut().spawn(Button).id();

    // Add the observer to the dummy button
    harness.app.world_mut().entity_mut(button_entity).observe(
        move |_trigger: On<PointerClick>, mut commands: Commands| {
            let mut tracks = AnimationTracks::default();
            tracks.add(AnimationTrack::new(
                AnimationProperty::ScaleUniform,
                1.0,
                0.0,
                0.3,
                EaseCurve::BackIn,
            ));
            tracks.add(AnimationTrack::new(
                AnimationProperty::Opacity,
                1.0,
                0.0,
                0.3,
                EaseCurve::CubicIn,
            ));

            commands
                .entity(node_entity)
                .insert((tracks, DespawnOnAnimationComplete));
        },
    );

    // Use harness to simulate click
    harness.simulate_click(button_entity);

    // Update to process commands
    harness.app.update();

    // Verify that AnimationTracks was added to the node entity
    let tracks = harness
        .app
        .world()
        .get::<AnimationTracks>(node_entity)
        .unwrap();
    assert_ne!(tracks.0.len(), 0);

    // Verify it has scale and opacity tracks
    let has_scale = tracks
        .0
        .iter()
        .any(|t| t.property == AnimationProperty::ScaleUniform);
    let has_opacity = tracks
        .0
        .iter()
        .any(|t| t.property == AnimationProperty::Opacity);

    assert!(has_scale, "Should have scale animation");
    assert!(has_opacity, "Should have opacity animation");
}
