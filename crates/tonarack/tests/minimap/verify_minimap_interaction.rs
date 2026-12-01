use bevy::prelude::*;
use tonarack::ui::{
    editor::{GraphCamera, GraphEditorWorld},
    widgets::{minimap::Minimap, node::NodeViewport},
};
use vut::Interaction;

// Minimal Plugin to setup hierarchy and UI
struct TestSetupPlugin;
impl Plugin for TestSetupPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MinimalPlugins);
        app.add_plugins(TransformPlugin);
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::asset::AssetPlugin::default());

        app.init_asset::<Shader>();
        app.init_asset::<Image>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<ColorMaterial>>();
        app.init_resource::<Assets<TextureAtlasLayout>>();
        app.init_resource::<Assets<Font>>();
        app.init_resource::<UiScale>();
        app.add_plugins(bevy::text::TextPlugin);

        // Use DefaultPickingPlugins for interaction/hover if used internally
        app.add_plugins(bevy::picking::DefaultPickingPlugins);

        app.add_plugins(bevy::ui::UiPlugin);

        // Register WindowEvent message for Picking
        app.add_message::<bevy::window::WindowEvent>();
    }
}

fn force_minimap_pressed(mut query: Query<&mut Interaction, With<Minimap>>) {
    for mut interaction in &mut query {
        *interaction = Interaction::Pressed;
    }
}

#[test]
fn verify_minimap_interaction_panning() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(TestSetupPlugin);

    // Systems
    app.add_systems(
        PostUpdate,
        (
            tonarack::ui::editor::sync_world_transform_from_style
                .before(bevy::transform::TransformSystems::Propagate),
            tonarack::ui::widgets::minimap::update_minimap
                .after(bevy::transform::TransformSystems::Propagate),
            // Force Interaction to Pressed to bypass Picking/UiPlugin reset
            force_minimap_pressed
                .before(tonarack::ui::widgets::minimap::handle_minimap_interaction),
            tonarack::ui::widgets::minimap::handle_minimap_interaction
                .after(tonarack::ui::widgets::minimap::update_minimap),
        ),
    );

    // 1. Spawn Window and Camera
    let window_id = app
        .world_mut()
        .spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(1280, 720),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ))
        .id();

    // Spawn Camera (needed for GraphCamera query in update_minimap)
    let projection = OrthographicProjection {
        scale: 1.0,
        ..OrthographicProjection::default_2d()
    };

    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        Projection::Orthographic(projection),
        Transform::default(),
        GlobalTransform::default(),
        GraphCamera,
        bevy::ui::IsDefaultUiCamera,
    ));

    // 2. Setup World Hierarchy
    // GraphEditorWorld -> Node -> NodeViewport
    let world_id = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0), // Start at 0,0
                top: Val::Px(0.0),
                ..default()
            },
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
        ))
        .id();

    // Define Bounds (0,0) to (1000, 1000) using static nodes
    // Top-Left
    let top_node = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                ..default()
            },
            NodeViewport,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .id();
    app.world_mut().entity_mut(world_id).add_child(top_node);

    // Bottom-Right
    let bottom_node = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(900.0), // 900 + 100 width = 1000 max
                top: Val::Px(900.0),  // 900 + 100 height = 1000 max
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                ..default()
            },
            NodeViewport,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .id();
    app.world_mut().entity_mut(world_id).add_child(bottom_node);

    // 3. Spawn Minimap
    // Size 200x200 for easy math
    let minimap_id = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Px(200.0),
                height: Val::Px(200.0),
                right: Val::Px(0.0), // Stick to bottom right
                bottom: Val::Px(0.0),
                ..default()
            },
            Minimap,
            Interaction::None, // Start with None
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
        ))
        .id();

    // 4. Update to settle layout
    app.update();
    app.update();

    // Verify initial layout of Minimap
    let minimap_gt = *app.world().get::<GlobalTransform>(minimap_id).unwrap();
    println!("Minimap GlobalTransform: {minimap_gt:?}");

    // 5. Simulate Click
    // We want to click center of Minimap.
    let click_pos = minimap_gt.translation().truncate();

    // Set Window Cursor using setter
    if let Some(mut window) = app.world_mut().get_mut::<Window>(window_id) {
        window.set_cursor_position(Some(click_pos));
    }

    // Set Interaction
    if let Some(mut interaction) = app.world_mut().get_mut::<Interaction>(minimap_id) {
        *interaction = Interaction::Pressed;
    }

    // Capture initial World Position
    let initial_world_style = app.world().get::<Node>(world_id).unwrap().clone();

    // Run Update (handle_minimap_interaction)
    app.update();

    // Check World Position
    let new_world_style = app.world().get::<Node>(world_id).unwrap();

    println!(
        "Initial World Style: {:?}, {:?}",
        initial_world_style.left, initial_world_style.top
    );
    println!(
        "New World Style: {:?}, {:?}",
        new_world_style.left, new_world_style.top
    );

    let left_val = if let Val::Px(v) = new_world_style.left {
        v
    } else {
        0.0
    };
    let top_val = if let Val::Px(v) = new_world_style.top {
        v
    } else {
        0.0
    };

    // Expectation:
    // It shouldn't be 0,0 anymore.
    assert!(
        left_val.abs() > 0.1 || top_val.abs() > 0.1,
        "World should have moved after minimap click"
    );
}
