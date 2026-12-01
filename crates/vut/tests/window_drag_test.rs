use bevy::{prelude::*, ui::ComputedNode};
use vut::{
    docking::{
        manager::DockArea,
        split_pane::{SplitDivider, SplitPane},
        window::{SubWindow, SubWindowHeader},
    },
    environment::VutEnvironment,
    testing::VutTestHarness,
    widget::Widget,
};

#[test]
fn test_sub_window_drag_and_dock() {
    let mut harness = VutTestHarness::new_full();

    // Setup drag boundary
    let drag_boundary = harness
        .app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(1000.0),
                height: Val::Px(1000.0),
                ..default()
            },
            ComputedNode::default(),
            GlobalTransform::from_xyz(500.0, 500.0, 0.0), // Center of 1000x1000
        ))
        .id();

    // We manually set the computed size for the boundary so the offset math works out
    let bound_comp = ComputedNode {
        size: Vec2::new(1000.0, 1000.0),
        ..default()
    };
    harness
        .app
        .world_mut()
        .entity_mut(drag_boundary)
        .insert(bound_comp);

    // Setup dock area 1
    let dock_1 = harness.spawn(DockArea::new().state_key("dock_1"));
    harness
        .app
        .world_mut()
        .entity_mut(dock_1)
        .insert(GlobalTransform::from_xyz(200.0, 200.0, 0.0));
    let dock1_comp = ComputedNode {
        size: Vec2::new(400.0, 400.0),
        ..default()
    };
    harness
        .app
        .world_mut()
        .entity_mut(dock_1)
        .insert(dock1_comp);

    // Setup dock area 2
    let dock_2 = harness.spawn(DockArea::new().state_key("dock_2"));
    harness
        .app
        .world_mut()
        .entity_mut(dock_2)
        .insert(GlobalTransform::from_xyz(800.0, 200.0, 0.0));
    let dock2_comp = ComputedNode {
        size: Vec2::new(400.0, 400.0),
        ..default()
    };
    harness
        .app
        .world_mut()
        .entity_mut(dock_2)
        .insert(dock2_comp);

    // Spawn window in dock_1
    let window_widget = SubWindow::new("Test Window", drag_boundary).state_key("win_1");
    let mut window_entity = Entity::PLACEHOLDER;

    let env = VutEnvironment::default();
    harness
        .app
        .world_mut()
        .commands()
        .entity(dock_1)
        .with_children(|p| {
            window_entity = window_widget.spawn(p, &env);
        });
    harness.app.world_mut().flush();
    harness.tick(1);

    // Find header
    let header_entity = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<SubWindowHeader>>()
        .single(harness.app.world())
        .unwrap();

    // Make window have global transform and computed node
    harness
        .app
        .world_mut()
        .entity_mut(window_entity)
        .insert(GlobalTransform::from_xyz(200.0, 200.0, 0.0));
    let win_comp = ComputedNode {
        size: Vec2::new(100.0, 100.0),
        ..default()
    };
    harness
        .app
        .world_mut()
        .entity_mut(window_entity)
        .insert(win_comp);

    // Simulate drag start on header
    harness.simulate_drag_start(header_entity);
    harness.tick(1);

    // Assert it popped out to the drag boundary
    let parent = harness
        .app
        .world()
        .get::<ChildOf>(window_entity)
        .unwrap()
        .parent();
    assert_eq!(parent, drag_boundary);

    let node = harness.app.world().get::<Node>(window_entity).unwrap();
    assert_eq!(node.position_type, PositionType::Absolute);

    // Simulate drag (move towards dock 2)
    harness.simulate_drag(header_entity, Vec2::new(600.0, 0.0));
    harness.tick(1);

    // Update global transform to reflect new position over dock 2
    harness
        .app
        .world_mut()
        .entity_mut(window_entity)
        .insert(GlobalTransform::from_xyz(800.0, 200.0, 0.0));
    harness.tick(1);

    // Simulate drag end
    harness.simulate_drag_end(header_entity);
    harness.tick(1);

    // Assert it docked into dock 2
    let new_parent = harness
        .app
        .world()
        .get::<ChildOf>(window_entity)
        .unwrap()
        .parent();
    assert_eq!(new_parent, dock_2);

    let new_node = harness.app.world().get::<Node>(window_entity).unwrap();
    assert_eq!(new_node.position_type, PositionType::Relative);
}

#[test]
fn test_split_pane_resizing() {
    let mut harness = VutTestHarness::new_full();

    let root = harness
        .app
        .world_mut()
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                width: Val::Px(1000.0),
                height: Val::Px(1000.0),
                ..default()
            },
            ComputedNode::default(),
            GlobalTransform::default(),
        ))
        .id();

    let root_comp = ComputedNode {
        size: Vec2::new(1000.0, 1000.0),
        ..default()
    };
    harness.app.world_mut().entity_mut(root).insert(root_comp);

    let camera = harness.app.world_mut().spawn(Camera::default()).id();

    // Build the split pane
    let env = VutEnvironment::default();
    let split_pane = SplitPane::new(camera).state_key("split").children((
        // child 1
        DockArea::new(),
        // divider
        SplitDivider::new(),
        // child 2
        DockArea::new(),
    ));

    let mut split_entity = Entity::PLACEHOLDER;
    harness
        .app
        .world_mut()
        .commands()
        .entity(root)
        .with_children(|p| {
            split_entity = split_pane.spawn(p, &env);
        });
    harness.app.world_mut().flush();

    let children = harness
        .app
        .world()
        .get::<Children>(split_entity)
        .unwrap()
        .iter()
        .collect::<Vec<_>>();
    assert_eq!(children.len(), 3);

    let child1 = children[0];
    let divider = children[1];
    let child2 = children[2];

    // Give them initial sizes
    harness.app.world_mut().entity_mut(child1).insert(Node {
        flex_grow: 1.0,
        ..default()
    });
    harness.app.world_mut().entity_mut(child2).insert(Node {
        flex_grow: 1.0,
        ..default()
    });

    harness.tick(1);

    // Simulate drag on the divider
    harness.simulate_drag(divider, Vec2::new(100.0, 0.0));
    harness.tick(1);

    // Due to the row-based drag calculation, child1 flex_grow should increase, child2 flex_grow should decrease
    let n1 = harness.app.world().get::<Node>(child1).unwrap();
    let n2 = harness.app.world().get::<Node>(child2).unwrap();

    assert!(n1.flex_grow.is_finite() && n1.flex_grow > 1.0);
    assert!(n2.flex_grow.is_finite() && n2.flex_grow < 1.0);
}
