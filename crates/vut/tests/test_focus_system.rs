use bevy::prelude::*;
use vut::{
    focus::{FocusManager, OnFocus, TabIndex},
    signals::Signal,
    testing::VutTestHarness,
};

fn setup_test_harness() -> VutTestHarness {
    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(vut::focus::VutFocusPlugin);
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
}

#[test]
fn test_tab_index_component() {
    let mut harness = setup_test_harness();

    // Create 3 focusable widgets with TabIndex
    let e1 = harness
        .app
        .world_mut()
        .spawn((Node::default(), TabIndex(0)))
        .id();
    let e2 = harness
        .app
        .world_mut()
        .spawn((Node::default(), TabIndex(1)))
        .id();
    let e3 = harness
        .app
        .world_mut()
        .spawn((Node::default(), TabIndex(2)))
        .id();

    harness.tick(1); // Ensure Startup system runs (setup_focus_ring)

    // Verify TabIndex components
    assert_eq!(harness.get::<TabIndex>(e1).0, 0);
    assert_eq!(harness.get::<TabIndex>(e2).0, 1);
    assert_eq!(harness.get::<TabIndex>(e3).0, 2);
}

#[test]
fn test_tab_focus_cycles() {
    let mut harness = setup_test_harness();

    let e1 = harness
        .app
        .world_mut()
        .spawn((Node::default(), TabIndex(0), Name::new("Widget1")))
        .id();
    let e2 = harness
        .app
        .world_mut()
        .spawn((Node::default(), TabIndex(1), Name::new("Widget2")))
        .id();
    let e3 = harness
        .app
        .world_mut()
        .spawn((Node::default(), TabIndex(2), Name::new("Widget3")))
        .id();

    // Run an initial update so Startup systems execute
    harness.tick(1);

    // Simulate pressing Tab
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);

    harness.tick(1);

    // After first Tab press, focus should be on e1 (first widget)
    let fm = harness.app.world().resource::<FocusManager>();
    assert_eq!(fm.focused_entity, Some(e1), "Focus should be on e1");

    // Clear Tab key
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Tab);
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear();

    // Press Tab again
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);
    harness.tick(1);

    let fm = harness.app.world().resource::<FocusManager>();
    assert_eq!(fm.focused_entity, Some(e2), "Focus should be on e2");

    // Clear Tab key
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Tab);
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear();

    // Press Tab again
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);
    harness.tick(1);

    let fm = harness.app.world().resource::<FocusManager>();
    assert_eq!(fm.focused_entity, Some(e3), "Focus should be on e3");

    // Clear Tab key
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Tab);
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear();

    // Press Tab again to wrap around
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);
    harness.tick(1);

    let fm = harness.app.world().resource::<FocusManager>();
    assert_eq!(fm.focused_entity, Some(e1), "Focus should wrap to e1");
}

#[test]
fn test_focus_manager_initialized() {
    let mut harness = setup_test_harness();
    harness.tick(1); // Run Startup systems

    let fm = harness.app.world().resource::<FocusManager>();
    assert!(
        fm.focused_entity.is_none(),
        "No entity should be focused initially"
    );
    assert!(
        fm.focus_ring_entity.is_some(),
        "Focus ring should be created during Startup"
    );
}

#[test]
fn test_focus_events_fire() {
    let mut harness = setup_test_harness();

    // Track OnFocus events with a counter
    let focus_counter = harness.app.world_mut().spawn(Signal::new(0_usize)).id();

    let e1 = harness
        .app
        .world_mut()
        .spawn((Node::default(), TabIndex(0)))
        .id();

    let counter_clone = focus_counter;
    harness.app.world_mut().entity_mut(e1).observe(
        move |_trigger: On<OnFocus>, mut query: Query<&mut Signal<usize>>| {
            if let Ok(mut c) = query.get_mut(counter_clone) {
                c.value += 1;
            }
        },
    );

    harness.tick(1); // Startup

    // Press Tab to focus e1
    harness
        .app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);
    harness.tick(1);

    let count = harness.get::<Signal<usize>>(focus_counter).value;
    assert_eq!(count, 1, "OnFocus should have fired once");
}
