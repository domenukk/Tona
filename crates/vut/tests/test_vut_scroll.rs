use bevy::prelude::*;
use vut::{
    builder::Label,
    scroll::{ItemBuilder, ScrollState, ScrollView, VirtualListState},
    testing::VutTestHarness,
};

#[test]
fn test_virtualization_lazy_spawning() {
    let mut harness = VutTestHarness::new_full();

    let scroll = ScrollView::new().children(ItemBuilder {
        count: 1000,
        item_height: 20.0,
        builder: |index: usize,
                  commands: &mut Commands,
                  _parent: Entity,
                  _env: &vut::environment::VutEnvironment| {
            commands
                .spawn((Node::default(), Name::new(format!("Item {index}"))))
                .id()
        },
    });

    harness.spawn(scroll);

    // Run systems to let virtualization run
    harness.tick(1);

    // Let's find the VirtualListState
    let mut list_state_query = harness.app.world_mut().query::<&VirtualListState>();
    let list_state = list_state_query
        .iter(harness.app.world())
        .next()
        .expect("VirtualListState should exist");

    // Verify that not all items are spawned
    assert!(
        list_state.spawned_items.len() < 100,
        "Should not spawn all items! Got {}",
        list_state.spawned_items.len()
    );
}

#[test]
fn test_scroll_inertia() {
    let mut harness = VutTestHarness::new_full();

    let scroll = ScrollView::new().children(Label::new("Content"));
    let entity = harness.spawn(scroll);

    // Set initial velocity
    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<ScrollState>(entity)
            .unwrap();
        state.velocity_y = 100.0;
    }

    // Simulate frames and check if velocity decreases or offset changes.

    let initial_offset = harness
        .app
        .world()
        .get::<ScrollState>(entity)
        .unwrap()
        .offset_y;

    harness
        .app
        .world_mut()
        .run_schedule(bevy::prelude::FixedUpdate);
    harness.tick(4);

    let state = harness.app.world().get::<ScrollState>(entity).unwrap();

    // Velocity should decrease due to friction (0.9 per frame)
    assert!(
        state.velocity_y < 100.0,
        "Velocity should decrease. Got {}",
        state.velocity_y
    );
    // Offset should have changed
    assert!(
        state.offset_y != initial_offset,
        "Offset should change due to velocity"
    );
}
