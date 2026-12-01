use audio_engine::data_model::SequencerState;
use bevy::prelude::*;

use crate::audio::{
    backend::{AudioBackend, AudioCommand},
    graph::NodeId,
};

/// Deduplication cache of the most recent [`SequencerState`] delivered to each audio node.
#[derive(Debug, Default)]
pub struct SequencerSentStateCache(audio_engine::hashbrown::HashMap<NodeId, SequencerState>);

/// Syncs sequencer state from `TonaRackState` to the audio engine.
///
/// Skips while a preset is loading or before a node is spawned in `SyncState`,
/// inserts into its deduplication cache only after `Ok(())`, retries transient
/// queue backpressure on the next frame, and prunes deleted or replaced node UUIDs.
pub fn sync_sequencer_state(
    query: Query<&NodeId>,
    state: Res<crate::core::state::TonaRackState>,
    backend: Res<AudioBackend>,
    sync_state: Res<crate::audio::backend::SyncState>,
    mut last_sent_state: Local<SequencerSentStateCache>,
    mut retry_pending: Local<bool>,
) {
    if sync_state.loading_preset
        || (!state.is_changed() && !sync_state.is_changed() && !*retry_pending)
    {
        return;
    }

    last_sent_state.0.retain(|id, _| {
        state
            .nodes
            .get(&id.0)
            .is_some_and(|nd| nd.state.as_any().is::<SequencerState>())
    });

    let mut any_failed = false;

    for id in &query {
        if !sync_state.spawned_nodes.contains(id) {
            continue;
        }
        if let Some(node_data) = state.nodes.get(&id.0)
            && let Some(sequencer_state) = node_data.state.as_any().downcast_ref::<SequencerState>()
        {
            if last_sent_state.0.get(id) == Some(sequencer_state) {
                continue;
            }

            match backend
                .command_sender
                .try_send(AudioCommand::SendNodeMessage(
                    (*id).into(),
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        sequencer_state.clone(),
                    )),
                )) {
                Ok(()) => {
                    last_sent_state.0.insert(*id, sequencer_state.clone());
                }
                Err(e) => {
                    any_failed = true;
                    error!("Failed to send sequencer state update: {e:?}");
                }
            }
        }
    }

    *retry_pending = any_failed;
}
