//! Engine-level undo/redo command history.
//!
//! [`CommandHistory`] maintains a cursor-based stack of [`crate::commands::UndoAction`]s
//! and can generate the corresponding [`crate::commands::AudioCommand`]s to reverse or
//! re-apply each action.  It is intentionally `no_std`-compatible and
//! Bevy-free so that any UI layer (or headless test harness) can use it.

#[cfg(test)]
use alloc::borrow::Cow;
use alloc::{boxed::Box, vec::Vec};

use crate::commands::{AudioCommand, UndoAction};

/// Default maximum depth for the undo history.
const DEFAULT_MAX_DEPTH: usize = 256;

/// A cursor-based undo/redo history that lives inside the audio engine.
///
/// New actions are pushed at `cursor`, truncating any redo tail.
/// `undo()` moves the cursor backward and returns the `AudioCommand`
/// needed to reverse the action.  `redo()` moves it forward and
/// returns the command to re-apply it.
#[derive(Debug)]
pub struct CommandHistory {
    /// Ordered list of reversible actions.
    actions: Vec<UndoAction>,
    /// Index of the *next* action to redo (or where the next push lands).
    /// `0` means nothing to undo; `actions.len()` means nothing to redo.
    cursor: usize,
    /// Maximum number of actions retained.  Oldest entries are evicted
    /// when the limit is exceeded.
    max_depth: usize,
}

impl Default for CommandHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandHistory {
    /// Creates an empty history with the default maximum depth (`256`).
    #[must_use]
    pub fn new() -> Self {
        Self {
            actions: Vec::with_capacity(DEFAULT_MAX_DEPTH),
            cursor: 0,
            max_depth: DEFAULT_MAX_DEPTH,
        }
    }

    /// Creates an empty history with the specified maximum depth.
    #[must_use]
    pub fn with_max_depth(max_depth: usize) -> Self {
        Self {
            actions: Vec::with_capacity(max_depth.min(DEFAULT_MAX_DEPTH)),
            cursor: 0,
            max_depth,
        }
    }

    /// Pushes a new action onto the stack.
    ///
    /// Any actions ahead of the current cursor (the "redo tail") are
    /// discarded, matching standard undo/redo semantics.
    pub fn push(&mut self, action: UndoAction) {
        // Truncate redo tail.
        if self.cursor < self.actions.len() {
            self.actions.truncate(self.cursor);
        }

        self.actions.push(action);
        self.cursor += 1;

        // Evict oldest if we've exceeded the limit.
        if self.max_depth > 0 && self.actions.len() > self.max_depth {
            let overflow = self.actions.len() - self.max_depth;
            self.actions.drain(0..overflow);
            self.cursor = self.cursor.saturating_sub(overflow);
        }
    }

    /// Undoes the most recent action and returns the [`AudioCommand`]
    /// that must be sent to the engine to reverse it.
    ///
    /// For structural actions (like `NodeDespawned`) that carry owned
    /// data (e.g., a `Box<dyn GraphNode>`), ownership is **moved** out
    /// of the history entry via `take()`.  This means the entry can
    /// only be undone once — subsequent redo will emit a `ForceRebuild`
    /// instead of a `SpawnNode` with the original node data.
    ///
    /// Returns `None` when there is nothing left to undo.
    pub fn undo(&mut self) -> Option<AudioCommand> {
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.actions.get_mut(self.cursor).map(reverse_action)
    }

    /// Redoes the next undone action and returns the [`AudioCommand`]
    /// that must be sent to the engine to re-apply it.
    ///
    /// Returns `None` when there is nothing left to redo.
    pub fn redo(&mut self) -> Option<AudioCommand> {
        if self.cursor >= self.actions.len() {
            return None;
        }
        let cmd = self.actions.get(self.cursor).map(reapply_action);
        self.cursor += 1;
        cmd
    }

    /// Returns `true` when `undo()` would produce a command.
    #[must_use]
    pub const fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    /// Returns `true` when `redo()` would produce a command.
    #[must_use]
    pub const fn can_redo(&self) -> bool {
        self.cursor < self.actions.len()
    }

    /// The number of actions that can currently be undone.
    #[must_use]
    pub const fn undo_count(&self) -> usize {
        self.cursor
    }

