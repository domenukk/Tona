use audio_engine::modules::sampler::SamplerNode;
use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::{DataBatch, DataValue, GraphMessage, GraphNode, NodeId},
    },
    core::{
        data_model::{MidiEvent, TimedMidiEvent},
        events::AppEvent,
        module::{ModuleRegistry, TonaRackModule},
        state::{NodeData, TonaRackState},
    },
    modules::sampler::{
        LoadSampleFromPath, SamplerLoadButton, SamplerModule, SamplerModuleState, SamplerPlugin,
        SamplerWaveformBar, SamplerWaveformCache, SamplerWaveformView,
    },
    ui::widgets::{
        expansion::ParameterItem,
        file_selector::{FileSelected, FileSelectorModal, FileSelectorPlugin},
    },
};
use vut::Interaction;

use crate::common::{TestContextBuilder, expect_audio_output};

const fn create_note_on(note: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity: 0.8,
        },
    }
}

#[test]
fn test_sampler_playback() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SamplerNode::new(8);
    let frames = 64;

    let sample = vec![0.5; 100];
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: sample.into(),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
        layer: 0,
    });

    let midi_input = DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(vec![
        create_note_on(60),
    ]));
    let inputs = vec![
        midi_input,
        DataValue::Control(0.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
    ];

    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.01, "Sampler silent after trigger");
}

#[test]
fn test_sampler_module_state_and_audio_node_hydration() {
    let module = SamplerModule::default();
    assert_eq!(module.name(), "Sampler");
    assert_eq!(module.category(), "Instruments");

    let mut state = module.default_state();
    assert_eq!(state.module_name(), "Sampler");

    let param_checks = [
        ("volume", 0.65_f32),
        ("speed", 1.5),
        ("attack", 0.08),
        ("decay", 0.25),
        ("sustain", 0.6),
        ("release", 0.4),
        ("cutoff", 2400.0),
        ("resonance", 0.55),
        ("filter_type", 2.0),
        ("drive", 0.35),
        ("pitch_offset", -7.0),
        ("pitch_cents", 15.0),
        ("time_stretch", 1.0),
        ("bpm_sync", 1.0),
        ("grain_size", 0.06),
        ("sample_start", 0.15),
        ("sample_end", 0.85),
        ("loop_start", 0.2),
        ("loop_end", 0.8),
    ];

    for (name, val) in param_checks {
        assert!(
            state.parameter_index(name).is_some(),
            "SamplerModuleState missing parameter_index for {name}"
        );
        state.set_parameter(name, DataValue::Control(val));
        assert_eq!(
            state.get_parameter(name),
            Some(DataValue::Control(val)),
            "SamplerModuleState get_parameter mismatch for {name}"
        );
    }

    state.set_string_parameter("sample_path", "assets/audio/grand_piano_C3.wav");
    assert_eq!(
        state.get_string_parameter("sample_path").as_deref(),
        Some("assets/audio/grand_piano_C3.wav")
    );

    if let Some(concrete) = state.as_any_mut().downcast_mut::<SamplerModuleState>() {
        concrete.engine_state.sample_start = 0.15;
        concrete.engine_state.sample_end = 0.85;
        concrete.engine_state.loop_mode = audio_engine::graph::LoopMode::PingPong;
        concrete.engine_state.slices = vec![(50, 250), (250, 600)];
        concrete.engine_state.slice_gains = vec![0.8, 1.1];
    }

    let node_data = NodeData {
        name: Some("Lead Sampler".to_string()),
        position: Vec2::ZERO,
        state,
        metadata: tonarack::core::state::NodeMetadata::new(),
        group_id: None,
    };

    let spawned_box = module.spawn_audio_node_with_state(Some(&node_data));
    let spawned = spawned_box
        .as_any()
        .downcast_ref::<SamplerNode>()
        .expect("Expected SamplerNode");

    for (name, val) in param_checks {
        assert_eq!(
            spawned.get_parameter(name),
            Some(DataValue::Control(val)),
            "Spawned SamplerNode did not hydrate parameter {name}"
        );
    }
    assert_eq!(spawned.state.sample_start, 0.15);
    assert_eq!(spawned.state.sample_end, 0.85);
    assert_eq!(
        spawned.state.loop_mode,
        audio_engine::graph::LoopMode::PingPong
    );
    assert_eq!(spawned.state.slices, vec![(50, 250), (250, 600)]);
    assert_eq!(spawned.state.slice_gains, vec![0.8, 1.1]);
}

