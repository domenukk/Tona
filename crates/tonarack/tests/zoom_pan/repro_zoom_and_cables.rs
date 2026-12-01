#[cfg(test)]
mod tests {
    use bevy::{camera::visibility::RenderLayers, prelude::*};
    use tonarack::ui::{
        editor::{CableCamera, GraphCamera},
        widgets::cables_3d::Cables3dPlugin,
    };

    #[test]
    fn test_zoom_sync_and_visibility() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(AssetPlugin::default());
        app.add_plugins(bevy::window::WindowPlugin::default());

        // Needed assets
        app.init_asset::<Mesh>();
        app.init_asset::<ColorMaterial>();
        app.init_asset::<Image>();

        // Init resources
        app.init_resource::<tonarack::audio::graph::AudioGraph>();
        app.init_resource::<tonarack::core::state::TonaRackState>();
        app.init_resource::<tonarack::ui::view_map::NodeViewMap>();
        app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
        app.add_plugins(bevy::gizmos::GizmoPlugin);
        app.insert_resource(bevy::ui::UiScale(1.0));

        app.add_plugins(Cables3dPlugin);
        app.add_systems(PostUpdate, tonarack::ui::editor::sync_cable_camera);

        // Spawn GraphCamera (Mocking what spawn_graph_editor usually does)
        let graph_cam = app
            .world_mut()
            .spawn((
                GraphCamera,
                Camera2d,
                Camera::default(),
                Projection::Orthographic(OrthographicProjection::default_2d()),
                Transform::default(),
                GlobalTransform::default(),
                RenderLayers::layer(0),
            ))
            .id();

        // Spawn CableCamera (Mocking initialization)
        let cable_cam = app
            .world_mut()
            .spawn((
                CableCamera,
                Camera2d,
                Camera {
                    order: 5,
                    ..default()
                },
                Projection::Orthographic(OrthographicProjection::default_2d()),
                Transform::from_translation(Vec3::new(0.0, 0.0, 500.0)),
                GlobalTransform::default(),
                RenderLayers::layer(1),
            ))
            .id();

        // Spawn mock GraphEditorWorld
        app.world_mut().spawn((
            tonarack::ui::editor::GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
        ));

        app.update(); // First update runs sync systems

        // 1. Test Zoom Sync
        // Change GraphCamera Scale
        if let Some(mut proj) = app.world_mut().get_mut::<Projection>(graph_cam)
            && let Projection::Orthographic(ortho) = &mut *proj
        {
            ortho.scale = 0.5; // Zoom In
        }

        app.update(); // Run sync system

        // Verify CableCamera Scale
        let cable_proj = app.world().get::<Projection>(cable_cam).unwrap();

        if let Projection::Orthographic(ortho) = cable_proj {
            assert_eq!(
                ortho.scale, 0.5,
                "CableCamera scale should match GraphCamera scale"
            );
        } else {
            panic!("Expected Orthographic Projection");
        }

        app.world().get::<Camera>(cable_cam).unwrap();

        // This test might be limited regarding "visibility" without rendering,
        // but verifying the Sync is step 1.
    }
}
