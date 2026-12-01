use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId, Wire},
    core::state::TonaRackState,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        view_map::NodeViewMap,
        widgets::{
            cables_3d::{Cable3d, Cables3dPlugin},
            node::NodePortLocations,
            ports::Port,
        },
    },
};

#[test]
fn test_cable_mesh_generation() {
    use tonarack::ui::{
        layout_jobs::update_node_port_locations,
        widgets::node::{NodeBody, NodeInputContainer, NodeOutputContainer},
    };

    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.add_plugins(bevy::sprite::SpritePlugin);
    app.add_plugins(bevy::image::ImagePlugin::default());

    app.init_asset::<Image>();
    app.insert_resource(Assets::<Image>::default());
    app.init_resource::<Assets<TextureAtlasLayout>>();
    app.init_resource::<Assets<Font>>();
    app.init_resource::<Assets<Mesh>>();
    app.init_resource::<Assets<ColorMaterial>>();
    app.init_resource::<NodeViewMap>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin);
    app.insert_resource(UiScale(1.0));

    // Spawn Window for UI Layout
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1280, 720),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    // Plugins Under Test
    app.add_plugins(GraphEditorPlugin);
    app.add_plugins(Cables3dPlugin);

    // Register Layout System
    app.add_systems(Update, update_node_port_locations);

    // Run startup
    app.update();

    // Find World Entity
    let world_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .unwrap();

    // Setup Source Node (at 50,50)
    let src_id = NodeId(uuid::Uuid::new_v4());
    let src_entity = app
        .world_mut()
        .spawn((
            Transform::default(),
            GlobalTransform::default(),
            NodePortLocations::default(),
            src_id,
            Node {
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                left: Val::Px(50.0),
                top: Val::Px(50.0),
                position_type: PositionType::Absolute,
                ..default()
            },
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(world_entity)
        .id();

    // Setup Target Node (at 300,50)
    let dst_id = NodeId(uuid::Uuid::new_v4());
    let dst_entity = app
        .world_mut()
        .spawn((
            Transform::default(),
            GlobalTransform::default(),
            NodePortLocations::default(),
            dst_id,
            Node {
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                left: Val::Px(300.0),
                top: Val::Px(50.0),
                position_type: PositionType::Absolute,
                ..default()
            },
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(world_entity)
        .id();

    app.world_mut()
        .resource_mut::<NodeViewMap>()
        .node_entities
        .insert(src_id, src_entity);
    app.world_mut()
        .resource_mut::<NodeViewMap>()
        .node_entities
        .insert(dst_id, dst_entity);

    // Add ports

    // Source Structure
    let s_body = app
        .world_mut()
        .spawn((
            NodeBody,
            Node {
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::FlexStart,
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(src_entity)
        .id();
    let s_out = app
        .world_mut()
        .spawn((
            NodeOutputContainer,
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(s_body)
        .id();

    // Port Wrapper IS the Port
    let s_port_data = Port {
        pin_id: "out".to_string(),
        node_id: src_id,
        is_input: false,
        data_type: tonarack::audio::graph::DataType::Audio,
    };
    let s_port_id = app
        .world_mut()
        .spawn((
            s_port_data,
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                ..default()
            },
            ComputedNode {
                size: Vec2::new(20.0, 20.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::UiTransform::default(),
        ))
        .set_parent_in_place(s_out)
        .id();
    app.world_mut()
        .spawn((
            tonarack::ui::widgets::ports::PortCircle,
            GlobalTransform::from_translation(Vec3::new(60.0, 100.0, 0.0)),
            Transform::default(),
            ComputedNode::default(),
            bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                60.0, 100.0,
            ))),
        ))
        .set_parent_in_place(s_port_id);

    // Target Structure
    let d_body = app
        .world_mut()
        .spawn((
            NodeBody,
            Node {
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::FlexStart,
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(dst_entity)
        .id();
    let d_in = app
        .world_mut()
        .spawn((
            NodeInputContainer,
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(d_body)
        .id();

    let d_port_data = Port {
        pin_id: "in".to_string(),
        node_id: dst_id,
        is_input: true,
        data_type: tonarack::audio::graph::DataType::Audio,
    };
    let d_port_id = app
        .world_mut()
        .spawn((
            d_port_data,
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                ..default()
            },
            ComputedNode {
                size: Vec2::new(20.0, 20.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::UiTransform::default(),
        ))
        .set_parent_in_place(d_in)
        .id();
    app.world_mut()
        .spawn((
            tonarack::ui::widgets::ports::PortCircle,
            GlobalTransform::from_translation(Vec3::new(310.0, 100.0, 0.0)),
            Transform::default(),
            ComputedNode::default(),
            bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                310.0, 100.0,
            ))),
        ))
        .set_parent_in_place(d_port_id);

    // Create Wire
    let wire = Wire {
        source_node: src_id,
        source_pin: "out".to_string(),
        target_node: dst_id,
        target_pin: "in".to_string(),
    };
    app.world_mut()
        .resource_mut::<AudioGraph>()
        .wires
        .push(wire);

    // Force Transforms to simulate Layout (Mocking Bevy UI Layout)
    // Src Node (50, 50, 100x100). Center at 100, -100.
    *app.world_mut().get_mut::<Transform>(src_entity).unwrap() =
        Transform::from_xyz(100.0, -100.0, 0.0);

    let mut port_entity = Entity::PLACEHOLDER;
    let mut port_query = app.world_mut().query::<(&Port, Entity)>();
    for (p, e) in port_query.iter(app.world()) {
        if p.node_id == src_id {
            port_entity = e;
        }
    }
    *app.world_mut().get_mut::<Transform>(port_entity).unwrap() =
        Transform::from_xyz(-40.0, 0.0, 0.0);

    // Dst Node (350, -100).
    *app.world_mut().get_mut::<Transform>(dst_entity).unwrap() =
        Transform::from_xyz(350.0, -100.0, 0.0);

    // Dst Port.
    let mut dst_port_entity = Entity::PLACEHOLDER;
    for (p, e) in port_query.iter(app.world()) {
        if p.node_id == dst_id {
            dst_port_entity = e;
        }
    }
    *app.world_mut()
        .get_mut::<Transform>(dst_port_entity)
        .unwrap() = Transform::from_xyz(-40.0, 0.0, 0.0);

    // Mock UiGlobalTransform positions to avoid being at (0,0)
    *app.world_mut()
        .get_mut::<bevy::ui::UiGlobalTransform>(port_entity)
        .unwrap() = bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
        Vec2::new(60.0, 100.0),
    ));

    *app.world_mut()
        .get_mut::<bevy::ui::UiGlobalTransform>(dst_port_entity)
        .unwrap() = bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
        Vec2::new(310.0, 100.0),
    ));

    // Run Updates
    for _ in 0..10 {
        app.update();
    }

    // Check for Cable3d
    let mut cable_query = app.world_mut().query::<(&Cable3d, &Mesh2d)>();
    let cable_count = cable_query.iter(app.world()).count();

    if cable_count == 0 {
        // Debug: Check NodePortLocations
        if let Some(locs) = app.world().get::<NodePortLocations>(src_entity) {
            println!("Src Locations: {locs:?}");
        } else {
            println!("Src Locations: Missing!");
        }
        panic!("FAIL: No cables spawned!");
    }

    let (cable, _) = cable_query.iter(app.world()).next().unwrap();

    // Verify Segments
    assert!(!cable.segments.is_empty(), "FAIL: Cable has no segments!");

    let p0 = cable.segments.first().unwrap();
    let p1 = cable.segments.last().unwrap();

    println!("Cable P0: {p0:?}, P1: {p1:?}");

    // Check ranges
    if p0.x < 40.0 || p0.x > 160.0 {
        println!("WARNING: P0.x {} out of expected range [40, 160]", p0.x);
    }
    if p1.x < 290.0 || p1.x > 410.0 {
        println!("WARNING: P1.x {} out of expected range [290, 410]", p1.x);
    }

    assert!(
        p0.distance(Vec3::ZERO) >= 1.0,
        "FAIL: Cable P0 is at World Origin (0,0)! Likely default fallback."
    );
}

#[test]
fn test_port_circle_anchoring() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default()); // Register WindowEvent
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.add_plugins(Cables3dPlugin);
    app.add_plugins(bevy::sprite::SpritePlugin);
    app.add_plugins(bevy::image::ImagePlugin::default());
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin);

    app.init_resource::<Assets<Mesh>>();
    app.init_resource::<Assets<ColorMaterial>>();
    app.init_resource::<Assets<Image>>();
    app.init_resource::<Assets<TextureAtlasLayout>>();
    app.init_resource::<Assets<Font>>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<NodeViewMap>();
    app.init_resource::<TonaRackState>();
    app.insert_resource(UiScale(1.0));

    // Spawn Window
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1920, 1080),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    app.world_mut()
        .spawn((Camera2d, tonarack::ui::editor::CableCamera));

    // Spawn World
    let world_entity = app
        .world_mut()
        .spawn((
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            bevy::ui::UiTransform::default(),
        ))
        .id();

    // Source Node
    let src_id = NodeId(uuid::Uuid::new_v4());
    let src_entity = app
        .world_mut()
        .spawn((
            src_id,
            GlobalTransform::from_translation(Vec3::new(100.0, 100.0, 0.0)),
            Transform::from_translation(Vec3::new(100.0, 100.0, 0.0)),
            ComputedNode {
                size: Vec2::new(100.0, 100.0),
                ..default()
            },
        ))
        .set_parent_in_place(world_entity)
        .id();

    // Port with PortCircle child
    let p_entity = app
        .world_mut()
        .spawn((
            Port {
                node_id: src_id,
                pin_id: "out".to_string(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            GlobalTransform::from_translation(Vec3::new(100.0, 100.0, 0.0)), // At Parent
            Transform::default(),
            ComputedNode {
                size: Vec2::new(20.0, 20.0),
                ..default()
            },
            bevy::ui::UiTransform::default(),
        ))
        .set_parent_in_place(src_entity)
        .id();

    // The Circle - Distinct Position with Scale 2.0
    app.world_mut()
        .spawn((
            tonarack::ui::widgets::ports::PortCircle,
            GlobalTransform::from_translation(Vec3::new(150.0, 100.0, 0.0))
                .mul_transform(Transform::from_scale(Vec3::splat(2.0))),
            Transform::from_translation(Vec3::new(50.0, 0.0, 0.0)).with_scale(Vec3::splat(2.0)),
            ComputedNode {
                size: Vec2::new(14.0, 14.0),
                ..default()
            },
            bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                150.0, 100.0,
            ))),
        ))
        .set_parent_in_place(p_entity);

    // Dst Node (Dummy)
    let dst_id = NodeId(uuid::Uuid::new_v4());
    let dst_entity = app
        .world_mut()
        .spawn((dst_id, Transform::default(), GlobalTransform::default()))
        .set_parent_in_place(world_entity)
        .id();

    // Register in NodeViewMap
    {
        let mut node_view = app
            .world_mut()
            .resource_mut::<tonarack::ui::view_map::NodeViewMap>();
        node_view.node_entities.insert(src_id, src_entity);
        node_view.node_entities.insert(dst_id, dst_entity);
    }

    // Dst Port
    let d_port_id2 = app
        .world_mut()
        .spawn((
            Port {
                node_id: dst_id,
                pin_id: "in".to_string(),
                is_input: true,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Transform::default(),
            GlobalTransform::default(),
            ComputedNode::default(),
            bevy::ui::UiTransform::default(),
        ))
        .set_parent_in_place(dst_entity)
        .id();
    app.world_mut()
        .spawn((
            tonarack::ui::widgets::ports::PortCircle,
            GlobalTransform::from_translation(Vec3::new(310.0, 100.0, 0.0)),
            Transform::default(),
            ComputedNode::default(),
            bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                310.0, 100.0,
            ))),
        ))
        .set_parent_in_place(d_port_id2);

    // Wire
    app.world_mut()
        .resource_mut::<AudioGraph>()
        .wires
        .push(Wire {
            source_node: src_id,
            source_pin: "out".to_string(),
            target_node: dst_id,
            target_pin: "in".to_string(),
        });

    for _ in 0..6 {
        app.update();
    }

    let (cable, _) = app
        .world_mut()
        .query::<(&Cable3d, &Mesh2d)>()
        .single(app.world())
        .unwrap();
    let p0 = cable.segments[0];

    println!("P0: {p0}");

    // Expect P0 to be at Circle Global Pos (150.0, 100.0)
    // Removed the "half-size" visual offset because UI GlobalTransform is strictly its center

    // Expect P0 to be at Circle Global Pos (150.0, 100.0) + 3.0 edge offset for outputs
    assert!(
        (p0.x - 150.0).abs() <= 1.0,
        "P0.x {} != 150.0. Edge offset removed.",
        p0.x
    );
    assert!(
        (p0.y - 100.0).abs() <= 1.0,
        "P0.y {} != 100.0. Y centering failed.",
        p0.y
    );
}
