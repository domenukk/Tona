//! Comprehensive E2E regression tests for VUT window management (`SubWindow`, `DockArea`,
//! `SplitPane`, `SplitDivider`, `WindowZOrderManager`) and adaptive navigation (`Navigator`,
//! `SplitNavigator`, RTL `Alt+Arrow` back/forward, `UiScale` resize handles, pop guards, results).

use core::time::Duration;

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
    },
    prelude::*,
    ui::ComputedNode,
};
use bevy_picking::{
    backend::HitData,
    events::Pointer,
    pointer::{Location, PointerButton, PointerId},
    prelude::{PointerClick, PointerDrag, PointerDragEnd, PointerDragStart, PointerPress},
};
use vut::{
    BodyText, CachedLogicalBounds, Column, DockArea, DockDropZoneHighlight, FocusActivate,
    FocusManager, HasModifier, NavigatePopForced, NavigatorCommandsExt, NavigatorHost,
    NavigatorState, RouteResult, SignalCommandsExt, SplitDivider, SplitLayoutMode,
    SplitMasterResizeHandle, SplitNavigator, SplitNavigatorHost, SplitPane, SubWindow,
    SubWindowAction, SubWindowBody, SubWindowClosed, SubWindowControlButton, SubWindowDisplayMode,
    SubWindowHeader, SubWindowResizeEdge, SubWindowResizeHandle, SubWindowState, TextDirectionRes,
    VutEnvironment, VutGamePlugin, VutState, Widget, WidgetNavigatorExt, WidgetScreenExt,
    WindowZOrderManager,
    persistence::{PushSplitPaneState, SerializedSplitPane},
    widgets::breadcrumb::Breadcrumb,
};
use vut_core::TextDirection;

fn dummy_pointer() -> Pointer {
    Pointer::new(
        PointerId::Mouse,
        Location {
            target: bevy::camera::NormalizedRenderTarget::None {
                width: 1280,
                height: 720,
            },
            position: Vec2::ZERO,
        },
    )
}

fn dummy_hit() -> HitData {
    HitData::new(Entity::PLACEHOLDER, 0.0, None, None)
}

fn send_drag_start(world: &mut World, entity: Entity) {
    world
        .commands()
        .entity(entity)
        .trigger(move |entity| PointerDragStart {
            entity,
            pointer: dummy_pointer(),
            button: PointerButton::Primary,
            hit: dummy_hit(),
        });
    world.flush();
}

fn send_drag(world: &mut World, entity: Entity, delta: Vec2) {
    world
        .commands()
        .entity(entity)
        .trigger(move |entity| PointerDrag {
            entity,
            pointer: dummy_pointer(),
            button: PointerButton::Primary,
            distance: delta,
            delta,
        });
    world.flush();
}

fn send_drag_end(world: &mut World, entity: Entity) {
    world
        .commands()
        .entity(entity)
        .trigger(move |entity| PointerDragEnd {
            entity,
            pointer: dummy_pointer(),
            button: PointerButton::Primary,
            distance: Vec2::ZERO,
        });
    world.flush();
}

fn send_press(world: &mut World, entity: Entity) {
    world
        .commands()
        .entity(entity)
        .trigger(move |entity| PointerPress {
            entity,
            pointer: dummy_pointer(),
            button: PointerButton::Primary,
            hit: dummy_hit(),
            count: 1,
        });
    world.flush();
}

fn send_click(world: &mut World, entity: Entity) {
    world
        .commands()
        .entity(entity)
        .trigger(move |entity| PointerClick {
            entity,
            pointer: dummy_pointer(),
            button: PointerButton::Primary,
            hit: dummy_hit(),
            duration: Duration::from_millis(40),
            count: 1,
        });
    world.flush();
}

fn set_logical_rect(world: &mut World, entity: Entity, x: f32, y: f32, w: f32, h: f32, dpr: f32) {
    let min = Vec2::new(x, y);
    let size = Vec2::new(w, h);
    world.entity_mut(entity).insert((
        ComputedNode {
            size: size * dpr,
            inverse_scale_factor: 1.0 / dpr,
            ..default()
        },
        CachedLogicalBounds {
            min,
            max: min + size,
            center: min + size * 0.5,
            size,
            inverse_scale_factor: 1.0 / dpr,
            valid: true,
        },
    ));
}

