//! Live responsive window resize, container-query auto-fit `Grid` & `ResponsiveStack`,
//! `AdaptiveScaffold`, foldable book/flat/closed-phone transitions, hinge-safe portal placement,
//! `HiDPI` `scale_factor`, `UiScale`, OS `text_scale`, `SyncCameraViewport`, and `SubWindow`
//! shrink-clamping integration tests.

use bevy::{
    camera::Viewport,
    prelude::*,
    text::RemSize,
    ui::{ComputedNode, UiGlobalTransform, UiScale},
    window::{PrimaryWindow, WindowResolution},
};
use vut::{
    AdaptiveScaffold, AdaptiveScaffoldState, BodyText, CachedLogicalBounds, Column, Grid,
    GridState, HasModifier, HostEnvironment, NavItem, NavigatorCommandsExt, NavigatorState,
    ResponsiveStack, ResponsiveVisibility, RouteContext, Row, SafeAreaNode, Screen,
    SignalCommandsExt, SignalWorldExt, SplitLayoutMode, SplitNavigator, SplitNavigatorHost,
    SubWindowDisplayMode, SubWindowState, Surface, SyncCameraViewport, ViewportMetricsRes,
    VutAppThrottler, VutEnvironment, VutScaleSettings, Widget, WidgetScreenExt,
    testing::VutTestHarness,
};
use vut_core::{
    AdaptiveNavMode, DisplayFold, FoldPosture, IconGlyph, PortalAnchorRect, PortalPlacement,
    SafeAreaInsets, ViewportMetrics, WidthClass, solve_portal_placement,
    split_viewport_around_fold,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum MailRoute {
    Inbox,
    Thread(u32),
}

fn build_mail_master(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .children((BodyText::new("Inbox"), BodyText::new("Starred")))
        .into_screen()
}

fn build_mail_detail(route: &MailRoute, _ctx: RouteContext) -> Screen {
    match *route {
        MailRoute::Inbox => Column::new()
            .fill()
            .children((BodyText::new("Select a thread"),))
            .into_screen(),
        MailRoute::Thread(id) => Column::new()
            .fill()
            .children((BodyText::new(format!("Thread #{id}")),))
            .into_screen(),
    }
}

fn configure_window(world: &mut World, logical_w: f32, logical_h: f32, scale_factor: f32) {
    let mut res = WindowResolution::default();
    res.set_scale_factor_override(Some(scale_factor));
    res.set(logical_w, logical_h);

    let mut q = world.query_filtered::<&mut Window, With<PrimaryWindow>>();
    if let Ok(mut win) = q.single_mut(world) {
        win.resolution = res;
    } else {
        world.spawn((
            Window {
                resolution: res,
                ..default()
            },
            PrimaryWindow,
        ));
    }
}

fn set_computed_box(
    world: &mut World,
    entity: Entity,
    left_dp: f32,
    top_dp: f32,
    w_dp: f32,
    h_dp: f32,
    eff_scale: f32,
) {
    let phys_size = Vec2::new(w_dp * eff_scale, h_dp * eff_scale);
    let phys_center = Vec2::new(left_dp * eff_scale, top_dp * eff_scale) + phys_size * 0.5;
    let inv = 1.0 / eff_scale;
    world.entity_mut(entity).insert((
        ComputedNode {
            size: phys_size,
            inverse_scale_factor: inv,
            ..default()
        },
        UiGlobalTransform::from(bevy::math::Affine2::from_translation(phys_center)),
        CachedLogicalBounds {
            min: Vec2::new(left_dp, top_dp),
            max: Vec2::new(left_dp + w_dp, top_dp + h_dp),
            center: Vec2::new(left_dp + w_dp * 0.5, top_dp + h_dp * 0.5),
            size: Vec2::new(w_dp, h_dp),
            inverse_scale_factor: inv,
            valid: true,
        },
    ));
}

#[test]
fn live_window_resize_foldable_open_close_dpi_uiscale_and_text_scale_adapt_on_the_fly() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(VutAppThrottler::event_driven());

    // Stage A: Wide desktop window (1440 x 900 @ 1.0x DPI).
    configure_window(harness.app.world_mut(), 1440.0, 900.0, 1.0);

    let tab_sig = harness.app.world_mut().spawn_signal(0_usize);
    let env = VutEnvironment::default();
    let root = harness.app.world_mut().spawn(Node::default()).id();

    let mut grid_ent = Entity::PLACEHOLDER;
    let mut cstack_ent = Entity::PLACEHOLDER;
    let mut desktop_badge = Entity::PLACEHOLDER;
    let mut phone_badge = Entity::PLACEHOLDER;
    let mut split_ent = Entity::PLACEHOLDER;
    harness
        .app
        .world_mut()
        .commands()
        .entity(root)
        .with_children(|p| {
            grid_ent = Grid::auto_fit(180.0)
                .max_columns(4)
                .animate_reflow(true)
                .children((
                    Surface::card(1).h(60.0),
                    Surface::card(1).h(60.0),
                    Surface::card(1).h(60.0),
                    Surface::card(1).h(60.0),
                ))
                .spawn(p, &env);
            cstack_ent = Row::new()
                .responsive_row(440.0)
                .children((BodyText::new("Left"), BodyText::new("Right")))
                .spawn(p, &env);
            desktop_badge = BodyText::new("Desktop Inspector")
                .show_from(WidthClass::Expanded)
                .spawn(p, &env);
            phone_badge = BodyText::new("Compact Header")
                .hide_from(WidthClass::Medium)
                .spawn(p, &env);
            split_ent = SplitNavigator::new(MailRoute::Inbox, build_mail_master, build_mail_detail)
                .breakpoint_px(700.0)
                .master_width_px(260.0)
                .spawn(p, &env);
        });

    let scaffold = harness.spawn(
        AdaptiveScaffold::new(
            vec![
                NavItem::vector(IconGlyph::Home, "Inbox"),
                NavItem::vector(IconGlyph::Search, "Docs"),
                NavItem::vector(IconGlyph::Sliders, "Prefs"),
            ],
            BodyText::new("Persistent Workspace Body"),
        )
        .bind(tab_sig.entity())
        .sidebar_width(220.0),
    );

    set_computed_box(
        harness.app.world_mut(),
        grid_ent,
        0.0,
        0.0,
        820.0,
        200.0,
        1.0,
    );
    set_computed_box(
        harness.app.world_mut(),
        cstack_ent,
        0.0,
        0.0,
        620.0,
        48.0,
        1.0,
    );
    set_computed_box(
        harness.app.world_mut(),
        split_ent,
        0.0,
        0.0,
        1200.0,
        800.0,
        1.0,
    );
    harness.tick(3);

    // Select tab 2 and drill into Thread(77) — both must survive every resize & fold transition!
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(tab_sig, 2_usize);
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_ent, MailRoute::Thread(77));
    harness.tick(3);

    {
        let w = harness.app.world();
        let vp = &w.resource::<ViewportMetricsRes>().0;
        assert_eq!(vp.width_class, WidthClass::Large);
        let sc = w.get::<AdaptiveScaffoldState>(scaffold).unwrap();
        assert_eq!(sc.mode, AdaptiveNavMode::Sidebar);
        assert_eq!(
            w.get::<Node>(sc.rail_entity()).unwrap().display,
            Display::Flex
        );
        assert_eq!(
            w.get::<Node>(sc.rail_entity()).unwrap().width,
            Val::Px(220.0)
        );
        assert_eq!(
            w.get::<Node>(sc.bottom_entity()).unwrap().display,
            Display::None
        );
        assert_eq!(w.get::<GridState>(grid_ent).unwrap().columns, 4);
        assert_eq!(w.get::<Node>(grid_ent).unwrap().display, Display::Grid);
        assert_eq!(
            w.get::<Node>(cstack_ent).unwrap().flex_direction,
            FlexDirection::Row
        );
        assert_eq!(w.get::<Node>(desktop_badge).unwrap().display, Display::Flex);
        assert_eq!(w.get::<Node>(phone_badge).unwrap().display, Display::None);
        assert_eq!(
            w.get::<SplitNavigatorHost>(split_ent)
                .unwrap()
                .breakpoint
                .mode,
            SplitLayoutMode::SideBySide
        );
    }

    // Stage B: Drag window steadily narrower (820 -> 580 -> 390 -> 330 dp) down to single column!
    configure_window(harness.app.world_mut(), 760.0, 820.0, 1.0);
    set_computed_box(
        harness.app.world_mut(),
        grid_ent,
        0.0,
        0.0,
        580.0,
        200.0,
        1.0,
    );
    harness.tick(2);
    assert_eq!(
        harness
            .app
            .world()
            .get::<GridState>(grid_ent)
            .unwrap()
            .columns,
        3
    );
    assert_eq!(
        harness
            .app
            .world()
            .get::<AdaptiveScaffoldState>(scaffold)
            .unwrap()
            .mode,
        AdaptiveNavMode::Rail
    );

    set_computed_box(
        harness.app.world_mut(),
        grid_ent,
        0.0,
        0.0,
        390.0,
        260.0,
        1.0,
    );
    set_computed_box(
        harness.app.world_mut(),
        cstack_ent,
        0.0,
        0.0,
        390.0,
        96.0,
        1.0,
    );
    harness.tick(2);
    assert_eq!(
        harness
            .app
            .world()
            .get::<GridState>(grid_ent)
            .unwrap()
            .columns,
        2
    );
    assert_eq!(
        harness
            .app
            .world()
            .get::<Node>(cstack_ent)
            .unwrap()
            .flex_direction,
        FlexDirection::Column,
        "Container-query ResponsiveStack must stack to 1 column when dragged below 440 dp"
    );

    configure_window(harness.app.world_mut(), 380.0, 800.0, 1.0);
    set_computed_box(
        harness.app.world_mut(),
        grid_ent,
        0.0,
        0.0,
        330.0,
        400.0,
        1.0,
    );
    set_computed_box(
        harness.app.world_mut(),
        split_ent,
        0.0,
        0.0,
        380.0,
        740.0,
        1.0,
    );
    harness.tick(3);
    {
        let w = harness.app.world();
        assert_eq!(
            w.resource::<ViewportMetricsRes>().0.width_class,
            WidthClass::Compact
        );
        let sc = w.get::<AdaptiveScaffoldState>(scaffold).unwrap();
        assert_eq!(sc.mode, AdaptiveNavMode::BottomBar);
        assert_eq!(
            w.get::<Node>(sc.rail_entity()).unwrap().display,
            Display::None
        );
        assert_eq!(
            w.get::<Node>(sc.bottom_entity()).unwrap().display,
            Display::Flex
        );
        assert_eq!(w.get::<GridState>(grid_ent).unwrap().columns, 1);
        assert_eq!(w.get::<Node>(desktop_badge).unwrap().display, Display::None);
        assert_eq!(w.get::<Node>(phone_badge).unwrap().display, Display::Flex);
        assert_eq!(
            w.get::<SplitNavigatorHost>(split_ent)
                .unwrap()
                .breakpoint
                .mode,
            SplitLayoutMode::Stacked
        );
        assert_eq!(
            &w.get::<NavigatorState<MailRoute>>(split_ent)
                .unwrap()
                .current_entry()
                .route,
            &MailRoute::Thread(77)
        );
        assert_eq!(w.get_signal(tab_sig).copied(), Some(2));
    }

    // Stage C: Hysteresis jitter around the 600 dp Compact/Medium edge — ZERO flapping!
    for jitter_w in [598.0_f32, 602.0, 599.0, 604.5] {
        configure_window(harness.app.world_mut(), jitter_w, 800.0, 1.0);
        harness.tick(1);
        assert_eq!(
            harness
                .app
                .world()
                .resource::<ViewportMetricsRes>()
                .0
                .width_class,
            WidthClass::Compact,
            "6 dp hysteresis must suppress chatter at {jitter_w} dp"
        );
    }
    configure_window(harness.app.world_mut(), 608.0, 800.0, 1.0);
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<ViewportMetricsRes>()
            .0
            .width_class,
        WidthClass::Medium
    );

    // Stage D: Unfolded book-posture foldable (884 x 1104 @ 2.2x DPI, 24 dp center hinge at x=430).
    let book_fold = DisplayFold::vertical(430.0, 24.0, 1104.0, FoldPosture::HalfOpened, true);
    let mut book_vp = ViewportMetrics::from_logical(884.0, 1104.0, 2.2);
    book_vp.fold = Some(book_fold);
    let (pane_a, pane_b) = split_viewport_around_fold(&book_vp, 0.0).expect("split");
    assert!((pane_a[2] - 430.0).abs() < 1e-3 && (pane_b[0] - 454.0).abs() < 1e-3);

    // Portal popover centered over the hinge automatically shifts off the [430..454] crease!
    let portal = solve_portal_placement(
        PortalAnchorRect {
            left: 420.0,
            top: 300.0,
            width: 40.0,
            height: 32.0,
        },
        [220.0, 160.0],
        PortalPlacement::Bottom,
        6.0,
        &book_vp,
        false,
    );
    let popup_right = portal.left + 220.0;
    assert!(
        popup_right <= 430.0 + 0.5 || portal.left >= 454.0 - 0.5,
        "Portal popover must never straddle foldable hinge [430..454], got left={}",
        portal.left
    );

    configure_window(harness.app.world_mut(), 884.0, 1104.0, 2.2);
    harness.app.world_mut().insert_resource(HostEnvironment {
        fold: Some(Some(book_fold)),
        safe_area: Some(SafeAreaInsets::default()),
        ..default()
    });
    set_computed_box(
        harness.app.world_mut(),
        split_ent,
        72.0,
        0.0,
        812.0,
        1104.0,
        2.2,
    );
    set_computed_box(
        harness.app.world_mut(),
        grid_ent,
        454.0,
        0.0,
        410.0,
        500.0,
        2.2,
    );
    harness.tick(3);
    {
        let w = harness.app.world();
        let vp = &w.resource::<ViewportMetricsRes>().0;
        assert_eq!(vp.fold, Some(book_fold));
        assert_eq!(vp.physical_size, [1944, 2428]);
        assert_eq!(
            w.get::<AdaptiveScaffoldState>(scaffold).unwrap().mode,
            AdaptiveNavMode::Rail
        );
        let split_host = w.get::<SplitNavigatorHost>(split_ent).unwrap();
        assert_eq!(split_host.breakpoint.mode, SplitLayoutMode::SideBySide);
        let master_node = w.get::<Node>(split_host.master_pane).unwrap();
        let Val::Px(mw) = master_node.width else {
            panic!("expected Px master width, got {:?}", master_node.width);
        };
        assert!(
            (mw - 358.0).abs() < 0.05,
            "expected 358 dp hinge master leaf, got {mw}"
        );
        assert_eq!(master_node.margin, UiRect::right(Val::Px(24.0)));
        assert_eq!(w.get::<GridState>(grid_ent).unwrap().columns, 2);
    }

    // Unfold completely flat without hinge obstruction -> restores 260 dp master width & 0 margin!
    let flat_fold = DisplayFold::vertical(442.0, 0.0, 1104.0, FoldPosture::Flat, false);
    harness
        .app
        .world_mut()
        .resource_mut::<HostEnvironment>()
        .fold = Some(Some(flat_fold));
    harness.tick(2);
    {
        let w = harness.app.world();
        let split_host = w.get::<SplitNavigatorHost>(split_ent).unwrap();
        let master_node = w.get::<Node>(split_host.master_pane).unwrap();
        assert_eq!(master_node.width, Val::Px(260.0));
        assert_eq!(master_node.margin, UiRect::ZERO);
        assert_eq!(
            w.get::<AdaptiveScaffoldState>(scaffold).unwrap().mode,
            AdaptiveNavMode::Sidebar
        );
    }

    // Stage E: Close fold onto outer phone cover display (412 x 915 @ 2.625x DPI + notch + 1.3x fontScale)!
    let base_rem = harness.app.world().resource::<RemSize>().0;
    configure_window(harness.app.world_mut(), 412.0, 915.0, 2.625);
    harness.app.world_mut().insert_resource(HostEnvironment {
        fold: Some(None),
        text_scale: Some(1.3),
        safe_area: Some(SafeAreaInsets {
            top: 48.0,
            right: 0.0,
            bottom: 34.0,
            left: 0.0,
        }),
        ..default()
    });
    set_computed_box(
        harness.app.world_mut(),
        split_ent,
        0.0,
        48.0,
        412.0,
        760.0,
        2.625,
    );
    set_computed_box(
        harness.app.world_mut(),
        grid_ent,
        0.0,
        80.0,
        360.0,
        420.0,
        2.625,
    );
    harness.tick(3);
    {
        let w = harness.app.world();
        let vp = &w.resource::<ViewportMetricsRes>().0;
        assert_eq!(vp.fold, None);
        assert_eq!(vp.width_class, WidthClass::Compact);
        assert!((vp.scale_factor - 2.625).abs() < 1e-3);
        let sc = w.get::<AdaptiveScaffoldState>(scaffold).unwrap();
        assert_eq!(sc.mode, AdaptiveNavMode::BottomBar);
        let sc_pad = w.get::<Node>(scaffold).unwrap().padding;
        assert_eq!(sc_pad.top, Val::Px(48.0));
        // Root delegates bottom safe-area inset directly into the docked `BottomBar` so its tonal
        // surface extends seamlessly behind the OS gesture indicator (`8 dp` base + `34 dp` inset).
        assert_eq!(sc_pad.bottom, Val::Px(0.0));
        assert_eq!(
            w.get::<Node>(sc.bottom_entity()).unwrap().padding.bottom,
            Val::Px(42.0)
        );
        assert_eq!(
            w.get::<SplitNavigatorHost>(split_ent)
                .unwrap()
                .breakpoint
                .mode,
            SplitLayoutMode::Stacked
        );
        assert_eq!(
            &w.get::<NavigatorState<MailRoute>>(split_ent)
                .unwrap()
                .current_entry()
                .route,
            &MailRoute::Thread(77),
            "Closing foldable to phone cover screen must preserve active Thread(77)"
        );
        assert_eq!(w.get_signal(tab_sig).copied(), Some(2));
        let scaled_rem = w.resource::<RemSize>().0;
        assert!(
            scaled_rem > base_rem * 1.1,
            "1.3x OS fontScale must enlarge RemSize ({base_rem} -> {scaled_rem})"
        );
    }

    // Stage F: User enables 1.5x UiScale on an 800 x 600 @ 2.0x tablet -> 533.3 dp Compact!
    configure_window(harness.app.world_mut(), 800.0, 600.0, 2.0);
    harness.app.world_mut().insert_resource(VutScaleSettings {
        user_scale: 1.5,
        viewport_scale: 1.0,
        min_scale: 0.75,
        max_scale: 2.0,
        sync_ui_scale: true,
    });
    harness.tick(3);
    {
        let w = harness.app.world();
        assert!((w.resource::<UiScale>().0 - 1.5).abs() < 1e-4);
        let vp = &w.resource::<ViewportMetricsRes>().0;
        assert_eq!(
            vp.physical_size,
            [1600, 1200],
            "Physical framebuffer size must stay exact under UiScale(1.5)"
        );
        assert!((vp.logical_size[0] - 800.0 / 1.5).abs() < 0.5);
        assert_eq!(
            vp.width_class,
            WidthClass::Compact,
            "800 dp / 1.5 UiScale = 533 dp must reclassify as Compact so layouts never overflow"
        );
        assert!((vp.safe_area.top - 48.0 / 1.5).abs() < 0.2);
        // 600 / 1.5 = 400 dp (`HeightClass::Short` landscape) -> side `Rail` preserves vertical space!
        assert_eq!(
            w.get::<AdaptiveScaffoldState>(scaffold).unwrap().mode,
            AdaptiveNavMode::Rail
        );
    }
    // Taller 800 x 900 @ 2.0x with UiScale(1.5) = 533 x 600 dp (`Compact` x `Medium`) -> `BottomBar`!
    configure_window(harness.app.world_mut(), 800.0, 900.0, 2.0);
    harness.tick(2);
    assert_eq!(
        harness
            .app
            .world()
            .get::<AdaptiveScaffoldState>(scaffold)
            .unwrap()
            .mode,
        AdaptiveNavMode::BottomBar
    );

    assert!(SafeAreaNode::default().avoid_keyboard);
    assert_eq!(ResponsiveStack::default().row_at, WidthClass::Medium);
    assert_eq!(ResponsiveVisibility::default().min_width, None);
    assert!(format!("{:?}", SafeAreaNode::default()).contains("SafeAreaNode"));
    assert!(format!("{:?}", ResponsiveStack::default()).contains("ResponsiveStack"));
    assert!(format!("{:?}", ResponsiveVisibility::default()).contains("ResponsiveVisibility"));
}

