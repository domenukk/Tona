use core::time::Duration;

use super::*;

#[test]
fn test_focus_ring_uses_ui_global_transform_hidpi_and_converges_without_churn() {
    let mut app = App::new();
    app.init_resource::<Time>();
    app.add_systems(Startup, setup_focus_ring);
    app.add_systems(Update, sync_focus_ring);
    app.update();

    let computed_a = ComputedNode {
        size: Vec2::new(240.0, 80.0),
        inverse_scale_factor: 0.5,
        ..Default::default()
    };
    // Works with zero 3D GlobalTransform attached (VutGamePlugin mode).
    let target_a = app
        .world_mut()
        .spawn((computed_a, UiGlobalTransform::from_xy(220.0, 100.0)))
        .id();

    let computed_b = ComputedNode {
        size: Vec2::new(160.0, 60.0),
        inverse_scale_factor: 0.5,
        ..Default::default()
    };
    let target_b = app
        .world_mut()
        .spawn((
            computed_b,
            GlobalTransform::IDENTITY,
            UiGlobalTransform::from_xy(480.0, 260.0),
        ))
        .id();

    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(target_a);
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.world_mut().run_schedule(Update);

    let ring = app
        .world()
        .resource::<FocusManager>()
        .focus_ring_entity
        .unwrap();
    let ring_node = app.world().get::<Node>(ring).unwrap();
    let ring_tf = app.world().get::<UiTransform>(ring).unwrap();
    assert_eq!(ring_node.left, Val::Px(0.0));
    assert_eq!(ring_node.top, Val::Px(0.0));
    assert_eq!(ring_node.width, Val::Px(120.0));
    assert_eq!(ring_node.height, Val::Px(40.0));
    assert_eq!(ring_tf.translation, Val2::px(50.0, 30.0));

    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update);
    assert!(
        !app.world()
            .entity(ring)
            .get_ref::<Node>()
            .unwrap()
            .is_changed()
    );
    assert!(
        !app.world()
            .entity(ring)
            .get_ref::<UiTransform>()
            .unwrap()
            .is_changed()
    );
    assert!(
        !app.world()
            .entity(ring)
            .get_ref::<Visibility>()
            .unwrap()
            .is_changed()
    );

    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(target_b);
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.world_mut().run_schedule(Update);
    // Size snaps once on target change; subsequent glide frames produce ZERO Taffy Node mutations!
    app.world_mut().clear_trackers();
    for _ in 0..8 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(120));
        app.world_mut().run_schedule(Update);
        assert!(
            !app.world()
                .entity(ring)
                .get_ref::<Node>()
                .unwrap()
                .is_changed(),
            "FocusRingVisual glide must animate purely via GPU UiTransform"
        );
    }
    let settled = app.world().get::<Node>(ring).unwrap();
    let settled_tf = app.world().get::<UiTransform>(ring).unwrap();
    assert_eq!(settled.left, Val::Px(0.0));
    assert_eq!(settled.top, Val::Px(0.0));
    assert_eq!(settled.width, Val::Px(80.0));
    assert_eq!(settled.height, Val::Px(30.0));
    assert_eq!(settled_tf.translation, Val2::px(200.0, 115.0));
}

#[test]
fn focus_ring_ignores_picking_and_tab_handles_despawned_prev_focus() {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.add_systems(Startup, setup_focus_ring);
    app.add_systems(Update, handle_tab_focus);

    let stale = app.world_mut().spawn(TabIndex(0)).id();
    let live = app.world_mut().spawn(TabIndex(1)).id();

    app.update();

    let ring = app
        .world()
        .resource::<FocusManager>()
        .focus_ring_entity
        .expect("focus ring must be spawned");
    assert_eq!(app.world().get::<Pickable>(ring), Some(&Pickable::IGNORE));

    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(stale);
    app.world_mut().entity_mut(stale).despawn();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);

    app.update();

    assert_eq!(
        app.world().resource::<FocusManager>().focused_entity,
        Some(live)
    );
}