#[test]
fn subwindow_hidpi_drag_viewport_clamp_dock_undock_and_z_order() {
    let mut app = App::new();
    app.add_plugins(VutGamePlugin);

    let env = VutEnvironment::default();
    let boundary = app.world_mut().spawn(Node::default()).id();
    let mut dock_right = Entity::PLACEHOLDER;
    let mut win_a = Entity::PLACEHOLDER;
    let mut win_b = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .entity(boundary)
        .with_children(|root| {
            dock_right = DockArea::new()
                .state_key("dock_right")
                .w(Val::Px(300.0))
                .h(Val::Px(720.0))
                .spawn(root, &env);
            win_a = SubWindow::new("Inspector", boundary)
                .frosted(true)
                .state_key("win_inspector")
                .absolute()
                .left(Val::Px(120.0))
                .top(Val::Px(80.0))
                .w(Val::Px(320.0))
                .h(Val::Px(220.0))
                .children((BodyText::new("Content"),))
                .spawn(root, &env);
            win_b = SubWindow::new("Mixer", boundary)
                .frosted(true)
                .absolute()
                .left(Val::Px(200.0))
                .top(Val::Px(140.0))
                .w(Val::Px(280.0))
                .h(Val::Px(200.0))
                .spawn(root, &env);
        });
    app.world_mut().flush();

    // Simulate 2x Retina layout (pure UiGlobalTransform mode — zero 3D GlobalTransform!).
    set_logical_rect(app.world_mut(), boundary, 0.0, 0.0, 1280.0, 720.0, 2.0);
    set_logical_rect(app.world_mut(), dock_right, 980.0, 0.0, 300.0, 720.0, 2.0);
    set_logical_rect(app.world_mut(), win_a, 120.0, 80.0, 320.0, 220.0, 2.0);
    set_logical_rect(app.world_mut(), win_b, 200.0, 140.0, 280.0, 200.0, 2.0);

    // Find win_a's titlebar header entity.
    let header_a = app
        .world_mut()
        .query_filtered::<(Entity, &SubWindowHeader), ()>()
        .iter(app.world())
        .find_map(|(e, h)| (h.parent_window == win_a).then_some(e))
        .expect("win_a header");

    // 1. Start drag at 2x Retina: logical width MUST stay 320 (NOT double to 640!).
    send_drag_start(app.world_mut(), header_a);
    let node_a = app.world().get::<Node>(win_a).expect("node_a");
    assert_eq!(node_a.width, Val::Px(320.0));
    assert_eq!(node_a.height, Val::Px(220.0));
    assert_eq!(node_a.left, Val::Px(120.0));
    assert_eq!(node_a.top, Val::Px(80.0));

    // 2. Extreme off-screen drag clamps titlebar safely within the viewport boundary.
    send_drag(app.world_mut(), header_a, Vec2::new(-5000.0, -5000.0));
    let clamped_tl = app.world().get::<Node>(win_a).expect("clamped");
    assert_eq!(
        clamped_tl.top,
        Val::Px(0.0),
        "titlebar never escapes above top"
    );
    if let Val::Px(l) = clamped_tl.left {
        assert!(
            l + 320.0 >= 56.0 - 0.1,
            "at least 56 px grab width remains visible"
        );
    } else {
        panic!("expected Val::Px left");
    }

    send_drag(app.world_mut(), header_a, Vec2::new(9000.0, 9000.0));
    let clamped_br = app.world().get::<Node>(win_a).expect("clamped br");
    if let Val::Px(t) = clamped_br.top {
        assert!(t <= 720.0 - 32.0 + 0.1, "titlebar stays above bottom edge");
    }

    // 3. Hover over dock_right lights up DockDropZoneHighlight; releasing docks into dock_right
    //    and clears the highlight cleanly.
    set_logical_rect(app.world_mut(), win_a, 1000.0, 200.0, 320.0, 220.0, 2.0);
    app.update();
    assert!(
        app.world()
            .get::<DockDropZoneHighlight>(dock_right)
            .expect("hl")
            .active
    );

    send_drag_end(app.world_mut(), header_a);
    app.update();
    assert!(
        !app.world()
            .get::<SubWindowState>(win_a)
            .expect("st")
            .is_dragging
    );
    assert!(
        !app.world()
            .get::<DockDropZoneHighlight>(dock_right)
            .expect("hl")
            .active
    );
    assert_eq!(
        app.world().get::<ChildOf>(win_a).map(ChildOf::parent),
        Some(dock_right)
    );
    assert_eq!(
        app.world()
            .get::<Node>(win_a)
            .expect("docked")
            .position_type,
        PositionType::Relative
    );
    assert_eq!(
        app.world()
            .resource::<VutState>()
            .windows
            .get("win_inspector")
            .and_then(|w| w.dock_target.as_deref()),
        Some("dock_right")
    );

    // 4. Undock back to floating by dragging header again.
    set_logical_rect(app.world_mut(), win_a, 980.0, 0.0, 300.0, 720.0, 2.0);
    send_drag_start(app.world_mut(), header_a);
    send_drag(app.world_mut(), header_a, Vec2::new(-400.0, 60.0));
    set_logical_rect(app.world_mut(), win_a, 580.0, 60.0, 300.0, 400.0, 2.0);
    send_drag_end(app.world_mut(), header_a);
    assert_eq!(
        app.world()
            .get::<Node>(win_a)
            .expect("undocked")
            .position_type,
        PositionType::Absolute
    );

    // 5. Z-order raise brings pressed window strictly above sibling without churning on repeat press.
    send_press(app.world_mut(), win_b);
    let zb1 = app.world().get::<ZIndex>(win_b).expect("zb").0;
    let za1 = app.world().get::<ZIndex>(win_a).expect("za").0;
    assert!(zb1 > za1);
    send_press(app.world_mut(), win_b);
    assert_eq!(
        app.world().get::<ZIndex>(win_b).expect("zb2").0,
        zb1,
        "pressing already-active front window must not bump ZIndex"
    );
    assert_eq!(
        app.world()
            .resource::<WindowZOrderManager>()
            .active_window(),
        Some(win_b)
    );
}

