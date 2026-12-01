use audio_engine::data_model::DefaultVoiceNodeIds;
use bevy::prelude::*;

use crate::{
    audio::graph::NodeId,
    ui::{
        library::DefaultGraphParams,
        ui_actions::{SpawnNodeOptions, spawn_connection, spawn_node_dynamic},
    },
};

pub fn setup_minimal_graph_system(mut commands: Commands, mut params: DefaultGraphParams) {
    let mut parent = params.world_res.as_ref().map(|r| r.0);
    if let Some(e) = params.world_query.iter().next()
        && parent.is_none()
    {
        parent = Some(e);
    }

    if let Some(p) = parent {
        commands
            .entity(p)
            .insert((Transform::default(), GlobalTransform::default()));
    }

    let ids = setup_minimal_graph(&mut commands, &mut params, parent);
    commands.insert_resource(ids);
    info!("Initialized Minimal Preset");
}

pub fn setup_minimal_graph(
    commands: &mut Commands,
    params: &mut DefaultGraphParams,
    parent: Option<Entity>,
) -> DefaultVoiceNodeIds {
    let id_midi = NodeId::default();
    let id_n2f = NodeId::default();
    let id_osc = NodeId::default();
    let id_env = NodeId::default();
    let id_gain = NodeId::default();
    let id_reverb = NodeId::default();
    let id_out = NodeId::default();

    spawn_preset_nodes(
        commands,
        params,
        parent,
        &[
            ("Midi Input", "Midi Input", Vec2::new(50.0, 200.0), id_midi),
            (
                "Note to Freq",
                "Note to Freq",
                Vec2::new(250.0, 200.0),
                id_n2f,
            ),
            ("Oscillator", "Oscillator", Vec2::new(450.0, 200.0), id_osc),
            ("Envelope", "Envelope", Vec2::new(450.0, 50.0), id_env),
            ("Amplifier", "Amplifier", Vec2::new(650.0, 200.0), id_gain),
            ("Reverb", "Reverb", Vec2::new(850.0, 200.0), id_reverb),
            ("Output", "Output", Vec2::new(1050.0, 200.0), id_out),
        ],
    );

    configure_default_params(&mut params.state, id_osc, id_env, id_reverb);

    connect_preset_nodes(
        params,
        &[
            (id_midi, "midi_out", id_n2f, "in"),
            (id_n2f, "gate", id_env, "gate"),
            (id_n2f, "out", id_osc, "freq"),
            (id_osc, "out", id_gain, "in_signal"),
            (id_env, "out", id_gain, "gain"),
            (id_gain, "out", id_reverb, "in"),
            (id_reverb, "out", id_out, "in"),
        ],
    );

    DefaultVoiceNodeIds {
        midi: id_midi.into(),
        note_to_freq: id_n2f.into(),
        env: id_env.into(),
        osc: id_osc.into(),
        gain: id_gain.into(),
        vis: NodeId::default().into(),
        output: id_out.into(),
        drums: NodeId::default().into(),
        drum_gain: NodeId::default().into(),
        filter: NodeId::default().into(),
        reverb: id_reverb.into(),
        mixer: NodeId::default().into(),
        sequencer: NodeId::default().into(),
        keyboard: NodeId::default().into(),
    }
}

fn spawn_preset_nodes(
    commands: &mut Commands,
    params: &mut DefaultGraphParams,
    parent: Option<Entity>,
    nodes: &[(&str, &str, Vec2, NodeId)],
) {
    for &(display_name, registry_name, pos, id) in nodes {
        spawn_node_dynamic(
            commands,
            &params.asset_server,
            &params.registry,
            &mut params.state,
            crate::ui::ui_actions::DynamicNodeParams {
                name: registry_name,
                pos,
                options: SpawnNodeOptions {
                    parent,
                    id_override: Some(id),
                    name_override: Some(display_name.to_string()),
                    ..default()
                },
            },
        );
    }
}

fn configure_default_params(
    state: &mut crate::core::state::TonaRackState,
    id_osc: NodeId,
    id_env: NodeId,
    id_reverb: NodeId,
) {
    // Osc: Saw waveform
    if let Some(node_data) = state.nodes.get_mut(&id_osc.0)
        && let Some(osc_state) = node_data
            .state
            .as_any_mut()
            .downcast_mut::<crate::modules::oscillator::OscillatorState>()
    {
        osc_state.waveform = 1.0;
    }

    // Env: Standard Pluck
    if let Some(node_data) = state.nodes.get_mut(&id_env.0)
        && let Some(env_state) = node_data
            .state
            .as_any_mut()
            .downcast_mut::<audio_engine::modules::envelope::EnvelopeState>()
    {
        env_state.attack = 0.01;
        env_state.decay = 0.3;
        env_state.sustain = 0.0;
        env_state.release = 0.2;
    }

    // Reverb: Subtle
    if let Some(node_data) = state.nodes.get_mut(&id_reverb.0)
        && let Some(reverb_state) = node_data
            .state
            .as_any_mut()
            .downcast_mut::<crate::modules::reverb::ReverbState>()
    {
        reverb_state.mix = 0.2;
        reverb_state.decay = 0.5;
    }
}

fn connect_preset_nodes(
    params: &mut DefaultGraphParams,
    connections: &[(NodeId, &str, NodeId, &str)],
) {
    for &(src, src_port, dst, dst_port) in connections {
        spawn_connection(
            &mut params.audio_graph,
            &mut params.state,
            src,
            src_port.to_string(),
            dst,
            dst_port.to_string(),
        );
    }
}
