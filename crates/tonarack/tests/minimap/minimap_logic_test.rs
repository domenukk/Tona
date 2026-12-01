use bevy::prelude::*;
use tonarack::ui::{
    editor::GraphCamera,
    widgets::{
        minimap::{Minimap, MinimapDot, MinimapViewportRect, update_minimap},
        node::NodeViewport,
    },
};

#[test]
fn test_minimap_logic() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::transform::TransformPlugin); // Needed for GlobalTransform
    app.add_plugins(bevy::window::WindowPlugin::default()); // Needed for Window
    app.init_asset::<Mesh>();

    app.init_asset::<Image>();
    app.init_asset::<Shader>();
    app.init_resource::<Assets<Mesh>>();
    app.init_resource::<Assets<Image>>();
    app.init_resource::<Assets<Shader>>();
    app.init_resource::<UiScale>(); // Needed by update_minimap

    // Register systems
    app.add_systems(Update, update_minimap);

    // Setup minimap
    _ = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(200.0),
                height: Val::Px(150.0),
                ..default()
            },
            Minimap,
            Transform::default(),
            GlobalTransform::default(),
            ComputedNode {
                size: Vec2::new(200.0, 150.0),
                ..default()
            },
        ))
        .id();

    // Spawn Viewport Rect
    app.world_mut()
        .spawn((Node::default(), MinimapViewportRect));

    // Spawn Nodes
    // Node A at 0,0 size 100,100
    app.world_mut().spawn((
        Node {
            width: Val::Px(100.0),
            height: Val::Px(100.0),
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            ..default()
        },
        GlobalTransform::from_translation(Vec3::new(0.0, 0.0, 0.0)),
        ComputedNode {
            size: Vec2::new(100.0, 100.0),
            ..default()
        },
        NodeViewport,
    ));

    // Node B at 900,900 size 100,100
    app.world_mut().spawn((
        Node {
            width: Val::Px(100.0),
            height: Val::Px(100.0),
            left: Val::Px(900.0),
            top: Val::Px(900.0),
            ..default()
        },
        GlobalTransform::from_translation(Vec3::new(900.0, 900.0, 0.0)),
        ComputedNode {
            size: Vec2::new(100.0, 100.0),
            ..default()
        },
        NodeViewport,
    ));

    // Spawn GraphCamera (Manual Components only)
    app.world_mut().spawn((
        // No Camera2d bundle!
        Transform::default(),
        GlobalTransform::default(),
        Projection::Orthographic(OrthographicProjection::default_2d()), // Only component needed by logic
        GraphCamera,
    ));

    // Run app once
    app.update();

    // Verify Minimap Dots
    let mut query = app.world_mut().query::<(&Node, &MinimapDot)>();
    let dots: Vec<&Node> = query.iter(app.world()).map(|(n, _)| n).collect();

    // With uniform 1:1 aspect-ratio scaling, the 2000x2000 square world bounds
    // map into a centered 150x150 square inside the 200x150 minimap (horizontal offset = 25.0px).
    // Node A (norm = 0.25): left = 25.0 + 0.25 * 150 = 62.5, top = 0.25 * 150 = 37.5.
    // Node B (norm = 0.70): left = 25.0 + 0.70 * 150 = 130.0, top = 0.70 * 150 = 105.0.

    let mut found_a = false;
    let mut found_b = false;

    for dot in dots {
        println!("Dot L: {:?}, T: {:?}", dot.left, dot.top);
        if let Val::Px(left) = dot.left {
            if (left - 62.5).abs() < 1.0 {
                found_a = true;
                if let Val::Px(top) = dot.top {
                    assert!((top - 37.5).abs() < 1.0, "Node A Top incorrect: {top}");
                }
            } else if (left - 130.0).abs() < 1.0 {
                found_b = true;
                if let Val::Px(top) = dot.top {
                    assert!((top - 105.0).abs() < 1.0, "Node B Top incorrect: {top}");
                }
            }
        }
    }

    assert!(found_a, "Node A dot not found");
    assert!(found_b, "Node B dot not found");
}
