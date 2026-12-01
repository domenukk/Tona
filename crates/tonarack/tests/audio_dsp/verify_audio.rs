use audio_engine::{GraphNode, modules::output::OutputNode};
use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::AudioCorePlugin,
        graph::{AudioGraphPlugin, NodeId, Wire},
    },
    core::{module::ModuleRegistry, state::NodeMetadata},
    modules::{
        output::MasterOutputNode,
        visualizer::visualization::{AudioVisualizationStream, prepare_visualization_node},
    },
};

#[derive(Resource)]
struct AudioVerified;

#[test]
fn verify_audio_pipeline() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Minimal plugins
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        AudioGraphPlugin,
        AudioCorePlugin,
    ))
    .init_resource::<ModuleRegistry>()
    .init_resource::<tonarack::core::state::TonaRackState>();

    app.add_systems(Startup, (check_resources, setup_audio_graph));
    app.add_systems(Update, (check_audio, dummy_audio_backend_system));

    for _ in 0..500 {
        app.update();
        if app.world().get_resource::<AudioVerified>().is_some() {
            // Audio output reached threshold — test passed
            assert!(
                app.world().get_resource::<AudioVerified>().is_some(),
                "AudioVerified resource should be present"
            );
            return;
        }
    }

    panic!("AUDIO_VERIFIED_TIMEOUT: Audio output did not reach threshold of 0.001");
}

fn check_resources(world: &World) {
    println!(
        "DEBUG: TonaRackState exists? {}",
        world.contains_resource::<tonarack::core::state::TonaRackState>()
    );
    println!(
        "DEBUG: SyncState exists? {}",
        world.contains_resource::<tonarack::audio::backend::SyncState>()
    );
}

fn setup_audio_graph(
    mut commands: Commands,
    mut graph: ResMut<tonarack::audio::graph::AudioGraph>,
    mut state: ResMut<tonarack::core::state::TonaRackState>,
) {
    // 1. Output
    let out_id = NodeId::new();
    commands.spawn((
        tonarack::audio::graph::NodeId(out_id.0),
        tonarack::core::module::ModuleTypeComponent("Output".to_string()),
        MasterOutputNode,
        tonarack::audio::graph::PendingProcessor(Box::new(OutputNode::new(None))),
        tonarack::audio::graph::NodeDefinitionComponent(OutputNode::default().definition()),
    ));
    state.nodes.insert(
        out_id.0,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
            position: Vec2::ZERO,
            metadata: NodeMetadata::default(),
            group_id: None,
        },
    );

    // 2. Oscillator
    let osc_id = NodeId::new();
    commands.spawn((
        tonarack::audio::graph::NodeId(osc_id.0),
        tonarack::core::module::ModuleTypeComponent("Oscillator".to_string()),
        tonarack::audio::graph::PendingProcessor(Box::new(
            audio_engine::modules::oscillator::OscillatorNode::new(None),
        )),
        tonarack::audio::graph::NodeDefinitionComponent(
            audio_engine::modules::oscillator::OscillatorNode::default().definition(),
        ),
    ));
    state.nodes.insert(
        osc_id.0,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
            position: Vec2::ZERO,
            metadata: NodeMetadata::default(),
            group_id: None,
        },
    );

    // 3. Connect
    graph.add_wire(Wire {
        source_node: osc_id,
        source_pin: "out".to_string(),
        target_node: out_id,
        target_pin: "in".to_string(),
    });
}

type MasterOutputQuery<'world, 'state> = Query<
    'world,
    'state,
    (Entity, &'static tonarack::audio::graph::NodeId),
    (With<MasterOutputNode>, Without<AudioVisualizationStream>),
>;

fn check_audio(
    mut commands: Commands,
    // visualizer setup usually happens in a system.
    // We can manually attach it if we find the MasterOutputNode
    q_out: MasterOutputQuery,
    q_stream: Query<&AudioVisualizationStream>,
) {
    for (entity, _id) in q_out.iter() {
        // Attach stream
        let node_ctor = |p| OutputNode::new(p);
        prepare_visualization_node(&mut commands, entity, node_ctor, 4096);
    }

    for stream in q_stream.iter() {
        // NOLINT: try_lock is best-effort; contention or poisoning just means we skip this poll iteration and retry on the next frame.
        if let Ok(mut consumer) = stream.consumer.try_lock() {
            let slots = consumer.slots();
            if slots > 0 {
                // Check for data
                let mut data = vec![];
                // NOLINT: read_chunk errors when fewer than `slots` samples are buffered; skipping until more audio is produced is the intended behavior.
                if let Ok(chunk) = consumer.read_chunk(slots) {
                    let (a, b) = chunk.as_slices();
                    data.extend_from_slice(a);
                    data.extend_from_slice(b);
                    chunk.commit_all();
                }

                let max_amp = data.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
                if max_amp > 0.001 {
                    println!("Audio Verified! Max Amp: {max_amp}");
                    commands.insert_resource(AudioVerified);
                } else {
                    // println!("Silence... Max Amp: {}", max_amp);
                }
            }
        }
    }
}

fn dummy_audio_backend_system(
    mut engine: NonSendMut<tonarack::audio::backend::PendingAudioEngine>,
) {
    if let Some(mut state) = engine.inner.take() {
        let mut out = [0.0; 256 * 2];
        let in_buf = [0.0; 256 * 2];
        state.process(&mut out, Some(&in_buf), &engine.rx);
        engine.inner = Some(state);
    }
}
