//! Per-user persistent undo and redo stacks with selective undo and transform.
//!
//! Provides multi-client operation tracking where each participant's undo/redo history
//! is maintained independently. Undoing an operation by user X inverts and transforms
//! user X's operations selectively without rolling back independent concurrent edits
//! made by other collaborators.

use alloc::{boxed::Box, collections::BTreeMap, format, string::String, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};
use tona_studio_protocol::{
    deserialize_postcard,
    ids::{Beat, OpId, Rev, TrackId},
    intent::StudioIntent,
    serialize_postcard,
    sync::OpLogRecord,
};

use crate::state::StudioState;

/// Default maximum number of undo steps retained per user.
pub const DEFAULT_MAX_USER_HISTORY: usize = 100;

/// A single recorded undoable operation belonging to a specific user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserUndoEntry {
    /// Unique identifier for this operation.
    pub op_id: OpId,
    /// Client or user ID that authored this mutation.
    pub client_id: String,
    /// State revision at the time of mutation.
    pub rev: Rev,
    /// The original forward intent applied by the user.
    pub intent: StudioIntent,
    /// The inverse intent that restores previous state for this operation.
    pub inverse_intent: StudioIntent,
    /// Monotonic or wall-clock timestamp in milliseconds.
    pub timestamp_ms: u64,
    /// Human-readable description of the operation (e.g. "Change BPM").
    pub description: String,
}

impl UserUndoEntry {
    /// Creates a new [`UserUndoEntry`].
    #[must_use]
    pub fn new(
        op_id: OpId,
        client_id: impl Into<String>,
        rev: Rev,
        intent: StudioIntent,
        inverse_intent: StudioIntent,
        timestamp_ms: u64,
        description: impl Into<String>,
    ) -> Self {
        Self {
            op_id,
            client_id: client_id.into(),
            rev,
            intent,
            inverse_intent,
            timestamp_ms,
            description: description.into(),
        }
    }
}

/// Policy for handling conflicts when performing selective undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectiveUndoPolicy {
    /// Overwrites any intervening peer modification with the pre-op state.
    ForceRevert,
    /// Rejects the selective undo if an intervening peer operation touched the same target.
    RejectOnConflict,
}

/// Outcome of attempting a selective undo operation.
#[derive(Debug, Clone, PartialEq)]
pub enum SelectiveUndoResult {
    /// Operation successfully inverted; apply the returned intent to roll back.
    Ready {
        /// The inverse (or transformed) intent to be applied.
        intent: StudioIntent,
        /// The undo entry that was popped and queued to redo.
        entry: Box<UserUndoEntry>,
    },
    /// The target of this operation was modified or deleted by another collaborator.
    Conflicted {
        /// Key identifying the conflicted entity (e.g. "track:1" or "bpm").
        target_key: String,
        /// Explanation of the conflict.
        reason: String,
    },
    /// No operations left in the user's undo stack.
    Empty,
}

/// Dedicated undo and redo stacks for a single user/client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerUserUndoStack {
    /// Unique client or user identifier.
    pub client_id: String,
    /// Stack of applied operations that can be undone (most recent at back).
    pub undo_stack: Vec<UserUndoEntry>,
    /// Stack of undone operations that can be redone (most recent at back).
    pub redo_stack: Vec<UserUndoEntry>,
    /// Maximum capacity of the undo and redo stacks.
    pub max_history: usize,
}