    /// The number of actions that can currently be redone.
    #[must_use]
    pub const fn redo_count(&self) -> usize {
        self.actions.len() - self.cursor
    }

    /// Total number of actions stored (undo + redo).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.actions.len()
    }

    /// Returns `true` if the history contains no actions.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    /// Discards all history, resetting to a clean state.
    pub fn clear(&mut self) {
        self.actions.clear();
        self.cursor = 0;
    }
}

/// Produces the [`AudioCommand`] that reverses `action`.
///
/// Takes `&mut` because `NodeDespawned` needs to move ownership
/// of the stored `Box<dyn GraphNode>` into the `SpawnNode` command.
fn reverse_action(action: &mut UndoAction) -> AudioCommand {
    match action {
        UndoAction::NodeSpawned(id) => AudioCommand::DespawnNode(*id),

        UndoAction::NodeDespawned(id, node) => {
            // Take ownership of the stored node for the SpawnNode command.
            // Replace with a dummy so the entry remains valid but empty.
            let taken = core::mem::replace(node, Box::new(crate::mock::PlaceholderNode));
            AudioCommand::SpawnNode(*id, taken)
        }

        UndoAction::ParamUpdated {
            node_id,
            name,
            old_value,
            ..
        } => AudioCommand::UpdateParam(*node_id, name.clone(), *old_value),

        UndoAction::ClipEdited {
            track_index,
            clip_index,
            ..
        } => {
            // Clip edits live in the arranger/UI layer; ForceRebuild syncs engine state.
            crate::logging::debug!(
                "Undo ClipEdited: track={track_index}, clip={clip_index} → ForceRebuild"
            );
            AudioCommand::ForceRebuild
        }

        UndoAction::RoutingChanged { .. } => {
            // Full topology is rebuilt by the UI after restoring wires.
            AudioCommand::ForceRebuild
        }

        UndoAction::MidiEdited {
            track_index,
            clip_index,
            ..
        } => {
            crate::logging::debug!(
                "Undo MidiEdited: track={track_index}, clip={clip_index} → ForceRebuild"
            );
            AudioCommand::ForceRebuild
        }
    }
}

