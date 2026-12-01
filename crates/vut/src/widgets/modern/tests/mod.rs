//! Comprehensive unit & ECS interaction tests for modern widgets, docking, rich `TextInput`,
//! unified touch scrolling / pull-to-refresh, and `AccessKit` actions.

use accesskit::{Action, ActionData, NodeId, TextPosition, TextSelection};
use bevy::{a11y::ActionRequest, prelude::*};
use vut_core::OklchColor;

use super::*;
use crate::{
    A11yNode, A11yRole, DockArea, DockDropZoneHighlight, PullToRefreshEvent, PullToRefreshPhase,
    PullToRefreshState, ScrollState, ScrollView, SplitDivider, SubWindow, SubWindowControlButton,
    SubWindowDisplayMode, SubWindowResizeEdge, SubWindowState, TextInput, TextInputState,
    TouchGestureMessage, VutClipboard, VutEnvironment, VutPlugin, Widget, WindowZOrderManager,
    docking::controls::apply_window_resize_delta, widgets::text_input::byte_index_from_local_x,
};

fn build_test_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutPlugin));
    app
}

fn ak_req(target: Entity, action: Action, data: Option<ActionData>) -> ActionRequest {
    ActionRequest(accesskit::ActionRequest {
        action,
        target_tree: accesskit::TreeId::ROOT,
        target_node: NodeId(target.to_bits()),
        data,
    })
}

#[test]
fn data_table_sorts_selects_and_virtualizes_rows() {
    let mut app = build_test_app();
    let cols = vec![
        DataTableColumn::text("Name", 2.0),
        DataTableColumn::numeric("Latency", 1.0),
    ];
    let rows = vec![
        vec!["Gamma".into(), "12.5 ms".into()],
        vec!["Alpha".into(), "2.1 ms".into()],
        vec!["Beta".into(), "45.0 ms".into()],
        vec!["Delta".into(), "8.0 ms".into()],
    ];
    let env = VutEnvironment::default();
    let mut table_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            table_ent = DataTable::new(cols, rows)
                .selection_mode(DataTableSelectionMode::Multi)
                .max_visible_rows(2)
                .spawn(p, &env);
        });
    app.update();

    let st_opt = app.world_mut().get_mut::<DataTableState>(table_ent);
    assert!(st_opt.is_some());
    if let Some(mut st) = st_opt {
        st.toggle_sort(1);
        assert_eq!(st.sort_direction, DataTableSortDirection::Ascending);
        assert_eq!(st.sorted_order, vec![1, 3, 0, 2]);
        st.toggle_sort(1);
        assert_eq!(st.sort_direction, DataTableSortDirection::Descending);
        assert_eq!(st.sorted_order, vec![2, 0, 3, 1]);
        assert!(st.toggle_select_row(2));
        assert!(st.toggle_select_row(0));
        assert_eq!(st.selected_rows, vec![0, 2]);
        st.scroll_window(2);
        assert_eq!(st.window_start, 2);
    }
    app.update();
}

#[test]
fn accordion_and_tree_view_respond_to_accesskit_expand_and_collapse() {
    let mut app = build_test_app();
    let env = VutEnvironment::default();
    let mut acc_root = Entity::PLACEHOLDER;
    let mut tree_root = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            acc_root = Accordion::new("Audio Routing")
                .expanded(false)
                .spawn(p, &env);
            tree_root = TreeView::new(vec![TreeItemSpec::branch(
                "Scene",
                vec![TreeItemSpec::leaf("Camera")],
            )])
            .spawn(p, &env);
        });
    app.update();

    let acc_hdr = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<disclosure_and_color::AccordionTargets>>();
        q.iter(app.world()).next()
    };
    let tree_row = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<navigation_and_data::TreeBranchTargets>>();
        q.iter(app.world()).next()
    };
    assert!(acc_hdr.is_some());
    assert!(tree_row.is_some());
    if let (Some(ah), Some(tr)) = (acc_hdr, tree_row) {
        app.world_mut()
            .write_message(ak_req(ah, Action::Expand, None));
        app.world_mut()
            .write_message(ak_req(tr, Action::Collapse, None));
        app.update();
        app.update();

        assert!(
            app.world()
                .get::<AccordionState>(acc_root)
                .is_some_and(|s| s.expanded)
        );
        assert_eq!(
            app.world().get::<A11yNode>(tr).and_then(|a| a.is_expanded),
            Some(false)
        );
    }
    assert!(app.world().get::<A11yNode>(tree_root).is_some());
}

#[test]
fn bottom_sheet_drawer_color_picker_range_slider_and_command_palette_work() {
    let mut app = build_test_app();
    let env = VutEnvironment::default();
    let mut sheet = Entity::PLACEHOLDER;
    let mut drawer = Entity::PLACEHOLDER;
    let mut picker = Entity::PLACEHOLDER;
    let mut range = Entity::PLACEHOLDER;
    let mut palette = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            sheet = BottomSheet::new()
                .title("Options")
                .open(true)
                .spawn(p, &env);
            drawer = Drawer::new(DrawerSide::Start).open(true).spawn(p, &env);
            picker = ColorPicker::new("Tint", OklchColor::new(0.7, 0.14, 210.0)).spawn(p, &env);
            range = RangeSlider::new("Band", 0.0, 100.0, 20.0, 80.0).spawn(p, &env);
            palette = crate::widgets::command_palette::CommandPaletteWidget.spawn(p, &env);
        });
    app.update();

    assert!(
        app.world()
            .get::<BottomSheetState>(sheet)
            .is_some_and(|s| s.open)
    );
    assert!(
        app.world()
            .get::<DrawerState>(drawer)
            .is_some_and(|d| d.open)
    );
    assert!(app.world().get::<ColorPickerState>(picker).is_some());
    assert_eq!(
        app.world().get::<A11yNode>(palette).map(|a| a.role),
        Some(A11yRole::Dialog)
    );

    app.world_mut().write_message(ak_req(
        range,
        Action::SetValue,
        Some(ActionData::NumericValue(30.0)),
    ));
    app.update();
    let rs = app.world().get::<RangeSliderState>(range);
    assert!(rs.is_some_and(|r| (r.low - 30.0).abs() < 1e-3 && (r.high - 80.0).abs() < 1e-3));
}