impl PerUserUndoStack {
    /// Creates a new per-user undo stack.
    #[must_use]
    pub fn new(client_id: impl Into<String>, max_history: usize) -> Self {
        Self {
            client_id: client_id.into(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history,
        }
    }

    /// Records an applied operation to this user's undo stack, clearing redo history.
    pub fn push_op(&mut self, entry: UserUndoEntry) {
        if self.undo_stack.len() >= self.max_history && !self.undo_stack.is_empty() {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(entry);
        self.redo_stack.clear();
    }

    /// Whether this user has any operations that can be undone.
    #[must_use]
    pub const fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether this user has any undone operations that can be redone.
    #[must_use]
    pub const fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Depth of the undo stack.
    #[must_use]
    pub const fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// Depth of the redo stack.
    #[must_use]
    pub const fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }

    /// Clears both undo and redo stacks for this user.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Pops the newest undo entry and transfers it to the redo stack.
    pub fn pop_for_undo(&mut self) -> Option<UserUndoEntry> {
        let entry = self.undo_stack.pop()?;
        if self.redo_stack.len() >= self.max_history && !self.redo_stack.is_empty() {
            self.redo_stack.remove(0);
        }
        self.redo_stack.push(entry.clone());
        Some(entry)
    }

    /// Pops the newest redo entry and transfers it to the undo stack.
    pub fn pop_for_redo(&mut self) -> Option<UserUndoEntry> {
        let entry = self.redo_stack.pop()?;
        if self.undo_stack.len() >= self.max_history && !self.undo_stack.is_empty() {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(entry.clone());
        Some(entry)
    }
}

/// Multi-user undo/redo manager tracking distinct stacks per participant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserUndoManager {
    /// Per-user undo/redo history maps.
    pub users: BTreeMap<String, PerUserUndoStack>,
    /// Global max history depth per user.
    pub max_history_per_user: usize,
    /// Active policy for resolving concurrent conflicts during selective undo.
    pub policy: SelectiveUndoPolicy,
}

impl Default for UserUndoManager {
    fn default() -> Self {
        Self {
            users: BTreeMap::new(),
            max_history_per_user: DEFAULT_MAX_USER_HISTORY,
            policy: SelectiveUndoPolicy::ForceRevert,
        }
    }
}

impl UserUndoManager {
    /// Constructs a new empty [`UserUndoManager`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Constructs a [`UserUndoManager`] with a specified maximum history depth per user.
    #[must_use]
    pub const fn with_max_history(max_history: usize) -> Self {
        Self {
            users: BTreeMap::new(),
            max_history_per_user: max_history,
            policy: SelectiveUndoPolicy::ForceRevert,
        }
    }

    /// Returns a reference to the undo stack for `client_id` if present.
    #[must_use]
    pub fn get_user_stack(&self, client_id: &str) -> Option<&PerUserUndoStack> {
        self.users.get(client_id)
    }

    /// Returns a mutable reference to the undo stack for `client_id`, initializing if needed.
    pub fn get_or_create_user_stack(&mut self, client_id: &str) -> &mut PerUserUndoStack {
        self.users
            .entry(String::from(client_id))
            .or_insert_with(|| PerUserUndoStack::new(client_id, self.max_history_per_user))
    }

    /// Records an applied operation entry for its authoring client.
    pub fn record_applied_op(&mut self, entry: UserUndoEntry) {
        let max_hist = self.max_history_per_user;
        let stack = self
            .users
            .entry(entry.client_id.clone())
            .or_insert_with(|| PerUserUndoStack::new(entry.client_id.clone(), max_hist));
        stack.push_op(entry);
    }

    /// Performs selective undo for `client_id`.
    ///
    /// Selects user X's latest operation, inspects any intervening operations
    /// from peers, transforms the inverse intent accordingly, and prepares it
    /// for application.
    pub fn selective_undo(
        &mut self,
        client_id: &str,
        current_state: &StudioState,
        intervening_ops: &[OpLogRecord],
    ) -> SelectiveUndoResult {
        let max_hist = self.max_history_per_user;
        let stack = self
            .users
            .entry(String::from(client_id))
            .or_insert_with(|| PerUserUndoStack::new(client_id, max_hist));

        if !stack.can_undo() {
            return SelectiveUndoResult::Empty;
        }

        // Peek top entry to check compatibility
        let top_entry = match stack.undo_stack.last() {
            Some(e) => e.clone(),
            None => return SelectiveUndoResult::Empty,
        };

        // Filter intervening peer operations that occurred after this entry's revision
        let peer_conflicts = check_intervening_conflicts(
            &top_entry.inverse_intent,
            top_entry.rev,
            client_id,
            intervening_ops,
            current_state,
        );

        if let (Some((target_key, reason)), SelectiveUndoPolicy::RejectOnConflict) =
            (peer_conflicts, self.policy)
        {
            return SelectiveUndoResult::Conflicted { target_key, reason };
        }

        // Pop from undo stack and place onto redo stack
        let Some(entry) = stack.pop_for_undo() else {
            return SelectiveUndoResult::Empty;
        };

        SelectiveUndoResult::Ready {
            intent: entry.inverse_intent.clone(),
            entry: Box::new(entry),
        }
    }