#[test]
fn subwindow_minimize_maximize_restore_resize_and_close_lifecycle() {
    let mut app = App::new();
    app.add_plugins(VutGamePlugin);
    app.insert_resource(UiScale(1.5));

    let env = VutEnvironment::default();
    let boundary = app.world_mut().spawn(Node::default()).id();
    let mut win = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(boundary)
        .with_children(|root| {
            win = SubWindow::new("Synth", boundary)
                .frosted(true)
                .min_size(Vec2::new(180.0, 130.0))
                .absolute()
                .left(Val::Px(100.0))
                .top(Val::Px(40.0))
                .w(Val::Px(360.0))
                .h(Val::Px(260.0))
                .children((BodyText::new("Oscillator"),))
                .spawn(root, &env);
        });
    app.world_mut().flush();
    set_logical_rect(app.world_mut(), boundary, 0.0, 0.0, 1280.0, 720.0, 2.0);
    set_logical_rect(app.world_mut(), win, 100.0, 40.0, 360.0, 260.0, 2.0);

    let find_btn = |world: &mut World, action: SubWindowAction| {
        world
            .query::<(Entity, &SubWindowControlButton)>()
            .iter(world)
            .find_map(|(e, b)| (b.window == win && b.action == action).then_some(e))
            .expect("control btn")
    };
    let min_btn = find_btn(app.world_mut(), SubWindowAction::Minimize);
    let max_btn = find_btn(app.world_mut(), SubWindowAction::Maximize);
    let close_btn = find_btn(app.world_mut(), SubWindowAction::Close);

    // 1. Minimize collapses body and sets height Auto; clicking again restores EXACT 260 px height!
    send_click(app.world_mut(), min_btn);
    assert_eq!(
        app.world()
            .get::<SubWindowState>(win)
            .expect("st")
            .display_mode,
        SubWindowDisplayMode::Minimized
    );
    assert_eq!(app.world().get::<Node>(win).expect("n").height, Val::Auto);
    let body_disp = app
        .world_mut()
        .query_filtered::<&Node, With<SubWindowBody>>()
        .single(app.world())
        .expect("body")
        .display;
    assert_eq!(body_disp, Display::None);

    send_click(app.world_mut(), min_btn);
    assert_eq!(
        app.world()
            .get::<SubWindowState>(win)
            .expect("st")
            .display_mode,
        SubWindowDisplayMode::Normal
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("n").height,
        Val::Px(260.0)
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("n").width,
        Val::Px(360.0)
    );

    // 2. Maximize fills boundary; Restore returns exact `(100, 40, 360, 260)`.
    send_click(app.world_mut(), max_btn);
    assert_eq!(
        app.world()
            .get::<SubWindowState>(win)
            .expect("st")
            .display_mode,
        SubWindowDisplayMode::Maximized
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("n").width,
        Val::Percent(100.0)
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("n").height,
        Val::Percent(100.0)
    );

    // Keyboard FocusActivate also toggles restore cleanly.
    app.world_mut()
        .commands()
        .entity(max_btn)
        .trigger(|target| FocusActivate { target });
    app.world_mut().flush();
    let restored = app.world().get::<Node>(win).expect("restored");
    assert_eq!(restored.left, Val::Px(100.0));
    assert_eq!(restored.top, Val::Px(40.0));
    assert_eq!(restored.width, Val::Px(360.0));
    assert_eq!(restored.height, Val::Px(260.0));

    // 3. Resize with UiScale(1.5): +90 window px = +60 UI px; North edge clamps at top = 0.0.
    let se_handle = app
        .world_mut()
        .query::<(Entity, &SubWindowResizeHandle)>()
        .iter(app.world())
        .find_map(|(e, h)| {
            (h.window == win && h.edge == SubWindowResizeEdge::SouthEast).then_some(e)
        })
        .expect("SE handle");
    let n_handle = app
        .world_mut()
        .query::<(Entity, &SubWindowResizeHandle)>()
        .iter(app.world())
        .find_map(|(e, h)| (h.window == win && h.edge == SubWindowResizeEdge::North).then_some(e))
        .expect("N handle");

    send_drag(app.world_mut(), se_handle, Vec2::new(90.0, 45.0));
    assert_eq!(
        app.world().get::<Node>(win).expect("w").width,
        Val::Px(420.0)
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("h").height,
        Val::Px(290.0)
    );

    send_drag(app.world_mut(), n_handle, Vec2::new(0.0, -300.0));
    assert_eq!(
        app.world().get::<Node>(win).expect("top").top,
        Val::Px(0.0),
        "North resize must never push titlebar above y = 0"
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("h").height,
        Val::Px(330.0)
    );

    // Shrinking past min_size clamps strictly at (180, 130).
    send_drag(app.world_mut(), se_handle, Vec2::new(-900.0, -900.0));
    assert_eq!(
        app.world().get::<Node>(win).expect("mw").width,
        Val::Px(180.0)
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("mh").height,
        Val::Px(130.0)
    );

    // 4. Close hides window and emits SubWindowClosed.
    send_click(app.world_mut(), close_btn);
    assert_eq!(
        app.world()
            .get::<SubWindowState>(win)
            .expect("st")
            .display_mode,
        SubWindowDisplayMode::Closed
    );
    assert_eq!(
        app.world().get::<Node>(win).expect("closed").display,
        Display::None
    );
    assert_eq!(app.world().resource::<Messages<SubWindowClosed>>().len(), 1);
}

