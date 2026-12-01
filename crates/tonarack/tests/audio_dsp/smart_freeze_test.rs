use bevy::prelude::*;
use tonarack::{
    audio::{freeze::*, music::EngineNodeCpuUsage},
    core::{module::*, state::*},
};
use uuid::Uuid;

#[test]
fn test_smart_freeze_trigger() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Add minimal plugins needed for the test
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::state::app::StatesPlugin);

    // Add the plugin we want to test and enable SmartFreezeSettings
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_plugins(SmartFreezePlugin);
    app.insert_resource(SmartFreezeSettings {
        enabled: true,
        threshold_us: DEFAULT_FREEZE_THRESHOLD_US,
    });

    // Initialize resources
    let mut module_registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut module_registry);
    app.insert_resource(module_registry);

    let mut state = TonaRackState::new_default();

    // Add a mock node that we want to freeze
    let node_id = audio_engine::graph::NodeId(Uuid::new_v4());
    let module_name = "Amplifier"; // Use a standard module

    let module = app
        .world()
        .resource::<ModuleRegistry>()
        .get(module_name)
        .unwrap();

    state.nodes.insert(
        node_id.0,
        NodeData {
            name: None,
            state: module.default_state(),
            position: Vec2::ZERO,
            metadata: NodeMetadata::new(),
            group_id: None,
        },
    );

    app.insert_resource(state);

    // Set high CPU usage for this node
    let mut cpu_usage = EngineNodeCpuUsage::default();
    cpu_usage
        .0
        .insert(node_id, DEFAULT_FREEZE_THRESHOLD_US + 100);
    app.insert_resource(cpu_usage);

    // Inject NodeActivityTracker with a negative timestamp to simulate 20s of idle time
    let mut tracker = NodeActivityTracker::default();
    tracker.last_edit.insert(node_id, -20.0);
    app.insert_resource(tracker);

    // Run the app for one frame
    app.update();

    // Check if a toast was spawned
    let mut query = app
        .world_mut()
        .query::<(Entity, &vut::portal::ToastTimer)>();
    let found = query.iter(app.world()).next().is_some();

    assert!(found, "Toast was not spawned for heavy node!");
}
