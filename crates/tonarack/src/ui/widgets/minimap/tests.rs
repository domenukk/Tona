use super::*;

#[test]
fn test_sync_minimap_hud_scale_prevents_zoom_settle_flash() {
    let mut app = App::new();
    app.insert_resource(UiScale(0.65));
    app.add_systems(Update, sync_minimap_hud_scale);

    let minimap = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(DEFAULT_MINIMAP_WIDTH),
                height: Val::Px(DEFAULT_MINIMAP_HEIGHT),
                right: Val::Px(HUD_MINIMAP_RIGHT_PX),
                bottom: Val::Px(HUD_MINIMAP_BOTTOM_PX),
                ..default()
            },
            Minimap,
            MinimapHudManaged,
        ))
        .id();
    let dot = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(40.0 / 0.65),
                top: Val::Px(20.0 / 0.65),
                width: Val::Px(12.0 / 0.65),
                height: Val::Px(8.0 / 0.65),
                ..default()
            },
            MinimapDot {
                target_node: Entity::PLACEHOLDER,
            },
        ))
        .id();
    app.update();

    let rendered_w_initial = match app.world().get::<Node>(minimap).unwrap().width {
        Val::Px(v) => v * 0.65,
        _ => panic!("expected Px"),
    };
    assert!((rendered_w_initial - DEFAULT_MINIMAP_WIDTH).abs() < 1e-3);

    // Simulate zoom-in settle commit from 0.65 -> 2.10: BEFORE layout runs, both Minimap and dot
    // must rescale immediately so effective screen size stays exact 204x128 px with 0 giant frame.
    app.world_mut().resource_mut::<UiScale>().0 = 2.10;
    app.update();

    let n = app.world().get::<Node>(minimap).unwrap();
    let rendered_w = match n.width {
        Val::Px(v) => v * 2.10,
        _ => panic!("expected Px"),
    };
    let rendered_h = match n.height {
        Val::Px(v) => v * 2.10,
        _ => panic!("expected Px"),
    };
    assert!((rendered_w - DEFAULT_MINIMAP_WIDTH).abs() < 1e-3);
    assert!((rendered_h - DEFAULT_MINIMAP_HEIGHT).abs() < 1e-3);

    let dn = app.world().get::<Node>(dot).unwrap();
    let dot_screen_w = match dn.width {
        Val::Px(v) => v * 2.10,
        _ => panic!("expected Px"),
    };
    assert!((dot_screen_w - 12.0).abs() < 1e-3);
}

use crate::ui::interaction::InteractionState;

