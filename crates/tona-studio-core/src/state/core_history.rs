//! `StudioCore` state machine with bounded, baseline-safe undo/redo history and `O(1)`
//! `song { }` delta undo (`M40.2`, `M40.8`).

use alloc::{boxed::Box, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::{
    ids::{Beat, DeviceId, ParamId, Rev, TrackId},
    intent::StudioIntent,
};

use super::{
    AutomationLaneState, ClipState, DEFAULT_MAX_HISTORY, MarkerState, SectionState, SliceVersions,
    StudioState, bump_all_slices,
};
use crate::intents::{DomainKind, Reject, StateDelta, reduce_intent_in_place};

/// Maximum inter-frame gap (`ms`) within which rapid continuous parameter drags on the exact same
/// target coalesce into a single undo step (`M41.4`).
pub const GESTURE_COALESCE_WINDOW_MS: u64 = 250;

const fn default_baseline_revision() -> Rev {
    Rev(1)
}

const fn default_time_signature() -> (u8, u8) {
    (4, 4)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContinuousGestureTarget {
    DeviceParam {
        track_id: TrackId,
        device_id: DeviceId,
        param_id: ParamId,
    },
    TrackVolume {
        track_id: TrackId,
    },
    TrackPan {
        track_id: TrackId,
    },
    TrackSend {
        track_id: TrackId,
        send_index: u32,
    },
    ModulationDepth {
        track_id: TrackId,
        modulator_id: u32,
    },
}

const fn continuous_gesture_target(intent: &StudioIntent) -> Option<ContinuousGestureTarget> {
    match *intent {
        StudioIntent::SetDeviceParam {
            track_id,
            device_id,
            param_id,
            ..
        } => Some(ContinuousGestureTarget::DeviceParam {
            track_id,
            device_id,
            param_id,
        }),
        StudioIntent::SetTrackVolumeDb { track_id, .. } => {
            Some(ContinuousGestureTarget::TrackVolume { track_id })
        }
        StudioIntent::SetTrackPan { track_id, .. } => {
            Some(ContinuousGestureTarget::TrackPan { track_id })
        }
        StudioIntent::SetTrackSendLevel {
            track_id,
            send_index,
            ..
        } => Some(ContinuousGestureTarget::TrackSend {
            track_id,
            send_index,
        }),
        StudioIntent::SetModulationDepth {
            track_id,
            modulator_id,
            ..
        } => Some(ContinuousGestureTarget::ModulationDepth {
            track_id,
            modulator_id,
        }),
        _ => None,
    }
}

fn is_unseeded_bootstrap_state(state: &StudioState) -> bool {
    state.code_text.trim().is_empty()
        && state.sections.is_empty()
        && state.markers.is_empty()
        && state.scenes.is_empty()
        && state.tracks.iter().all(|t| {
            t.name.eq_ignore_ascii_case("master")
                && t.clips.is_empty()
                && t.devices.is_empty()
                && t.modulators.is_empty()
                && t.automation_lanes.is_empty()
                && t.drum_patterns.is_empty()
                && t.clip_slots.is_empty()
        })
}

/// Reversible lightweight snapshot for `song { }` (and appended `#section`) code edits (`M40.8`, `M41.4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FastSongUndoEntry {
    revision: Rev,
    op_seq: u128,
    next_id_counter: u32,
    slice_versions: SliceVersions,
    bpm: f64,
    #[serde(default = "default_time_signature")]
    time_signature: (u8, u8),
    is_unseeded_bootstrap: bool,
    code_text: String,
    sections: Option<Vec<SectionState>>,
    #[serde(default)]
    markers: Option<Vec<MarkerState>>,
    loop_region: (Beat, Beat),
    loop_enabled: bool,
    workspace_rev: u64,
    last_changed_files: Vec<String>,
    workspace_delta: Vec<(String, Option<String>)>,
    track_clips_delta: Vec<(usize, Vec<ClipState>)>,
    #[serde(default)]
    track_automation_lanes_delta: Vec<(usize, Vec<AutomationLaneState>)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum HistorySnapshot {
    SongDelta(Box<FastSongUndoEntry>),
    Full(Box<StudioState>),
}

impl HistorySnapshot {
    const fn revision(&self) -> Rev {
        match self {
            Self::SongDelta(d) => d.revision,
            Self::Full(s) => s.revision,
        }
    }

    fn is_unseeded_bootstrap(&self) -> bool {
        match self {
            Self::SongDelta(d) => d.is_unseeded_bootstrap,
            Self::Full(s) => is_unseeded_bootstrap_state(s),
        }
    }
}

fn diff_workspace_file_maps(
    old: &alloc::collections::BTreeMap<String, String>,
    new: &alloc::collections::BTreeMap<String, String>,
) -> Vec<String> {
    let mut changed = Vec::new();
    for (k, new_v) in new {
        if old.get(k) != Some(new_v) {
            changed.push(k.clone());
        }
    }
    for k in old.keys() {
        if !new.contains_key(k) {
            changed.push(k.clone());
        }
    }
    changed.sort();
    changed
}

fn swap_song_undo_entry(state: &mut StudioState, entry: FastSongUndoEntry) -> FastSongUndoEntry {
    let cur_is_unseeded = is_unseeded_bootstrap_state(state);
    let cur_rev = core::mem::replace(&mut state.revision, entry.revision);
    let cur_op_seq = core::mem::replace(&mut state.op_seq, entry.op_seq);
    let cur_next_id = core::mem::replace(&mut state.next_id_counter, entry.next_id_counter);
    let cur_slices = core::mem::replace(&mut state.slice_versions, entry.slice_versions);
    let cur_bpm = core::mem::replace(&mut state.transport.bpm, entry.bpm);
    let cur_time_sig =
        core::mem::replace(&mut state.transport.time_signature, entry.time_signature);
    let cur_code = core::mem::replace(&mut state.code_text, entry.code_text);
    let cur_sections = entry
        .sections
        .map(|secs| core::mem::replace(&mut state.sections, secs));
    let cur_markers = entry
        .markers
        .map(|mks| core::mem::replace(&mut state.markers, mks));
    let cur_loop_reg = core::mem::replace(&mut state.transport.loop_region, entry.loop_region);
    let cur_loop_en = core::mem::replace(&mut state.transport.loop_enabled, entry.loop_enabled);
    let cur_ws_rev = core::mem::replace(&mut state.workspace_rev, entry.workspace_rev);
    let cur_changed = core::mem::take(&mut state.last_changed_files);
    let cur_had_main = state.workspace_files.contains_key("main.tona");

    let mut transition_changed = Vec::with_capacity(entry.workspace_delta.len() + 1);
    let mut reverse_ws = Vec::with_capacity(entry.workspace_delta.len());
    for (key, prev_val) in entry.workspace_delta {
        let cur_val = match prev_val {
            Some(ref v) => state.workspace_files.insert(key.clone(), v.clone()),
            None => state.workspace_files.remove(&key),
        };
        if cur_val != prev_val {
            transition_changed.push(key.clone());
        }
        reverse_ws.push((key, cur_val));
    }
    if cur_code != state.code_text
        && (cur_had_main || state.workspace_files.contains_key("main.tona"))
        && !transition_changed.iter().any(|k| k == "main.tona")
    {
        transition_changed.push(String::from("main.tona"));
    }
    transition_changed.sort();
    state.last_changed_files = transition_changed;

    let mut reverse_clips = Vec::with_capacity(entry.track_clips_delta.len());
    for (trk_idx, prev_clips) in entry.track_clips_delta {
        if let Some(track) = state.tracks.get_mut(trk_idx) {
            let cur_clips = core::mem::replace(&mut track.clips, prev_clips);
            reverse_clips.push((trk_idx, cur_clips));
        }
    }

    let mut reverse_auto_lanes = Vec::with_capacity(entry.track_automation_lanes_delta.len());
    for (trk_idx, prev_lanes) in entry.track_automation_lanes_delta {
        if let Some(track) = state.tracks.get_mut(trk_idx) {
            let cur_lanes = core::mem::replace(&mut track.automation_lanes, prev_lanes);
            reverse_auto_lanes.push((trk_idx, cur_lanes));
        }
    }

    FastSongUndoEntry {
        revision: cur_rev,
        op_seq: cur_op_seq,
        next_id_counter: cur_next_id,
        slice_versions: cur_slices,
        bpm: cur_bpm,
        time_signature: cur_time_sig,
        is_unseeded_bootstrap: cur_is_unseeded,
        code_text: cur_code,
        sections: cur_sections,
        markers: cur_markers,
        loop_region: cur_loop_reg,
        loop_enabled: cur_loop_en,
        workspace_rev: cur_ws_rev,
        last_changed_files: cur_changed,
        workspace_delta: reverse_ws,
        track_clips_delta: reverse_clips,
        track_automation_lanes_delta: reverse_auto_lanes,
    }
}

/// `StudioCore` state machine wrapping `StudioState` with bounded, baseline-safe undo/redo history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioCore {
    pub state: StudioState,
    undo_stack: Vec<HistorySnapshot>,
    redo_stack: Vec<HistorySnapshot>,
    max_history: usize,
    #[serde(default = "default_baseline_revision")]
    baseline_revision: Rev,
    #[serde(default)]
    baseline_sealed: bool,
    #[serde(skip)]
    gesture_clock_ms: Option<u64>,
    #[serde(skip)]
    last_gesture: Option<(ContinuousGestureTarget, u64)>,
}

impl Default for StudioCore {
    fn default() -> Self {
        Self {
            state: StudioState::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history: DEFAULT_MAX_HISTORY,
            baseline_revision: default_baseline_revision(),
            baseline_sealed: false,
            gesture_clock_ms: None,
            last_gesture: None,
        }
    }
}

impl StudioCore {
    /// Maximum inter-frame gap (`250 ms`) for same-target continuous drag coalescing (`M41.4`).
    pub const GESTURE_COALESCE_WINDOW_MS: u64 = GESTURE_COALESCE_WINDOW_MS;

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_state(state: StudioState) -> Self {
        let baseline_revision = state.revision;
        let baseline_sealed = !is_unseeded_bootstrap_state(&state);
        Self {
            state,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history: DEFAULT_MAX_HISTORY,
            baseline_revision,
            baseline_sealed,
            gesture_clock_ms: None,
            last_gesture: None,
        }
    }

    /// Sets the current monotonic/epoch gesture clock (`ms`) used for `250 ms` drag coalescing (`M41.4`).
    pub const fn set_gesture_clock_ms(&mut self, now_ms: u64) {
        self.gesture_clock_ms = Some(now_ms);
    }

    /// Advances the gesture clock by `delta_ms` (initializing to `delta_ms` if unset).
    pub const fn advance_gesture_clock_ms(&mut self, delta_ms: u64) {
        self.gesture_clock_ms = Some(match self.gesture_clock_ms {
            Some(prev) => prev.saturating_add(delta_ms),
            None => delta_ms,
        });
    }

    /// Applies `intent` at monotonic/epoch timestamp `now_ms`, coalescing rapid (`<= 250 ms`)
    /// continuous parameter drags on the exact same target into a single undo step (`M41.4`).
    ///
    /// # Errors
    /// Returns [`Reject`] if intent validation fails.
    pub fn apply_intent_at(
        &mut self,
        intent: StudioIntent,
        now_ms: u64,
    ) -> Result<StateDelta, Reject> {
        self.set_gesture_clock_ms(now_ms);
        self.apply_intent(intent)
    }

    /// Attaches pre-mutation `automation_lanes` for `track_id` onto the top `FastSongUndoEntry`
    /// so `undo()` / `redo()` restore per-track automation lane slices alongside `song {}` (`M41.4`).
    pub fn attach_track_automation_lanes_undo(
        &mut self,
        track_id: TrackId,
        prev_lanes: Vec<AutomationLaneState>,
    ) {
        let Some(trk_idx) = self.state.tracks.iter().position(|t| t.id == track_id) else {
            return;
        };
        if let Some(HistorySnapshot::SongDelta(entry)) = self.undo_stack.last_mut()
            && !entry
                .track_automation_lanes_delta
                .iter()
                .any(|(idx, _)| *idx == trk_idx)
        {
            entry
                .track_automation_lanes_delta
                .push((trk_idx, prev_lanes));
        }
    }

    #[must_use]
    pub const fn state(&self) -> &StudioState {
        &self.state
    }

    pub const fn state_mut(&mut self) -> &mut StudioState {
        &mut self.state
    }

    /// Returns the floor revision of the active loaded project baseline (`M40.2`).
    #[must_use]
    pub const fn baseline_revision(&self) -> Rev {
        self.baseline_revision
    }

    /// Establishes the current `state` as the undo floor baseline, discarding prior project history.
    pub fn seal_project_baseline(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_gesture = None;
        self.baseline_revision = self.state.revision;
        self.baseline_sealed = !is_unseeded_bootstrap_state(&self.state);
    }

    /// Synchronizes `state.revision` with an explicit caller/server revision while keeping the
    /// baseline floor consistent so the very next edit remains cleanly undoable (`M40.2`).
    pub const fn adopt_explicit_revision(&mut self, revision: Rev) {
        self.state.revision = revision;
        if self.baseline_sealed
            && (self.undo_stack.is_empty() || revision.0 < self.baseline_revision.0)
        {
            self.baseline_revision = revision;
        }
    }

    /// Opens/switches to a new project script and resets the undo floor baseline to it (`M40.2`).
    ///
    /// # Errors
    /// Returns [`Reject`] if applying `code_text` fails validation.
    pub fn open_project_baseline(&mut self, code_text: String) -> Result<StateDelta, Reject> {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_gesture = None;
        self.baseline_sealed = false;
        let delta = self.apply_intent(StudioIntent::EditCodeText {
            new_text: code_text,
        })?;
        self.seal_project_baseline();
        Ok(delta)
    }

    /// Synchronizes tracks, mixer strips, sections, and transport BPM from `state.code_text` via `tonalang::lens`.
    pub fn sync_from_code_lens(&mut self) {
        crate::intents::sync_state_from_code_lens(&mut self.state);
    }

    #[must_use]
    pub const fn max_history(&self) -> usize {
        self.max_history
    }

    pub fn set_max_history(&mut self, max: usize) {
        self.max_history = max;
        if self.undo_stack.len() > self.max_history {
            self.undo_stack
                .drain(..self.undo_stack.len() - self.max_history);
        }
        if self.redo_stack.len() > self.max_history {
            self.redo_stack
                .drain(..self.redo_stack.len() - self.max_history);
        }
    }

    #[must_use]
    fn is_undoable_snapshot(&self, snap: &HistorySnapshot) -> bool {
        if !self.baseline_sealed {
            return true;
        }
        snap.revision().0 >= self.baseline_revision.0 && !snap.is_unseeded_bootstrap()
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.undo_stack
            .last()
            .is_some_and(|snap| self.is_undoable_snapshot(snap))
    }

    #[must_use]
    pub const fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    #[must_use]
    pub fn undo_depth(&self) -> usize {
        self.undo_stack
            .iter()
            .filter(|snap| self.is_undoable_snapshot(snap))
            .count()
    }

    #[must_use]
    pub const fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn clear_history(&mut self) {
        self.seal_project_baseline();
    }

    fn push_undo_bounded(&mut self, entry: HistorySnapshot) {
        if self.undo_stack.len() >= self.max_history && !self.undo_stack.is_empty() {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(entry);
    }

    fn push_redo_bounded(&mut self, entry: HistorySnapshot) {
        if self.redo_stack.len() >= self.max_history && !self.redo_stack.is_empty() {
            self.redo_stack.remove(0);
        }
        self.redo_stack.push(entry);
    }

    /// Applies a domain mutation intent, pushing previous state onto undo history on success.
    ///
    /// # Errors
    /// Returns [`Reject`] if intent validation fails.
    pub fn apply_intent(&mut self, intent: StudioIntent) -> Result<StateDelta, Reject> {
        let is_initial_project_load = !self.baseline_sealed
            && self.undo_stack.is_empty()
            && is_unseeded_bootstrap_state(&self.state)
            && matches!(&intent, StudioIntent::EditCodeText { new_text } if !new_text.trim().is_empty());
        let target_opt = continuous_gesture_target(&intent);
        let snapshot = Box::new(self.state.clone());
        match reduce_intent_in_place(&mut self.state, intent) {
            Ok(delta) => {
                if is_initial_project_load {
                    self.baseline_revision = self.state.revision;
                    self.baseline_sealed = true;
                    self.last_gesture = None;
                } else if let (Some(target), Some(now_ms)) = (target_opt, self.gesture_clock_ms) {
                    let coalesced = self.last_gesture.is_some_and(|(prev_target, prev_ms)| {
                        prev_target == target
                            && now_ms >= prev_ms
                            && now_ms.saturating_sub(prev_ms) <= GESTURE_COALESCE_WINDOW_MS
                            && !self.undo_stack.is_empty()
                    });
                    if !coalesced {
                        self.push_undo_bounded(HistorySnapshot::Full(snapshot));
                    }
                    self.last_gesture = Some((target, now_ms));
                } else {
                    self.last_gesture = None;
                    self.push_undo_bounded(HistorySnapshot::Full(snapshot));
                }
                self.redo_stack.clear();
                Ok(delta)
            }
            Err(reject) => {
                self.state = *snapshot;
                Err(reject)
            }
        }
    }

    /// Applies an already-validated `.tona` code mutation directly onto `self.state` and records an
    /// `O(1)` delta undo entry for `song { }` edits without cloning all tracks/files (`M40.8`).
    ///
    /// # Errors
    /// Returns [`Reject`] if locked-track validation fails.
    pub fn apply_code_edit_state_only(&mut self, new_text: String) -> Result<(), Reject> {
        self.last_gesture = None;
        let is_initial_project_load = !self.baseline_sealed
            && self.undo_stack.is_empty()
            && is_unseeded_bootstrap_state(&self.state)
            && !new_text.trim().is_empty();

        #[cfg(feature = "tonalang")]
        if !is_initial_project_load {
            let prev_rev = self.state.revision;
            let prev_op_seq = self.state.op_seq;
            let prev_next_id = self.state.next_id_counter;
            let prev_slices = self.state.slice_versions;
            let prev_bpm = self.state.transport.bpm;
            let prev_unseeded = is_unseeded_bootstrap_state(&self.state);
            let prev_code = core::mem::replace(&mut self.state.code_text, new_text);
            if let Some(patch) =
                crate::intents::code_sync::sync_state_after_song_edit_capturing_undo(
                    &mut self.state,
                    &prev_code,
                    true,
                    None,
                )
            {
                self.state.slice_versions.bump_workspace();
                self.state.slice_versions.bump_transport();
                self.state.slice_versions.bump_arrangement();
                let _op_id = self.state.next_op_id();
                self.state.bump_revision();
                self.push_undo_bounded(HistorySnapshot::SongDelta(Box::new(FastSongUndoEntry {
                    revision: prev_rev,
                    op_seq: prev_op_seq,
                    next_id_counter: prev_next_id,
                    slice_versions: prev_slices,
                    bpm: prev_bpm,
                    time_signature: patch.prev_time_signature,
                    is_unseeded_bootstrap: prev_unseeded,
                    code_text: prev_code,
                    sections: patch.prev_sections,
                    markers: Some(patch.prev_markers),
                    loop_region: patch.prev_loop_region,
                    loop_enabled: patch.prev_loop_enabled,
                    workspace_rev: patch.prev_workspace_rev,
                    last_changed_files: patch.prev_last_changed_files,
                    workspace_delta: patch.changed_workspace_prev,
                    track_clips_delta: patch.dirty_track_prev_clips,
                    track_automation_lanes_delta: patch.track_automation_lanes_delta,
                })));
                self.redo_stack.clear();
                return Ok(());
            }
            let restored_new = core::mem::replace(&mut self.state.code_text, prev_code);
            let snapshot = Box::new(self.state.clone());
            self.state.code_text = restored_new;
            self.finish_full_code_edit_state_only(false, snapshot);
            return Ok(());
        }

        let snapshot = Box::new(self.state.clone());
        self.state.code_text = new_text;
        self.finish_full_code_edit_state_only(is_initial_project_load, snapshot);
        Ok(())
    }

    /// Applies a remote collaborative code synchronization without polluting the local user's
    /// linear `undo_stack` or clearing `redo_stack`, preserving per-author selective undo (`P0-3`).
    pub fn apply_remote_code_sync(&mut self, new_text: String) {
        self.state.code_text = new_text;
        crate::intents::sync_state_from_code_lens(&mut self.state);
        self.state.slice_versions.bump_workspace();
        self.state.slice_versions.bump_transport();
        self.state.slice_versions.bump_tracks_mixer();
        self.state.slice_versions.bump_arrangement();
        self.state.slice_versions.bump_devices();
        self.state.slice_versions.bump_pattern_editor();
        self.state.slice_versions.bump_live();
        let _op_id = self.state.next_op_id();
        self.state.bump_revision();
    }

    fn finish_full_code_edit_state_only(
        &mut self,
        is_initial_project_load: bool,
        snapshot: Box<StudioState>,
    ) {
        crate::intents::sync_state_from_code_lens(&mut self.state);
        self.state.slice_versions.bump_workspace();
        self.state.slice_versions.bump_transport();
        self.state.slice_versions.bump_tracks_mixer();
        self.state.slice_versions.bump_arrangement();
        self.state.slice_versions.bump_devices();
        self.state.slice_versions.bump_pattern_editor();
        self.state.slice_versions.bump_live();
        let _op_id = self.state.next_op_id();
        self.state.bump_revision();
        if is_initial_project_load {
            self.baseline_revision = self.state.revision;
            self.baseline_sealed = true;
        } else {
            self.push_undo_bounded(HistorySnapshot::Full(snapshot));
        }
        self.redo_stack.clear();
    }

    /// Reverts the most recent intent above the project baseline, pushing current state to redo.
    pub fn undo(&mut self) -> Option<StateDelta> {
        self.last_gesture = None;
        if !self.can_undo() {
            if self.baseline_sealed {
                self.undo_stack.clear();
            }
            return None;
        }
        let prev = self.undo_stack.pop()?;
        let prev_rev = self.state.revision.0;
        let prev_op_seq = self.state.op_seq;
        let prev_ws_rev = self.state.workspace_rev;
        let prev_slices = self.state.slice_versions;
        let redo_entry = match prev {
            HistorySnapshot::SongDelta(delta_entry) => HistorySnapshot::SongDelta(Box::new(
                swap_song_undo_entry(&mut self.state, *delta_entry),
            )),
            HistorySnapshot::Full(prev_box) => {
                let current = core::mem::replace(&mut self.state, *prev_box);
                self.state.last_changed_files =
                    diff_workspace_file_maps(&current.workspace_files, &self.state.workspace_files);
                HistorySnapshot::Full(Box::new(current))
            }
        };
        self.push_redo_bounded(redo_entry);
        self.state.revision = Rev(prev_rev.max(self.state.revision.0).saturating_add(1));
        self.state.op_seq = prev_op_seq.max(self.state.op_seq);
        let op_id = self.state.next_op_id();
        self.state.workspace_rev = prev_ws_rev.max(self.state.workspace_rev).saturating_add(1);
        self.state.slice_versions.adopt_max(prev_slices);
        bump_all_slices(&mut self.state);
        let mut delta = StateDelta::new(op_id, "Undo", DomainKind::Code);
        delta.rev = self.state.revision;
        delta.changed_slices = crate::slices::extract_all_slices(&self.state);
        Some(delta)
    }

    /// Re-applies the most recently undone intent, pushing current state to the undo stack.
    pub fn redo(&mut self) -> Option<StateDelta> {
        self.last_gesture = None;
        let next = self.redo_stack.pop()?;
        let prev_rev = self.state.revision.0;
        let prev_op_seq = self.state.op_seq;
        let prev_ws_rev = self.state.workspace_rev;
        let prev_slices = self.state.slice_versions;
        let undo_entry = match next {
            HistorySnapshot::SongDelta(delta_entry) => HistorySnapshot::SongDelta(Box::new(
                swap_song_undo_entry(&mut self.state, *delta_entry),
            )),
            HistorySnapshot::Full(next_box) => {
                let current = core::mem::replace(&mut self.state, *next_box);
                self.state.last_changed_files =
                    diff_workspace_file_maps(&current.workspace_files, &self.state.workspace_files);
                HistorySnapshot::Full(Box::new(current))
            }
        };
        self.push_undo_bounded(undo_entry);
        self.state.revision = Rev(prev_rev.max(self.state.revision.0).saturating_add(1));
        self.state.op_seq = prev_op_seq.max(self.state.op_seq);
        let op_id = self.state.next_op_id();
        self.state.workspace_rev = prev_ws_rev.max(self.state.workspace_rev).saturating_add(1);
        self.state.slice_versions.adopt_max(prev_slices);
        bump_all_slices(&mut self.state);
        let mut delta = StateDelta::new(op_id, "Redo", DomainKind::Code);
        delta.rev = self.state.revision;
        delta.changed_slices = crate::slices::extract_all_slices(&self.state);
        Some(delta)
    }
}

#[cfg(all(test, feature = "tonalang"))]
mod baseline_undo_tests {
    use super::*;

    fn user_track_count(core: &StudioCore) -> usize {
        core.state()
            .tracks
            .iter()
            .filter(|t| !t.name.eq_ignore_ascii_case("master"))
            .count()
    }

    #[test]
    fn studio_core_undo_stops_at_initial_6_track_baseline_and_resets_on_project_switch() {
        let starter_6 = "\
bpm: 124
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hihat)
bass = Saw(cutoff: 400hz)
lead = Saw(cutoff: 1800hz)
pad = Sine()
#main 4bars {
    kick [x _ x _]
    snare [_ x _ x]
    hat [x x x x]
    bass [C2:1bar]
    lead [C4 E4 G4 B4]
    pad [C3:4bars]
}
";
        let mut core = StudioCore::new();
        assert!(
            core.apply_intent(StudioIntent::EditCodeText {
                new_text: String::from(starter_6),
            })
            .is_ok()
        );
        assert_eq!(user_track_count(&core), 6);
        assert!(!core.can_undo());
        assert_eq!(core.undo_depth(), 0);
        assert!(core.undo().is_none());
        assert_eq!(user_track_count(&core), 6);

        assert!(
            core.apply_intent(StudioIntent::AddTrack {
                name: String::from("arp"),
                track_type: String::from("synth"),
            })
            .is_ok()
        );
        assert_eq!(user_track_count(&core), 7);
        assert!(core.can_undo());

        assert!(core.undo().is_some());
        assert_eq!(user_track_count(&core), 6);
        assert!(!core.can_undo());
        assert!(core.undo().is_none());
        assert_eq!(user_track_count(&core), 6);
        assert!(core.undo().is_none());
        assert_eq!(user_track_count(&core), 6);
        assert_ne!(core.state().code_text.trim(), "");

        assert!(core.redo().is_some());
        assert_eq!(user_track_count(&core), 7);
        assert!(core.undo().is_some());
        assert_eq!(user_track_count(&core), 6);
        assert!(!core.can_undo());

        let proj_b = "bpm: 96\nkick = Drum(#kick)\nbass = Sine()\nkeys = Saw()\n#a 2bars {\n    kick [x _]\n}\n";
        assert!(core.open_project_baseline(String::from(proj_b)).is_ok());
        assert_eq!(user_track_count(&core), 3);
        assert!(!core.can_undo());
        assert!(
            core.apply_intent(StudioIntent::AddTrack {
                name: String::from("vox"),
                track_type: String::from("audio"),
            })
            .is_ok()
        );
        assert_eq!(user_track_count(&core), 4);
        assert!(core.undo().is_some());
        assert_eq!(user_track_count(&core), 3);
        assert!(!core.can_undo());
        assert!(core.undo().is_none());
        assert_eq!(user_track_count(&core), 3);
    }
}
