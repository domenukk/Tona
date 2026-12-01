use audio_engine::{
    buffer_pool::AudioBufferPool,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, ProcessContext},
};
use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::{AudioBackend, AudioCommand, SyncState},
        graph::{AudioGraph, NodeDefinitionComponent, NodeId, Wire},
    },
    core::{
        events::AppEvent,
        module::{ModuleTypeComponent, TonaRackModule},
        state::{NodeData, NodeMetadata, TonaRackState},
    },
    modules::{
        mixer::MixerModule,
        mult::MultModule,
        sampler::{
            LoadSampleFromPath, SamplerModule, SamplerModuleState, SamplerPlugin,
            SamplerWaveformBar, SamplerWaveformCache,
        },
        voice_combiner::VoiceCombinerModule,
    },
    ui::widgets::{
        expansion::{NodeExpansion, NodeExpansionPlugin},
        knob::{Knob, KnobPlugin},
        node::{NodeInputContainer, NodeOutputContainer, NodeViewport},
        ports::{Port, PortPlugin},
    },
};

pub fn verify_sampler_e2e_workflow() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()));
    app.init_asset::<Font>();
    app.init_asset_loader::<bevy::text::FontLoader>();
    app.init_resource::<Assets<Image>>();
    app.init_resource::<TonaRackState>();
    app.init_resource::<AudioGraph>();
    app.init_resource::<AudioBackend>();
    app.add_message::<AppEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_plugins((
        SamplerPlugin,
        tonarack::ui::widgets::file_selector::FileSelectorPlugin,
        KnobPlugin,
    ));

    let cmd_rx = app
        .world()
        .resource::<AudioBackend>()
        .command_sender
        .clone();
    let sampler_mod = SamplerModule::default();
    let node_id = NodeId::new();
    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .insert(
            node_id.0,
            NodeData {
                name: Some("Sampler".to_string()),
                position: Vec2::ZERO,
                state: Box::new(SamplerModuleState::default()),
                metadata: NodeMetadata::new(),
                group_id: None,
            },
        );

    let root = app
        .world_mut()
        .spawn((Node::default(), node_id, NodeViewport))
        .id();
    let content = app.world_mut().spawn(Node::default()).id();
    app.world_mut().entity_mut(root).add_child(content);
    {
        let mut commands = app.world_mut().commands();
        sampler_mod.setup_node_entity(&mut commands, root);
        sampler_mod.build_ui(&mut commands, content);
    }
    app.world_mut().flush();

    // 1. Load a real .wav sample and verify waveform bars render
    let wav_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/audio/grand_piano_C3.wav");
    assert!(
        wav_path.exists(),
        "Test WAV must exist at {}",
        wav_path.display()
    );
    app.world_mut().write_message(LoadSampleFromPath {
        node_id,
        path: wav_path.to_string_lossy().into_owned(),
        trigger_preview: true,
    });
    for _ in 0..50 {
        app.update();
        let bars_ready = app
            .world_mut()
            .query_filtered::<Entity, With<SamplerWaveformBar>>()
            .iter(app.world())
            .count()
            > 0;
        if bars_ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let bar_count = app
        .world_mut()
        .query::<&SamplerWaveformBar>()
        .iter(app.world())
        .count();
    assert_eq!(bar_count, 64, "Sampler must spawn 64 waveform bars");

    let mut active_bars = 0_usize;
    let mut max_bar_px = 0.0_f32;
    for (_, node, bg) in app
        .world_mut()
        .query::<(&SamplerWaveformBar, &Node, &BackgroundColor)>()
        .iter(app.world())
    {
        if let Val::Px(px) = node.height {
            max_bar_px = max_bar_px.max(px);
            if px > 6.0 {
                active_bars += 1;
            }
        }
        assert_ne!(bg.0, Color::NONE);
    }
    assert!(
        active_bars >= 8 && max_bar_px > 15.0,
        "Sampler waveform bars must render loaded WAV envelope (active_bars={active_bars}, max_bar_px={max_bar_px})"
    );
    let cache = app
        .world()
        .get::<SamplerWaveformCache>(root)
        .expect("SamplerWaveformCache must exist");
    assert_eq!(cache.display_points.len(), 200);

    // 2. Simulate knob drag on Sampler's cutoff knob and verify state + DSP sync
    let cutoff_knob_ent = app
        .world_mut()
        .query::<(Entity, &Knob)>()
        .iter(app.world())
        .find_map(|(e, k)| (k.param_name == "cutoff").then_some(e))
        .expect("Sampler UI must build a cutoff Knob");
    {
        let world = app.world_mut();
        world
            .entity_mut(cutoff_knob_ent)
            .insert(vut::widgets::UserManipulating);
        if let Some(mut enc) = world.get_mut::<vut::widgets::encoder::EncoderState>(cutoff_knob_ent)
        {
            enc.current = 0.65;
        }
    }
    app.update();

    let mut events: Vec<AppEvent> = Vec::new();
    let mut cursor = bevy::ecs::message::MessageCursor::<AppEvent>::default();
    if let Some(messages) = app
        .world()
        .get_resource::<bevy::ecs::message::Messages<AppEvent>>()
    {
        for ev in cursor.read(messages) {
            events.push(ev.clone());
        }
    }
    let cutoff_val = events
        .iter()
        .find_map(|ev| match ev {
            AppEvent::ParameterChange {
                node_id: id,
                param_name,
                value,
            } if *id == node_id.0 && param_name == "cutoff" => Some(*value),
            _ => None,
        })
        .expect("Dragging Sampler cutoff knob must emit AppEvent::ParameterChange");
    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .get_mut(&node_id.0)
        .expect("Sampler NodeData")
        .state
        .set_parameter("cutoff", DataValue::Control(cutoff_val));

    // 3. Hydrate SamplerNode via TonaRackModule, apply queued LoadSample messages, and verify audio output
    let mut dsp_node = {
        let state_res = app.world().resource::<TonaRackState>();
        sampler_mod.spawn_audio_node_with_state(state_res.nodes.get(&node_id.0))
    };
    assert_eq!(
        dsp_node.get_parameter("cutoff"),
        Some(DataValue::Control(cutoff_val))
    );

    let mut got_load_sample = false;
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
                got_load_sample = true;
                dsp_node.handle_message(GraphMessage::LoadSample {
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
                dsp_node.handle_message(msg);
            }
            _ => {}
        }
    }
    assert!(got_load_sample, "Expected AudioCommand::LoadSample");

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
    ])));
    let out = dsp_node.process_buffer(inputs, 512, &mut pool, &ctx);
    let Some(DataValue::Audio(buf)) = out.get(0) else {
        panic!("Expected stereo audio output from SamplerNode");
    };
    let peak = buf
        .as_raw()
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    assert!(
        peak > 0.01,
        "Sampler must output audible signal after WAV load and knob drag, got peak={peak}"
    );

    verify_flexible_modules_stress_workflow();
}