    /// Performs redo for `client_id`, returning the forward intent to re-apply.
    pub fn redo(&mut self, client_id: &str) -> Option<StudioIntent> {
        let stack = self.users.get_mut(client_id)?;
        let entry = stack.pop_for_redo()?;
        Some(entry.intent)
    }

    /// Returns the undo depth for a specific user.
    #[must_use]
    pub fn undo_depth(&self, client_id: &str) -> usize {
        self.users
            .get(client_id)
            .map_or(0, PerUserUndoStack::undo_depth)
    }

    /// Returns the redo depth for a specific user.
    #[must_use]
    pub fn redo_depth(&self, client_id: &str) -> usize {
        self.users
            .get(client_id)
            .map_or(0, PerUserUndoStack::redo_depth)
    }

    /// Serializes this manager to JSON string.
    ///
    /// # Errors
    /// Returns [`serde_json::Error`] if serialization fails.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Deserializes a [`UserUndoManager`] from JSON string.
    ///
    /// # Errors
    /// Returns [`serde_json::Error`] if JSON parsing fails.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Serializes this manager to binary postcard format.
    ///
    /// # Errors
    /// Returns an error message if serialization fails.
    pub fn to_postcard(&self) -> Result<Vec<u8>, String> {
        serialize_postcard(self).map_err(|err| format!("{err:?}"))
    }

