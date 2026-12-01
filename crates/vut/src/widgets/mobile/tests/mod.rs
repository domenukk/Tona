//! Dedicated unit & ECS interaction tests for all 11 Mobile & Hybrid VUT widgets.

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput},
    },
    prelude::*,
};
use vut_core::{CivilDate, CivilTime, ClockFormat, IconGlyph};

use super::*;
use crate::{
    A11yNode, A11yRole, FocusManager, PullToRefreshPhase, PullToRefreshState, ScrollView,
    TouchGestureMessage, VutA11yToggleExpand, VutEnvironment, VutPlugin, Widget,
    builder::Label as VutLabel,
};

fn build_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutPlugin));
    app
}

#[test]
fn app_bar_list_tile_pull_to_refresh_and_feedback_widgets_spawn_accessible() {
    let mut app = build_app();
    let env = VutEnvironment::default();
    let mut bar_ent = Entity::PLACEHOLDER;
    let mut tile_ent = Entity::PLACEHOLDER;
    let mut scroll_ent = Entity::PLACEHOLDER;
    let mut ptr_bar = Entity::PLACEHOLDER;
    let mut spin_ent = Entity::PLACEHOLDER;
    let mut av_ent = Entity::PLACEHOLDER;
    let mut empty_ent = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            bar_ent = AppBar::new("Settings")
                .subtitle("Device")
                .with_back_button()
                .spawn(p, &env);
            tile_ent = ListTile::new("wifi", "Wi-Fi")
                .subtitle("Connected")
                .icon(IconGlyph::Sliders)
                .trailing(ListTileTrailing::ValueWithChevron("5 GHz".into()))
                .spawn(p, &env);
            scroll_ent = ScrollView::new().spawn(p, &env);
            ptr_bar = PullToRefreshBar::new(scroll_ent).spawn(p, &env);
            spin_ent = Spinner::circular().label("Syncing").spawn(p, &env);
            av_ent = Avatar::new("Ada Lovelace")
                .size(AvatarSize::Lg)
                .status(AvatarStatus::Online)
                .spawn(p, &env);
            empty_ent = EmptyState::new(IconGlyph::Search, "No Results", "Try another query.")
                .spawn(p, &env);
        });
    app.update();
    app.world_mut()
        .entity_mut(scroll_ent)
        .insert(PullToRefreshState {
            phase: PullToRefreshPhase::Refreshing,
            progress: 1.0,
            ..default()
        });
    app.update();

    assert_eq!(
        app.world().get::<A11yNode>(bar_ent).map(|a| a.role),
        Some(A11yRole::Toolbar)
    );
    assert_eq!(
        app.world().get::<A11yNode>(tile_ent).map(|a| a.role),
        Some(A11yRole::Button)
    );
    assert_eq!(
        app.world().get::<Node>(ptr_bar).map(|n| n.display),
        Some(Display::Flex)
    );
    assert!(
        app.world()
            .get::<SpinnerState>(spin_ent)
            .is_some_and(|s| s.active)
    );
    assert_eq!(
        app.world().get::<A11yNode>(av_ent).map(|a| a.role),
        Some(A11yRole::Image)
    );
    assert!(app.world().get::<A11yNode>(empty_ent).is_some());
}

#[test]
fn select_alert_dialog_and_toast_host_lifecycle() {
    let mut app = build_app();
    let env = VutEnvironment::default();
    let mut sel_ent = Entity::PLACEHOLDER;
    let mut dlg_ent = Entity::PLACEHOLDER;
    let mut toast_ent = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            sel_ent = Select::new(
                "Quality",
                vec![
                    SelectOption::new("low", "Low"),
                    SelectOption::new("high", "High"),
                ],
            )
            .searchable(true)
            .spawn(p, &env);
            dlg_ent = AlertDialog::new("Reset Settings", "Restore defaults?")
                .tone(AlertDialogTone::Destructive)
                .open(true)
                .spawn(p, &env);
            toast_ent = ToastHost::new().spawn(p, &env);
        });
    app.update();

    app.world_mut().write_message(VutA11yToggleExpand {
        target: sel_ent,
        expand: true,
    });
    app.update();
    let st_opt = app.world_mut().get_mut::<SelectState>(sel_ent);
    assert!(st_opt.is_some());
    if let Some(mut st) = st_opt {
        assert!(st.open);
        st.filter_query.push_str("hi");
        assert!(!st.matches_filter(0));
        assert!(st.matches_filter(1));
        assert!(st.choose(1).is_some());
        assert!(!st.open);
    }

    assert!(
        app.world()
            .get::<AlertDialogState>(dlg_ent)
            .is_some_and(|d| d.open && d.trap_active)
    );
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Escape,
        logical_key: Key::Escape,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert!(
        app.world()
            .get::<AlertDialogState>(dlg_ent)
            .is_some_and(|d| !d.open && !d.trap_active)
    );

    app.world_mut().resource_mut::<ToastQueue>().push(
        ToastRequest::info("saved", "Saved project")
            .severity(ToastSeverity::Success)
            .with_action("Undo"),
    );
    app.update();
    assert_eq!(
        app.world().get::<Node>(toast_ent).map(|n| n.display),
        Some(Display::Flex)
    );
}

