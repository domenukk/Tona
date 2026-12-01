use bevy::{ecs::world::CommandQueue, prelude::*};
use vut::{
    Widget,
    builder::Panel,
    lifecycle::{OnMountHook, OnUnmountHook, VutLifecyclePlugin, WidgetLifecycleExt},
};

#[derive(Resource, Default)]
struct LifecycleCounter {
    mounts: u32,
    unmounts: u32,
}

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(VutLifecyclePlugin);
    app.init_resource::<LifecycleCounter>();
    app
}

#[test]
fn test_lifecycle_hooks() {
    let mut app = setup_test_app();
    let root_entity = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let widget = Panel::new()
        .on_mount(
            |_trigger: bevy::ecs::observer::On<'_, '_, bevy::ecs::lifecycle::Add<OnMountHook>>,
             mut counter: ResMut<LifecycleCounter>| {
                counter.mounts += 1;
            },
        )
        .on_unmount(
            |_trigger: bevy::ecs::observer::On<
                '_,
                '_,
                bevy::ecs::lifecycle::Remove<OnUnmountHook>,
            >,
             mut counter: ResMut<LifecycleCounter>| {
                counter.unmounts += 1;
            },
        );

    let env = vut::environment::VutEnvironment::default();

    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, app.world());
    let mut spawned_entity = None;
    commands.entity(root_entity).with_children(|p| {
        spawned_entity = Some(widget.spawn(p, &env));
    });
    queue.apply(app.world_mut());
    app.world_mut().flush();

    // Run systems to detect mount
    app.update();

    let counter = app.world().resource::<LifecycleCounter>();
    assert_eq!(counter.mounts, 1, "on_mount should have triggered");
    assert_eq!(
        counter.unmounts, 0,
        "on_unmount should not have triggered yet"
    );

    let spawned = spawned_entity.unwrap();

    // Now despawn the entity to test on_unmount
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, app.world());
    commands.entity(spawned).try_despawn();
    queue.apply(app.world_mut());

    // Run systems to detect unmount
    app.update();

    let counter = app.world().resource::<LifecycleCounter>();
    assert_eq!(counter.unmounts, 1, "on_unmount should have triggered");
}