#[test]
fn sync_camera_viewport_is_hidpi_exact_and_subwindows_clamp_on_window_shrink() {
    let mut harness = VutTestHarness::new_full();
    // 2.0x Retina window: 800 x 600 dp -> 1600 x 1200 physical pixels.
    configure_window(harness.app.world_mut(), 800.0, 600.0, 2.0);

    let cam = harness.app.world_mut().spawn(Camera::default()).id();
    // Omit `GlobalTransform` (matching `VutGamePlugin` UI entities):
    // 400 x 300 dp box at (100, 100) dp => physical (200, 200) size (800, 600).
    let _vp_node = harness
        .app
        .world_mut()
        .spawn((
            Node::default(),
            ComputedNode {
                size: Vec2::new(800.0, 600.0),
                inverse_scale_factor: 0.5,
                ..default()
            },
            UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                600.0, 500.0,
            ))),
            SyncCameraViewport {
                target_cameras: vec![cam],
            },
        ))
        .id();

    let boundary = harness.app.world_mut().spawn(Node::default()).id();
    set_computed_box(
        harness.app.world_mut(),
        boundary,
        0.0,
        0.0,
        1280.0,
        720.0,
        1.0,
    );
    let subwin = harness
        .app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(920.0),
                top: Val::Px(500.0),
                width: Val::Px(340.0),
                height: Val::Px(220.0),
                ..default()
            },
            SubWindowState {
                drag_boundary: boundary,
                is_dragging: false,
                display_mode: SubWindowDisplayMode::Normal,
                saved_rect: None,
                min_size: Vec2::new(180.0, 120.0),
                resizable: true,
            },
        ))
        .id();
    set_computed_box(
        harness.app.world_mut(),
        subwin,
        920.0,
        500.0,
        340.0,
        220.0,
        1.0,
    );

    harness.tick(2);

    let applied: &Viewport = harness
        .app
        .world()
        .get::<Camera>(cam)
        .and_then(|c| c.viewport.as_ref())
        .expect("Camera::viewport synced");
    assert_eq!(applied.physical_position, UVec2::new(200, 200));
    assert_eq!(applied.physical_size, UVec2::new(800, 600));

    // Steady frame performs zero Camera or SubWindow Node writes.
    harness.app.world_mut().clear_trackers();
    harness.app.update();
    assert!(
        !harness
            .app
            .world()
            .entity(cam)
            .get_ref::<Camera>()
            .unwrap()
            .is_changed()
    );
    assert!(
        !harness
            .app
            .world()
            .entity(subwin)
            .get_ref::<Node>()
            .unwrap()
            .is_changed()
    );

    // Shrink boundary down to narrow 420 x 560 window -> SubWindow clamps back into view!
    set_computed_box(
        harness.app.world_mut(),
        boundary,
        0.0,
        0.0,
        420.0,
        560.0,
        1.0,
    );
    harness.tick(2);
    let sn = harness.app.world().get::<Node>(subwin).unwrap();
    let Val::Px(new_left) = sn.left else {
        panic!("expected Px left, got {:?}", sn.left);
    };
    let Val::Px(new_top) = sn.top else {
        panic!("expected Px top, got {:?}", sn.top);
    };
    assert!(
        (0.0..=80.5).contains(&new_left) && (0.0..=340.5).contains(&new_top),
        "SubWindow must reclamp cleanly inside shrunken 420x560 boundary, got ({new_left}, {new_top})"
    );
}

