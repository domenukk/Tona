use bevy::input::mouse::{MouseScrollUnit, MouseWheel};

use super::*;

#[test]
fn test_scroll_momentum_hidpi_logical_bounds_and_idle_no_mutation() {
    let mut app = App::new();
    app.add_systems(Update, (scroll_momentum, sync_scroll_content).chain());

    // 2x HiDPI: physical viewport 400px -> logical 200px; physical content 1000px -> logical 500px;
    // logical max_scroll_y = 300.0 (not 600.0).
    let inner = app
        .world_mut()
        .spawn((
            ScrollContent,
            Node::default(),
            ComputedNode {
                size: Vec2::new(400.0, 1000.0),
                inverse_scale_factor: 0.5,
                ..default()
            },
        ))
        .id();
    let outer = app
        .world_mut()
        .spawn((
            ScrollState {
                offset_y: 450.0, // Overscrolled beyond logical max_scroll_y (300.0)
                ..default()
            },
            ComputedNode {
                size: Vec2::new(400.0, 400.0),
                inverse_scale_factor: 0.5,
                ..default()
            },
        ))
        .add_child(inner)
        .id();

    app.update();
    let state_after = app.world().get::<ScrollState>(outer).unwrap();
    // Should clamp to logical max_scroll_y + MAX_OVERSCROLL_PX = 380.0 and pull back negatively.
    assert!(
        state_after.offset_y <= 300.0 + MAX_OVERSCROLL_PX + 1e-3,
        "2x HiDPI overscroll must clamp against logical max_scroll=300, got {}",
        state_after.offset_y
    );
    assert!(
        state_after.velocity_y < 0.0,
        "Overscroll beyond logical max_scroll must receive pull-back force"
    );

    // Now place at rest inside bounds and run two updates: idle frame must not dirty ScrollState or Node.
    {
        let mut state = app.world_mut().get_mut::<ScrollState>(outer).unwrap();
        state.offset_y = 100.0;
        state.velocity_y = 0.0;
        state.offset_x = 0.0;
        state.velocity_x = 0.0;
    }
    app.update(); // Syncs Node::top = -100.0

    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update); // Idle frame
    let state_ref = app.world().entity(outer).get_ref::<ScrollState>().unwrap();
    assert!(
        !state_ref.is_changed(),
        "Idle scroll_momentum frame must not mutate ScrollState"
    );
    let node_ref = app.world().entity(inner).get_ref::<Node>().unwrap();
    assert!(
        !node_ref.is_changed(),
        "Idle sync_scroll_content frame must not mutate ScrollContent Node"
    );
}

