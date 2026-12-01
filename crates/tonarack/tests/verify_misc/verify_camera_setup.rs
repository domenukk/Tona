#[cfg(test)]
mod tests {
    use bevy::{prelude::*, render::camera::CameraRenderGraph};
    use tonarack::{
        core::state::TonaRackState,
        ui::{
            editor::{CableCamera, GraphCamera, OverlayCamera, spawn_graph_editor},
            view_map::NodeViewMap,
        },
    };

    #[test]
    fn verify_camera_components() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);

        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
        app.init_resource::<NodeViewMap>();
        app.init_resource::<Time>();
        app.init_resource::<TonaRackState>();

        // We need to register components used in queries? No, Entity/Component is built-in.

        app.add_systems(Startup, spawn_graph_editor);

        // Add window for cameras to attach to
        app.world_mut().spawn((
            Window {
                title: "Headless".into(),
                resolution: bevy::window::WindowResolution::new(800, 600),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));

        app.update();

        // Check GraphCamera
        let graph_cam = app
            .world_mut()
            .query_filtered::<Entity, With<GraphCamera>>()
            .single(app.world())
            .unwrap();
        assert!(
            app.world().entity(graph_cam).contains::<Camera>(),
            "GraphCamera missing Camera"
        );
        assert!(
            app.world()
                .entity(graph_cam)
                .contains::<CameraRenderGraph>(),
            "GraphCamera missing CameraRenderGraph"
        );
        assert!(
            app.world().entity(graph_cam).contains::<Transform>(),
            "GraphCamera missing Transform"
        );

        // Check CableCamera
        let cable_cam = app
            .world_mut()
            .query_filtered::<Entity, With<CableCamera>>()
            .single(app.world())
            .unwrap();
        assert!(
            app.world().entity(cable_cam).contains::<Camera>(),
            "CableCamera missing Camera"
        );
        assert!(
            app.world()
                .entity(cable_cam)
                .contains::<CameraRenderGraph>(),
            "CableCamera missing CameraRenderGraph"
        );

        // Check OverlayCamera
        let overlay_cam = app
            .world_mut()
            .query_filtered::<Entity, With<OverlayCamera>>()
            .single(app.world())
            .unwrap();
        assert!(
            app.world().entity(overlay_cam).contains::<Camera>(),
            "OverlayCamera missing Camera"
        );
    }
}
