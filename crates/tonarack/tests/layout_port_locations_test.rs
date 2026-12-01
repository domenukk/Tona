use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    ui::{
        layout_jobs::update_node_port_locations,
        widgets::{
            node::{NodeBody, NodeInputContainer, NodePortLocations},
            ports::Port,
        },
    },
};
use uuid::Uuid;

#[test]
fn test_layout_port_locations() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.add_systems(Update, update_node_port_locations);

    // Mock Window for DPI (optional, defaults to 1.0)
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1920, 1080),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    // Create a Node Hierarchy
    let node_id = NodeId(Uuid::new_v4());

    let wrapper_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            Port {
                node_id: NodeId(uuid::Uuid::nil()),
                pin_id: "In".to_string(),
                data_type: tonarack::audio::graph::DataType::Audio,
                is_input: true,
            },
        ))
        .id();

    let input_container_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            NodeInputContainer,
            // Children -> Wrapper
        ))
        .add_child(wrapper_entity)
        .id();

    let body_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            NodeBody,
            // Children -> InputContainer
        ))
        .add_child(input_container_entity)
        .id();

    let main_node_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            node_id,
            // Children -> NodeBody
            NodePortLocations::default(),
            ComputedNode::default(),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .add_child(body_entity)
        .id();

    // Run System
    app.update();

    // Check NodePortLocations
    let locations = app
        .world()
        .get::<NodePortLocations>(main_node_entity)
        .unwrap();
    println!("Locations: {locations:?}");

    assert!(
        locations.inputs.contains_key("In"),
        "Should contain input port 'In'"
    );
}
