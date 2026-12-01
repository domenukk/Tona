#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::ui::{
        interaction::{GraphInteractions, InteractionState},
        interactions::node::handle_node_drag,
    };
    use vut::Interaction;

    #[test]
    fn test_drag_logic_direction() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<tonarack::ui::context_menu::ContextMenuState>();
        app.init_resource::<tonarack::core::state::TonaRackState>();
        app.init_resource::<tonarack::core::module::ModuleRegistry>();
        app.init_resource::<Time>(); // Required for delta calculations if used?
        app.init_resource::<InteractionState>();

        let node = app
            .world_mut()
            .spawn((
                Node {
                    left: Val::Px(100.0),
                    top: Val::Px(100.0),
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                Interaction::None,
                ViewVisibility::default(),
                tonarack::audio::graph::NodeId::default(),
                tonarack::ui::widgets::node::NodeViewport,
            ))
            .id();

        // Screen-space Y is down, so a negative delta.y should decrease `top` (move node up).
        let mut state = app.world_mut().resource_mut::<InteractionState>();
        state.drag_last_screen_pos = Vec2::new(0.0, 10.0);
        state.cursor_pos = Vec2::new(0.0, 0.0); // Cursor moved UP (screen Y decreased)
        state.zoom_level = 1.0;

        // Initialize Input Resources required by GraphInteractions
        app.init_resource::<ButtonInput<MouseButton>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<Touches>();
        app.add_message::<bevy::input::mouse::MouseMotion>();
        app.add_message::<bevy::input::mouse::MouseWheel>();
        app.add_message::<bevy::input::gestures::PinchGesture>();

        app.add_systems(Update, move |mut params: GraphInteractions| {
            handle_node_drag(&mut params, node);
        });

        app.update();

        let node_ref = app.world().get::<Node>(node).unwrap();
        let top = if let Val::Px(v) = node_ref.top {
            v
        } else {
            0.0
        };

        println!("Initial Top: 100.0");
        println!("Final Top: {top}");

        assert!(
            top < 100.0,
            "Node should move UP (Top decrease) when World Y increases (Mouse Up)"
        );
    }
}