#[test]
fn text_area_search_bar_stepper_carousel_and_date_time_pickers_work() {
    let mut app = build_app();
    let env = VutEnvironment::default();
    let mut area_ent = Entity::PLACEHOLDER;
    let mut search_ent = Entity::PLACEHOLDER;
    let mut step_ent = Entity::PLACEHOLDER;
    let mut car_ent = Entity::PLACEHOLDER;
    let mut date_ent = Entity::PLACEHOLDER;
    let mut time_ent = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            area_ent = TextArea::new("Notes").initial_value("Line1").spawn(p, &env);
            search_ent = SearchBar::new().initial_query("synth").spawn(p, &env);
            step_ent = Stepper::new("Voices", 1.0, 16.0, 4.0)
                .step(2.0)
                .spawn(p, &env);
            car_ent = Carousel::new("Onboarding", 3)
                .pages((
                    VutLabel::new("One"),
                    VutLabel::new("Two"),
                    VutLabel::new("Three"),
                ))
                .spawn(p, &env);
            date_ent = DatePicker::new("Schedule", CivilDate::new(2026, 11, 26)).spawn(p, &env);
            time_ent = TimePicker::new("Alarm", CivilTime::new(9, 30))
                .format(ClockFormat::Hour12)
                .spawn(p, &env);
        });
    app.update();

    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(area_ent);
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Enter,
        logical_key: Key::Enter,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert_eq!(
        app.world()
            .get::<TextAreaState>(area_ent)
            .map(|s| s.value.as_str()),
        Some("Line1\n")
    );

    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(search_ent);
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Escape,
        logical_key: Key::Escape,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert_eq!(
        app.world()
            .get::<SearchBarState>(search_ent)
            .map(|s| s.query.as_str()),
        Some("")
    );

    app.world_mut().write_message(crate::FocusStepValue {
        target: step_ent,
        delta: 2.0,
        fine: false,
    });
    app.update();
    assert!(
        app.world()
            .get::<StepperState>(step_ent)
            .is_some_and(|s| (s.value - 8.0).abs() < 1e-3)
    );

    app.world_mut()
        .write_message(TouchGestureMessage::DragEnded {
            pointer: vut_core::PointerIdKey(2),
            position: Vec2::new(200.0, 300.0),
            velocity: Vec2::new(-300.0, 0.0),
            vertical: false,
        });
    app.update();
    assert_eq!(
        app.world()
            .get::<CarouselState>(car_ent)
            .map(|c| c.active_page),
        Some(1)
    );

    if let Some(mut dp) = app.world_mut().get_mut::<DatePickerState>(date_ent) {
        dp.shift_month(2);
        assert_eq!((dp.view_year, dp.view_month), (2027, 1));
    }
    if let Some(mut tp) = app.world_mut().get_mut::<TimePickerState>(time_ent) {
        tp.time = tp.time.toggle_meridiem();
        assert_eq!(tp.time.format_display(ClockFormat::Hour12), "09:30 PM");
    }
    app.update();
}

#[test]
fn idle_and_steady_toast_host_produce_zero_ecs_churn() {
    use core::time::Duration;

    use crate::ThemedStyle;

    let mut app = build_app();
    let env = VutEnvironment::default();
    let mut toast_ent = Entity::PLACEHOLDER;
    let mut spawned = Vec::new();

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            toast_ent = ToastHost::new().spawn(p, &env);
            spawned.push(
                Select::new(
                    "Preset",
                    vec![
                        SelectOption::new("a", "Alpha"),
                        SelectOption::new("b", "Beta"),
                    ],
                )
                .spawn(p, &env),
            );
            spawned.push(
                AlertDialog::new("Notice", "Ready")
                    .open(false)
                    .spawn(p, &env),
            );
            spawned.push(DatePicker::new("Date", CivilDate::new(2026, 11, 26)).spawn(p, &env));
            spawned.push(TimePicker::new("Time", CivilTime::new(14, 15)).spawn(p, &env));
        });
    assert_eq!(spawned.len(), 4);
    for _ in 0..3 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
    }

    for _ in 0..6 {
        app.world_mut().clear_trackers();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
        let w = app.world_mut();
        assert_eq!(w.query_filtered::<(), Changed<Node>>().iter(w).count(), 0);
        assert_eq!(
            w.query_filtered::<(), Changed<ThemedStyle>>()
                .iter(w)
                .count(),
            0
        );
        assert_eq!(
            w.query_filtered::<(), Changed<A11yNode>>().iter(w).count(),
            0
        );
    }

    let mut toast_req = ToastRequest::info("sync", "Cloud synced");
    toast_req.duration_secs = 4.0;
    app.world_mut().resource_mut::<ToastQueue>().push(toast_req);
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();
    assert_eq!(
        app.world().get::<Node>(toast_ent).map(|n| n.display),
        Some(Display::Flex)
    );
    for _ in 0..6 {
        app.world_mut().clear_trackers();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
        let w = app.world_mut();
        assert_eq!(w.query_filtered::<(), Changed<Node>>().iter(w).count(), 0);
        assert_eq!(
            w.query_filtered::<(), Changed<ThemedStyle>>()
                .iter(w)
                .count(),
            0
        );
        assert_eq!(
            w.query_filtered::<(), Changed<A11yNode>>().iter(w).count(),
            0
        );
    }
}