#[test]
fn active_focus_scope_isolates_modals_skips_hidden_nodes_and_renders_borderless_glow() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(ThemeTokens::coastal_golden_hour())
        .insert_resource(ActiveFocusScope(Some(2)))
        .add_plugins(VutFocusPlugin);

    // Scope 1 (background HUD) must never capture focus while Scope 2 modal is active.
    let hud_btn = app.world_mut().spawn((TabIndex(0), FocusScope(1))).id();
    // Hidden Scope 2 button must be skipped.
    let hidden_modal_btn = app
        .world_mut()
        .spawn((
            TabIndex(1),
            FocusScope(2),
            Node {
                display: Display::None,
                ..default()
            },
        ))
        .id();
    let computed = ComputedNode {
        size: Vec2::new(180.0, 44.0),
        inverse_scale_factor: 1.0,
        ..Default::default()
    };
    let visible_modal_btn = app
        .world_mut()
        .spawn((
            TabIndex(2),
            FocusScope(2),
            Node::default(),
            computed,
            UiGlobalTransform::from_xy(300.0, 200.0),
        ))
        .id();

    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);
    app.update();

    let focused = app.world().resource::<FocusManager>().focused_entity;
    assert_eq!(focused, Some(visible_modal_btn));
    assert_ne!(focused, Some(hud_btn));
    assert_ne!(focused, Some(hidden_modal_btn));

    // Under borderless coastal theme, FocusRingVisual must enforce strictly 0px borders.
    let ring = app
        .world()
        .resource::<FocusManager>()
        .focus_ring_entity
        .unwrap();
    let ring_node = app.world().get::<Node>(ring).unwrap();
    assert_eq!(ring_node.border, UiRect::ZERO);
    let ring_bg = app.world().get::<BackgroundColor>(ring).unwrap();
    assert!(ring_bg.0.to_srgba().alpha > 0.1);
}

#[test]
fn spatial_navigation_resolves_2d_grid_and_aligned_vertical_rails() {
    let mut world = World::new();
    let tl = world.spawn_empty().id();
    let tr = world.spawn_empty().id();
    let bl = world.spawn_empty().id();
    let br = world.spawn_empty().id();

    let candidates = [
        FocusCandidate {
            entity: tl,
            center: Vec2::new(100.0, 100.0),
            size: Vec2::new(120.0, 36.0),
            contour: None,
        },
        FocusCandidate {
            entity: tr,
            center: Vec2::new(300.0, 100.0),
            size: Vec2::new(120.0, 36.0),
            contour: None,
        },
        FocusCandidate {
            entity: bl,
            center: Vec2::new(100.0, 200.0),
            size: Vec2::new(120.0, 36.0),
            contour: None,
        },
        FocusCandidate {
            entity: br,
            center: Vec2::new(300.0, 200.0),
            size: Vec2::new(120.0, 36.0),
            contour: None,
        },
    ];

    assert_eq!(
        find_best_spatial_target(candidates[0], FocusDirection::Right, &candidates),
        Some(tr)
    );
    assert_eq!(
        find_best_spatial_target(candidates[0], FocusDirection::Down, &candidates),
        Some(bl)
    );

    let circle_cand = candidates[0].with_contour(vut_core::ShapeContour::Circle);
    assert!(circle_cand.contains_point(Vec2::new(100.0, 100.0)));
    assert!(!circle_cand.contains_point(Vec2::new(155.0, 115.0)));
    assert_eq!(
        find_best_spatial_target(candidates[3], FocusDirection::Left, &candidates),
        Some(bl)
    );
    assert_eq!(
        find_best_spatial_target(candidates[3], FocusDirection::Up, &candidates),
        Some(tr)
    );
    assert_eq!(
        find_best_spatial_target(candidates[0], FocusDirection::Up, &candidates),
        None
    );
}

