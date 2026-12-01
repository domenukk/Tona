use bevy::prelude::*;
use tonarack::{
    audio::graph::{DataType, NodeId},
    ui::widgets::ports::{Port, hydrate_ports},
};

#[test]
fn test_port_hydration() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    // Add system
    app.add_systems(Update, hydrate_ports);

    let node_id = NodeId(uuid::Uuid::new_v4());

    // Spawn Hierarchy
    let root = app
        .world_mut()
        .spawn((node_id, Transform::default(), GlobalTransform::default()))
        .id();

    let body = app
        .world_mut()
        .spawn((Transform::default(), GlobalTransform::default()))
        .set_parent_in_place(root)
        .id();

    let port = app
        .world_mut()
        .spawn((
            Port {
                node_id: NodeId(uuid::Uuid::nil()),
                pin_id: "test".to_string(),
                is_input: true,
                data_type: DataType::Audio,
            },
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(body)
        .id();

    // Run system
    app.update();

    // Check
    let p = app.world().get::<Port>(port).unwrap();
    assert_eq!(
        p.node_id, node_id,
        "Port should be hydrated with ancestor NodeId"
    );
}