pub fn verify_flexible_modules_stress_workflow() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        PortPlugin,
        NodeExpansionPlugin,
    ));
    app.init_asset::<Font>();
    app.init_asset_loader::<bevy::text::FontLoader>();
    app.init_resource::<AudioBackend>();
    app.init_resource::<TonaRackState>();
    app.init_resource::<AudioGraph>();
    app.init_resource::<SyncState>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    let mixer_mod = MixerModule;
    let mult_mod = MultModule;
    let vc_mod = VoiceCombinerModule;
    mixer_mod.plugin(&mut app);
    mult_mod.plugin(&mut app);
    vc_mod.plugin(&mut app);

    let mixer_id = NodeId(uuid::Uuid::from_u128(901));
    let mult_id = NodeId(uuid::Uuid::from_u128(902));
    let vc_id = NodeId(uuid::Uuid::from_u128(903));
    let peer_id = NodeId(uuid::Uuid::from_u128(904));

    for (id, m) in [
        (mixer_id, &mixer_mod as &dyn TonaRackModule),
        (mult_id, &mult_mod as &dyn TonaRackModule),
        (vc_id, &vc_mod as &dyn TonaRackModule),
    ] {
        app.world_mut()
            .resource_mut::<SyncState>()
            .spawned_nodes
            .insert(id);
        app.world_mut()
            .resource_mut::<TonaRackState>()
            .nodes
            .insert(
                id.0,
                NodeData {
                    name: None,
                    position: Vec2::ZERO,
                    state: m.default_state(),
                    metadata: NodeMetadata::new(),
                    group_id: None,
                },
            );
        let dsp = m.spawn_audio_node();
        let def = dsp.definition();
        let root = app
            .world_mut()
            .spawn((
                Node::default(),
                id,
                NodeViewport,
                NodeExpansion::default(),
                ModuleTypeComponent(m.name().to_string()),
                NodeDefinitionComponent(def.clone()),
            ))
            .id();
        let in_c = app
            .world_mut()
            .spawn((Node::default(), NodeInputContainer))
            .id();
        let content = app.world_mut().spawn(Node::default()).id();
        let out_c = app
            .world_mut()
            .spawn((Node::default(), NodeOutputContainer))
            .id();
        app.world_mut()
            .entity_mut(root)
            .add_children(&[in_c, content, out_c]);

        let mut cmds = app.world_mut().commands();
        m.setup_node_entity(&mut cmds, root);
        m.build_ui(&mut cmds, content);
        let asset_server = app.world().resource::<AssetServer>().clone();
        let mut cmds = app.world_mut().commands();
        tonarack::ui::widgets::ports::spawn_input_ports(&mut cmds, &asset_server, in_c, &def, id);
        tonarack::ui::widgets::ports::spawn_output_ports(&mut cmds, &asset_server, out_c, &def, id);
        app.world_mut().flush();
    }

    app.update();
    app.update();

    let count_visible_ports = |app: &mut App, nid: NodeId, is_input: bool| -> usize {
        let mut q = app.world_mut().query::<(&Port, &Node)>();
        q.iter(app.world())
            .filter(|(p, n)| {
                p.node_id == nid && p.is_input == is_input && n.display != Display::None
            })
            .count()
    };

    // 1. Stress test Mixer N+1 outputs from 0 to 10 cables (crossing old 7-port limit) and back down
    assert_eq!(count_visible_ports(&mut app, mixer_id, false), 1);
    for k in 0..10 {
        let pin = if k == 0 {
            "out".to_string()
        } else {
            format!("out{k}")
        };
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .wires
            .push(Wire {
                source_node: mixer_id,
                source_pin: pin,
                target_node: peer_id,
                target_pin: format!("in{k}"),
            });
        app.update();
        app.update();
        assert_eq!(
            count_visible_ports(&mut app, mixer_id, false),
            k + 2,
            "Mixer with {} output cables must show {} output ports",
            k + 1,
            k + 2
        );
    }
    for k in (0..10).rev() {
        app.world_mut().resource_mut::<AudioGraph>().wires.pop();
        app.update();
        app.update();
        assert_eq!(
            count_visible_ports(&mut app, mixer_id, false),
            k + 1,
            "Mixer after unplugging to {k} output cables must collapse to {} output ports",
            k + 1
        );
    }

    // 2. Stress test Voice Combiner N+1 inputs from 0 to 10 cables (crossing old 8-lane limit) and back down
    assert_eq!(count_visible_ports(&mut app, vc_id, true), 1);
    for k in 0..10 {
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .wires
            .push(Wire {
                source_node: peer_id,
                source_pin: "out".to_string(),
                target_node: vc_id,
                target_pin: format!("in{k}"),
            });
        app.update();
        app.update();
        assert_eq!(
            count_visible_ports(&mut app, vc_id, true),
            k + 2,
            "Voice Combiner with {} input cables must show {} input ports",
            k + 1,
            k + 2
        );
    }
    for k in (0..10).rev() {
        app.world_mut().resource_mut::<AudioGraph>().wires.pop();
        app.update();
        app.update();
        assert_eq!(
            count_visible_ports(&mut app, vc_id, true),
            k + 1,
            "Voice Combiner after unplugging to {k} input cables must collapse to {} input ports",
            k + 1
        );
    }
}