#[test]
fn stale_tab_message_before_tab_index_spawn_does_not_focus_new_widget() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_plugins(VutFocusPlugin);

    // Frame 1: zero TabIndex entities exist; dispatch a Tab KeyboardInput message.
    app.world_mut()
        .resource_mut::<Messages<bevy::input::keyboard::KeyboardInput>>()
        .write(bevy::input::keyboard::KeyboardInput {
            key_code: KeyCode::Tab,
            logical_key: bevy::input::keyboard::Key::Tab,
            state: bevy::input::ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    app.update();
    assert_eq!(app.world().resource::<FocusManager>().focused_entity, None);

    // Frame 2: spawn a TabIndex widget WITHOUT pressing Tab again; the stale message from
    // Frame 1 must already have been drained so focus stays None.
    let _late_btn = app.world_mut().spawn((TabIndex(0), Node::default())).id();
    app.update();
    assert_eq!(
        app.world().resource::<FocusManager>().focused_entity,
        None,
        "Stale Tab KeyboardInput from before TabIndex spawn must not spuriously focus new widgets"
    );
}

#[cfg(feature = "gamepad")]
fn spawn_gamepad_test_node(world: &mut World, tab: usize, size: Vec2, pos: Vec2) -> Entity {
    world
        .spawn((
            TabIndex(tab),
            FocusScope(7),
            Node::default(),
            InheritedVisibility::VISIBLE,
            ComputedNode {
                size,
                inverse_scale_factor: 1.0,
                ..ComputedNode::default()
            },
            UiGlobalTransform::from_xy(pos.x, pos.y),
        ))
        .id()
}

#[cfg(feature = "gamepad")]
#[test]
fn gamepad_navigation_captures_slider_axis_cycles_bumpers_and_respects_scope() {
    use core::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use bevy::input::gamepad::{Gamepad, GamepadButton};

    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(ActiveFocusScope(Some(7)))
        .add_plugins(VutFocusPlugin);

    let activated = Arc::new(AtomicBool::new(false));
    let activated_observer = Arc::clone(&activated);

    let slider_ent = spawn_gamepad_test_node(
        app.world_mut(),
        0,
        Vec2::new(200.0, 32.0),
        Vec2::new(200.0, 100.0),
    );
    app.world_mut()
        .entity_mut(slider_ent)
        .insert(FocusAxisCapture::Horizontal);

    let confirm_btn = spawn_gamepad_test_node(
        app.world_mut(),
        1,
        Vec2::new(200.0, 40.0),
        Vec2::new(200.0, 180.0),
    );
    app.world_mut()
        .entity_mut(confirm_btn)
        .observe(move |_: On<'_, '_, FocusActivate>| {
            activated_observer.store(true, Ordering::SeqCst);
        });

    // Unscoped/wrong-scope widget must never receive gamepad focus.
    let other_scope = app.world_mut().spawn((TabIndex(2), FocusScope(99))).id();

    let pad = app.world_mut().spawn(Gamepad::default()).id();
    app.update();
    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(slider_ent);

    // DPadRight on a horizontal-capturing slider emits FocusStepValue without moving focus.
    app.world_mut()
        .get_mut::<Gamepad>(pad)
        .unwrap()
        .digital_mut()
        .press(GamepadButton::DPadRight);
    app.world_mut()
        .get_mut::<Gamepad>(pad)
        .unwrap()
        .digital_mut()
        .press(GamepadButton::RightTrigger);
    app.update();

    assert_eq!(
        app.world().resource::<FocusManager>().focused_entity,
        Some(slider_ent)
    );
    assert_ne!(
        app.world().resource::<FocusManager>().focused_entity,
        Some(other_scope)
    );
    let step_msgs: Vec<FocusStepValue> = app
        .world_mut()
        .resource_mut::<Messages<FocusStepValue>>()
        .drain()
        .collect();
    assert_eq!(step_msgs.len(), 1);
    assert_eq!(step_msgs[0].target, slider_ent);
    assert!((step_msgs[0].delta - 1.0).abs() < f32::EPSILON);

    let bumper_msgs: Vec<FocusBumperStep> = app
        .world_mut()
        .resource_mut::<Messages<FocusBumperStep>>()
        .drain()
        .collect();
    assert_eq!(bumper_msgs, vec![FocusBumperStep { delta: 1 }]);

    // DPadDown is orthogonal to FocusAxisCapture::Horizontal, so focus moves spatially to confirm_btn.
    {
        let mut gp = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        gp.digital_mut().clear();
        gp.digital_mut().release(GamepadButton::DPadRight);
        gp.digital_mut().release(GamepadButton::RightTrigger);
        gp.digital_mut().press(GamepadButton::DPadDown);
    }
    app.update();
    assert_eq!(
        app.world().resource::<FocusManager>().focused_entity,
        Some(confirm_btn)
    );

    // South triggers FocusActivate on confirm_btn; East emits FocusCancel.
    {
        let mut gp = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        gp.digital_mut().clear();
        gp.digital_mut().release(GamepadButton::DPadDown);
        gp.digital_mut().press(GamepadButton::South);
        gp.digital_mut().press(GamepadButton::East);
    }
    app.update();
    assert!(activated.load(Ordering::SeqCst));
    let cancel_count = app
        .world_mut()
        .resource_mut::<Messages<FocusCancel>>()
        .drain()
        .count();
    assert_eq!(cancel_count, 1);
}

#[test]
fn gate_r_focus_ring_suppresses_slanted_contours_and_matches_pill_radius() {
    use vut_core::{ShapeContour, StylizedSurfaceSpec};

    use crate::surfaces::contour::ContourSurface;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, crate::VutPlugin));
    app.update();

    let slanted_btn = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(160.0),
                height: Val::Px(40.0),
                ..default()
            },
            ComputedNode {
                size: Vec2::new(160.0, 40.0),
                inverse_scale_factor: 1.0,
                ..Default::default()
            },
            UiGlobalTransform::from_xy(100.0, 80.0),
            Visibility::Inherited,
            TabIndex(1),
            ContourSurface::new(StylizedSurfaceSpec::from_contour(
                ShapeContour::SlantedParallelogram {
                    skew_tan: 0.25,
                    radius_px: 6.0,
                },
            )),
        ))
        .id();

    let pill_btn = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(160.0),
                height: Val::Px(36.0),
                ..default()
            },
            ComputedNode {
                size: Vec2::new(160.0, 36.0),
                inverse_scale_factor: 1.0,
                ..Default::default()
            },
            UiGlobalTransform::from_xy(100.0, 140.0),
            Visibility::Inherited,
            TabIndex(2),
            ContourSurface::new(StylizedSurfaceSpec::from_contour(ShapeContour::Pill)),
        ))
        .id();

    {
        let mut fm = app.world_mut().resource_mut::<FocusManager>();
        fm.focused_entity = Some(slanted_btn);
        fm.focus_visible = true;
        fm.ring_style = FocusRingStyle::TonalGlow;
    }
    app.update();
    let ring_ent = app
        .world()
        .resource::<FocusManager>()
        .focus_ring_entity
        .expect("focus ring entity");
    assert_eq!(
        *app.world().get::<Visibility>(ring_ent).expect("ring vis"),
        Visibility::Hidden,
        "SlantedParallelogram must suppress axis-aligned rectangular focus overlay"
    );

    // Focusing a Pill ContourSurface displays the focus ring with exact half-height radius (18 px).
    {
        let mut fm = app.world_mut().resource_mut::<FocusManager>();
        fm.focused_entity = Some(pill_btn);
        fm.focus_visible = true;
    }
    app.update();
    assert_eq!(
        *app.world().get::<Visibility>(ring_ent).expect("ring vis"),
        Visibility::Inherited
    );
    let ring_node = app.world().get::<Node>(ring_ent).expect("ring node");
    assert_eq!(ring_node.border_radius, BorderRadius::all(Val::Px(18.0)));
}

