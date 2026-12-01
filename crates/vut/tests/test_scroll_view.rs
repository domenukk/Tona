use bevy::prelude::*;
use vut::{
    Widget,
    builder::Label,
    widgets::scroll_view::{
        ScrollConfig, ScrollContentFrame, ScrollDirection, ScrollState, ScrollView,
    },
};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(vut::persistence::VutPersistencePlugin);
    app
}

fn spawn_widget(app: &mut App, widget: impl Widget) -> Entity {
    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let env = vut::environment::VutEnvironment::default();
    let mut widget_entity = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        widget_entity = widget.spawn(p, &env);
    });

    app.world_mut().flush();
    widget_entity
}

#[test]
fn test_scroll_view_spawns() {
    let mut app = setup_test_app();

    let scroll = ScrollView::new().children((Label::new("Item 1"), Label::new("Item 2")));
    let entity = spawn_widget(&mut app, scroll);

    // ScrollView should have a ScrollState component
    assert!(
        app.world().get::<ScrollState>(entity).is_some(),
        "ScrollView should have ScrollState"
    );

    // Should have children (the inner content frame)
    let children = app.world().get::<Children>(entity).unwrap();
    assert_eq!(
        children.len(),
        1,
        "ScrollView should have 1 child (content frame)"
    );

    // The inner frame should have ScrollContentFrame marker
    let inner = children[0];
    assert!(
        app.world().get::<ScrollContentFrame>(inner).is_some(),
        "Inner node should have ScrollContentFrame marker"
    );

    // The inner frame should contain 2 label children
    let inner_children = app.world().get::<Children>(inner).unwrap();
    assert_eq!(
        inner_children.len(),
        2,
        "Content frame should have 2 children"
    );
}

#[test]
fn test_scroll_state_initialized() {
    let mut app = setup_test_app();

    let scroll = ScrollView::new().children(Label::new("Content"));
    let entity = spawn_widget(&mut app, scroll);

    let state = app.world().get::<ScrollState>(entity).unwrap();
    assert_eq!(state.offset, Vec2::ZERO, "Initial offset should be zero");
    assert_eq!(
        state.velocity,
        Vec2::ZERO,
        "Initial velocity should be zero"
    );
    assert!(!state.is_dragging, "Should not be dragging initially");
}

#[test]
fn test_scroll_config_defaults() {
    let mut app = setup_test_app();

    let scroll = ScrollView::new().children(Label::new("Content"));
    let entity = spawn_widget(&mut app, scroll);

    let config = app.world().get::<ScrollConfig>(entity).unwrap();
    assert!(
        config.enable_inertia,
        "Inertia should be enabled by default"
    );
    assert!(config.enable_spring, "Spring should be enabled by default");
    assert!(
        (config.friction - 0.92).abs() < f32::EPSILON,
        "Default friction should be 0.92"
    );
    assert!(
        (config.spring_k - 15.0).abs() < f32::EPSILON,
        "Default spring_k should be 15.0"
    );
    assert!(
        (config.scroll_speed - 50.0).abs() < f32::EPSILON,
        "Default scroll_speed should be 50.0"
    );
}

#[test]
fn test_scroll_custom_config() {
    let mut app = setup_test_app();

    let custom_config = ScrollConfig {
        enable_inertia: false,
        enable_spring: false,
        friction: 0.85,
        spring_k: 20.0,
        scroll_speed: 100.0,
        snap_size: None,
        direction: ScrollDirection::Vertical,
    };

    let scroll = ScrollView::new()
        .config(custom_config)
        .children(Label::new("Content"));
    let entity = spawn_widget(&mut app, scroll);

    let config = app.world().get::<ScrollConfig>(entity).unwrap();
    assert!(!config.enable_inertia, "Inertia should be disabled");
    assert!(!config.enable_spring, "Spring should be disabled");
    assert!((config.friction - 0.85).abs() < f32::EPSILON);
    assert!((config.spring_k - 20.0).abs() < f32::EPSILON);
    assert!((config.scroll_speed - 100.0).abs() < f32::EPSILON);
}

#[test]
fn test_scroll_view_overflow_clip() {
    let mut app = setup_test_app();

    let scroll = ScrollView::new().children(Label::new("Content"));
    let entity = spawn_widget(&mut app, scroll);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(
        node.overflow,
        Overflow::clip(),
        "ScrollView should clip overflow"
    );
}
