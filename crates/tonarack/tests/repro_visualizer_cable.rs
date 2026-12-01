use bevy::prelude::*;
use tonarack::{
    audio::graph::AudioGraph,
    core::module::ModuleRegistry,
    ui::{library::Preset, widgets::cables_3d::Cable3d},
};

#[test]
fn test_visualizer_cable_present() {
    // SAFETY: Setting environment variables before any other threads are spawned is safe in tests.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut app = tonarack::create_app(false);
    app.init_asset::<tonarack::ui::materials::WaveformMaterial>();
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<tonarack::ui::sync::AnimatedParameterValues>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(tonarack::ui::widgets::cables_3d::Cables3dPlugin);

    // Apply state to world in a startup system
    app.add_systems(
        Startup,
        move |mut commands: Commands,
              mut current_state: ResMut<tonarack::core::state::TonaRackState>,
              mut graph: ResMut<AudioGraph>,
              asset_server: Res<AssetServer>,
              registry: Res<ModuleRegistry>| {
            commands.spawn((
                Camera::default(),
                GlobalTransform::default(),
                tonarack::ui::editor::CableCamera,
            ));
            let preset = Preset::EurorackVibes;
            let state = preset.build_state(&registry);
            tonarack::ui::ui_actions::apply_state_to_world(
                &mut commands,
                &asset_server,
                &registry,
                &mut graph,
                &mut current_state,
                state,
                None,
            );
        },
    );

    // Run app to process startup systems
    app.update();
    app.update();
    app.update();

    // Run again to let PostUpdate systems (like cable spawning) run
    app.update();
    app.update();
    app.update();

    // Now check for cables
    let world = app.world_mut();
    println!("Wires: {:?}", world.resource::<AudioGraph>().wires);
    let mut query = world.query::<(Entity, &Cable3d)>();

    let mut found_cable = false;

    // Find Visualizer and Output node IDs first.
    let mut vis_id = None;
    let mut out_id = None;

    let mut node_query = world.query::<(
        Entity,
        &tonarack::audio::graph::NodeId,
        &tonarack::core::module::ModuleTypeComponent,
    )>();
    for (_, id, mod_type) in node_query.iter(world) {
        if mod_type.0 == "Visualizer" {
            vis_id = Some(*id);
        }
        if mod_type.0 == "Output" {
            out_id = Some(*id);
        }
    }

    assert!(vis_id.is_some(), "Visualizer node not found");
    assert!(out_id.is_some(), "Output node not found");

    let vis_id = vis_id.unwrap();
    let out_id = out_id.unwrap();

    for (_, cable) in query.iter(world) {
        println!(
            "Cable: src={:?}, dst={:?}",
            cable.source_node, cable.target_node
        );
        if cable.source_node == Some(vis_id) && cable.target_node == Some(out_id) {
            found_cable = true;
            break;
        }
    }

    assert!(found_cable, "Cable from Visualizer to Output not found!");
}
