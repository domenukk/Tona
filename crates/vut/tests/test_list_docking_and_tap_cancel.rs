//! Integration tests covering `VirtualList` (`scroll_to_index`, keyboard navigation, and legacy
//! negative-offset `ScrollView` recycling), `Docking` (`SplitDivider` and `SubWindow` exclusive
//! `TouchGestureArena` capture), and touch drag-vs-tap cancellation across `ListTile`, `DataTable`,
//! `TreeView`, `MachinedButton`, `RadioGroup`, `Accordion`, and `WidgetEventExt::emit`.

#![forbid(unsafe_code)]

use bevy::{
    input::{
        keyboard::Key,
        touch::{ForceTouch, TouchInput, TouchPhase},
    },
    prelude::*,
};
use bevy_picking::pointer::{Location, PointerId};
use vut::{
    Accordion, AccordionState, DataTable, DataTableColumn, DataTableSelectionChanged,
    DataTableState, FocusManager, ListTile, ListTileActivated, MachinedButton, MachinedButtonState,
    RadioGroup, RadioGroupState, ScrollView, SplitPane, SubWindow, SubWindowHeader,
    TouchGestureArena, TreeItemSpec, TreeView, VutEnvironment, VutGamePlugin, Widget,
    WidgetEventExt,
    builder::Label,
    docking::split_pane::{SplitDivider, SplitDividerState},
    scroll::ScrollState as UnifiedScrollState,
    widgets::{
        modern::{disclosure_and_color::AccordionTargets, navigation_and_data::TreeBranchTargets},
        scroll_view::{ScrollState as WidgetScrollState, ScrollView as WidgetScrollView},
        virtual_list::{VirtualItem, VirtualList, VirtualListSelectionChanged, VirtualListState},
    },
};
use vut_core::PointerIdKey;

#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
struct EmitPing(u32);

fn send_touch(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    app.world_mut().write_message(TouchInput {
        id,
        phase,
        position,
        window: Entity::PLACEHOLDER,
        force: Option::<ForceTouch>::None,
    });
}

fn send_key_press(app: &mut App, key_code: KeyCode, _logical_key: Key) {
    let mut kb = app
        .world_mut()
        .get_resource_or_insert_with(ButtonInput::<KeyCode>::default);
    kb.reset_all();
    kb.press(key_code);
}

const fn pointer_loc(pos: Vec2) -> Location {
    Location {
        target: bevy::camera::NormalizedRenderTarget::None {
            width: 1280,
            height: 720,
        },
        position: pos,
    }
}

fn trigger_click(app: &mut App, entity: Entity, pointer_id: PointerId, pos: Vec2) {
    app.world_mut()
        .entity_mut(entity)
        .trigger(|e| PointerClick {
            entity: e,
            pointer: Pointer::new(pointer_id, pointer_loc(pos)),
            button: PointerButton::Primary,
            count: 1,
            hit: bevy_picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            duration: core::time::Duration::from_millis(50),
        });
    app.world_mut().flush();
}

fn trigger_drag_start(app: &mut App, entity: Entity, pointer_id: PointerId, pos: Vec2) {
    app.world_mut()
        .entity_mut(entity)
        .trigger(|e| PointerDragStart {
            entity: e,
            pointer: Pointer::new(pointer_id, pointer_loc(pos)),
            button: PointerButton::Primary,
            hit: bevy_picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });
    app.world_mut().flush();
}

fn trigger_drag_move(app: &mut App, entity: Entity, pointer_id: PointerId, pos: Vec2, delta: Vec2) {
    app.world_mut().entity_mut(entity).trigger(|e| PointerDrag {
        entity: e,
        pointer: Pointer::new(pointer_id, pointer_loc(pos)),
        button: PointerButton::Primary,
        delta,
        distance: delta.abs(),
    });
    app.world_mut().flush();
}

fn trigger_drag_end(app: &mut App, entity: Entity, pointer_id: PointerId, pos: Vec2) {
    app.world_mut()
        .entity_mut(entity)
        .trigger(|e| PointerDragEnd {
            entity: e,
            pointer: Pointer::new(pointer_id, pointer_loc(pos)),
            button: PointerButton::Primary,
            distance: Vec2::new(40.0, 0.0),
        });
    app.world_mut().flush();
}