#[test]
fn test_minimap_click_to_pan_uses_ui_global_transform_and_clears_target_pan() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<UiScale>()
        .insert_resource(InteractionState {
            target_world_pan: Some(Vec2::new(500.0, 500.0)),
            user_has_navigated: false,
            ..InteractionState::default()
        })
        .add_systems(Update, handle_minimap_interaction);

    let mut window = Window {
        resolution: bevy::window::WindowResolution::new(1280, 720),
        ..default()
    };
    // Click inside the bottom-right minimap rect centered at (1162, 640), size 204x128.
    window.set_cursor_position(Some(Vec2::new(1210.0, 670.0)));
    let window_ent = app.world_mut().spawn(window).id();

    let world_ent = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            GraphEditorWorld,
            GlobalTransform::IDENTITY,
        ))
        .id();

    app.world_mut().spawn((
        Node {
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(200.0),
            height: Val::Px(120.0),
            ..default()
        },
        GlobalTransform::IDENTITY,
        ComputedNode {
            size: Vec2::new(200.0, 120.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        NodeViewport,
    ));
    app.world_mut().spawn((
        Node {
            left: Val::Px(1200.0),
            top: Val::Px(800.0),
            width: Val::Px(200.0),
            height: Val::Px(120.0),
            ..default()
        },
        GlobalTransform::IDENTITY,
        ComputedNode {
            size: Vec2::new(200.0, 120.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        NodeViewport,
    ));

    // Minimap GlobalTransform stays at (0, 0) (Bevy 0.20 UI behavior),
    // while UiGlobalTransform carries the real bottom-right screen center.
    app.world_mut().spawn((
        Node {
            width: Val::Px(DEFAULT_MINIMAP_WIDTH),
            height: Val::Px(DEFAULT_MINIMAP_HEIGHT),
            ..default()
        },
        Minimap,
        Interaction::Pressed,
        GlobalTransform::IDENTITY,
        UiGlobalTransform::from_translation(Vec2::new(1162.0, 640.0)),
        ComputedNode {
            size: Vec2::new(DEFAULT_MINIMAP_WIDTH, DEFAULT_MINIMAP_HEIGHT),
            inverse_scale_factor: 1.0,
            ..default()
        },
    ));

    app.update();

    let world_node = app
        .world()
        .get::<Node>(world_ent)
        .expect("GraphEditorWorld Node");
    let panned_left = val_px(world_node.left, 0.0);
    let panned_top = val_px(world_node.top, 0.0);
    assert!(
        panned_left.abs() > 1.0 || panned_top.abs() > 1.0,
        "Clicking inside minimap UiGlobalTransform rect must pan world, got ({panned_left}, {panned_top})"
    );

    let state = app.world().resource::<InteractionState>();
    assert!(
        state.target_world_pan.is_none(),
        "Minimap click-to-pan must clear target_world_pan"
    );
    assert!(
        state.user_has_navigated,
        "Minimap click-to-pan must mark user_has_navigated = true"
    );

    // Move cursor to (50, 50) (near GlobalTransform::IDENTITY origin, far outside minimap)
    // and confirm world pan does NOT change.
    app.world_mut()
        .get_mut::<Window>(window_ent)
        .expect("Window")
        .set_cursor_position(Some(Vec2::new(50.0, 50.0)));
    app.update();

    let world_node_after = app
        .world()
        .get::<Node>(world_ent)
        .expect("GraphEditorWorld Node");
    assert_eq!(world_node_after.left, Val::Px(panned_left));
    assert_eq!(world_node_after.top, Val::Px(panned_top));
}

#[test]
fn test_minimap_hidpi_content_bounds_and_click_coordinates() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(UiScale(1.0));

    // 2x HiDPI: physical 480x320 with inverse_scale_factor 0.5 -> logical 240x160.
    app.world_mut().spawn((
        Node {
            left: Val::Px(100.0),
            top: Val::Px(50.0),
            width: Val::Px(240.0),
            height: Val::Px(160.0),
            ..default()
        },
        GlobalTransform::IDENTITY,
        ComputedNode {
            size: Vec2::new(480.0, 320.0),
            inverse_scale_factor: 0.5,
            ..default()
        },
        NodeViewport,
    ));

    let mut sys_state =
        bevy::ecs::system::SystemState::<(NodeViewportQuery, Res<UiScale>)>::new(app.world_mut());
    let (node_q, ui_scale) = sys_state.get(app.world()).expect("SystemState valid");
    let (bounds, rects) = calculate_content_bounds(&node_q, &ui_scale);
    assert_eq!(rects.len(), 1);
    assert!(
        (bounds.size() - Vec2::new(240.0, 160.0)).length() < 1e-3,
        "2x HiDPI content bounds must convert physical 480x320 via inverse_scale_factor to 240x160, got {:?}",
        bounds.size()
    );

    // 2x HiDPI click at logical center (1162, 640) maps to exact local center (102, 64).
    let ugt = UiGlobalTransform::from_translation(Vec2::new(2324.0, 1280.0));
    let computed = ComputedNode {
        size: Vec2::new(408.0, 256.0),
        inverse_scale_factor: 0.5,
        ..default()
    };
    let node = Node {
        width: Val::Px(DEFAULT_MINIMAP_WIDTH),
        height: Val::Px(DEFAULT_MINIMAP_HEIGHT),
        ..default()
    };
    let (rel, size) =
        compute_minimap_local_click(Vec2::new(1162.0, 640.0), 2.0, 1.0, &node, &ugt, &computed)
            .expect("Center click at 2x HiDPI must be inside minimap");
    assert!((size - Vec2::new(204.0, 128.0)).length() < 1e-3);
    assert!((rel - Vec2::new(102.0, 64.0)).length() < 1e-3);
}
