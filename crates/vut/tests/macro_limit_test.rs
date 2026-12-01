use bevy::prelude::*;
use vut::{builder::Label, *};

#[test]
fn test_unbounded_children() {
    let mut app = App::new();
    app.add_plugins(VutPlugin);

    // Spawn layout
    let env = VutEnvironment::new();

    let layout = vut! {
        Row [
            Label("1"), Label("2"), Label("3"), Label("4"), Label("5"),
            Label("6"), Label("7"), Label("8"), Label("9"), Label("10"),
            Label("11"), Label("12"), Label("13"), Label("14"), Label("15")
        ]
    };

    let mut entity_query = app.world_mut().query::<Entity>();
    let count_before = entity_query.iter(app.world()).count();

    let mut commands = app.world_mut().commands();
    let mut root = commands.spawn(Node::default());

    let mut row_entity = None;
    root.with_children(|p| {
        row_entity = Some(layout.spawn(p, &env));
    });

    app.world_mut().flush();

    let row_id = row_entity.unwrap();

    // Verify children count of the row
    let children = app.world().get::<Children>(row_id).unwrap();
    assert_eq!(children.len(), 15);

    // Verify overall entity count increase (1 root, 1 container, 15 children)
    let count_after = entity_query.iter(app.world()).count();
    assert_eq!(count_after - count_before, 17); // root + container + 15 labels
}