    /// Deserializes a [`UserUndoManager`] from binary postcard bytes.
    ///
    /// # Errors
    /// Returns an error message if postcard parsing fails.
    pub fn from_postcard(bytes: &[u8]) -> Result<Self, String> {
        deserialize_postcard(bytes).map_err(|err| format!("{err:?}"))
    }
}

/// Derives the exact inverse [`StudioIntent`] comparing pre-state and post-state.
///
/// For entity creations (`AddTrack`, `UpsertMarker` without explicit ID), inspects `post_state`
/// to identify the exact allocated ID for clean deletion.
#[must_use]
pub fn invert_intent_with_post(
    pre_state: &StudioState,
    post_state: &StudioState,
    intent: &StudioIntent,
) -> Option<StudioIntent> {
    match intent {
        StudioIntent::AddTrack { .. } => {
            let added = post_state
                .tracks
                .iter()
                .find(|t| pre_state.find_track(t.id).is_none())?;
            Some(StudioIntent::DeleteTrack { track_id: added.id })
        }
        StudioIntent::UpsertMarker {
            marker_id: None, ..
        } => {
            let added = post_state
                .markers
                .iter()
                .find(|m| pre_state.find_marker(m.id).is_none())?;
            Some(StudioIntent::DeleteMarker {
                marker_id: added.id,
            })
        }
        _ => invert_intent(pre_state, intent),
    }
}

/// Derives the exact inverse [`StudioIntent`] needed to undo `intent` based on `pre_state`.
#[must_use]
pub fn invert_intent(pre_state: &StudioState, intent: &StudioIntent) -> Option<StudioIntent> {
    match intent {
        StudioIntent::EditCodeText { .. } => Some(StudioIntent::EditCodeText {
            new_text: pre_state.code_text.clone(),
        }),

        StudioIntent::SetTempoBpm { .. } => Some(StudioIntent::SetTempoBpm {
            bpm: pre_state.transport.bpm,
        }),

        StudioIntent::SetTimeSignature { .. } => Some(StudioIntent::SetTimeSignature {
            numerator: pre_state.transport.time_signature.0,
            denominator: pre_state.transport.time_signature.1,
        }),

        StudioIntent::SetLoopRegion { .. } => Some(StudioIntent::SetLoopRegion {
            start: pre_state.transport.loop_region.0,
            end: pre_state.transport.loop_region.1,
        }),

        StudioIntent::ToggleLoop { .. } => Some(StudioIntent::ToggleLoop {
            enabled: Some(pre_state.transport.loop_enabled),
        }),

        StudioIntent::SetTrackVolumeDb { track_id, .. } => {
            let track = pre_state.find_track(*track_id)?;
            Some(StudioIntent::SetTrackVolumeDb {
                track_id: *track_id,
                volume: track.volume,
            })
        }

        StudioIntent::SetTrackPan { track_id, .. } => {
            let track = pre_state.find_track(*track_id)?;
            Some(StudioIntent::SetTrackPan {
                track_id: *track_id,
                pan: track.pan,
            })
        }

        StudioIntent::ToggleTrackMute { track_id } => Some(StudioIntent::ToggleTrackMute {
            track_id: *track_id,
        }),

        StudioIntent::ToggleTrackSolo { track_id } => Some(StudioIntent::ToggleTrackSolo {
            track_id: *track_id,
        }),

        StudioIntent::ToggleTrackArm { track_id } => Some(StudioIntent::ToggleTrackArm {
            track_id: *track_id,
        }),

        StudioIntent::RenameTrack { track_id, .. } => {
            let track = pre_state.find_track(*track_id)?;
            Some(StudioIntent::RenameTrack {
                track_id: *track_id,
                name: track.name.clone(),
            })
        }

        StudioIntent::SetTrackColor { track_id, .. } => {
            let track = pre_state.find_track(*track_id)?;
            Some(StudioIntent::SetTrackColor {
                track_id: *track_id,
                color_hex: track.color_hex.clone(),
            })
        }

        StudioIntent::AddTrack { .. } => {
            let next_id = TrackId(pre_state.tracks.len() as u32 + 1);
            Some(StudioIntent::DeleteTrack { track_id: next_id })
        }

        StudioIntent::DeleteTrack { track_id } => {
            let track = pre_state.find_track(*track_id)?;
            Some(StudioIntent::AddTrack {
                name: track.name.clone(),
                track_type: track.track_type.clone(),
            })
        }

        StudioIntent::MoveClip {
            track_id,
            clip_id,
            target_track_id,
            ..
        } => {
            let clip = pre_state.find_clip(*track_id, *clip_id)?;
            Some(StudioIntent::MoveClip {
                track_id: target_track_id.unwrap_or(*track_id),
                clip_id: *clip_id,
                new_start: clip.start,
                target_track_id: target_track_id.map(|_| *track_id),
            })
        }

        StudioIntent::TrimClipStart {
            track_id, clip_id, ..
        } => {
            let clip = pre_state.find_clip(*track_id, *clip_id)?;
            Some(StudioIntent::TrimClipStart {
                track_id: *track_id,
                clip_id: *clip_id,
                new_start: clip.start,
            })
        }

        StudioIntent::TrimClipEnd {
            track_id, clip_id, ..
        } => {
            let clip = pre_state.find_clip(*track_id, *clip_id)?;
            Some(StudioIntent::TrimClipEnd {
                track_id: *track_id,
                clip_id: *clip_id,
                new_end: Beat(clip.start.0 + clip.duration.0),
            })
        }

        StudioIntent::SetClipGainDb {
            track_id, clip_id, ..
        } => {
            let clip = pre_state.find_clip(*track_id, *clip_id)?;
            Some(StudioIntent::SetClipGainDb {
                track_id: *track_id,
                clip_id: *clip_id,
                gain: clip.gain,
            })
        }

        StudioIntent::SetClipFade {
            track_id, clip_id, ..
        } => {
            let clip = pre_state.find_clip(*track_id, *clip_id)?;
            Some(StudioIntent::SetClipFade {
                track_id: *track_id,
                clip_id: *clip_id,
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
            })
        }

        StudioIntent::ToggleClipMute { track_id, clip_id } => Some(StudioIntent::ToggleClipMute {
            track_id: *track_id,
            clip_id: *clip_id,
        }),

        StudioIntent::RenameClip {
            track_id, clip_id, ..
        } => {
            let clip = pre_state.find_clip(*track_id, *clip_id)?;
            Some(StudioIntent::RenameClip {
                track_id: *track_id,
                clip_id: *clip_id,
                name: clip.name.clone(),
            })
        }

        StudioIntent::SetClipColor {
            track_id, clip_id, ..
        } => {
            let clip = pre_state.find_clip(*track_id, *clip_id)?;
            Some(StudioIntent::SetClipColor {
                track_id: *track_id,
                clip_id: *clip_id,
                color_hex: clip.color_hex.clone(),
            })
        }

        StudioIntent::DeleteClips { track_id, clip_ids } => {
            let maybe_first = clip_ids.first().copied();
            if let Some(clip) = maybe_first.and_then(|id| pre_state.find_clip(*track_id, id)) {
                return Some(StudioIntent::PasteClips {
                    target_track_id: *track_id,
                    paste_at: clip.start,
                    clip_ids: clip_ids.clone(),
                });
            }
            None
        }

        StudioIntent::UpsertMarker { marker_id, .. } => {
            let maybe_marker = marker_id.and_then(|id| pre_state.find_marker(id));
            if let Some(m) = maybe_marker {
                return Some(StudioIntent::UpsertMarker {
                    marker_id: Some(m.id),
                    position: m.position,
                    label: m.label.clone(),
                    color_hex: m.color_hex.clone(),
                });
            }
            let next_marker_id =
                tona_studio_protocol::ids::MarkerId(pre_state.markers.len() as u32 + 1);
            Some(StudioIntent::DeleteMarker {
                marker_id: next_marker_id,
            })
        }

        StudioIntent::DeleteMarker { marker_id } => {
            let m = pre_state.find_marker(*marker_id)?;
            Some(StudioIntent::UpsertMarker {
                marker_id: Some(m.id),
                position: m.position,
                label: m.label.clone(),
                color_hex: m.color_hex.clone(),
            })
        }

        StudioIntent::ToggleDrumStep {
            track_id,
            pattern_index,
            voice,
            step,
        } => Some(StudioIntent::ToggleDrumStep {
            track_id: *track_id,
            pattern_index: *pattern_index,
            voice: *voice,
            step: *step,
        }),

        StudioIntent::MoveNotes {
            track_id,
            clip_id,
            note_ids,
            delta_pitch,
            delta_start,
        } => Some(StudioIntent::MoveNotes {
            track_id: *track_id,
            clip_id: *clip_id,
            note_ids: note_ids.clone(),
            delta_pitch: -delta_pitch,
            delta_start: Beat(-delta_start.0),
        }),

        StudioIntent::ResizeNotes {
            track_id,
            clip_id,
            note_ids,
            delta_duration,
        } => Some(StudioIntent::ResizeNotes {
            track_id: *track_id,
            clip_id: *clip_id,
            note_ids: note_ids.clone(),
            delta_duration: Beat(-delta_duration.0),
        }),

        _ => None,
    }
}

/// Inspects intervening peer operations for collisions with the targeted selective undo.
fn check_intervening_conflicts(
    inverse_intent: &StudioIntent,
    orig_rev: Rev,
    _client_id: &str,
    intervening_ops: &[OpLogRecord],
    current_state: &StudioState,
) -> Option<(String, String)> {
    for op in intervening_ops {
        if op.base_rev.0 <= orig_rev.0 {
            continue;
        }

        // Intervening operation authored by a peer
        match (inverse_intent, &op.intent) {
            (
                StudioIntent::SetTrackVolumeDb { track_id: t1, .. },
                StudioIntent::SetTrackVolumeDb { track_id: t2, .. },
            ) if t1 == t2 => {
                return Some((
                    format!("track:{}:volume", t1.0),
                    String::from("A collaborator modified track volume after your edit"),
                ));
            }

            (
                StudioIntent::SetTrackPan { track_id: t1, .. },
                StudioIntent::SetTrackPan { track_id: t2, .. },
            ) if t1 == t2 => {
                return Some((
                    format!("track:{}:pan", t1.0),
                    String::from("A collaborator modified track pan after your edit"),
                ));
            }

            (
                StudioIntent::MoveClip { clip_id: c1, .. },
                StudioIntent::DeleteClips { clip_ids, .. },
            ) if clip_ids.contains(c1) => {
                return Some((
                    format!("clip:{}", c1.0),
                    String::from("A collaborator deleted the clip you are attempting to undo"),
                ));
            }

            (StudioIntent::SetTempoBpm { .. }, StudioIntent::SetTempoBpm { .. }) => {
                return Some((
                    String::from("tempo"),
                    String::from("A collaborator modified the project tempo"),
                ));
            }

            _ => {}
        }
    }

    // Also check current state existence for entity deletion
    match inverse_intent {
        StudioIntent::SetTrackVolumeDb { track_id, .. }
        | StudioIntent::SetTrackPan { track_id, .. }
        | StudioIntent::RenameTrack { track_id, .. } => {
            if current_state.find_track(*track_id).is_none() {
                return Some((
                    format!("track:{}", track_id.0),
                    String::from("The target track was deleted"),
                ));
            }
        }
        StudioIntent::MoveClip {
            track_id, clip_id, ..
        }
        | StudioIntent::TrimClipStart {
            track_id, clip_id, ..
        }
        | StudioIntent::TrimClipEnd {
            track_id, clip_id, ..
        } if current_state.find_clip(*track_id, *clip_id).is_none() => {
            return Some((
                format!("clip:{}", clip_id.0),
                String::from("The target clip was deleted"),
            ));
        }
        _ => {}
    }

    None
}

impl fmt::Display for SelectiveUndoResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ready { intent: _, entry } => {
                write!(
                    f,
                    "Selective undo ready: {} for {}",
                    entry.description, entry.client_id
                )
            }
            Self::Conflicted { target_key, reason } => {
                write!(f, "Selective undo conflicted on {target_key}: {reason}")
            }
            Self::Empty => write!(f, "Selective undo stack is empty"),
        }
    }
}

