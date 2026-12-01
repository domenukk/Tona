use bevy::prelude::*;
use vut::{
    Widget,
    animations::{AnimationTracks, CollapseOnMount, DespawnOnAnimationComplete},
    testing::VutTestHarness,
};

/// Helper: run updates with real time advancing between them.
/// Bevy's `MinimalPlugins` measures wall-clock delta, so we sleep
/// between frames to ensure animations tick forward.
fn tick_with_real_time(harness: &mut VutTestHarness, frames: usize) {
    let sleep_per_frame = std::time::Duration::from_millis(20);
    for _ in 0..frames {
        std::thread::sleep(sleep_per_frame);
        harness.app.update();
    }
}

#[test]
fn test_collapse_and_despawn() {
    let mut harness = VutTestHarness::new_full();

    // Spawn an entity with Node and CollapseOnMount
    let entity = harness
        .app
        .world_mut()
        .spawn((
            Node {
                height: Val::Px(100.0),
                ..default()
            },
            CollapseOnMount { duration: 0.1 },
        ))
        .id();

    // Run systems to trigger init
    harness.app.update();

    // Verify CollapseOnMount is removed and AnimationTracks + DespawnOnAnimationComplete are added
    assert!(harness.app.world().get::<CollapseOnMount>(entity).is_none());
    assert!(harness.app.world().get::<AnimationTracks>(entity).is_some());
    assert!(
        harness
            .app
            .world()
            .get::<DespawnOnAnimationComplete>(entity)
            .is_some()
    );

    // Run enough updates for animation to complete.
    // The animation duration is 0.1s; 10 frames × 20ms sleep = 200ms of real time.
    tick_with_real_time(&mut harness, 10);

    // Verify entity is despawned
    assert!(
        harness.app.world().get_entity(entity).is_err(),
        "Entity should be despawned after animation completes"
    );
}

#[test]
fn test_phantom_spacer_widget() {
    let mut harness = VutTestHarness::new_full();

    let spacer = vut::widgets::phantom_spacer::PhantomSpacer::new(
        vut::animations::AnimationProperty::Width,
        100.0,
        0.1,
        false, // shrinking
    );

    let root = harness
        .app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();
    let env = vut::environment::VutEnvironment::default();
    let mut entity = Entity::PLACEHOLDER;

    harness
        .app
        .world_mut()
        .commands()
        .entity(root)
        .with_children(|p| {
            entity = spacer.spawn(p, &env);
        });

    harness.app.update();

    // Verify AnimationTracks is added
    assert!(harness.app.world().get::<AnimationTracks>(entity).is_some());

    // Verify DespawnAfterAnimation is added because growing=false
    assert!(
        harness
            .app
            .world()
            .get::<vut::drag_drop::DespawnAfterAnimation>(entity)
            .is_some()
    );

    // Run enough updates for animation to complete.
    // The animation duration is 0.1s; 10 frames × 20ms sleep = 200ms of real time.
    tick_with_real_time(&mut harness, 10);

    // Verify entity is despawned
    assert!(
        harness.app.world().get_entity(entity).is_err(),
        "Entity should be despawned after animation completes"
    );
}
