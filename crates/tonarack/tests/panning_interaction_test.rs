#[cfg(test)]
mod tests {
    use bevy::{
        input::mouse::{MouseButtonInput, MouseMotion},
        prelude::*,
        window::CursorMoved,
    };
    use tonarack::{
        audio::graph::AudioGraph,
        core::state::TonaRackState,
        ui::{
            editor::{GraphCamera, GraphEditorCanvas, GraphEditorWorld},
            interaction::{
                GraphInteractions, InteractionMode, InteractionState, handle_interactions,
            },
        },
    };
    use vut::Interaction;

    fn setup_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_plugins(bevy::ui::UiPlugin);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Image>();
        app.init_asset::<Mesh>();
        app.init_asset::<Shader>();
        app.init_asset::<TextureAtlasLayout>();
        app.init_asset::<Font>();
        app.add_plugins(bevy::text::TextPlugin);
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::render::camera::CameraPlugin);
        app.add_plugins(bevy::picking::DefaultPickingPlugins);
        app.add_plugins(bevy::window::WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        });

        app.init_resource::<TonaRackState>();
        app.init_resource::<InteractionState>();
        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
        app.init_resource::<ButtonInput<MouseButton>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<Touches>();
        app.init_resource::<bevy::render::texture::ManualTextureViews>();
        app.init_resource::<InteractionState>();

        app.add_message::<CursorMoved>();
        app.add_message::<MouseButtonInput>();
        app.add_message::<MouseMotion>();
        app.add_message::<bevy::input::mouse::MouseWheel>();
        app.add_message::<bevy::input::gestures::PinchGesture>();
        app.add_message::<bevy::window::WindowResized>();

        // Spawn Window
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(800, 600),
                title: "Test".into(),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));

        // Spawn Camera
        app.world_mut().spawn((
            Camera2d,
            Camera::default(),
            Projection::Orthographic(OrthographicProjection::default_2d()),
            Transform::default(),
            GlobalTransform::default(),
            GraphCamera,
        ));

        // Spawn GraphEditorWorld
        app.world_mut().spawn((
            Node::default(),
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        // Spawn GraphEditorCanvas (the background)
        app.world_mut().spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            Interaction::None, // Will be set to Pressed to simulate click
            GraphEditorCanvas,
            Transform::default(),
            GlobalTransform::default(),
        ));

        app
    }

    #[test]
    fn test_prove_panning_is_broken() {
        let mut app = setup_app();

        // 1. Initial State
        app.update();

        // Simulate moving cursor to center of screen
        let window = app
            .world_mut()
            .query::<Entity>()
            .iter(app.world())
            .find(|e| app.world().get::<Window>(*e).is_some())
            .unwrap();
        if let Some(mut win) = app.world_mut().get_mut::<Window>(window) {
            win.set_cursor_position(Some(Vec2::new(400.0, 300.0)));
        }

        // Ensure state is updated with cursor pos
        app.world_mut()
            .resource_mut::<InteractionState>()
            .cursor_pos = Vec2::new(400.0, 300.0);

        // 2. Simulate Click on Canvas
        // Find canvas entity
        let canvas_entity = app
            .world_mut()
            .query_filtered::<Entity, With<GraphEditorCanvas>>()
            .single(app.world())
            .unwrap();

        // Set canvas to Pressed
        *app.world_mut()
            .get_mut::<Interaction>(canvas_entity)
            .unwrap() = Interaction::Pressed;

        // Press Left Mouse Button
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);

        // Run interaction system manually like in interaction_tdd.rs
        // This avoids other systems consuming the 'just_pressed' state
        let mut system_state: bevy::ecs::system::SystemState<(
            GraphInteractions,
            ResMut<AudioGraph>,
        )> = bevy::ecs::system::SystemState::new(app.world_mut());
        let (params, graph) = system_state.get_mut(app.world_mut()).unwrap();
        handle_interactions(params, graph);

        // 3. Check State
        {
            let state = app.world().resource::<InteractionState>();
            println!("Interaction Mode after click: {:?}", state.mode);
            assert_eq!(state.mode, InteractionMode::Panning);
        }

        // 4. Simulate Movement
        // Add MouseMotion event
        app.world_mut().write_message(MouseMotion {
            delta: Vec2::new(10.0, 5.0),
        });

        // Run interaction system again
        {
            let mut system_state: bevy::ecs::system::SystemState<(
                GraphInteractions,
                ResMut<AudioGraph>,
            )> = bevy::ecs::system::SystemState::new(app.world_mut());
            let (params, graph) = system_state.get_mut(app.world_mut()).unwrap();
            handle_interactions(params, graph);
        }

        // 5. Verify World Movement
        // The GraphEditorWorld style (left, top) should have changed
        let world_entity = app
            .world_mut()
            .query_filtered::<Entity, With<GraphEditorWorld>>()
            .single(app.world())
            .unwrap();
        let node_style = app.world().get::<Node>(world_entity).unwrap();

        println!(
            "World Style after move: left={:?}, top={:?}",
            node_style.left, node_style.top
        );

        // handle_graph_pan moves world by delta
        // check_pan_start was called in first run, handle_graph_pan in second run
        assert!(
            matches!(node_style.left, Val::Px(x) if x != 0.0),
            "GraphEditorWorld.left should have moved, but was {:?}",
            node_style.left
        );
        assert!(
            matches!(node_style.top, Val::Px(y) if y != 0.0),
            "GraphEditorWorld.top should have moved, but was {:?}",
            node_style.top
        );
    }
}
