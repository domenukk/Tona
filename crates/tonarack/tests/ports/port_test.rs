use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    core::state::NodeMetadata,
    ui::{
        layout_jobs::update_node_port_locations,
        view_map::NodeViewMap,
        widgets::{
            node::{NodeBody, NodeOutputContainer, NodePortLocations},
            ports::Port,
        },
    },
};

#[test]
fn test_port() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: None,
        exit_condition: bevy::window::ExitCondition::DontExit,
        ..default()
    });
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.init_resource::<Assets<Image>>();
    app.init_resource::<Assets<TextureAtlasLayout>>();
    app.init_resource::<Assets<Font>>();
    app.init_resource::<NodeViewMap>();
    app.init_resource::<tonarack::core::state::TonaRackState>();

    app.add_systems(Update, update_node_port_locations);

    let node_id = NodeId(uuid::Uuid::new_v4());
    app.world_mut()
        .resource_mut::<tonarack::core::state::TonaRackState>()
        .nodes
        .insert(
            node_id.0,
            tonarack::core::state::NodeData {
                group_id: None,
                state: Box::new(tonarack::modules::oscillator::OscillatorState::default()), // any state
                position: bevy::math::Vec2::new(0.0, 0.0),
                metadata: NodeMetadata::default(),
                name: None,
            },
        );

    let root = app
        .world_mut()
        .spawn((
            Transform::default(),
            GlobalTransform::default(),
            NodePortLocations::default(),
            node_id,
            Node::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    app.world_mut()
        .resource_mut::<NodeViewMap>()
        .node_entities
        .insert(node_id, root);

    let body = app
        .world_mut()
        .spawn((
            NodeBody,
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(root)
        .id();

    let output_container = app
        .world_mut()
        .spawn((
            NodeOutputContainer,
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(body)
        .id();

    app.world_mut()
        .spawn((
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            Port {
                pin_id: "out_1".to_string(),
                node_id,
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
        ))
        .set_parent_in_place(output_container);

    app.update();

    let mut system_state: bevy::ecs::system::SystemState<Query<&NodePortLocations>> =
        bevy::ecs::system::SystemState::new(app.world_mut());
    let query = system_state.get(app.world_mut()).unwrap();

    let loc = query.get(root).unwrap();
    println!("Locations: {loc:?}");
    assert!(
        !loc.outputs.is_empty(),
        "Expected port locations to be populated"
    );
    assert!(
        loc.outputs.contains_key("out_1"),
        "Expected output port 'out_1' to be located"
    );
}
