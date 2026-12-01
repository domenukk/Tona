use std::collections::HashMap;

use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId, Wire, WireConnected},
    core::state::{NodeMetadata, TonaRackState},
    ui::{
        editor::{GraphCamera, GraphEditorCanvas, GraphEditorWorld},
        view_map::{NodeViewMap, ViewMapPlugin},
        widgets::{
            cables_3d::{Cable3d, Cables3dPlugin},
            ports::Port,
        },
    },
};

#[test]
fn test_cable_spawns_at_correct_camera_position() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    app.add_plugins(
        DefaultPlugins
            .set(bevy::window::WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                render_creation: bevy::render::settings::RenderCreation::Automatic(Box::new(
                    bevy::render::settings::WgpuSettings {
                        backends: None,
                        ..default()
                    },
                )),
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::winit::WinitPlugin>(),
    );

    // Manual transform propagation system to fix GT=0 issue
    app.add_systems(
        PostUpdate,
        manual_transform_propagation.after(bevy::ui::UiSystems::Layout),
    );

    app.init_asset::<Mesh>();
    app.init_asset::<StandardMaterial>();
    app.init_asset::<ColorMaterial>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.insert_resource(bevy::ui::UiScale(1.0));
    app.init_resource::<Assets<Font>>();
    app.init_resource::<Assets<Image>>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.add_message::<bevy::picking::backend::PointerHits>();

    app.add_plugins(ViewMapPlugin);
    app.add_plugins(Cables3dPlugin);

    // Spawn Mock Window (Headless)
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600), // Use u32 as per compiler hint
            title: "Headless Test".to_string(),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    // Spawn Graph Camera - CHAINED to avoid Bundle tuple issues
    app.world_mut()
        .spawn(Camera2d)
        .insert(Camera {
            order: 0,
            is_active: true,
            viewport: Some(bevy::camera::Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(800, 600),
                depth: 0.0..1.0,
            }),
            ..default()
        })
        .insert(GraphCamera)
        .insert(tonarack::ui::editor::CableCamera)
        .insert(bevy::camera::visibility::RenderLayers::layer(0))
        .insert((Transform::default(), GlobalTransform::default()))
        .insert(Transform::default())
        .insert(Projection::Orthographic(
            OrthographicProjection::default_2d(),
        ));

    // Spawn Editor Canvas & World (Real Hierarchy)
    let world_node = app
        .world_mut()
        .spawn((
            GraphEditorWorld,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Px(800.0), // Use explicit pixels to ensure layout in headless
                height: Val::Px(600.0),
                // flex_grow: 1.0,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    app.world_mut().spawn((
        GraphEditorCanvas,
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    // Fix Camera Target
    let cam_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphCamera>>()
        .single(app.world())
        .unwrap();
    app.world_mut()
        .entity_mut(world_node)
        .insert(bevy::ui::UiTargetCamera(cam_entity));

    // Spawn a Node with Ports
    let n1 = NodeId(uuid::Uuid::new_v4());
    let n2 = NodeId(uuid::Uuid::new_v4());

    {
        let mut state = app.world_mut().resource_mut::<TonaRackState>();
        state.nodes.insert(
            n1.0,
            tonarack::core::state::NodeData {
                name: None,
                position: Vec2::new(50.0, 50.0),
                state: Box::new(()),
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
        state.nodes.insert(
            n2.0,
            tonarack::core::state::NodeData {
                name: None,
                position: Vec2::new(300.0, 300.0),
                state: Box::new(()),
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
    }

    // Helper to spawn a styled node
    let spawn_test_node =
        |app: &mut App, id: NodeId, pos: Vec2, name: &str, is_input: bool| -> Entity {
            // Root
            let root = app
                .world_mut()
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(pos.x),
                        top: Val::Px(pos.y),
                        width: Val::Px(100.0),
                        height: Val::Px(100.0),
                        ..default()
                    },
                    GlobalTransform::from(Transform::from_translation(pos.extend(0.0))),
                    Transform::from_translation(pos.extend(0.0)),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                    id, // Add NodeId component
                    Name::new(name.to_string()),
                    tonarack::ui::widgets::node::NodePortLocations {
                        inputs: if is_input {
                            [("in".to_string(), Vec2::ZERO)].into()
                        } else {
                            HashMap::default()
                        },
                        outputs: if is_input {
                            HashMap::default()
                        } else {
                            [("out".to_string(), Vec2::ZERO)].into()
                        },
                    },
                ))
                .id();

            app.world_mut().entity_mut(world_node).add_child(root);

            // Port
            let port = app
                .world_mut()
                .spawn((
                    Node {
                        width: Val::Px(10.0),
                        height: Val::Px(10.0),
                        margin: UiRect::all(Val::Px(5.0)),
                        ..default()
                    },
                    Port {
                        node_id: id,
                        pin_id: if is_input {
                            "in".to_string()
                        } else {
                            "out".to_string()
                        },
                        data_type: tonarack::audio::graph::DataType::Audio,
                        is_input,
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .id();

            app.world_mut().entity_mut(root).add_child(port);

            // Register in NodeViewMap
            let mut map = app.world_mut().resource_mut::<NodeViewMap>();
            map.node_entities.insert(id, root);

            port
        };

    spawn_test_node(&mut app, n1, Vec2::new(50.0, 50.0), "Node 1", false);
    spawn_test_node(&mut app, n2, Vec2::new(300.0, 300.0), "Node 2", true);

    // Add Wire and send WireConnected message
    let wire = Wire {
        source_node: n1,
        source_pin: "out".to_string(),
        target_node: n2,
        target_pin: "in".to_string(),
    };
    app.world_mut()
        .resource_mut::<AudioGraph>()
        .wires
        .push(wire.clone());
    app.world_mut().write_message(WireConnected(wire));

    // Run Frames
    for _i in 0..10 {
        app.update();
    }

    // Check Transforms via NodeViewMap (AFTER mutable access is done)
    let map = app.world().resource::<NodeViewMap>();
    println!("NodeViewMap: {map:?}");

    let key1 = (n1, "out".to_string());
    if let Some(pos1) = map.port_positions.get(&key1) {
        println!("Port 1 Screen Pos: {pos1:?}");
    } else {
        panic!("Port 1 not found in NodeViewMap");
    }

    let key2 = (n2, "in".to_string());
    if let Some(pos2) = map.port_positions.get(&key2) {
        println!("Port 2 Screen Pos: {pos2:?}");
    } else {
        panic!("Port 2 not found in NodeViewMap");
    }

    // Check Cables
    // NOLINT: Bevy query single() returns Err unless exactly one Cable3d matches; that ECS Err is an expected no-op, not a swallowed error.
    if let Ok((cable, transform)) = app
        .world_mut()
        .query::<(&Cable3d, &Transform)>()
        .single(app.world())
    {
        println!("Cable Transformation: {:?}", transform.translation);

        let seg_start = cable.segments.first().unwrap();
        let seg_end = cable.segments.last().unwrap();

        println!("Cable Start Seg: {seg_start:?}");
        println!("Cable End Seg: {seg_end:?}");

        assert_ne!(*seg_start, Vec3::ZERO, "Cable Start should not be ZERO");
        assert_ne!(*seg_end, Vec3::ZERO, "Cable End should not be ZERO");
    } else {
        panic!(
            "Cable entity not found! (Count: {})",
            app.world_mut()
                .query::<&Cable3d>()
                .iter(app.world())
                .count()
        );
    }
}

type GlobalTransformQuery<'world, 'state> =
    Query<'world, 'state, (Entity, &'static GlobalTransform)>;
type ChildTransformQuery<'world, 'state> = Query<
    'world,
    'state,
    (
        Entity,
        &'static Transform,
        Option<&'static ChildOf>,
        &'static mut GlobalTransform,
    ),
>;

fn manual_transform_propagation(mut params: ParamSet<(GlobalTransformQuery, ChildTransformQuery)>) {
    // Phase 1: Snapshot Parent GTs
    let mut lookup = std::collections::HashMap::new();
    for (e, gt) in params.p0().iter() {
        lookup.insert(e, *gt);
    }

    // Phase 2: Update Child GTs
    for (_entity, transform, parent, mut gt) in &mut params.p1() {
        if let Some(parent) = parent {
            // ChildOf has parent() method
            let parent_entity = parent.parent();
            if let Some(parent_gt) = lookup.get(&parent_entity) {
                let new_gt = parent_gt.mul_transform(*transform);
                if *gt != new_gt {
                    // println!("Propagating to {:?}: {:?} * {:?} = {:?}", entity, parent_gt.translation(), transform.translation, new_gt.translation());
                    *gt = new_gt;
                }
            } else {
                // println!("Parent {:?} not found in lookup for child {:?}", parent_entity, entity);
                *gt = GlobalTransform::from(*transform);
            }
        } else {
            // println!("Entity {:?} has no parent", entity);
            *gt = GlobalTransform::from(*transform);
        }
    }
}