#[test]
fn subwindow_resize_zorder_controls_and_split_divider_a11y_work() {
    let mut app = build_test_app();
    let env = VutEnvironment::default();
    let boundary = app.world_mut().spawn(Node::default()).id();
    let mut win_a = Entity::PLACEHOLDER;
    let mut dock_ent = Entity::PLACEHOLDER;
    let mut div_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(boundary)
        .with_children(|p| {
            dock_ent = DockArea::new().spawn(p, &env);
            div_ent = SplitDivider::new().spawn(p, &env);
            win_a = SubWindow::new("Inspector", boundary)
                .frosted(true)
                .resizable(true)
                .spawn(p, &env);
        });
    app.update();

    assert_eq!(
        app.world().get::<A11yNode>(win_a).map(|a| a.role),
        Some(A11yRole::Dialog)
    );
    assert_eq!(
        app.world().get::<A11yNode>(div_ent).map(|a| a.role),
        Some(A11yRole::Separator)
    );
    assert!(app.world().get::<DockDropZoneHighlight>(dock_ent).is_some());
    assert_eq!(
        app.world()
            .get::<SubWindowState>(win_a)
            .map(|s| s.display_mode),
        Some(SubWindowDisplayMode::Normal)
    );

    let mut node = Node {
        left: Val::Px(100.0),
        top: Val::Px(80.0),
        width: Val::Px(300.0),
        height: Val::Px(200.0),
        ..default()
    };
    apply_window_resize_delta(
        &mut node,
        Vec2::new(300.0, 200.0),
        Vec2::new(200.0, 120.0),
        SubWindowResizeEdge::SouthEast,
        Vec2::new(-500.0, 50.0),
    );
    assert_eq!(node.width, Val::Px(200.0));
    assert_eq!(node.height, Val::Px(250.0));

    let mut zm = app.world_mut().resource_mut::<WindowZOrderManager>();
    let z1 = zm.next_z();
    let z2 = zm.next_z();
    assert!(z2.0 > z1.0);

    let ctrl_count = app
        .world_mut()
        .query::<&SubWindowControlButton>()
        .iter(app.world())
        .filter(|c| c.window == win_a)
        .count();
    assert_eq!(ctrl_count, 3);
}

#[test]
fn text_input_accesskit_replace_selection_clipboard_and_caret_hit_work() {
    let mut app = build_test_app();
    let env = VutEnvironment::default();
    let mut input_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            input_ent = TextInput::new()
                .placeholder("API Key")
                .initial_value("hello world")
                .password_toggle(true)
                .spawn(p, &env);
        });
    app.update();

    app.world_mut().write_message(ak_req(
        input_ent,
        Action::SetTextSelection,
        Some(ActionData::SetTextSelection(TextSelection {
            anchor: TextPosition {
                node: NodeId(input_ent.to_bits()),
                character_index: 6,
            },
            focus: TextPosition {
                node: NodeId(input_ent.to_bits()),
                character_index: 11,
            },
        })),
    ));
    app.world_mut().write_message(ak_req(
        input_ent,
        Action::ReplaceSelectedText,
        Some(ActionData::Value("VUT".into())),
    ));
    app.update();

    assert_eq!(
        app.world()
            .get::<TextInputState>(input_ent)
            .map(|s| s.value.as_str()),
        Some("hello VUT")
    );

    let mut cb = app.world_mut().resource_mut::<VutClipboard>();
    cb.set_text("copied_token");
    assert_eq!(cb.get_text().as_deref(), Some("copied_token"));

    assert_eq!(byte_index_from_local_x("abcdef", None, 0.0), 0);
    assert!(byte_index_from_local_x("abcdef", None, 24.0) >= 2);
}

#[test]
fn touch_scroll_drives_scroll_view_and_triggers_pull_to_refresh() {
    let mut app = build_test_app();
    let env = VutEnvironment::default();
    let mut scroll_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            scroll_ent = ScrollView::new().spawn(p, &env);
        });
    app.update();
    app.world_mut()
        .entity_mut(scroll_ent)
        .insert(PullToRefreshState::default());
    app.update();

    app.world_mut()
        .write_message(TouchGestureMessage::DragMoved {
            pointer: vut_core::PointerIdKey(1),
            position: Vec2::new(100.0, 200.0),
            delta: Vec2::new(0.0, 80.0),
            vertical: true,
        });
    app.update();
    assert_eq!(
        app.world()
            .get::<PullToRefreshState>(scroll_ent)
            .map(|p| p.phase),
        Some(PullToRefreshPhase::Armed)
    );

    app.world_mut()
        .write_message(TouchGestureMessage::DragEnded {
            pointer: vut_core::PointerIdKey(1),
            position: Vec2::new(100.0, 200.0),
            velocity: Vec2::new(0.0, 40.0),
            vertical: true,
        });
    app.update();

    assert_eq!(
        app.world()
            .get::<PullToRefreshState>(scroll_ent)
            .map(|p| p.phase),
        Some(PullToRefreshPhase::Refreshing)
    );
    assert!(app.world().get::<ScrollState>(scroll_ent).is_some());
    assert!(
        !app.world()
            .resource::<Messages<PullToRefreshEvent>>()
            .is_empty()
    );
}