fn bound_indices(world: &World, list_ent: Entity) -> Vec<usize> {
    let children = world.get::<Children>(list_ent).expect("list children");
    let mut out: Vec<usize> = children
        .iter()
        .filter_map(|e| world.get::<VirtualItem>(e).map(|v| v.index))
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn virtual_list_scroll_to_index_works_for_fixed_variable_grid_and_negative_legacy_scroll() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    // 1. Variable-extent list inside real negative-offset legacy WidgetScrollView.
    let extents: Vec<f32> = (0..200)
        .map(|i| if i % 2 == 0 { 40.0 } else { 60.0 })
        .collect();
    let mut legacy_scroll = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            legacy_scroll = WidgetScrollView::new()
                .children(
                    VirtualList::new(0, |idx, sp, _| {
                        sp.spawn((Node::default(), Text::new(format!("V{idx}"))))
                            .id()
                    })
                    .variable_extents(extents),
                )
                .spawn(root, &env);
        });
    app.world_mut().flush();

    let mut lq = app.world_mut().query::<(Entity, &mut VirtualListState)>();
    let (var_list, mut st) = lq
        .iter_mut(app.world_mut())
        .next()
        .expect("variable virtual list");
    st.scroll_to_index(120);
    app.world_mut()
        .get_mut::<WidgetScrollState>(legacy_scroll)
        .expect("legacy scroll state")
        .max_depth = Vec2::new(0.0, 9_500.0);
    app.world_mut()
        .get_mut::<WidgetScrollState>(legacy_scroll)
        .expect("legacy scroll state")
        .velocity = Vec2::new(0.0, -500.0);

    app.update();

    let leg_state = app
        .world()
        .get::<WidgetScrollState>(legacy_scroll)
        .expect("legacy scroll state");
    // 60 pairs of (40 + 60) = 6,000 px -> negative offset.y = -6,000.0 and zeroed velocity.
    assert!(
        (leg_state.offset.y - (-6_000.0)).abs() < 1e-3,
        "expected negative legacy offset -6000, got {}",
        leg_state.offset.y
    );
    assert_eq!(leg_state.velocity.y, 0.0);
    let var_bound = bound_indices(app.world(), var_list);
    assert!(
        var_bound.contains(&120),
        "expected variable VirtualList to recycle around index 120 for negative legacy offset, got {:?}",
        &var_bound[..5.min(var_bound.len())]
    );

    // 2. Multi-column fixed-extent grid inside unified ScrollView: scroll_to_index clamps OOB.
    let mut unified_scroll = Entity::PLACEHOLDER;
    let mut grid_list = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            unified_scroll = ScrollView::new().spawn(root, &env);
        });
    app.world_mut().flush();
    app.world_mut()
        .commands()
        .entity(unified_scroll)
        .with_children(|p| {
            grid_list = VirtualList::new(400, |idx, sp, _| {
                sp.spawn((Node::default(), Text::new(format!("G{idx}"))))
                    .id()
            })
            .item_size(80.0, 50.0)
            .columns(4)
            .spawn(p, &env);
        });
    app.world_mut().flush();
    app.world_mut()
        .get_mut::<VirtualListState>(grid_list)
        .expect("grid state")
        .scroll_to_index(999_999);
    app.update();

    // Last item is 399 -> row 99 -> 99 * 50 = 4,950 px.
    let u_state = app
        .world()
        .get::<UnifiedScrollState>(unified_scroll)
        .expect("unified scroll state");
    assert!(
        (u_state.offset_y - 4_950.0).abs() < 1e-3,
        "expected clamped row 99 offset 4950, got {}",
        u_state.offset_y
    );
}

