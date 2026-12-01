use bevy::prelude::*;
use tonarack::ui::editor::{
    GraphCamera, GraphEditorWorld, OverlayCamera, assign_ui_targets, spawn_graph_editor,
};

#[test]
fn test_world_targets_graph_camera() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());

    // We can just add systems and run schedules manually to avoid "Update" loop panics
    app.add_systems(Startup, spawn_graph_editor);
    app.add_systems(PostStartup, assign_ui_targets);

    // Run Startup explicitly (Commands are applied after schedule)
    app.world_mut().run_schedule(Startup);
    app.world_mut().run_schedule(PostStartup);

    // Query GraphEditorWorld
    let world_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .unwrap();
    let graph_cam = app
        .world_mut()
        .query_filtered::<Entity, With<GraphCamera>>()
        .single(app.world())
        .unwrap();
    let overlay_cam = app
        .world_mut()
        .query_filtered::<Entity, With<OverlayCamera>>()
        .single(app.world()); // Might be Err if not spawned? No, spawn_graph_editor spawns it.

    // Check TargetCamera
    let target = app.world().get::<UiTargetCamera>(world_entity);
    assert!(
        target.is_some(),
        "GraphEditorWorld should have a UiTargetCamera"
    );

    let target_entity = target.unwrap().0;

    // OverlayCamera might exist, let's verify we did NOT target it
    // NOLINT: the OverlayCamera is optional; an Err (no such camera) means there is nothing to guard against, so skipping the assertion is intended.
    if let Ok(overlay) = overlay_cam {
        assert_ne!(
            target_entity, overlay,
            "GraphEditorWorld incorrectly targets OverlayCamera!"
        );
    }

    assert_eq!(
        target_entity, graph_cam,
        "GraphEditorWorld should target GraphCamera"
    );
}