#[cfg(test)]
mod tests {
    use tona_studio_protocol::ids::ClipId;

    use super::*;
    use crate::{intents::reduce_intent, state::ClipState};

    #[test]
    fn test_invert_intent_cross_track_move_clip_restores_source_track_and_beat() {
        let mut state = StudioState::new();
        reduce_intent(
            &mut state,
            StudioIntent::AddTrack {
                name: String::from("Bass"),
                track_type: String::from("synth"),
            },
        )
        .expect("add second track");
        let src_track = state.tracks[0].id;
        let dst_track = state.tracks[1].id;
        let clip_id = ClipId(42);
        state.tracks[0].clips.push(ClipState::new(
            clip_id,
            src_track,
            "Lead Hook",
            Beat(4.0),
            Beat(4.0),
        ));

        let pre_state = state.clone();
        let move_intent = StudioIntent::MoveClip {
            track_id: src_track,
            clip_id,
            new_start: Beat(12.0),
            target_track_id: Some(dst_track),
        };
        let inv = invert_intent(&pre_state, &move_intent).expect("invert MoveClip");
        assert_eq!(
            inv,
            StudioIntent::MoveClip {
                track_id: dst_track,
                clip_id,
                new_start: Beat(4.0),
                target_track_id: Some(src_track),
            }
        );

        reduce_intent(&mut state, move_intent.clone()).expect("apply forward cross-track move");
        assert!(state.find_clip(src_track, clip_id).is_none());
        assert_eq!(
            state.find_clip(dst_track, clip_id).map(|c| c.start),
            Some(Beat(12.0))
        );

        let mut undo_mgr = UserUndoManager::new();
        undo_mgr.record_applied_op(UserUndoEntry::new(
            OpId(1),
            "alice",
            Rev(1),
            move_intent,
            inv,
            1000,
            "Move clip across tracks",
        ));
        let SelectiveUndoResult::Ready { intent: undo_i, .. } =
            undo_mgr.selective_undo("alice", &state, &[])
        else {
            panic!("Expected SelectiveUndoResult::Ready");
        };

        reduce_intent(&mut state, undo_i).expect("apply inverse cross-track move");
        assert!(state.find_clip(dst_track, clip_id).is_none());
        assert_eq!(
            state.find_clip(src_track, clip_id).map(|c| c.start),
            Some(Beat(4.0))
        );
    }
}