#[test]
fn virtual_list_keyboard_navigation_steps_rows_pages_grid_lanes_and_scrolls_into_view() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let scroller = app
        .world_mut()
        .spawn((
            Node::default(),
            UnifiedScrollState::default(),
            ComputedNode {
                size: Vec2::new(320.0, 200.0),
                inverse_scale_factor: 1.0,
                ..default()
            },
        ))
        .id();

    let mut list_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(scroller)
        .with_children(|p| {
            list_ent = VirtualList::new(200, |idx, sp, _| {
                sp.spawn((Node::default(), Text::new(format!("R{idx}"))))
                    .id()
            })
            .item_size(320.0, 40.0)
            .spawn(p, &env);
        });
    app.world_mut().flush();
    app.update();

    // Focus the VirtualList with focus_visible initially hidden (as if focused via pointer).
    {
        let mut fm = app.world_mut().resource_mut::<FocusManager>();
        fm.focused_entity = Some(list_ent);
        fm.focus_visible = false;
    }

    // First ArrowDown picks index 0 and reveals :focus-visible.
    send_key_press(&mut app, KeyCode::ArrowDown, Key::ArrowDown);
    app.update();
    assert_eq!(
        app.world()
            .get::<VirtualListState>(list_ent)
            .unwrap()
            .focused_index(),
        Some(0)
    );
    assert!(app.world().resource::<FocusManager>().focus_visible);

    // PageDown steps by 200 / 40 = 5 rows -> index 5 (item [200..240] scrolls viewport to 40).
    send_key_press(&mut app, KeyCode::PageDown, Key::PageDown);
    app.update();
    assert_eq!(
        app.world()
            .get::<VirtualListState>(list_ent)
            .unwrap()
            .focused_index(),
        Some(5)
    );
    let scroll_y = app
        .world()
        .get::<UnifiedScrollState>(scroller)
        .unwrap()
        .offset_y;
    assert!(
        (scroll_y - 40.0).abs() < 1e-3,
        "expected minimal scroll to 40.0 for row 5 in 200px viewport, got {scroll_y}"
    );

    // End jumps to 199 and scrolls so bottom edge (200 * 40 = 8000) fits in 200px viewport -> 7800.
    send_key_press(&mut app, KeyCode::End, Key::End);
    app.update();
    assert_eq!(
        app.world()
            .get::<VirtualListState>(list_ent)
            .unwrap()
            .focused_index(),
        Some(199)
    );
    let end_scroll_y = app
        .world()
        .get::<UnifiedScrollState>(scroller)
        .unwrap()
        .offset_y;
    assert!(
        (end_scroll_y - 7_800.0).abs() < 1e-3,
        "expected End scroll 7800.0, got {end_scroll_y}"
    );

    // Home jumps back to 0 and scrolls to 0.0.
    send_key_press(&mut app, KeyCode::Home, Key::Home);
    app.update();
    assert_eq!(
        app.world()
            .get::<VirtualListState>(list_ent)
            .unwrap()
            .focused_index(),
        Some(0)
    );
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroller)
            .unwrap()
            .offset_y,
        0.0
    );

    assert!(
        app.world_mut()
            .resource_mut::<Messages<VirtualListSelectionChanged>>()
            .drain()
            .any(|msg| msg
                == VirtualListSelectionChanged {
                    list: list_ent,
                    index: 0,
                })
    );
}

