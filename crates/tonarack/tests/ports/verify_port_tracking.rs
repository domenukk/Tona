use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        interaction::InteractionState,
        widgets::ports::Port,
    },
};

#[test]
fn test_port_tracking() {
    let mut app = App::new();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_asset::<bevy::text::Font>();
    app.init_asset::<TextureAtlasLayout>();
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::render::camera::CameraPlugin);
    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: Some(bevy::window::Window {
            resolution: bevy::window::WindowResolution::new(1280, 720),
            ..default()
        }),
        exit_condition: bevy::window::ExitCondition::DontExit,
        close_when_requested: false,
        ..default()
    });
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);

    // Manual Asset Init REMOVED (RenderPlugin handles it)

    // Core Logic
    app.add_plugins(GraphEditorPlugin);
    app.add_systems(Update, tonarack::ui::editor::sync_graph_scale);
    // Debug Plugins
    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);

    // Setup Resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<InteractionState>();
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<InteractionState>();

    // Spawn Port
    let node_id = NodeId::default();
    let pin_id = "out".to_string();

    // Run app briefly to init plugins
    app.update();

    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let size = bevy::render::render_resource::Extent3d {
        width: 1280,
        height: 720,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new_fill(
        size,
        bevy::render::render_resource::TextureDimension::D2,
        &[0, 0, 0, 0],
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    // You might need to set texture_descriptor usage if using for render target?
    image.texture_descriptor.usage = bevy::render::render_resource::TextureUsages::RENDER_ATTACHMENT
        | bevy::render::render_resource::TextureUsages::TEXTURE_BINDING;
    images.add(image);

    // Assign Target to GraphCamera
    let graph_camera_entity = app
        .world_mut()
        .query_filtered::<Entity, With<bevy::prelude::Camera>>()
        .iter(app.world())
        .find(|e| {
            app.world()
                .get::<tonarack::ui::editor::GraphCamera>(*e)
                .is_some()
        })
        .unwrap();

    if let Some(mut cam) = app.world_mut().get_mut::<Camera>(graph_camera_entity) {
        cam.clear_color = bevy::camera::ClearColorConfig::Default;
    }

    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1920, 1080)
                .with_scale_factor_override(1.0),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    // Link GraphEditorWorld to Camera
    let world_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .map_err(|e| format!("GraphEditorWorld not found: {e:?}"))
        .unwrap();

    app.world_mut()
        .entity_mut(world_entity)
        .insert(bevy::ui::UiTargetCamera(graph_camera_entity));

    let node_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            ComputedNode::default(),
            Transform::from_xyz(100.0, 100.0, 0.0),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            NodeId::default(), // Required for update_node_view_map? No, but useful
        ))
        .id();

    let port_entity = app
        .world_mut()
        .spawn((
            Port {
                node_id,
                pin_id: pin_id.clone(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Node::default(),
            ComputedNode::default(),
            Transform::from_xyz(10.0, 10.0, 0.0),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    app.world_mut()
        .entity_mut(node_entity)
        .add_child(port_entity);
    app.world_mut()
        .entity_mut(world_entity)
        .add_child(node_entity);

    // Phase 1: Baseline (Zoom 1.0, Pan 0,0)
    app.update();
    app.update();
    app.update(); // Extra updates for layout settling

    let port_pos_1 = {
        let map = app
            .world()
            .resource::<tonarack::ui::view_map::NodeViewMap>();
        *map.port_positions.get(&(node_id, pin_id.clone())).unwrap()
    };

    println!("Base Pos: {port_pos_1:?}");

    // Phase 2: Zoom 2.0
    app.world_mut()
        .resource_mut::<InteractionState>()
        .zoom_level = 2.0;
    app.world_mut().resource_mut::<bevy::ui::UiScale>().0 = 2.0;

    app.update();
    app.update();
    app.update();

    let port_pos_2 = {
        let map = app
            .world()
            .resource::<tonarack::ui::view_map::NodeViewMap>();
        *map.port_positions.get(&(node_id, pin_id.clone())).unwrap()
    };

    // In Bevy 0.14+, UiScale is applied during extraction, so GlobalTransform remains in logical coordinates.
    // Therefore, zoom does NOT affect the GlobalTransform translation of UI nodes!
    assert_eq!(
        port_pos_2, port_pos_1,
        "GlobalTransform should remain in logical coordinates regardless of zoom"
    );

    // However, the camera projection scale SHOULD be updated to reflect the zoom.
    let proj = app.world().get::<Projection>(graph_camera_entity).unwrap();
    if let Projection::Orthographic(ortho) = proj {
        assert_eq!(
            ortho.scale, 0.5,
            "Camera projection should be scaled inversely to zoom"
        );
    } else {
        panic!("Camera is not orthographic");
    }

    // Phase 3: Pan
    {
        let mut style_query = app.world_mut().query::<&mut Node>();
        let mut style = style_query.get_mut(app.world_mut(), world_entity).unwrap();
        style.left = Val::Px(50.0);
        style.top = Val::Px(50.0);
    }

    app.update();
    app.update();

    let port_pos_3 = {
        let map = app
            .world()
            .resource::<tonarack::ui::view_map::NodeViewMap>();
        *map.port_positions.get(&(node_id, pin_id)).unwrap()
    };
    println!("Pan (50,50) Pos: {port_pos_3:?}");

    println!("VERIFICATION SUCCESS: Port tracking executed headless mock without panics.");
}
