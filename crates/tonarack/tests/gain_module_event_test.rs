use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraphPlugin, NodeId, PendingProcessor},
    core::{
        events::AppEvent,
        module::TonaRackModule,
        state::{NodeData, TonaRackState},
    },
    modules::amplifier::AmplifierModule,
};
use uuid::Uuid;

#[test]
fn test_gain_module_event_flow() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    // Add AudioGraphPlugin to register resources
    app.add_plugins(AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::audio::backend::SyncState>();
    if !app
        .world()
        .contains_resource::<bevy::prelude::Messages<AppEvent>>()
    {
        app.add_message::<AppEvent>();
    }

    let tx = audio_engine::queues::CommandQueue::new();
    app.insert_resource(tonarack::audio::backend::AudioBackend {
        command_sender: tx,
        ..Default::default()
    });

    // Register handlers
    app.add_systems(Update, tonarack::core::handlers::handle_app_events);
    app.add_systems(PostUpdate, tonarack::audio::backend::sync_audio_graph);
    app.init_resource::<tonarack::core::module::ModuleRegistry>(); // For sync_audio_graph

    // Setup Gain Module Manually for Test
    let gain_module = AmplifierModule;
    let default_state = gain_module.default_state();
    let node_id = NodeId(Uuid::new_v4());

    // Insert into State
    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .insert(
            node_id.0,
            NodeData {
                name: None,
                group_id: None,
                state: default_state,
                position: Vec2::ZERO,
                metadata: tonarack::core::state::NodeMetadata::default(),
            },
        );

    // Create PendingProcessor
    let processor = gain_module.spawn_audio_node();
    let pending = PendingProcessor(processor);

    // Spawn Entity interactions would target
    let entity = app
        .world_mut()
        .spawn((
            node_id,
            pending,
            tonarack::core::module::ModuleTypeComponent("Gain".to_string()),
        ))
        .id();

    // Update App (Should consume PendingProcessor)
    app.update();

    // Verify PendingProcessor is GONE
    assert!(
        app.world()
            .entity(entity)
            .get::<PendingProcessor>()
            .is_none(),
        "PendingProcessor should be consumed by sync_audio_graph"
    );

    // Emit Event
    app.world_mut().write_message(AppEvent::ParameterChange {
        node_id: node_id.0,
        param_name: "gain".to_string(),
        value: 0.5,
    });

    // Loop to process event
    app.update();
    app.update();

    // Verify State
    let state = app.world().resource::<TonaRackState>();
    let node_state = state.nodes.get(&node_id.0).unwrap();
    // Check via get_parameter
    let val = node_state.state.get_parameter("gain");
    assert!(val.is_some(), "Should respond to get_parameter('gain')");
    if let Some(tonarack::audio::graph::DataValue::Control(v)) = val {
        assert_eq!(v, 0.5, "State should be updated to 0.5");
    } else {
        panic!("Parameter value is not Control");
    }
}