#[test]
fn docking_split_divider_and_sub_window_claim_touch_gesture_arena() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let cam = app.world_mut().spawn(Camera2d).id();
    let root_id = app.world_mut().spawn(Node::default()).id();
    let mut win_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(root_id)
        .with_children(|root| {
            SplitPane::new(cam)
                .children((Label::new("Left"), SplitDivider::new(), Label::new("Right")))
                .spawn(root, &env);
            win_ent = SubWindow::new("Inspector", root_id)
                .children(Label::new("Body"))
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let divider = {
        let mut q = app.world_mut().query::<(Entity, &SplitDividerState)>();
        q.iter(app.world()).next().expect("split divider").0
    };
    let header = {
        let mut q = app.world_mut().query::<(Entity, &SubWindowHeader)>();
        q.iter(app.world())
            .find_map(|(e, h)| (h.parent_window == win_ent).then_some(e))
            .expect("subwindow header")
    };

    // 1. Touch drag start on SplitDivider claims pointer 41 exclusively in TouchGestureArena.
    trigger_drag_start(
        &mut app,
        divider,
        PointerId::Touch(41),
        Vec2::new(100.0, 100.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(41)),
        Some(divider)
    );
    // While pointer 41 is owned by divider, SubWindow cannot steal it.
    trigger_drag_start(
        &mut app,
        header,
        PointerId::Touch(41),
        Vec2::new(100.0, 100.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(41)),
        Some(divider)
    );
    trigger_drag_end(
        &mut app,
        divider,
        PointerId::Touch(41),
        Vec2::new(140.0, 100.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(41)),
        None
    );

    // 2. Touch drag on SubWindow header claims pointer 42 for the parent SubWindow and releases on end.
    trigger_drag_start(
        &mut app,
        header,
        PointerId::Touch(42),
        Vec2::new(200.0, 40.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(42)),
        Some(win_ent)
    );
    trigger_drag_move(
        &mut app,
        header,
        PointerId::Touch(42),
        Vec2::new(230.0, 55.0),
        Vec2::new(30.0, 15.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(42)),
        Some(win_ent)
    );
    trigger_drag_end(
        &mut app,
        header,
        PointerId::Touch(42),
        Vec2::new(230.0, 55.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(42)),
        None
    );
}

#[test]
fn touch_drag_and_cancel_suppress_accidental_tap_across_list_and_control_widgets() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    app.add_message::<EmitPing>();
    let env = VutEnvironment::default();

    let mut tile_ent = Entity::PLACEHOLDER;
    let mut table_ent = Entity::PLACEHOLDER;
    let mut btn_ent = Entity::PLACEHOLDER;
    let mut radio_ent = Entity::PLACEHOLDER;
    let mut acc_ent = Entity::PLACEHOLDER;
    let mut emit_ent = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            tile_ent = ListTile::new("tile_a", "Row A").spawn(root, &env);
            table_ent = DataTable::new(
                vec![DataTableColumn::text("Name", 1.0)],
                vec![vec!["Alpha".into()], vec!["Beta".into()]],
            )
            .spawn(root, &env);
            TreeView::new(vec![TreeItemSpec::branch(
                "Root",
                vec![TreeItemSpec::leaf("Child")],
            )])
            .spawn(root, &env);
            btn_ent = MachinedButton::new("Engage").spawn(root, &env);
            radio_ent = RadioGroup::new("Choice", &["One", "Two"]).spawn(root, &env);
            acc_ent = Accordion::new("Details").spawn(root, &env);
            emit_ent = Label::new("TapMe").emit(EmitPing(7)).spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let table_row = {
        let table_children = app
            .world()
            .get::<Children>(table_ent)
            .expect("table children");
        let child = table_children.iter().nth(1).expect("table body/row child");
        app.world()
            .get::<Children>(child)
            .and_then(|gc| gc.first().copied())
            .unwrap_or(child)
    };
    let tree_branch_row = {
        let mut q = app.world_mut().query::<(Entity, &TreeBranchTargets)>();
        q.iter(app.world()).next().expect("tree branch").0
    };
    let radio_second_btn = {
        let mut q = app.world_mut().query::<(Entity, &vut::A11yNode)>();
        q.iter(app.world())
            .find_map(|(e, a)| (a.label.as_deref() == Some("Two")).then_some(e))
            .expect("second radio button")
    };
    let acc_header = {
        let mut q = app.world_mut().query::<(Entity, &AccordionTargets)>();
        q.iter(app.world()).next().expect("accordion targets").1.hdr
    };

    // 1. Touch drag > 8 dp slop followed by release -> EVERY widget suppresses the accidental PointerClick!
    send_touch(&mut app, 90, TouchPhase::Started, Vec2::new(100.0, 100.0));
    app.update();
    send_touch(&mut app, 90, TouchPhase::Moved, Vec2::new(100.0, 130.0));
    app.update();
    send_touch(&mut app, 90, TouchPhase::Ended, Vec2::new(100.0, 130.0));
    app.update();

    assert!(
        app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(90))
    );

    let drag_ptr = PointerId::Touch(90);
    let pos = Vec2::new(100.0, 130.0);
    trigger_click(&mut app, tile_ent, drag_ptr, pos);
    trigger_click(&mut app, table_row, drag_ptr, pos);
    trigger_click(&mut app, tree_branch_row, drag_ptr, pos);
    trigger_click(&mut app, btn_ent, drag_ptr, pos);
    trigger_click(&mut app, radio_second_btn, drag_ptr, pos);
    trigger_click(&mut app, acc_header, drag_ptr, pos);
    trigger_click(&mut app, emit_ent, drag_ptr, pos);

    assert!(
        app.world()
            .resource::<Messages<ListTileActivated>>()
            .is_empty(),
        "ListTile must ignore click after touch scroll drag"
    );
    assert!(
        app.world()
            .resource::<Messages<DataTableSelectionChanged>>()
            .is_empty(),
        "DataTable row must ignore click after touch scroll drag"
    );
    assert_eq!(
        app.world()
            .get::<DataTableState>(table_ent)
            .unwrap()
            .selected_rows,
        Vec::<usize>::new()
    );
    assert!(
        !app.world()
            .get::<MachinedButtonState>(btn_ent)
            .unwrap()
            .is_on,
        "MachinedButton must ignore click after touch scroll drag"
    );
    assert_eq!(
        app.world()
            .get::<RadioGroupState>(radio_ent)
            .unwrap()
            .selected_index,
        0,
        "RadioGroup must ignore click after touch scroll drag"
    );
    assert!(
        !app.world().get::<AccordionState>(acc_ent).unwrap().expanded,
        "Accordion must ignore click after touch scroll drag"
    );
    assert!(
        app.world().resource::<Messages<EmitPing>>().is_empty(),
        "WidgetEventExt::emit must ignore click after touch scroll drag"
    );

    // Next frame clears cancelled_taps; a clean touch tap (<= 8 dp) MUST activate all of them!
    send_touch(&mut app, 91, TouchPhase::Started, Vec2::new(100.0, 100.0));
    app.update();
    send_touch(&mut app, 91, TouchPhase::Ended, Vec2::new(102.0, 101.0));
    app.update();

    assert!(
        !app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(91))
    );

    let tap_ptr = PointerId::Touch(91);
    let tap_pos = Vec2::new(102.0, 101.0);
    trigger_click(&mut app, tile_ent, tap_ptr, tap_pos);
    trigger_click(&mut app, table_row, tap_ptr, tap_pos);
    trigger_click(&mut app, btn_ent, tap_ptr, tap_pos);
    trigger_click(&mut app, radio_second_btn, tap_ptr, tap_pos);
    trigger_click(&mut app, acc_header, tap_ptr, tap_pos);
    trigger_click(&mut app, emit_ent, tap_ptr, tap_pos);

    assert_eq!(
        app.world_mut()
            .resource_mut::<Messages<ListTileActivated>>()
            .drain()
            .count(),
        1
    );
    assert_eq!(
        app.world()
            .get::<DataTableState>(table_ent)
            .unwrap()
            .selected_rows,
        vec![0]
    );
    assert!(
        app.world()
            .get::<MachinedButtonState>(btn_ent)
            .unwrap()
            .is_on
    );
    assert_eq!(
        app.world()
            .get::<RadioGroupState>(radio_ent)
            .unwrap()
            .selected_index,
        1
    );
    assert!(app.world().get::<AccordionState>(acc_ent).unwrap().expanded);
    let pings: Vec<EmitPing> = app
        .world_mut()
        .resource_mut::<Messages<EmitPing>>()
        .drain()
        .collect();
    assert_eq!(pings, vec![EmitPing(7)]);

    // Touch Canceled must also suppress PointerClick on the same frame.
    send_touch(&mut app, 92, TouchPhase::Started, Vec2::new(50.0, 50.0));
    app.update();
    send_touch(&mut app, 92, TouchPhase::Canceled, Vec2::new(50.0, 50.0));
    app.update();
    trigger_click(
        &mut app,
        emit_ent,
        PointerId::Touch(92),
        Vec2::new(50.0, 50.0),
    );
    assert!(app.world().resource::<Messages<EmitPing>>().is_empty());

    // Mouse clicks are never suppressed by touch cancellation state.
    trigger_click(&mut app, emit_ent, PointerId::Mouse, Vec2::new(50.0, 50.0));
    assert_eq!(
        app.world_mut()
            .resource_mut::<Messages<EmitPing>>()
            .drain()
            .count(),
        1
    );
}

