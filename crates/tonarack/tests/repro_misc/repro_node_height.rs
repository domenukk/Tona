#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::ui::widgets::node::{
        NodeBody, NodeContent, NodeInputContainer, NodeOutputContainer,
    };

    #[test]
    fn test_node_height_expands_to_fit_content() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(bevy::window::WindowPlugin::default());

        app.init_asset::<Shader>();
        app.init_asset::<Image>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<ColorMaterial>>();
        app.init_resource::<Assets<TextureAtlasLayout>>();
        app.init_asset::<Font>();

        app.init_resource::<bevy::ui::UiScale>();

        app.add_plugins(bevy::text::TextPlugin);
        app.add_plugins(bevy::picking::DefaultPickingPlugins);
        app.add_plugins(bevy::ui::UiPlugin);

        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(1920, 1080),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));
        app.world_mut()
            .spawn((Camera2d, Camera::default(), bevy::ui::IsDefaultUiCamera));

        // Spawn Node Hierarchy manually to represent a node

        let root = app
            .world_mut()
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Auto,
                    min_width: Val::Px(150.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
            ))
            .id();

        // Header
        let header = app
            .world_mut()
            .spawn((
                Node {
                    height: Val::Px(24.0),
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
            ))
            .id();

        // Body
        let body = app
            .world_mut()
            .spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    flex_grow: 1.0,
                    column_gap: Val::Px(4.0),
                    padding: UiRect::all(Val::Px(4.0)),
                    ..default()
                },
                NodeBody,
                Transform::default(),
                GlobalTransform::default(),
            ))
            .id();

        // Input Container (empty but configured like spawn_node_shell)
        let input_container = app
            .world_mut()
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(0.0)),
                    align_items: AlignItems::FlexStart,
                    min_width: Val::Px(32.0),
                    ..default()
                },
                NodeInputContainer,
            ))
            .id();

        let _font: Handle<Font> = app
            .world()
            .resource::<AssetServer>()
            .load("fonts/FiraMono-Medium.ttf");

        // Content (Tall via Text)
        let content = app
            .world_mut()
            .spawn((
                Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                NodeContent,
            ))
            .with_children(|parent| {
                parent.spawn(Node {
                    height: Val::Px(200.0),
                    width: Val::Px(50.0),
                    ..default()
                });
            })
            .id();

        // Output Container (empty)
        let output_container = app
            .world_mut()
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(0.0)),
                    min_width: Val::Px(32.0),
                    ..default()
                },
                NodeOutputContainer,
            ))
            .id();

        app.world_mut().entity_mut(body).add_child(input_container);
        app.world_mut().entity_mut(body).add_child(content);
        app.world_mut().entity_mut(body).add_child(output_container);

        app.world_mut().entity_mut(root).add_child(header);
        app.world_mut().entity_mut(root).add_child(body);

        app.add_systems(
            PostUpdate,
            tonarack::ui::editor::sync_world_transform_from_style,
        );

        for _ in 0..10 {
            app.update();
        }

        let node_gt = app
            .world()
            .get::<GlobalTransform>(root)
            .unwrap()
            .translation()
            .truncate();
        let body_gt = app
            .world()
            .get::<GlobalTransform>(body)
            .unwrap()
            .translation()
            .truncate();

        let node_computed = app.world().get::<ComputedNode>(root).unwrap().size();
        let body_computed = app.world().get::<ComputedNode>(body).unwrap().size();

        println!("Node GT: {node_gt:?}, Size: {node_computed:?}");
        println!("Body GT: {body_gt:?}, Size: {body_computed:?}");

        // Check for bounds visual clipping
        // Node's true bottom in global space:
        let node_bottom = node_gt.y - node_computed.y / 2.0;
        let body_bottom = body_gt.y - body_computed.y / 2.0;

        // Ensure the body does not visually fall outside the node's bounds!
        assert!(
            body_bottom >= node_bottom - 1.0,
            "Body visually clips out of Node. Body bottom: {body_bottom}, Node bottom: {node_bottom}"
        );
    }
}
