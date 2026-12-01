use bevy::prelude::*;
use vut::{Widget, builder::Panel, style::HasModifier};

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
fn test_width_height() {
    let mut app = setup_test_app();

    let panel = Panel::new().width(200.0).height(100.0);
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.width, Val::Px(200.0), "Width should be 200px");
    assert_eq!(node.height, Val::Px(100.0), "Height should be 100px");
}

#[test]
fn test_padding() {
    let mut app = setup_test_app();

    let panel = Panel::new().pad(10.0);
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.padding, UiRect::all(Val::Px(10.0)));
}

#[test]
fn test_padding_axes() {
    let mut app = setup_test_app();

    let panel = Panel::new().pad_x(8.0).pad_y(16.0);
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.padding.left, Val::Px(8.0));
    assert_eq!(node.padding.right, Val::Px(8.0));
    assert_eq!(node.padding.top, Val::Px(16.0));
    assert_eq!(node.padding.bottom, Val::Px(16.0));
}

#[test]
fn test_margin() {
    let mut app = setup_test_app();

    let panel = Panel::new().marg(5.0);
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.margin, UiRect::all(Val::Px(5.0)));
}

#[test]
fn test_background_color() {
    let mut app = setup_test_app();

    let panel = Panel::new().bg(Color::srgb(1.0, 0.0, 0.0));
    let entity = spawn_widget(&mut app, panel);

    let bg = app.world().get::<BackgroundColor>(entity).unwrap();
    let srgba = bg.0.to_srgba();
    assert!((srgba.red - 1.0).abs() < 0.01, "Background should be red");
    assert!((srgba.green).abs() < 0.01, "Background green should be 0");
}

#[test]
fn test_border() {
    let mut app = setup_test_app();

    let panel = Panel::new().border(UiRect::all(Val::Px(2.0)));
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.border, UiRect::all(Val::Px(2.0)));
}

#[test]
fn test_border_color() {
    let mut app = setup_test_app();

    let panel = Panel::new()
        .border(UiRect::all(Val::Px(1.0)))
        .border_color(Color::srgb(0.0, 1.0, 0.0));
    let entity = spawn_widget(&mut app, panel);

    let bc = app.world().get::<BorderColor>(entity).unwrap();
    let srgba = bc.top.to_srgba();
    assert!((srgba.green - 1.0).abs() < 0.01, "Border should be green");
}

#[test]
fn test_flex_grow() {
    let mut app = setup_test_app();

    let panel = Panel::new().flex_grow(2.0);
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert!(
        (node.flex_grow - 2.0).abs() < f32::EPSILON,
        "flex_grow should be 2.0"
    );
}

#[test]
fn test_modifier_chaining() {
    let mut app = setup_test_app();

    let panel = Panel::new()
        .width(300.0)
        .height(200.0)
        .pad(10.0)
        .marg(5.0)
        .flex_grow(1.0)
        .bg(Color::srgb(0.5, 0.5, 0.5));
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.width, Val::Px(300.0));
    assert_eq!(node.height, Val::Px(200.0));
    assert_eq!(node.padding, UiRect::all(Val::Px(10.0)));
    assert_eq!(node.margin, UiRect::all(Val::Px(5.0)));
    assert!((node.flex_grow - 1.0).abs() < f32::EPSILON);

    let bg = app.world().get::<BackgroundColor>(entity).unwrap();
    let srgba = bg.0.to_srgba();
    assert!((srgba.red - 0.5).abs() < 0.01);
}

#[test]
fn test_absolute_positioning() {
    let mut app = setup_test_app();

    let panel = Panel::new().absolute().left(10.0).top(20.0);
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.position_type, PositionType::Absolute);
    assert_eq!(node.left, Val::Px(10.0));
    assert_eq!(node.top, Val::Px(20.0));
}

#[test]
fn test_val_helpers() {
    use vut::style::{pct, px, vh, vw};
    assert_eq!(px(100.0), Val::Px(100.0));
    assert_eq!(pct(50.0), Val::Percent(50.0));
    assert_eq!(vw(100.0), Val::Vw(100.0));
    assert_eq!(vh(100.0), Val::Vh(100.0));
}

#[test]
fn test_size_shorthand() {
    let mut app = setup_test_app();

    let panel = Panel::new().size(400.0, 300.0);
    let entity = spawn_widget(&mut app, panel);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.width, Val::Px(400.0));
    assert_eq!(node.height, Val::Px(300.0));
}