#[test]
fn split_pane_row_and_column_conserve_flex_grow_on_hidpi_and_restore_skips_dividers() {
    let mut app = App::new();
    app.add_plugins(VutGamePlugin);

    let env = VutEnvironment::default();
    let cam = app.world_mut().spawn_empty().id();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut pane_a = Entity::PLACEHOLDER;
    let mut divider = Entity::PLACEHOLDER;
    let mut pane_b = Entity::PLACEHOLDER;
    let mut split = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        split = SplitPane::new(cam)
            .state_key("vert_split")
            .column()
            .w(Val::Px(400.0))
            .h(Val::Px(600.0))
            .spawn(p, &env);
    });
    app.world_mut().flush();
    app.world_mut()
        .commands()
        .entity(split)
        .with_children(|sp| {
            pane_a = Column::new().flex_grow(1.0).spawn(sp, &env);
            divider = SplitDivider::new()
                .w(Val::Percent(100.0))
                .h(Val::Px(4.0))
                .spawn(sp, &env);
            pane_b = Column::new().flex_grow(1.0).spawn(sp, &env);
        });
    app.world_mut().flush();

    // 2x Retina parent (800x1200 physical = 400x600 logical).
    set_logical_rect(app.world_mut(), split, 0.0, 0.0, 400.0, 600.0, 2.0);

    // Drag vertical column divider down by +150 logical px (25% of 600 -> +0.5 / -0.5 grow).
    send_drag(app.world_mut(), divider, Vec2::new(0.0, 150.0));
    let ga = app.world().get::<Node>(pane_a).expect("a").flex_grow;
    let gd = app.world().get::<Node>(divider).expect("d").flex_grow;
    let gb = app.world().get::<Node>(pane_b).expect("b").flex_grow;
    assert!((ga - 1.5).abs() < 1.0e-3, "expected 1.5, got {ga}");
    assert!((gb - 0.5).abs() < 1.0e-3, "expected 0.5, got {gb}");
    assert!(
        (ga + gb - 2.0).abs() < 1.0e-4,
        "total flex_grow must be conserved"
    );
    assert_eq!(gd, 0.0, "divider must never gain flex_grow");

    // PushSplitPaneState must restore pane_a=0.4 and pane_b=1.6 while leaving divider at 0.0!
    app.world_mut()
        .commands()
        .entity(split)
        .trigger(|target| PushSplitPaneState {
            target,
            key: String::from("vert_split"),
            state: SerializedSplitPane {
                segment_flex_grows: vec![0.4, 1.6],
            },
        });
    app.world_mut().flush();
    assert!((app.world().get::<Node>(pane_a).expect("a").flex_grow - 0.4).abs() < 1.0e-4);
    assert_eq!(
        app.world().get::<Node>(divider).expect("div").flex_grow,
        0.0,
        "PushSplitPaneState must skip SplitDividerState"
    );
    assert!((app.world().get::<Node>(pane_b).expect("b").flex_grow - 1.6).abs() < 1.0e-4);

    // Keyboard ArrowDown on focused SplitDivider adjusts adjacent panes cleanly.
    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(divider);
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::ArrowDown,
        logical_key: Key::ArrowDown,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert!(app.world().get::<Node>(pane_a).expect("a2").flex_grow > 0.42);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HardeningRoute {
    List,
    Item(u32),
    Editor,
}