#[test]
fn nav_bar_indicator_stays_pixel_locked_on_resize_and_fold_unhide_and_glides_on_tab_switch() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(vut::MotionClockOverride {
            fixed_dt_secs: Some(1.0 / 60.0),
        });

    let tab_sig = harness.app.world_mut().spawn_signal(1_usize);
    let bar = harness.spawn(
        vut::NavigationBar::new(vec![
            NavItem::vector(IconGlyph::Home, "Home"),
            NavItem::vector(IconGlyph::Search, "Explore"),
            NavItem::vector(IconGlyph::Sliders, "Studio"),
            NavItem::vector(IconGlyph::Check, "Tasks"),
        ])
        .active(1)
        .bind(tab_sig.entity())
        .frosted(false)
        .flush(true),
    );
    harness.tick(1);

    // Collect the 4 `SlidingIndicatorItem` entities in index order plus the `SlidingIndicator`.
    let mut items: Vec<(usize, Entity)> = {
        let w = harness.app.world_mut();
        w.query::<(Entity, &vut::SlidingIndicatorItem)>()
            .iter(w)
            .filter(|(_, m)| m.owner == bar)
            .map(|(e, m)| (m.index, e))
            .collect()
    };
    items.sort_by_key(|&(idx, _)| idx);
    assert_eq!(items.len(), 4);

    let ind_ent = {
        let w = harness.app.world_mut();
        w.query::<(Entity, &vut::SlidingIndicator)>()
            .iter(w)
            .find_map(|(e, i)| (i.owner == bar).then_some(e))
            .expect("nav bar indicator")
    };

    let layout_bar = |world: &mut World, left: f32, width: f32| {
        set_computed_box(world, bar, left, 700.0, width, 66.0, 1.0);
        let slot_w = (width - 16.0) / 4.0;
        for &(idx, item_ent) in &items {
            let ix = left + 8.0 + (idx as f32) * slot_w;
            set_computed_box(world, item_ent, ix, 707.0, slot_w, 51.0, 1.0);
        }
    };

    // 1. Continuous fold-close / window-drag shrink (600 dp -> 392 dp): 0.0 px lag every frame!
    for step in 0..=16 {
        let w = 600.0 - (step as f32) * 13.0;
        let left = (1440.0 - w) * 0.5;
        layout_bar(harness.app.world_mut(), left, w);
        harness.tick(1);

        let world = harness.app.world();
        let ind = world.get::<vut::SlidingIndicator>(ind_ent).unwrap();
        assert!(
            matches!(ind.kind, vut::SlidingIndicatorKind::IconPill { .. }),
            "NavigationBar must use a sleek stadium IconPill indicator"
        );
        let item1_cx = world
            .get::<UiGlobalTransform>(items[1].1)
            .unwrap()
            .translation
            .x;
        let ind_cx = left + ind.rect_spring.value.x + ind.rect_spring.value.z * 0.5;
        let gt_cx = world
            .get::<UiGlobalTransform>(ind_ent)
            .unwrap()
            .translation
            .x;
        assert!(
            (ind_cx - item1_cx).abs() < 0.1 && (gt_cx - item1_cx).abs() < 0.1,
            "Active icon must stay dead-center inside capsule on resize step {step}: item={item1_cx}, ind={ind_cx}, gt={gt_cx}"
        );
    }

    // 2. Hide bar (unfold to book), then re-show at a totally different width (588 dp): frame-0 exact!
    harness
        .app
        .world_mut()
        .get_mut::<Node>(bar)
        .unwrap()
        .display = Display::None;
    harness.tick(2);
    harness
        .app
        .world_mut()
        .get_mut::<Node>(bar)
        .unwrap()
        .display = Display::Flex;
    layout_bar(harness.app.world_mut(), (1440.0 - 588.0) * 0.5, 588.0);
    harness.tick(1);
    {
        let world = harness.app.world();
        let item1_cx = world
            .get::<UiGlobalTransform>(items[1].1)
            .unwrap()
            .translation
            .x;
        let gt_cx = world
            .get::<UiGlobalTransform>(ind_ent)
            .unwrap()
            .translation
            .x;
        assert!(
            (gt_cx - item1_cx).abs() < 0.1,
            "Re-shown BottomBar must snap capsule onto icon on frame 0 (item={item1_cx}, gt={gt_cx})"
        );
    }

    // 3. Switching active tab (1 -> 2) smoothly glides mid-flight and locks dead-center on settle!
    let start_cx = harness
        .app
        .world()
        .get::<UiGlobalTransform>(items[1].1)
        .unwrap()
        .translation
        .x;
    let end_cx = harness
        .app
        .world()
        .get::<UiGlobalTransform>(items[2].1)
        .unwrap()
        .translation
        .x;
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(tab_sig, 2_usize);
    harness.tick(3);
    let mid_cx = harness
        .app
        .world()
        .get::<UiGlobalTransform>(ind_ent)
        .unwrap()
        .translation
        .x;
    assert!(
        mid_cx > start_cx + 8.0 && mid_cx < end_cx - 8.0,
        "Tab change must spring-glide smoothly between slots ({start_cx} < {mid_cx} < {end_cx})"
    );
    harness.tick(30);
    let final_cx = harness
        .app
        .world()
        .get::<UiGlobalTransform>(ind_ent)
        .unwrap()
        .translation
        .x;
    assert!((final_cx - end_cx).abs() < 0.1);
}

