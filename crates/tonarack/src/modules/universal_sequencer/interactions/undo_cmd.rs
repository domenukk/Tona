//! Undo/redo command for atomic [`SequencerState`] snapshots (step edits, pattern clear, length,
//! direction, and arpeggiator mode changes).

use std::sync::Arc;

use audio_engine::data_model::SequencerState;
use bevy::prelude::{Commands, World, error};

use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::{GraphMessage, NodeId},
    },
    core::state::TonaRackState,
    ui::undo::{UndoCommand, UndoStack},
};

/// Atomic snapshot-based undo/redo command for a `Universal Sequencer` node.
#[derive(Debug)]
pub struct SequencerSnapshotCommand {
    pub node_id: NodeId,
    pub label: &'static str,
    pub before: SequencerState,
    pub after: SequencerState,
}

impl SequencerSnapshotCommand {
    /// Applies a [`SequencerState`] snapshot to both `TonaRackState` and the live `AudioBackend`.
    fn apply_snapshot(world: &mut World, node_id: NodeId, snapshot: &SequencerState) {
        if let Some(mut state) = world.get_resource_mut::<TonaRackState>()
            && let Some(node_data) = state.nodes.get_mut(&node_id.0)
            && let Some(seq_state) = node_data
                .state
                .as_any_mut()
                .downcast_mut::<SequencerState>()
        {
            *seq_state = snapshot.clone();
        }
        if let Some(backend) = world.get_resource::<AudioBackend>() {
            let msg = GraphMessage::Custom(Arc::new(snapshot.clone()));
            if let Err(err) = backend
                .command_sender
                .try_send(AudioCommand::SendNodeMessage(node_id.into(), msg))
            {
                error!("Failed to sync sequencer undo/redo snapshot to audio thread: {err:?}");
            }
        }
    }
}

impl UndoCommand for SequencerSnapshotCommand {
    fn node_id(&self) -> Option<NodeId> {
        Some(self.node_id)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn execute(&mut self, world: &mut World) {
        Self::apply_snapshot(world, self.node_id, &self.after);
    }

    fn undo(&mut self, world: &mut World) {
        Self::apply_snapshot(world, self.node_id, &self.before);
    }

    fn description(&self) -> String {
        format!("Sequencer: {}", self.label)
    }
}

/// Records an already-applied [`SequencerState`] transition onto [`UndoStack`] when present.
pub(super) fn record_sequencer_undo(
    commands: &mut Commands,
    node_id: NodeId,
    label: &'static str,
    before: SequencerState,
    after: SequencerState,
) {
    commands.queue(move |world: &mut World| {
        if let Some(mut stack) = world.get_resource_mut::<UndoStack>() {
            let cursor = stack.cursor;
            if cursor < stack.stack.len() {
                stack.stack.truncate(cursor);
            }
            stack.stack.push(Box::new(SequencerSnapshotCommand {
                node_id,
                label,
                before,
                after,
            }));
            stack.cursor += 1;
            let max_depth = stack.max_depth;
            if max_depth > 0 && stack.stack.len() > max_depth {
                let overflow = stack.stack.len() - max_depth;
                stack.stack.drain(0..overflow);
                stack.cursor = stack.cursor.saturating_sub(overflow);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use audio_engine::data_model::NoteEvent;
    use bevy::prelude::App;
    use uuid::Uuid;

    use super::*;
    use crate::core::state::NodeData;

    #[test]
    fn test_sequencer_snapshot_command_undo_redo_round_trip() {
        let mut app = App::new();
        let node_id = NodeId(Uuid::new_v4());
        let before = SequencerState::default();
        let mut after = before.clone();
        after.sequencer_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            trigger: true,
            velocity: 0.9,
            note: 64,
            ..Default::default()
        });

        let mut rack = TonaRackState::default();
        rack.nodes.insert(
            node_id.0,
            NodeData {
                name: Some("Universal Sequencer".to_string()),
                state: Box::new(before.clone()),
                position: bevy::math::Vec2::ZERO,
                group_id: None,
                metadata: crate::core::state::NodeMetadata::default(),
            },
        );
        app.insert_resource(rack);
        app.insert_resource(UndoStack {
            stack: Vec::new(),
            cursor: 0,
            max_depth: 10,
        });

        app.world_mut()
            .resource_scope(|world, mut stack: bevy::prelude::Mut<UndoStack>| {
                stack.push(
                    Box::new(SequencerSnapshotCommand {
                        node_id,
                        label: "Toggle Step",
                        before: before.clone(),
                        after: after.clone(),
                    }),
                    world,
                );
                assert!(stack.can_undo());
                let count_after_exec = world
                    .resource::<TonaRackState>()
                    .nodes
                    .get(&node_id.0)
                    .unwrap()
                    .state
                    .as_any()
                    .downcast_ref::<SequencerState>()
                    .unwrap()
                    .sequencer_data
                    .tracks[0]
                    .patterns[0]
                    .active_notes()
                    .len();
                assert_eq!(count_after_exec, 1);

                stack.undo(world);
                assert!(stack.can_redo());
                let count_after_undo = world
                    .resource::<TonaRackState>()
                    .nodes
                    .get(&node_id.0)
                    .unwrap()
                    .state
                    .as_any()
                    .downcast_ref::<SequencerState>()
                    .unwrap()
                    .sequencer_data
                    .tracks[0]
                    .patterns[0]
                    .active_notes()
                    .len();
                assert_eq!(count_after_undo, 0);

                stack.redo(world);
                let count_after_redo = world
                    .resource::<TonaRackState>()
                    .nodes
                    .get(&node_id.0)
                    .unwrap()
                    .state
                    .as_any()
                    .downcast_ref::<SequencerState>()
                    .unwrap()
                    .sequencer_data
                    .tracks[0]
                    .patterns[0]
                    .active_notes()
                    .len();
                assert_eq!(count_after_redo, 1);
            });
    }
}
