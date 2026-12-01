use audio_engine::graph::NodeId;
use bevy::prelude::*;

use crate::{
    audio::backend::{AudioBackend, AudioCommand},
    core::data_model::{DefaultVoiceNodeIds, SynthState},
};

#[derive(Debug)]
/// Plugin for the default audio graph setup and event handling.
pub struct DefaultGraphPlugin;

impl Plugin for DefaultGraphPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, sync_synth_knobs);
    }
}

// System to sync UI params (Keyboard/Knobs state model) to Audio Graph

fn sync_synth_knobs(
    state: Res<crate::core::state::TonaRackState>,
    node_ids: Option<Res<DefaultVoiceNodeIds>>,
    backend: Res<AudioBackend>,
    sync_state: Res<crate::audio::backend::SyncState>,
) {
    let Some(node_ids) = node_ids else {
        return;
    };

    if state.is_changed()
        && let Some(synth_state) = state.get_global::<SynthState>()
    {
        let p = &synth_state.params;

        // Envelope
        if node_ids.env != NodeId::default()
            && sync_state.spawned_nodes.contains(&node_ids.env.into())
        {
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                node_ids.env,
                "attack".into(),
                p.attack,
            )) {
                error!("Failed to send Env attack param: {:?}", e);
            }
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                node_ids.env,
                "release".into(),
                p.release,
            )) {
                error!("Failed to send Env release param: {:?}", e);
            }
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                node_ids.env,
                "decay".into(),
                p.decay,
            )) {
                error!("Failed to send Env decay param: {:?}", e);
            }
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                node_ids.env,
                "sustain".into(),
                p.sustain,
            )) {
                error!("Failed to send Env sustain param: {:?}", e);
            }
        }

        // Oscillator
        if node_ids.osc != NodeId::default()
            && sync_state.spawned_nodes.contains(&node_ids.osc.into())
            && let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                node_ids.osc,
                "mix".into(), // Verify Osc mix param name?
                p.osc_mix,
            ))
        {
            error!("Failed to send Osc mix param: {:?}", e);
        }

        // Filter
        if node_ids.filter != NodeId::default()
            && sync_state.spawned_nodes.contains(&node_ids.filter.into())
        {
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                node_ids.filter,
                "cutoff".into(),
                p.filter_cutoff,
            )) {
                error!("Failed to send Filter cutoff param: {:?}", e);
            }
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                node_ids.filter,
                "resonance".into(),
                p.filter_resonance,
            )) {
                error!("Failed to send Filter resonance param: {:?}", e);
            }
        }
    }
}