#[test]
fn test_handle_scroll_wheel_branches_pixel_vs_line() {
    let mut app = App::new();
    app.add_message::<MouseWheel>();
    app.add_systems(Update, handle_scroll_wheel);

    let outer = app
        .world_mut()
        .spawn((ScrollState::default(), Hovered))
        .id();

    app.world_mut().write_message(MouseWheel {
        unit: MouseScrollUnit::Pixel,
        x: 0.0,
        y: -15.0,
        phase: bevy::input::touch::TouchPhase::Moved,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert!((app.world().get::<ScrollState>(outer).unwrap().offset_y - 15.0).abs() < 1e-4);

    app.world_mut().write_message(MouseWheel {
        unit: MouseScrollUnit::Line,
        x: 0.0,
        y: -2.0,
        phase: bevy::input::touch::TouchPhase::Moved,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert!(
        (app.world().get::<ScrollState>(outer).unwrap().offset_y
            - (15.0 + 2.0 * WHEEL_LINE_SCROLL_PX))
            .abs()
            < 1e-4
    );
}

#[test]
fn test_virtual_list_guards_zero_item_height_and_merges_existing_node() {
    let mut app = App::new();
    app.add_systems(Update, update_virtual_list);

    // Zero item_height must safely skip without NaN/panic or spawning items.
    let zero_outer = app
        .world_mut()
        .spawn((
            ScrollState::default(),
            ComputedNode {
                size: Vec2::new(300.0, 200.0),
                inverse_scale_factor: 1.0,
                ..default()
            },
        ))
        .id();
    let zero_content = app.world_mut().spawn(ScrollContent).id();
    let zero_list = app
        .world_mut()
        .spawn((
            VirtualListState {
                count: 50,
                item_height: 0.0,
                visible_range: 0..0,
                env: VutEnvironment::default(),
                spawned_items: VecDeque::new(),
            },
            VirtualListBuilder {
                builder: Box::new(|_, commands, _, _| commands.spawn(Node::default()).id()),
            },
        ))
        .id();
    app.world_mut()
        .entity_mut(zero_outer)
        .add_child(zero_content);
    app.world_mut()
        .entity_mut(zero_content)
        .add_child(zero_list);

    // Positive item_height with user-configured Node padding/flex_direction must preserve user fields.
    let valid_outer = app
        .world_mut()
        .spawn((
            ScrollState::default(),
            ComputedNode {
                size: Vec2::new(600.0, 200.0), // 2x HiDPI -> logical height 100px -> 4 items of 25px
                inverse_scale_factor: 0.5,
                ..default()
            },
        ))
        .id();
    let valid_content = app.world_mut().spawn(ScrollContent).id();
    let valid_list = app
        .world_mut()
        .spawn((
            VirtualListState {
                count: 100,
                item_height: 25.0,
                visible_range: 0..0,
                env: VutEnvironment::default(),
                spawned_items: VecDeque::new(),
            },
            VirtualListBuilder {
                builder: Box::new(|_, commands, _, _| {
                    commands
                        .spawn(Node {
                            padding: UiRect::all(Val::Px(12.0)),
                            flex_direction: FlexDirection::Row,
                            ..default()
                        })
                        .id()
                }),
            },
        ))
        .id();
    app.world_mut()
        .entity_mut(valid_outer)
        .add_child(valid_content);
    app.world_mut()
        .entity_mut(valid_content)
        .add_child(valid_list);

    app.update();

    assert!(
        app.world()
            .get::<VirtualListState>(zero_list)
            .unwrap()
            .spawned_items
            .is_empty()
    );

    let list_state = app.world().get::<VirtualListState>(valid_list).unwrap();
    assert_eq!(list_state.visible_range, 0..4);
    let item_2 = list_state.item_entity(2).unwrap();
    let item_node = app.world().get::<Node>(item_2).unwrap();
    assert_eq!(item_node.position_type, PositionType::Absolute);
    assert_eq!(item_node.top, Val::Px(50.0));
    assert_eq!(
        item_node.padding,
        UiRect::all(Val::Px(12.0)),
        "VirtualList must merge top into existing Node rather than wiping user padding"
    );
    assert_eq!(item_node.flex_direction, FlexDirection::Row);
}

#[test]
fn test_virtual_list_vecdeque_sliding_window_transitions() {
    let mut app = App::new();
    app.add_systems(Update, update_virtual_list);
    let outer = app
        .world_mut()
        .spawn((
            ScrollState::default(),
            ComputedNode {
                size: Vec2::new(600.0, 200.0),
                inverse_scale_factor: 0.5,
                ..default()
            },
        ))
        .id();
    let content = app.world_mut().spawn(ScrollContent).id();
    let list = app
        .world_mut()
        .spawn((
            VirtualListState {
                count: 100,
                item_height: 25.0,
                visible_range: 0..0,
                env: VutEnvironment::default(),
                spawned_items: VecDeque::new(),
            },
            VirtualListBuilder {
                builder: Box::new(|_, commands, _, _| commands.spawn(Node::default()).id()),
            },
        ))
        .id();
    app.world_mut().entity_mut(outer).add_child(content);
    app.world_mut().entity_mut(content).add_child(list);

    app.update();
    let item_2 = app
        .world()
        .get::<VirtualListState>(list)
        .unwrap()
        .item_entity(2)
        .unwrap();

    // Scroll down (overlapping window)
    app.world_mut()
        .get_mut::<ScrollState>(outer)
        .unwrap()
        .offset_y = 50.0;
    app.update();
    let after_down = app.world().get::<VirtualListState>(list).unwrap();
    assert_eq!(after_down.visible_range, 2..6);
    assert_eq!(after_down.spawned_items.len(), 4);
    assert_eq!(after_down.item_entity(2), Some(item_2));
    assert!(after_down.item_entity(1).is_none());

    // Scroll up (overlapping window)
    app.world_mut()
        .get_mut::<ScrollState>(outer)
        .unwrap()
        .offset_y = 25.0;
    app.update();
    let after_up = app.world().get::<VirtualListState>(list).unwrap();
    assert_eq!(after_up.visible_range, 1..5);
    assert_eq!(after_up.item_entity(2), Some(item_2));
    assert!(after_up.item_entity(5).is_none());

    // Non-overlapping jump
    app.world_mut()
        .get_mut::<ScrollState>(outer)
        .unwrap()
        .offset_y = 1000.0;
    app.update();
    let after_jump = app.world().get::<VirtualListState>(list).unwrap();
    assert_eq!(after_jump.visible_range, 40..44);
    assert_eq!(after_jump.spawned_items.len(), 4);
    assert!(after_jump.item_entity(40).is_some());
    assert!(after_jump.item_entity(2).is_none());

    // Empty range (past end of count)
    app.world_mut()
        .get_mut::<ScrollState>(outer)
        .unwrap()
        .offset_y = 5000.0;
    app.update();
    let after_empty = app.world().get::<VirtualListState>(list).unwrap();
    assert!(after_empty.visible_range.is_empty());
    assert!(after_empty.spawned_items.is_empty());
}
