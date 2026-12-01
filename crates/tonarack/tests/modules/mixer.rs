use tonarack::{
    audio::graph::{DataValue, GraphNode},
    modules::mixer::MixerNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_mixer_default_values() {
    let mixer = MixerNode::default();
    // Default volumes are 0.8 according to implementation
    assert_eq!(mixer.gains[0], 0.8);
    assert_eq!(mixer.gains[1], 0.8);
    assert_eq!(mixer.gains[2], 0.8);
    assert_eq!(mixer.gains[3], 0.8);
    assert_eq!(mixer.master_gain, 1.0);
}

#[test]
fn test_mixer_summing_unity_gain() {
    let (mut pool, mut context) = TestContextBuilder::default().build();
    context.sample_rate = 0.0;
    let mut node = MixerNode::default();
    for i in 0..4 {
        node.gains[i] = 1.0;
        node.gain_smoothers[i].current = 1.0;
        node.gain_smoothers[i].target = 1.0;
    }

    let frames = 64;

    // Inputs: 4 stereo inputs mapped to correct indices
    let mut inputs = pool.get_data_batch(7);
    inputs.set(0, DataValue::Control(1.0), &mut pool); // master_gain
    inputs.set(3, create_audio_input(frames, 2, 0.1), &mut pool); // in0
    inputs.set(4, create_audio_input(frames, 2, 0.2), &mut pool); // in1
    inputs.set(5, create_audio_input(frames, 2, 0.3), &mut pool); // in2
    inputs.set(6, create_audio_input(frames, 2, 0.4), &mut pool); // in3
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // 0.1 + 0.2 + 0.3 + 0.4 = 1.0
    let expected = 1.0;
    assert!(
        (out_buf[0] - expected).abs() < 1e-4,
        "Mixer sum failed. Got {}, expected {}",
        out_buf[0],
        expected
    );
}

#[test]
fn test_mixer_volume_scaling() {
    let (mut pool, mut context) = TestContextBuilder::default().build();
    context.sample_rate = 0.0;
    let mut node = MixerNode::default();
    node.gains[0] = 0.5;
    node.gain_smoothers[0].current = 0.5;
    node.gain_smoothers[0].target = 0.5;
    node.gains[1] = 0.0;
    node.gain_smoothers[1].current = 0.0;
    node.gain_smoothers[1].target = 0.0;
    node.gains[2] = 2.0;
    node.gain_smoothers[2].current = 2.0;
    node.gain_smoothers[2].target = 2.0;

    let frames = 64;

    let mut inputs = pool.get_data_batch(7);
    inputs.set(0, DataValue::Control(1.0), &mut pool); // master_gain
    inputs.set(3, create_audio_input(frames, 2, 1.0), &mut pool); // in0
    inputs.set(4, create_audio_input(frames, 2, 1.0), &mut pool); // in1
    inputs.set(5, create_audio_input(frames, 2, 1.0), &mut pool); // in2
    inputs.set(6, create_audio_input(frames, 2, 0.0), &mut pool); // in3
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // (1.0 * 0.5) + (1.0 * 0.0) + (1.0 * 2.0) + (0.0 * 1.0) = 0.5 + 0.0 + 2.0 + 0.0 = 2.5
    let expected = 2.5;
    assert!(
        (out_buf[0] - expected).abs() < 1e-4,
        "Mixer volume scaling failed. Got {}, expected {}",
        out_buf[0],
        expected
    );
}

#[test]
fn test_mixer_parameters() {
    let mut node = MixerNode::default();

    node.set_parameter("gain0", create_control_input(0.11));
    node.set_parameter("gain1", create_control_input(0.22));
    node.set_parameter("gain2", create_control_input(0.33));
    node.set_parameter("gain3", create_control_input(0.44));
    node.set_parameter("master_gain", create_control_input(0.99));

    assert_eq!(node.gains[0], 0.11);
    assert_eq!(node.gains[1], 0.22);
    assert_eq!(node.gains[2], 0.33);
    assert_eq!(node.gains[3], 0.44);
    assert_eq!(node.master_gain, 0.99);
}

#[test]
fn test_mixer_disconnected_inputs() {
    let (mut pool, mut context) = TestContextBuilder::default().build();
    context.sample_rate = 0.0;
    let mut node = MixerNode::default();

    // Default volumes all 0.8, Aux 1.0
    // Inputs: Only input 1 provided
    let frames = 64;
    let mut inputs = pool.get_data_batch(4);
    inputs.set(0, DataValue::Control(1.0), &mut pool); // master_gain
    inputs.set(3, create_audio_input(frames, 2, 1.0), &mut pool); // in0
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // 1.0 * 0.8 = 0.8
    let expected = 0.8;
    assert!(
        (out_buf[0] - expected).abs() < 1e-4,
        "Mixer partial input failed. Got {}, expected {}",
        out_buf[0],
        expected
    );
}

#[test]
fn test_mixer_dynamic_resize_beyond_18_channels() {
    let (mut pool, mut context) = TestContextBuilder::default().build();
    context.sample_rate = 0.0;
    let mut node = MixerNode::default();

    let target_channels = 24;
    node.handle_message(audio_engine::graph::GraphMessage::Custom(
        std::sync::Arc::new(audio_engine::modules::mixer::UpdateMixerChannels {
            channels: target_channels,
        }),
    ));
    assert_eq!(node.channels, target_channels);
    assert_eq!(node.gains.len(), target_channels);

    for ch in 0..target_channels {
        node.gains[ch] = 0.1;
        node.gain_smoothers[ch].current = 0.1;
        node.gain_smoothers[ch].target = 0.1;
    }

    let frames = 64;
    // 3 global inputs (master_gain, aux1_in, aux2_in) + 13 ports per channel
    let total_ports = 3 + target_channels * 13;
    let mut inputs = pool.get_data_batch(total_ports);
    inputs.set(0, DataValue::Control(1.0), &mut pool);
    for ch in 0..target_channels {
        let in_port_idx = 3 + ch;
        inputs.set(in_port_idx, create_audio_input(frames, 2, 1.0), &mut pool);
    }

    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    let expected = target_channels as f32 * 0.1;
    assert!(
        (out_buf[0] - expected).abs() < 1e-4,
        "Expected 24-channel sum {expected}, got {}",
        out_buf[0]
    );
}

#[test]
fn test_mixer_dynamic_ui_spawns_all_channel_ports_and_widgets_beyond_18() {
    use bevy::prelude::*;
    use tonarack::{
        audio::{
            backend::{AudioBackend, SyncState},
            graph::{AudioGraph, NodeDefinitionComponent, NodeId, Wire},
        },
        core::{
            module::{ModuleTypeComponent, TonaRackModule},
            state::{NodeData, NodeMetadata, TonaRackState},
        },
        modules::mixer::{MixerDynamicPortState, MixerLaneInfo, MixerModule},
        ui::widgets::{
            knob::Knob,
            node::{NodeInputContainer, NodeOutputContainer},
            ports::{Port, PortPlugin},
        },
    };

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), PortPlugin));
    app.init_asset::<Font>();
    app.init_resource::<AudioBackend>();
    app.init_resource::<TonaRackState>();
    app.init_resource::<AudioGraph>();
    app.init_resource::<SyncState>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    let module = MixerModule;
    module.plugin(&mut app);

    let mixer_uuid = uuid::Uuid::from_u128(100);
    let mixer_id = NodeId(mixer_uuid);
    let other_id = NodeId(uuid::Uuid::from_u128(200));

    app.world_mut()
        .resource_mut::<SyncState>()
        .spawned_nodes
        .insert(mixer_id);
    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .insert(
            mixer_uuid,
            NodeData {
                name: None,
                position: Vec2::ZERO,
                state: module.default_state(),
                metadata: NodeMetadata::new(),
                group_id: None,
            },
        );

    let default_mixer = MixerNode::default();
    let root = app
        .world_mut()
        .spawn((
            Node::default(),
            mixer_id,
            ModuleTypeComponent("Mixer".to_string()),
            NodeDefinitionComponent(default_mixer.definition()),
        ))
        .id();
    let in_container = app
        .world_mut()
        .spawn((Node::default(), NodeInputContainer))
        .id();
    let content = app.world_mut().spawn(Node::default()).id();
    let out_container = app
        .world_mut()
        .spawn((Node::default(), NodeOutputContainer))
        .id();
    app.world_mut()
        .entity_mut(root)
        .add_children(&[in_container, content, out_container]);

    {
        let mut commands = app.world_mut().commands();
        module.build_ui(&mut commands, content);
    }
    app.world_mut().flush();

    // Connect channel 18 input ("in18") and 10 outputs ("out" through "out9")
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.wires.push(Wire {
            source_node: other_id,
            source_pin: "out".to_string(),
            target_node: mixer_id,
            target_pin: "in18".to_string(),
        });
        graph.wires.push(Wire {
            source_node: mixer_id,
            source_pin: "out".to_string(),
            target_node: other_id,
            target_pin: "in".to_string(),
        });
        for out_lane in 1..=9 {
            graph.wires.push(Wire {
                source_node: mixer_id,
                source_pin: format!("out{out_lane}"),
                target_node: other_id,
                target_pin: "in".to_string(),
            });
        }
    }

    // Run two update ticks so dynamic ports/widgets spawn and PortPlugin + tag_mixer_ui_elements hydrate them
    app.update();
    app.update();

    let port_state = app
        .world()
        .get::<MixerDynamicPortState>(root)
        .copied()
        .expect("MixerDynamicPortState should be attached");
    assert_eq!(port_state.spawned_in_channels, 20);
    assert_eq!(port_state.spawned_max_out, 11);

    let spawned_port_names: std::collections::HashSet<String> = {
        let mut q = app.world_mut().query::<&Port>();
        q.iter(app.world()).map(|p| p.pin_id.clone()).collect()
    };
    for expected_pin in [
        "in18",
        "pan18",
        "vol_cv18",
        "gain18",
        "mute18",
        "solo18",
        "aux1_send18",
        "aux2_send18",
        "aux1_pre18",
        "aux2_pre18",
        "delay18",
        "cued18",
        "vca_assign18",
        "in19",
        "out10",
        "out11",
    ] {
        assert!(
            spawned_port_names.contains(expected_pin),
            "Missing dynamically spawned port {expected_pin}"
        );
    }

    let knob_names: std::collections::HashSet<String> = {
        let mut q = app.world_mut().query::<(&Knob, &MixerLaneInfo)>();
        q.iter(app.world())
            .filter(|(_, info)| info.lane >= 18)
            .map(|(k, _)| k.param_name.clone())
            .collect()
    };
    for expected_knob in [
        "gain18",
        "pan18",
        "mute18",
        "solo18",
        "aux1_send18",
        "aux2_send18",
        "aux1_pre18",
        "aux2_pre18",
        "delay18",
        "cued18",
        "vca_assign18",
        "gain19",
        "pan19",
        "mute19",
        "solo19",
    ] {
        assert!(
            knob_names.contains(expected_knob),
            "Missing dynamically spawned and tagged parameter widget {expected_knob}"
        );
    }
}
