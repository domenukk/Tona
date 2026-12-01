use bevy::prelude::*;
use vut::{
    HasModifier, Widget,
    builder::{Label, *},
    signals::Signal,
    vut,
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
fn test_vut_macro_widget_only() {
    let mut app = setup_test_app();

    let widget = vut!(Label("test"));
    let entity = spawn_widget(&mut app, widget);

    let text = app.world().get::<Text>(entity).unwrap();
    assert_eq!(text.0, "test");
}

#[test]
fn test_vut_macro_with_modifiers() {
    let mut app = setup_test_app();

    let widget = vut!(Panel {
        width: 100.0,
        height: 50.0
    });
    let entity = spawn_widget(&mut app, widget);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.width, Val::Px(100.0));
    assert_eq!(node.height, Val::Px(50.0));
}

#[test]
fn test_vut_macro_with_children() {
    let mut app = setup_test_app();

    let widget = vut!(Column [Label("a"), Label("b")]);
    let entity = spawn_widget(&mut app, widget);

    let children = app.world().get::<Children>(entity).unwrap();
    assert_eq!(
        children.len(),
        2,
        "Column should have 2 children from macro"
    );
}

#[test]
fn test_vut_macro_full() {
    // Widget(args) { modifiers } [ children ]
    let mut app = setup_test_app();

    let widget = vut!(Panel { width: 200.0 }[Label("inside")]);
    let entity = spawn_widget(&mut app, widget);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.width, Val::Px(200.0));

    let children = app.world().get::<Children>(entity).unwrap();
    assert_eq!(children.len(), 1, "Panel should have 1 child");
}

#[test]
fn test_vut_macro_if_else() {
    let mut app = setup_test_app();

    let sig = app.world_mut().spawn(Signal::new(true)).id();

    let widget = vut!(IfElse(sig) [Label("yes"), Label("no")]);
    let entity = spawn_widget(&mut app, widget);

    // IfElse container should have ConditionalBranch component
    let branch = app.world().get::<vut::ConditionalBranch>(entity).unwrap();
    assert_eq!(branch.condition_entity, sig);
    assert!(branch.false_child.is_some());
}

#[test]
fn test_vut_macro_if_only() {
    let mut app = setup_test_app();

    let sig = app.world_mut().spawn(Signal::new(false)).id();

    let widget = vut!(If(sig)[Label("conditional")]);
    let entity = spawn_widget(&mut app, widget);

    // VUT v3 zero-wrapper `If`: attaches `ConditionalVisibility` directly on the target widget
    // without spawning an extra `IfElseContainer` or hidden `NilWidget`.
    let vis = app
        .world()
        .get::<vut::ConditionalVisibility>(entity)
        .expect("If must attach ConditionalVisibility directly to target entity");
    assert_eq!(vis.condition_entity, sig);
    assert!(
        app.world().get::<Text>(entity).is_some(),
        "If must return the inner Label entity directly with zero wrapper"
    );
}

#[test]
fn test_vut_macro_naked_list() {
    let mut app = setup_test_app();

    // Naked list should create a Cons chain
    let widget_tuple = vut!([Label("a"), Label("b")]);
    // Spawn using WidgetTuple::spawn_all
    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let env = vut::environment::VutEnvironment::default();

    app.world_mut().commands().entity(root).with_children(|p| {
        use vut::widget::WidgetTuple;
        widget_tuple.spawn_all(p, &env);
    });

    app.world_mut().flush();

    let children = app.world().get::<Children>(root).unwrap();
    assert_eq!(children.len(), 2, "Naked list should spawn 2 children");
}

#[test]
fn test_vut_macro_string_literal() {
    let mut app = setup_test_app();

    // String literals become Labels via Widget impl for &str
    let entity = spawn_widget(&mut app, "hello macro");

    let text = app.world().get::<Text>(entity).unwrap();
    assert_eq!(text.0, "hello macro");
}

#[test]
fn test_vut_macro_row_with_modifiers_and_children() {
    let mut app = setup_test_app();

    let widget = vut!(Row { pad: 5.0 } [Label("x"), Label("y"), Label("z")]);
    let entity = spawn_widget(&mut app, widget);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.padding, UiRect::all(Val::Px(5.0)));
    assert_eq!(node.flex_direction, FlexDirection::Row);

    let children = app.world().get::<Children>(entity).unwrap();
    assert_eq!(children.len(), 3);
}

#[test]
fn test_vut_macro_empty_widget() {
    let mut app = setup_test_app();

    let widget = vut!(Panel);
    let entity = spawn_widget(&mut app, widget);

    assert!(app.world().get::<Node>(entity).is_some());
}

#[test]
fn test_vut_macro_nested() {
    let mut app = setup_test_app();

    let widget = vut!(Column [
        Row [Label("a"), Label("b")],
        Row [Label("c"), Label("d")]
    ]);
    let entity = spawn_widget(&mut app, widget);

    let children_vec: Vec<Entity> = app.world().get::<Children>(entity).unwrap().to_vec();
    assert_eq!(children_vec.len(), 2, "Column should have 2 Row children");

    for child in children_vec {
        let grandchildren = app.world().get::<Children>(child).unwrap();
        assert_eq!(grandchildren.len(), 2, "Each Row should have 2 Labels");
    }
}