#[test]
fn text_glyph_pixel_snap_tracks_container_moves_with_zero_drift_and_even_kerning() {
    use bevy::text::{GlyphAtlasInfo, PositionedGlyph, TextLayoutInfo};

    let mut harness = VutTestHarness::new_full();
    // Simulate "en" with adjacent .49 / .51 fractional local origins at a half-pixel node origin.
    let make_glyph = |x: f32, y: f32, w: f32, h: f32| PositionedGlyph {
        position: Vec2::new(x + w * 0.5, y + h * 0.5),
        atlas_info: GlyphAtlasInfo {
            texture: AssetId::default(),
            rect: Rect::new(0.0, 0.0, w, h),
            offset: Vec2::ZERO,
            is_alpha_mask: true,
        },
        section_index: 0,
        line_index: 0,
    };

    let txt = harness
        .app
        .world_mut()
        .spawn((
            Node::default(),
            ComputedNode {
                size: Vec2::new(81.0, 19.0),
                inverse_scale_factor: 1.0,
                ..default()
            },
            UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                140.0, 60.0,
            ))),
            TextLayoutInfo {
                scale_factor: 1.0,
                glyphs: vec![
                    make_glyph(27.49, 3.3, 7.0, 10.0),
                    make_glyph(34.51, 3.3, 7.0, 10.0),
                ],
                size: Vec2::new(81.0, 19.0),
                ..default()
            },
        ))
        .id();

    harness.tick(1);
    let initial_positions: Vec<Vec2> = harness
        .app
        .world()
        .get::<TextLayoutInfo>(txt)
        .unwrap()
        .glyphs
        .iter()
        .map(|g| g.position)
        .collect();
    // Error-coupled X snapping keeps `27.49 -> 27` and `34.51 -> 34` (exact 7.0 px gap, not 8.0 px!).
    let gap = (initial_positions[1].x - 3.5) - (initial_positions[0].x - 3.5);
    assert!(
        (gap - 7.0).abs() < 1e-3,
        "Adjacent .49/.51 glyphs must preserve crisp 7 px advance (got {gap})"
    );

    // Move container across 24 arbitrary fractional centers (simulating resize/fold/centering) and
    // assert 100% exact integer screen-space pixels on EVERY frame + zero cumulative drift on return!
    let centers = [
        Vec2::new(140.5, 60.5),
        Vec2::new(212.25, 88.75),
        Vec2::new(319.8, 104.2),
        Vec2::new(404.5, 772.5),
        Vec2::new(404.5, 772.5),
        Vec2::new(920.33, 310.67),
        Vec2::new(140.0, 60.0),
    ];
    for cycle in 0..4 {
        for &c in &centers {
            *harness
                .app
                .world_mut()
                .get_mut::<UiGlobalTransform>(txt)
                .unwrap() = UiGlobalTransform::from(bevy::math::Affine2::from_translation(c));
            harness.tick(1);

            let w = harness.app.world();
            let comp = w.get::<ComputedNode>(txt).unwrap();
            let gt = w.get::<UiGlobalTransform>(txt).unwrap();
            let origin = gt.translation + comp.content_box().min;
            for (gi, g) in w
                .get::<TextLayoutInfo>(txt)
                .unwrap()
                .glyphs
                .iter()
                .enumerate()
            {
                let screen_tl = origin + g.position - g.atlas_info.rect.size() * 0.5;
                assert!(
                    (screen_tl.x - screen_tl.x.round()).abs() < 1.5e-3
                        && (screen_tl.y - screen_tl.y.round()).abs() < 1.5e-3,
                    "Glyph {gi} fell off pixel grid on cycle {cycle} at c={c:?}: screen_tl={screen_tl:?}"
                );
            }
        }
    }

    let returned: Vec<Vec2> = harness
        .app
        .world()
        .get::<TextLayoutInfo>(txt)
        .unwrap()
        .glyphs
        .iter()
        .map(|g| g.position)
        .collect();
    assert!(
        (returned[0] - initial_positions[0]).length() < 1e-3
            && (returned[1] - initial_positions[1]).length() < 1e-3,
        "Zero cumulative glyph drift after 28 fractional moves: init={initial_positions:?}, end={returned:?}"
    );

    // Steady frame performs zero `TextLayoutInfo` mutations.
    harness.app.world_mut().clear_trackers();
    harness.app.update();
    assert!(
        !harness
            .app
            .world()
            .entity(txt)
            .get_ref::<TextLayoutInfo>()
            .unwrap()
            .is_changed()
    );
}
