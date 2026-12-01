use bevy::prelude::*;
use vut::{
    Widget,
    builder::{Label, *},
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
fn test_row_spawns_children() {
    let mut app = setup_test_app();

    let row = Row::new().children((Label::new("A"), Label::new("B"), Label::new("C")));
    let row_entity = spawn_widget(&mut app, row);

    let children = app.world().get::<Children>(row_entity).unwrap();
    assert_eq!(children.len(), 3, "Row should have 3 children");

    // Verify the row's flex direction
    let node = app.world().get::<Node>(row_entity).unwrap();
    assert_eq!(
        node.flex_direction,
        FlexDirection::Row,
        "Row should be FlexDirection::Row"
    );
}

#[test]
fn test_column_spawns_children() {
    let mut app = setup_test_app();

    let col = Column::new().children((Label::new("X"), Label::new("Y")));
    let col_entity = spawn_widget(&mut app, col);

    let children = app.world().get::<Children>(col_entity).unwrap();
    assert_eq!(children.len(), 2, "Column should have 2 children");

    let node = app.world().get::<Node>(col_entity).unwrap();
    assert_eq!(
        node.flex_direction,
        FlexDirection::Column,
        "Column should be FlexDirection::Column"
    );
}

#[test]
fn test_panel_basic() {
    let mut app = setup_test_app();

    let panel = Panel::new();
    let panel_entity = spawn_widget(&mut app, panel);

    // Panel should exist with a Node component
    assert!(
        app.world().get::<Node>(panel_entity).is_some(),
        "Panel should have a Node component"
    );
}

#[test]
fn test_panel_with_children() {
    let mut app = setup_test_app();

    let panel = Panel::new().children((Label::new("child1"), Label::new("child2")));
    let panel_entity = spawn_widget(&mut app, panel);

    let children = app.world().get::<Children>(panel_entity).unwrap();
    assert_eq!(children.len(), 2, "Panel should have 2 children");
}

#[test]
fn test_card_with_slots() {
    let mut app = setup_test_app();

    let card = Card::new()
        .header(Label::new("Title"))
        .bdy(Label::new("Body Content"));
    let card_entity = spawn_widget(&mut app, card);

    // Card should have children (header + body spawned inside)
    let children = app.world().get::<Children>(card_entity).unwrap();
    assert_eq!(
        children.len(),
        2,
        "Card should have header and body children"
    );

    // Card should be a column layout
    let node = app.world().get::<Node>(card_entity).unwrap();
    assert_eq!(
        node.flex_direction,
        FlexDirection::Column,
        "Card should use column layout"
    );
}

#[test]
fn test_label_text() {
    let mut app = setup_test_app();

    let label = Label::new("Hello World");
    let label_entity = spawn_widget(&mut app, label);

    // Label spawns as a Text entity
    let text = app.world().get::<Text>(label_entity).unwrap();
    assert_eq!(text.0, "Hello World", "Label text content should match");
}

#[test]
fn test_label_color() {
    let mut app = setup_test_app();

    let label = Label::new("Colored").color(Color::srgb(1.0, 0.0, 0.0));
    let label_entity = spawn_widget(&mut app, label);

    let text_color = app.world().get::<TextColor>(label_entity).unwrap();
    let srgba = text_color.0.to_srgba();
    assert!((srgba.red - 1.0).abs() < 0.01, "Label should be red");
}

#[test]
fn test_nested_layout() {
    let mut app = setup_test_app();

    // Row inside Column inside Panel
    let layout = Panel::new()
        .children(Column::new().children(Row::new().children((Label::new("a"), Label::new("b")))));

    let panel_entity = spawn_widget(&mut app, layout);

    // Panel -> Column
    let panel_children = app.world().get::<Children>(panel_entity).unwrap();
    assert_eq!(
        panel_children.len(),
        1,
        "Panel should have 1 child (Column)"
    );

    let col_entity = panel_children[0];
    let col_node = app.world().get::<Node>(col_entity).unwrap();
    assert_eq!(col_node.flex_direction, FlexDirection::Column);

    // Column -> Row
    let col_children = app.world().get::<Children>(col_entity).unwrap();
    assert_eq!(col_children.len(), 1, "Column should have 1 child (Row)");

    let row_entity = col_children[0];
    let row_node = app.world().get::<Node>(row_entity).unwrap();
    assert_eq!(row_node.flex_direction, FlexDirection::Row);

    // Row -> 2 Labels
    let row_children = app.world().get::<Children>(row_entity).unwrap();
    assert_eq!(row_children.len(), 2, "Row should have 2 children (Labels)");
}

#[test]
fn test_string_literal_as_widget() {
    let mut app = setup_test_app();

    // &str implements Widget (becomes Label)
    let entity = spawn_widget(&mut app, "hello");

    let text = app.world().get::<Text>(entity).unwrap();
    assert_eq!(text.0, "hello");
}