#[test]
fn cancelled_taps_ttl_survives_one_delayed_frame_isolates_multitouch_and_resets_on_retap() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    app.add_message::<EmitPing>();
    let env = VutEnvironment::default();

    let mut target_a = Entity::PLACEHOLDER;
    let mut target_b = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            target_a = Label::new("A").emit(EmitPing(1)).spawn(root, &env);
            target_b = Label::new("B").emit(EmitPing(2)).spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    // Multi-touch: finger 201 drags past slop while finger 202 performs a clean tap on the same frame.
    send_touch(&mut app, 201, TouchPhase::Started, Vec2::new(10.0, 10.0));
    send_touch(&mut app, 202, TouchPhase::Started, Vec2::new(200.0, 10.0));
    app.update();
    send_touch(&mut app, 201, TouchPhase::Moved, Vec2::new(10.0, 50.0));
    app.update();
    send_touch(&mut app, 201, TouchPhase::Ended, Vec2::new(10.0, 50.0));
    send_touch(&mut app, 202, TouchPhase::Ended, Vec2::new(201.0, 11.0));
    app.update();

    // Frame T: finger 201 is suppressed, finger 202 activates cleanly!
    assert!(
        app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(201))
    );
    assert!(
        !app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(202))
    );
    trigger_click(
        &mut app,
        target_a,
        PointerId::Touch(201),
        Vec2::new(10.0, 50.0),
    );
    trigger_click(
        &mut app,
        target_b,
        PointerId::Touch(202),
        Vec2::new(201.0, 11.0),
    );
    let pings_t: Vec<EmitPing> = app
        .world_mut()
        .resource_mut::<Messages<EmitPing>>()
        .drain()
        .collect();
    assert_eq!(pings_t, vec![EmitPing(2)]);

    // Frame T+1: 1-frame grace TTL still suppresses a deferred PointerClick from finger 201.
    app.update();
    assert!(
        app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(201))
    );
    trigger_click(
        &mut app,
        target_a,
        PointerId::Touch(201),
        Vec2::new(10.0, 50.0),
    );
    assert!(app.world().resource::<Messages<EmitPing>>().is_empty());

    // Frame T+2: TTL expires automatically (zero stale entries retained).
    app.update();
    assert!(
        !app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(201))
    );

    // Same-finger rapid re-tap on frame T+1 after a drag immediately clears cancellation.
    send_touch(&mut app, 203, TouchPhase::Started, Vec2::new(40.0, 40.0));
    app.update();
    send_touch(&mut app, 203, TouchPhase::Moved, Vec2::new(40.0, 80.0));
    app.update();
    send_touch(&mut app, 203, TouchPhase::Ended, Vec2::new(40.0, 80.0));
    app.update();
    assert!(
        app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(203))
    );
    // Immediate new tap with same pointer ID 203 on the next frame:
    send_touch(&mut app, 203, TouchPhase::Started, Vec2::new(40.0, 40.0));
    app.update();
    send_touch(&mut app, 203, TouchPhase::Ended, Vec2::new(41.0, 40.0));
    app.update();
    assert!(
        !app.world()
            .resource::<TouchGestureArena>()
            .was_drag_cancelled(PointerIdKey(203))
    );
    trigger_click(
        &mut app,
        target_a,
        PointerId::Touch(203),
        Vec2::new(41.0, 40.0),
    );
    let retap_pings: Vec<EmitPing> = app
        .world_mut()
        .resource_mut::<Messages<EmitPing>>()
        .drain()
        .collect();
    assert_eq!(retap_pings, vec![EmitPing(1)]);
}