/// Produces the [`AudioCommand`] that re-applies `action` (redo).
///
/// Structural actions that transferred ownership during `undo()`
/// (e.g., `NodeDespawned` whose node was moved to a `SpawnNode`
/// command) will emit `ForceRebuild` as a fallback.
fn reapply_action(action: &UndoAction) -> AudioCommand {
    match action {
        UndoAction::NodeSpawned(_id) => {
            // We lack the original node data; UI must re-send SpawnNode.
            AudioCommand::ForceRebuild
        }

        UndoAction::NodeDespawned(id, _node) => {
            // We cannot clone a `dyn GraphNode`; ask the UI to rebuild.
            crate::logging::debug!("Undo NodeDespawned: {id:?} → ForceRebuild (UI must re-spawn)");
            AudioCommand::ForceRebuild
        }
        UndoAction::ParamUpdated {
            node_id,
            name,
            new_value,
            ..
        } => AudioCommand::UpdateParam(*node_id, name.clone(), *new_value),

        UndoAction::ClipEdited { .. }
        | UndoAction::RoutingChanged { .. }
        | UndoAction::MidiEdited { .. } => AudioCommand::ForceRebuild,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::NodeId;

    fn make_node_id(n: u128) -> NodeId {
        NodeId(uuid::Uuid::from_u128(n))
    }

    /// Helper to build a `ParamUpdated` action concisely in tests.
    fn param_updated(
        node_id: NodeId,
        name: &'static str,
        old_value: f32,
        new_value: f32,
    ) -> UndoAction {
        UndoAction::ParamUpdated {
            node_id,
            name: Cow::Borrowed(name),
            old_value,
            new_value,
        }
    }

    #[test]
    fn test_push_and_undo_param_update() {
        let mut history = CommandHistory::new();
        let node_id = make_node_id(1);

        history.push(param_updated(node_id, "volume", 0.5, 0.8));

        assert!(history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.undo_count(), 1);

        let cmd = history.undo().expect("should produce undo command");
        match cmd {
            AudioCommand::UpdateParam(id, name, val) => {
                assert_eq!(id, node_id);
                assert_eq!(&*name, "volume");
                assert!((val - 0.5).abs() < f32::EPSILON);
            }
            other => panic!("expected UpdateParam, got {other:?}"),
        }

        assert!(!history.can_undo());
        assert!(history.can_redo());
    }

    #[test]
    fn test_redo_after_undo() {
        let mut history = CommandHistory::new();
        let node_id = make_node_id(2);

        history.push(param_updated(node_id, "gain", 0.8, 1.0));

        history.undo();

        let cmd = history.redo().expect("should produce redo command");
        // Redo of ParamUpdated now emits UpdateParam with the new_value
        match cmd {
            AudioCommand::UpdateParam(id, name, val) => {
                assert_eq!(id, node_id);
                assert_eq!(&*name, "gain");
                assert!((val - 1.0).abs() < f32::EPSILON);
            }
            other => panic!("expected UpdateParam, got {other:?}"),
        }

        assert!(history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn test_push_clears_redo_tail() {
        let mut history = CommandHistory::new();
        let node_id = make_node_id(3);

        history.push(param_updated(node_id, "a", 1.0, 1.5));
        history.push(param_updated(node_id, "b", 2.0, 2.5));
        history.push(param_updated(node_id, "c", 3.0, 3.5));

        // Undo twice to create redo tail
        history.undo();
        history.undo();
        assert_eq!(history.undo_count(), 1);
        assert_eq!(history.redo_count(), 2);

        // Push a new action — redo tail should be gone
        history.push(param_updated(node_id, "d", 4.0, 4.5));
        assert_eq!(history.undo_count(), 2);
        assert_eq!(history.redo_count(), 0);
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn test_undo_spawn_produces_despawn() {
        let mut history = CommandHistory::new();
        let node_id = make_node_id(10);

        history.push(UndoAction::NodeSpawned(node_id));

        let cmd = history.undo().expect("should produce undo command");
        assert!(matches!(cmd, AudioCommand::DespawnNode(id) if id == node_id));
    }

    #[test]
    fn test_undo_despawn_produces_spawn() {
        let mut history = CommandHistory::new();
        let node_id = make_node_id(11);
        let placeholder_node: Box<dyn crate::graph::GraphNode> =
            Box::new(crate::mock::PlaceholderNode);

        history.push(UndoAction::NodeDespawned(node_id, placeholder_node));

        let cmd = history.undo().expect("should produce undo command");
        assert!(matches!(cmd, AudioCommand::SpawnNode(id, _) if id == node_id));
    }

    #[test]
    fn test_empty_history_undo_returns_none() {
        let mut history = CommandHistory::new();
        assert!(history.undo().is_none());
        assert!(!history.can_undo());
    }

    #[test]
    fn test_empty_history_redo_returns_none() {
        let mut history = CommandHistory::new();
        assert!(history.redo().is_none());
        assert!(!history.can_redo());
    }

    #[test]
    fn test_max_depth_eviction() {
        let mut history = CommandHistory::with_max_depth(3);
        let node_id = make_node_id(20);

        for i in 0..5 {
            history.push(param_updated(node_id, "x", i as f32, (i + 1) as f32));
        }

        assert_eq!(history.len(), 3);
        assert_eq!(history.undo_count(), 3);

        // Oldest actions (i=0, i=1) were evicted; remaining are i=2,3,4
        // Undoing gets us old_val=4.0 (most recent), then 3.0, then 2.0
        let cmd = history.undo().expect("undo most recent");
        match cmd {
            AudioCommand::UpdateParam(_, _, val) => {
                assert!((val - 4.0).abs() < f32::EPSILON);
            }
            other => panic!("expected UpdateParam, got {other:?}"),
        }
    }

    #[test]
    fn test_clear_resets_state() {
        let mut history = CommandHistory::new();
        let node_id = make_node_id(30);

        history.push(param_updated(node_id, "x", 1.0, 2.0));

        history.clear();
        assert_eq!(history.len(), 0);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.len(), 0);
    }

    #[test]
    fn test_undo_redo_round_trip_multiple_actions() {
        let mut history = CommandHistory::new();
        let n1 = make_node_id(100);
        let n2 = make_node_id(101);

        history.push(UndoAction::NodeSpawned(n1));
        history.push(param_updated(n1, "vol", 0.0, 0.5));
        history.push(UndoAction::NodeSpawned(n2));

        assert_eq!(history.undo_count(), 3);

        // Undo all three
        let c1 = history.undo().unwrap();
        assert!(matches!(c1, AudioCommand::DespawnNode(id) if id == n2));

        let c2 = history.undo().unwrap();
        assert!(matches!(c2, AudioCommand::UpdateParam(..)));

        let c3 = history.undo().unwrap();
        assert!(matches!(c3, AudioCommand::DespawnNode(id) if id == n1));

        assert!(!history.can_undo());
        assert_eq!(history.redo_count(), 3);

        // Redo the first one
        let r1 = history.redo().unwrap();
        // Redo of NodeSpawned → ForceRebuild (UI must re-send)
        assert!(matches!(r1, AudioCommand::ForceRebuild));
    }

    #[test]
    fn test_undo_routing_changed_produces_force_rebuild() {
        let mut history = CommandHistory::new();
        history.push(UndoAction::RoutingChanged {
            old_wires: alloc::vec![],
        });

        let cmd = history.undo().expect("should produce command");
        assert!(matches!(cmd, AudioCommand::ForceRebuild));
    }

    #[test]
    fn test_max_depth_zero_means_unlimited() {
        // max_depth of 0 should not evict anything (acts as unlimited)
        let mut history = CommandHistory::with_max_depth(0);
        let node_id = make_node_id(40);

        for i in 0..100 {
            history.push(param_updated(node_id, "x", i as f32, (i + 1) as f32));
        }

        assert_eq!(history.len(), 100);
    }

    #[test]
    fn test_default_impl() {
        let history = CommandHistory::default();
        assert_eq!(history.len(), 0);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn test_undo_clip_edited_produces_force_rebuild() {
        let mut history = CommandHistory::new();
        history.push(UndoAction::ClipEdited {
            track_index: 0,
            clip_index: 1,
            old_clip: Box::new(crate::data_model::arranger::Clip {
                start_beat: 0.0,
                length_beats: 4.0,
                start_bar: 0,
                length_bars: 1,
                track_target: 0,
                data: crate::data_model::arranger::ClipData::Midi(alloc::vec![]),
                preset_override: None,
                detected_bpm: None,
                target_duration_beats: None,
                fade_in_beats: 0.0,
                fade_out_beats: 0.0,
                warp_mode: crate::data_model::arranger::WarpMode::None,
                warp_markers: alloc::vec![],
                pitch_curve: None,
                length_override: None,
                dynamic_length_variations: alloc::vec![],
            }),
        });

        let cmd = history.undo().expect("should produce command");
        assert!(matches!(cmd, AudioCommand::ForceRebuild));
    }

    #[test]
    fn test_undo_midi_edited_produces_force_rebuild() {
        let mut history = CommandHistory::new();
        history.push(UndoAction::MidiEdited {
            track_index: 0,
            clip_index: 0,
            old_events: alloc::vec![],
        });

        let cmd = history.undo().expect("should produce command");
        assert!(matches!(cmd, AudioCommand::ForceRebuild));
    }

    #[test]
    fn test_interleaved_undo_redo() {
        let mut history = CommandHistory::new();
        let node_id = make_node_id(50);

        history.push(param_updated(node_id, "a", 1.0, 1.5));
        history.push(param_updated(node_id, "b", 2.0, 2.5));

        // Undo one
        let c = history.undo().unwrap();
        assert!(matches!(c, AudioCommand::UpdateParam(_, _, v) if (v - 2.0).abs() < f32::EPSILON));

        // Redo it — now emits UpdateParam with new_value instead of ForceRebuild
        let c = history.redo().unwrap();
        assert!(matches!(c, AudioCommand::UpdateParam(_, _, v) if (v - 2.5).abs() < f32::EPSILON));

        // Undo both
        history.undo();
        history.undo();
        assert_eq!(history.undo_count(), 0);
        assert_eq!(history.redo_count(), 2);

        // Push new — redo tail gone
        history.push(UndoAction::NodeSpawned(node_id));
        assert_eq!(history.len(), 1);
        assert_eq!(history.redo_count(), 0);
    }
}