#[test]
fn test_sampler_ui_build_and_real_wav_loading_pipeline() {
    bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()));
    app.init_asset::<Font>();
    app.init_resource::<Assets<Image>>();
    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::audio::graph::AudioGraph>();
    app.init_resource::<AudioBackend>();
    app.add_message::<AppEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_plugins((SamplerPlugin, FileSelectorPlugin));

    let cmd_rx = app
        .world()
        .resource::<AudioBackend>()
        .command_sender
        .clone();
    let module = SamplerModule::default();
    let node_uuid = uuid::Uuid::new_v4();
    let node_id = NodeId(node_uuid);

    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .insert(
            node_uuid,
            NodeData {
                name: None,
                position: Vec2::ZERO,
                state: module.default_state(),
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
            },
        );

    let root = app
        .world_mut()
        .spawn((Node::default(), node_id, Name::new("Node: Sampler")))
        .id();
    let content = app.world_mut().spawn(Node::default()).id();
    app.world_mut().entity_mut(root).add_child(content);

    let mut commands = app.world_mut().commands();
    module.setup_node_entity(&mut commands, root);
    module.build_ui(&mut commands, content);
    app.world_mut().flush();

    assert!(
        app.world().get::<SamplerWaveformCache>(root).is_some(),
        "setup_node_entity must attach SamplerWaveformCache to Sampler root entity"
    );
    let waveform_view_count = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<SamplerWaveformView>>();
        q.iter(app.world()).count()
    };
    assert_eq!(
        waveform_view_count, 1,
        "build_ui must spawn SamplerWaveformView"
    );
    let load_btn_count = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<SamplerLoadButton>>();
        q.iter(app.world()).count()
    };
    assert_eq!(load_btn_count, 1, "build_ui must spawn SamplerLoadButton");
    let param_item_count = {
        let mut q = app.world_mut().query::<&ParameterItem>();
        q.iter(app.world()).count()
    };
    assert!(
        param_item_count >= 25,
        "Expected >= 25 ParameterItems (23 parameters + waveform + load button), got {param_item_count}"
    );

    // Resolve real WAV file in workspace assets/audio/grand_piano_C3.wav
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let wav_path = manifest_dir.join("../../assets/audio/grand_piano_C3.wav");
    assert!(
        wav_path.exists(),
        "Expected test audio asset at {}",
        wav_path.display()
    );
    let wav_path_str = wav_path.to_string_lossy().to_string();

    app.world_mut().write_message(LoadSampleFromPath {
        node_id,
        path: wav_path_str.clone(),
        trigger_preview: true,
    });

    // Step frames until async decode completes and waveform bars are spawned
    for _ in 0..50 {
        app.update();
        let bars_ready = {
            let mut q = app
                .world_mut()
                .query_filtered::<Entity, With<SamplerWaveformBar>>();
            q.iter(app.world()).count() > 0
        };
        if bars_ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // Verify TonaRackState.sample_path was synchronized
    let saved_path = app
        .world()
        .resource::<TonaRackState>()
        .nodes
        .get(&node_uuid)
        .and_then(|n| n.state.get_string_parameter("sample_path"));
    assert_eq!(saved_path.as_deref(), Some(wav_path_str.as_str()));

    // Verify SamplerWaveformCache and SamplerWaveformBar children
    let cache = app
        .world()
        .get::<SamplerWaveformCache>(root)
        .expect("SamplerWaveformCache must exist");
    assert_eq!(cache.display_points.len(), 200);
    assert!(
        cache.display_points.iter().any(|&p| p > 0.05),
        "Waveform display_points should contain non-zero peaks from grand_piano_C3.wav"
    );
    assert!(cache.texture.is_some());

    let bar_count = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<SamplerWaveformBar>>();
        q.iter(app.world()).count()
    };
    assert_eq!(
        bar_count, 64,
        "Expected 64 SamplerWaveformBar children inside SamplerWaveformView"
    );

    // Drain AudioCommands sent to backend and apply them to a real SamplerNode
    let mut sampler_node = SamplerNode::new(8);
    let mut got_load_sample = false;
    let mut got_zone_range = false;
    let mut got_preview_midi = false;

    while let Some(cmd) = cmd_rx.pop() {
        match cmd {
            AudioCommand::LoadSample {
                note,
                data,
                sample_rate,
                channels,
                base_bpm,
                layer,
                ..
            } => {
                assert_eq!(note, 60, "Sample should load with root note 60 (C3)");
                got_load_sample = true;
                sampler_node.handle_message(GraphMessage::LoadSample {
                    note,
                    data,
                    sample_rate,
                    channels,
                    note_range: None,
                    velocity_range: None,
                    base_bpm,
                    layer,
                });
            }
            AudioCommand::SendNodeMessage(_, msg) => {
                if matches!(
                    msg,
                    GraphMessage::SetZoneRange {
                        note: 60,
                        note_range: (0, 127)
                    }
                ) {
                    got_zone_range = true;
                }
                sampler_node.handle_message(msg);
            }
            AudioCommand::InjectMidi(_, events) => {
                got_preview_midi = !events.is_empty();
            }
            _ => {}
        }
    }

    assert!(got_load_sample, "Expected AudioCommand::LoadSample");
    assert!(
        got_zone_range,
        "Expected AudioCommand::SendNodeMessage(SetZoneRange (0, 127))"
    );
    assert!(
        got_preview_midi,
        "Expected AudioCommand::InjectMidi preview"
    );

    // Verify chromatic playback across C2 (48), C3 (60), and C4 (72) produces non-silent audio
    let (mut pool, context) = TestContextBuilder::default().build();
    for note in [48_u8, 60, 72] {
        sampler_node.reset();
        let midi_input = DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(vec![
            create_note_on(note),
        ]));
        let out = sampler_node
            .process_buffer(DataBatch::new(vec![midi_input]), 256, &mut pool, &context)
            .into_inner();
        let buf = expect_audio_output(&out, 0, 256, 2);
        let peak = buf.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            peak > 0.01,
            "Expected non-silent chromatic playback for MIDI note {note}, got peak={peak}"
        );
    }
}