#[test]
fn sub_window_resize_handle_and_draggable_claim_touch_gesture_arena() {
    use vut::drag_drop::DragDropExt;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let root_id = app.world_mut().spawn(Node::default()).id();
    let mut draggable_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(root_id)
        .with_children(|root| {
            SubWindow::new("Resizable", root_id)
                .children(Label::new("Body"))
                .spawn(root, &env);
            draggable_ent = Label::new("Item").draggable(42_u32).spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let resize_handle = {
        let mut q = app
            .world_mut()
            .query::<(Entity, &vut::docking::controls::SubWindowResizeHandle)>();
        q.iter(app.world()).next().expect("resize handle").0
    };

    // Resize handle claims touch pointer 51 and releases cleanly on drag end.
    trigger_drag_start(
        &mut app,
        resize_handle,
        PointerId::Touch(51),
        Vec2::new(300.0, 200.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(51)),
        Some(resize_handle)
    );
    trigger_drag_move(
        &mut app,
        resize_handle,
        PointerId::Touch(51),
        Vec2::new(320.0, 210.0),
        Vec2::new(20.0, 10.0),
    );
    // Draggable cannot steal already-claimed pointer 51.
    trigger_drag_start(
        &mut app,
        draggable_ent,
        PointerId::Touch(51),
        Vec2::new(320.0, 210.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(51)),
        Some(resize_handle)
    );
    trigger_drag_end(
        &mut app,
        resize_handle,
        PointerId::Touch(51),
        Vec2::new(320.0, 210.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(51)),
        None
    );

    // Draggable claims touch pointer 52 and releases cleanly on drag end.
    trigger_drag_start(
        &mut app,
        draggable_ent,
        PointerId::Touch(52),
        Vec2::new(80.0, 80.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(52)),
        Some(draggable_ent)
    );
    trigger_drag_end(
        &mut app,
        draggable_ent,
        PointerId::Touch(52),
        Vec2::new(140.0, 80.0),
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(52)),
        None
    );
}