#[test]
fn split_navigator_live_resize_uiscale_rtl_alt_arrows_guard_result_and_breadcrumb() {
    let mut app = App::new();
    app.add_plugins(VutGamePlugin);
    app.insert_resource(UiScale(1.5));

    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let guard_sig = app.world_mut().spawn(vut::Signal::new(false)).id();
    let mut split_nav = Entity::PLACEHOLDER;
    let mut breadcrumb = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        split_nav = SplitNavigator::with_tabs(
            HardeningRoute::List,
            [HardeningRoute::List],
            |_ctx| BodyText::new("Master").into_screen(),
            move |r: &HardeningRoute, _ctx| match *r {
                HardeningRoute::List => BodyText::new("Empty").into_screen(),
                HardeningRoute::Item(id) => BodyText::new(format!("Item {id}")).into_screen(),
                HardeningRoute::Editor => BodyText::new("Editor")
                    .guard_pop_signal(false, guard_sig)
                    .into_screen(),
            },
        )
        .initial_mode(SplitLayoutMode::SideBySide)
        .master_width_px(280.0)
        .spawn(p, &env);
        breadcrumb = Breadcrumb::new(&["List", "Item", "Editor"])
            .bind_navigator(split_nav)
            .spawn(p, &env);
    });
    app.world_mut().flush();
    assert!(app.world().get_entity(breadcrumb).is_ok());

    // Container 1000 px wide (SideBySide). Drag resize handle by +90 window px at UiScale(1.5) = +60 UI px.
    set_logical_rect(app.world_mut(), split_nav, 0.0, 0.0, 1000.0, 700.0, 2.0);
    let handle = app
        .world_mut()
        .query::<(Entity, &SplitMasterResizeHandle)>()
        .iter(app.world())
        .find_map(|(e, h)| (h.navigator == split_nav).then_some(e))
        .expect("resize handle");
    send_drag(app.world_mut(), handle, Vec2::new(90.0, 0.0));
    let mw = app
        .world()
        .get::<SplitNavigatorHost>(split_nav)
        .expect("sh")
        .master_width_px;
    assert!((mw - 340.0).abs() < 0.1, "expected 340 px, got {mw}");

    // Switch to RTL: dragging left (-60 window px = -40 UI px) widens inline-start Master pane to 380 px!
    app.world_mut().resource_mut::<TextDirectionRes>().0 = TextDirection::Rtl;
    send_drag(app.world_mut(), handle, Vec2::new(-60.0, 0.0));
    let mw_rtl = app
        .world()
        .get::<SplitNavigatorHost>(split_nav)
        .expect("sh")
        .master_width_px;
    assert!(
        (mw_rtl - 380.0).abs() < 0.1,
        "expected 380 px in RTL, got {mw_rtl}"
    );

    // Push Item(7) -> Editor; in RTL, Alt+ArrowRight pops Back to Item(7), Alt+ArrowLeft goes Forward!
    app.world_mut()
        .commands()
        .nav_push(split_nav, HardeningRoute::Item(7));
    app.update();
    app.world_mut()
        .commands()
        .nav_push(split_nav, HardeningRoute::Editor);
    app.update();
    assert_eq!(
        app.world()
            .get::<NavigatorHost>(split_nav)
            .expect("h")
            .depth,
        3
    );

    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.press(KeyCode::AltLeft);
        kb.press(KeyCode::ArrowRight);
    }
    app.update();
    assert_eq!(
        app.world()
            .get::<NavigatorHost>(split_nav)
            .expect("h")
            .depth,
        2,
        "Alt+ArrowRight must navigate Back in RTL"
    );

    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.clear_just_pressed(KeyCode::ArrowRight);
        kb.release(KeyCode::ArrowRight);
        kb.press(KeyCode::ArrowLeft);
    }
    app.update();
    assert_eq!(
        app.world()
            .get::<NavigatorHost>(split_nav)
            .expect("h")
            .depth,
        3,
        "Alt+ArrowLeft must navigate Forward in RTL"
    );
    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.release(KeyCode::AltLeft);
        kb.release(KeyCode::ArrowLeft);
    }

    // Activate pop guard -> normal pop blocked, forced pop succeeds.
    app.world_mut().commands().set_signal(guard_sig, true);
    app.update();
    app.world_mut().commands().nav_pop(split_nav);
    app.update();
    assert_eq!(
        app.world()
            .get::<NavigatorHost>(split_nav)
            .expect("guarded")
            .depth,
        3
    );

    app.world_mut()
        .commands()
        .entity(split_nav)
        .trigger(|navigator| NavigatePopForced { navigator });
    app.update();
    assert_eq!(
        app.world()
            .get::<NavigatorHost>(split_nav)
            .expect("forced")
            .depth,
        2
    );

    // Pop with typed RouteResult<u32> delivers payload cleanly.
    let delivered = std::sync::Arc::new(core::sync::atomic::AtomicU32::new(0));
    let delivered_clone = delivered.clone();
    app.world_mut()
        .entity_mut(split_nav)
        .observe(move |ev: On<'_, '_, RouteResult<u32>>| {
            delivered_clone.store(ev.value, core::sync::atomic::Ordering::Relaxed);
        });
    app.world_mut()
        .commands()
        .nav_pop_with_result(split_nav, 42_u32);
    app.update();
    assert_eq!(delivered.load(core::sync::atomic::Ordering::Relaxed), 42);

    // Collapse container to 420 px -> live switch to Stacked (despawns Master pane slot cleanly).
    set_logical_rect(app.world_mut(), split_nav, 0.0, 0.0, 420.0, 700.0, 2.0);
    app.update();
    let sh_narrow = app
        .world()
        .get::<SplitNavigatorHost>(split_nav)
        .expect("narrow");
    assert_eq!(sh_narrow.breakpoint.mode, SplitLayoutMode::Stacked);
    assert!(sh_narrow.master_slot.is_none());

    // Multi-tab switch isolates tab 1's stack from tab 0.
    app.world_mut().commands().nav_select_tab(split_nav, 1);
    app.update();
    assert_eq!(
        app.world()
            .get::<NavigatorState<HardeningRoute>>(split_nav)
            .expect("ns")
            .active_tab(),
        1
    );
}