#[test]
fn test_sampler_load_button_and_file_selector_e2e_flow() {
    bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()));
    app.init_asset::<Font>();
    app.init_resource::<Assets<Image>>();
    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::audio::graph::AudioGraph>();
    app.init_resource::<AudioBackend>();
    app.add_message::<AppEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();

    let mut registry = ModuleRegistry::default();
    registry.register::<SamplerModule>();
    app.insert_resource(registry);

    app.add_plugins((SamplerPlugin, FileSelectorPlugin));
    app.add_systems(Update, tonarack::core::handlers::handle_app_events);

    let module = SamplerModule::default();
    let node_uuid = uuid::Uuid::new_v4();
    let node_id = NodeId(node_uuid);

    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .insert(
            node_uuid,
            NodeData {
                name: None,
                position: Vec2::ZERO,
                state: module.default_state(),
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
            },
        );

    let root = app.world_mut().spawn((Node::default(), node_id)).id();
    let content = app.world_mut().spawn(Node::default()).id();
    app.world_mut().entity_mut(root).add_child(content);

    let mut commands = app.world_mut().commands();
    module.setup_node_entity(&mut commands, root);
    module.build_ui(&mut commands, content);
    app.world_mut().flush();

    // Press the SamplerLoadButton
    let load_btn = app
        .world_mut()
        .query_filtered::<Entity, With<SamplerLoadButton>>()
        .single(app.world())
        .expect("SamplerLoadButton must exist");
    app.world_mut()
        .entity_mut(load_btn)
        .insert(Interaction::Pressed);

    app.update();
    app.update();

    // Verify FileSelectorModal was spawned for the Sampler node
    let modal_count = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<FileSelectorModal>>();
        q.iter(app.world()).count()
    };
    assert_eq!(
        modal_count, 1,
        "Pressing SamplerLoadButton should spawn FileSelectorModal"
    );

    // Simulate selecting drum_break_120bpm.wav in the FileSelectorModal
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let wav_path = manifest_dir.join("../../assets/audio/drum_break_120bpm.wav");
    assert!(wav_path.exists());

    app.world_mut().write_message(FileSelected {
        requester: root,
        param_name: Some("sample_path".to_string()),
        file_path: wav_path,
    });

    for _ in 0..50 {
        app.update();
        let bars_ready = {
            let mut q = app
                .world_mut()
                .query_filtered::<Entity, With<SamplerWaveformBar>>();
            q.iter(app.world()).count() > 0
        };
        if bars_ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let bars = {
        let mut q = app
            .world_mut()
            .query_filtered::<Entity, With<SamplerWaveformBar>>();
        q.iter(app.world()).count()
    };
    assert_eq!(
        bars, 64,
        "Selecting a WAV file via FileSelected -> ParameterStringChange should load the sample and render 64 waveform bars"
    );
}