#[test]
fn gate_r_focus_ring_respects_contour_hit_mask_and_clamps_oversized_chamfer() {
    use vut_core::ShapeContour;

    use crate::surfaces::contour::ContourHitMask;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, crate::VutPlugin));
    app.update();

    let glass_slanted = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(160.0),
                height: Val::Px(36.0),
                ..default()
            },
            ComputedNode {
                size: Vec2::new(160.0, 36.0),
                inverse_scale_factor: 1.0,
                ..Default::default()
            },
            UiGlobalTransform::from_xy(100.0, 80.0),
            Visibility::Inherited,
            TabIndex(1),
            ContourHitMask::new(ShapeContour::SlantedParallelogram {
                skew_tan: 0.25,
                radius_px: 6.0,
            }),
        ))
        .id();

    let glass_chamfered = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(160.0),
                height: Val::Px(36.0),
                ..default()
            },
            ComputedNode {
                size: Vec2::new(160.0, 36.0),
                inverse_scale_factor: 1.0,
                ..Default::default()
            },
            UiGlobalTransform::from_xy(100.0, 140.0),
            Visibility::Inherited,
            TabIndex(2),
            ContourHitMask::new(ShapeContour::ChamferedOctagon { chamfer_px: 120.0 }),
        ))
        .id();

    {
        let mut fm = app.world_mut().resource_mut::<FocusManager>();
        fm.focused_entity = Some(glass_slanted);
        fm.focus_visible = true;
        fm.ring_style = FocusRingStyle::TonalGlow;
    }
    app.update();
    let ring_ent = app
        .world()
        .resource::<FocusManager>()
        .focus_ring_entity
        .expect("focus ring entity");
    assert_eq!(
        *app.world().get::<Visibility>(ring_ent).expect("ring vis"),
        Visibility::Hidden,
        "Glass-contoured ContourHitMask SlantedParallelogram must suppress rectangular focus overlay"
    );

    {
        let mut fm = app.world_mut().resource_mut::<FocusManager>();
        fm.focused_entity = Some(glass_chamfered);
        fm.focus_visible = true;
    }
    app.update();
    assert_eq!(
        *app.world().get::<Visibility>(ring_ent).expect("ring vis"),
        Visibility::Inherited
    );
    let ring_node = app.world().get::<Node>(ring_ent).expect("ring node");
    assert_eq!(ring_node.border_radius, BorderRadius::all(Val::Px(18.0)));
}
