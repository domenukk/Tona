#[cfg(test)]
use alloc::string::String;
use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use fast_rands::Rand;

#[cfg(test)]
use crate::dsp::mixing::FadeCurve;
use crate::{
    ProcessContext, buffer_pool::AudioBufferPool, data_model::NodeState,
    dsp::mixing::apply_fade_curve, graph::DataValue,
};

mod play_mode;
mod scene_control;
mod session_scene;
mod state;

pub use play_mode::{ClipPlayDirection, ClipPlayMode, ClipPosition};
pub use session_scene::{
    ActiveSessionMidiTracker, CompletedPassRing, DEFAULT_COMPLETED_PASS_CAPACITY,
    DEFAULT_NOTE_OFF_RING_CAPACITY, MIDI_CHANNEL_COUNT, MIDI_NOTE_COUNT, PendingTrackLaunch,
    QueuedSceneState, SESSION_NOTE_OFF_VELOCITY, STOP_QUEUE_SENTINEL, SceneSwitch,
    SessionCompletedClipPass, SessionNoteOffRing, SessionRuntimeSnapshot, SessionSceneRuntime,
    SessionTrackNoteOff, SessionTrackPlaybackState, SessionTrackRuntimeState,
    compute_queued_scene_launch_beat_q64, compute_scene_length_beats_q64, resolve_scene_switch,
};
pub use state::*;
use state::{
    NO_LENGTH_OVERRIDE_CV, NO_PATTERN_OVERRIDE_CV, STEPS_PER_BEAT_I64, clip_name_for_slot,
    is_quantization_disabled,
};

/// `ClipLauncherNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "ClipLauncher",
    doc = "docs/modules/clip_launcher.md",
    source,
    manual_state
)]
#[inputs(position_in(Audio, required, doc = "Global Timeline Position (Beats)"))]
#[outputs(
    pattern_cv_out_(
        Audio,
        count = "self.track_count",
        required,
        doc = "Active pattern CV for Track"
    ),
    volume_cv_out_(Audio, count = "self.track_count", doc = "Volume CV for Track"),
    length_cv_out_(
        Audio,
        count = "self.track_count",
        doc = "Length Override CV for Track (-1.0 for none)"
    )
)]
pub struct ClipLauncherNode {
    pub state: ClipLauncherState,
    pub last_global_position: f64,
    last_global_pos_q64: i128,
    last_synced_global_pos_bits: u64,
    pub track_count: usize,
    pub rng: fast_rands::StdRand,
    pub cv_bufs: Vec<crate::graph::AudioBuffer>,
    pub vol_bufs: Vec<crate::graph::AudioBuffer>,
    pub len_bufs: Vec<crate::graph::AudioBuffer>,
    clip_play_time_q64: Vec<i128>,
    last_synced_play_time_bits: Vec<u64>,
    session_scene: alloc::boxed::Box<SessionSceneRuntime>,
}

impl Default for ClipLauncherNode {
    fn default() -> Self {
        Self::new(16)
    }
}

const DEFAULT_CLIP_LAUNCHER_RNG_SEED: u64 = 0xC119_1A0C_5EED_BEEF;

impl ClipLauncherNode {
    #[must_use]
    pub fn new(track_count: usize) -> Self {
        let mut state = ClipLauncherState::default();
        state.tracks.resize(track_count, TrackSlot::default());
        state.playing_clip_index.resize(track_count, None);
        state.queued_clip_index.resize(track_count, None);
        state.recording_clip_index.resize(track_count, None);
        state.clip_play_time_beats.resize(track_count, 0.0);
        state.track_controlled.resize(track_count, false);
        state.slot_stop_buttons.resize(track_count, Vec::new());

        Self {
            state,
            last_global_position: 0.0,
            last_global_pos_q64: 0,
            last_synced_global_pos_bits: 0.0_f64.to_bits(),
            track_count,
            rng: fast_rands::StdRand::with_seed(DEFAULT_CLIP_LAUNCHER_RNG_SEED),
            cv_bufs: Vec::with_capacity(track_count),
            vol_bufs: Vec::with_capacity(track_count),
            len_bufs: Vec::with_capacity(track_count),
            clip_play_time_q64: alloc::vec![0_i128; track_count],
            last_synced_play_time_bits: alloc::vec![0.0_f64.to_bits(); track_count],
            session_scene: alloc::boxed::Box::new(SessionSceneRuntime::new(track_count)),
        }
    }

    pub fn trigger_clip(&mut self, track_idx: usize, slot_idx: usize) {
        if track_idx < self.track_count {
            self.sync_global_pos_from_state();
            let was_playing = self.state.playing_clip_index[track_idx];
            self.session_scene.pending_track_launches[track_idx] = None;
            self.session_scene.stop_at_beat_q64[track_idx] = None;
            self.state.trigger_clip(track_idx, slot_idx);
            if self.state.playing_clip_index[track_idx] != was_playing {
                self.session_scene.flush_track_midi_notes_queued(track_idx);
                self.clip_play_time_q64[track_idx] = 0;
                self.last_synced_play_time_bits[track_idx] = 0.0_f64.to_bits();
                self.session_scene.clip_launch_beat_q64[track_idx] = self.last_global_pos_q64;
                self.session_scene.clip_pass_count[track_idx] = 0;
            }
            self.publish_runtime_snapshot();
        }
    }

    pub fn record_clip(&mut self, track_idx: usize, slot_idx: usize) {
        if track_idx < self.track_count {
            if let Some(track) = self.state.tracks.get_mut(track_idx) {
                if track.clips.len() <= slot_idx {
                    track.clips.resize(slot_idx + 1, None);
                }
                if track.clips[slot_idx].is_none() {
                    track.clips[slot_idx] = Some(ClipSlot {
                        name: clip_name_for_slot(slot_idx),
                        ..ClipSlot::default()
                    });
                }
            }
            self.state.recording_clip_index[track_idx] = Some(slot_idx);
            self.trigger_clip(track_idx, slot_idx);
        }
    }

    pub(super) fn stop_track_inner(&mut self, track_idx: usize) {
        if track_idx < self.track_count {
            self.session_scene.flush_track_midi_notes_queued(track_idx);
            self.session_scene.pending_track_launches[track_idx] = None;
            self.session_scene.stop_at_beat_q64[track_idx] = None;
            self.session_scene.clip_pass_count[track_idx] = 0;
            self.clip_play_time_q64[track_idx] = 0;
            self.last_synced_play_time_bits[track_idx] = 0.0_f64.to_bits();
            self.state.stop_track(track_idx);
        }
    }

    pub fn stop_track(&mut self, track_idx: usize) {
        if track_idx < self.track_count {
            self.stop_track_inner(track_idx);
            self.publish_runtime_snapshot();
        }
    }

    pub fn resync_track(&mut self, track_idx: usize) {
        if track_idx < self.track_count {
            self.session_scene.flush_track_midi_notes_queued(track_idx);
            self.session_scene.pending_track_launches[track_idx] = None;
            self.session_scene.stop_at_beat_q64[track_idx] = None;
            self.session_scene.clip_pass_count[track_idx] = 0;
            self.clip_play_time_q64[track_idx] = 0;
            self.last_synced_play_time_bits[track_idx] = 0.0_f64.to_bits();
            self.state.resync_track(track_idx);
            self.publish_runtime_snapshot();
        }
    }

    /// Returns every track to its freshly-constructed transport state: no playing, queued, or
    /// recording clip, zero clip-local play time, and no remembered timeline position.
    /// Clip contents, selection, quantization, and transport mode are user data and stay intact.
    pub fn reset_impl(&mut self) {
        self.state.playing_clip_index.fill(None);
        self.state.queued_clip_index.fill(None);
        self.state.recording_clip_index.fill(None);
        self.state.clip_play_time_beats.fill(0.0);
        self.state.track_controlled.fill(false);
        self.last_global_position = 0.0;
        self.last_global_pos_q64 = 0;
        self.last_synced_global_pos_bits = 0.0_f64.to_bits();
        self.clip_play_time_q64.fill(0);
        self.last_synced_play_time_bits.fill(0.0_f64.to_bits());
        self.rng = fast_rands::StdRand::with_seed(DEFAULT_CLIP_LAUNCHER_RNG_SEED);
        self.session_scene.reset();
        self.publish_runtime_snapshot();
    }

    /// Clip-local playhead of the clip playing on `track_idx`.
    #[must_use]
    pub fn clip_position(&self, track_idx: usize) -> Option<ClipPosition> {
        let slot_idx = self
            .state
            .playing_clip_index
            .get(track_idx)
            .copied()
            .flatten()?;
        let clip = self.state.get_slot(track_idx, slot_idx)?;
        let elapsed = *self.state.clip_play_time_beats.get(track_idx)?;
        Some(clip.play_mode.position(elapsed, clip.loop_length_beats))
    }

    fn apply_follow_action(&mut self, track_idx: usize, action: FollowActionType) {
        if let Some(TrackSlot { clips }) = self.state.tracks.get(track_idx) {
            let current_idx = self.state.playing_clip_index[track_idx];
            let num_slots = clips.len();
            if num_slots == 0 {
                return;
            }

            let next_idx = match action {
                FollowActionType::Stop => None,
                FollowActionType::Repeat => current_idx,
                FollowActionType::PlayNext => {
                    let mut i = current_idx.map_or(0, |idx| (idx + 1) % num_slots);
                    let initial_i = i;
                    while clips[i].is_none() {
                        i = (i + 1) % num_slots;
                        if i == initial_i {
                            break;
                        }
                    }
                    if clips[i].is_some() { Some(i) } else { None }
                }
                FollowActionType::PlayPrevious => {
                    let mut i = current_idx.map_or(num_slots - 1, |idx| {
                        if idx == 0 { num_slots - 1 } else { idx - 1 }
                    });
                    let initial_i = i;
                    while clips[i].is_none() {
                        i = if i == 0 { num_slots - 1 } else { i - 1 };
                        if i == initial_i {
                            break;
                        }
                    }
                    if clips[i].is_some() { Some(i) } else { None }
                }
                FollowActionType::PlayFirst => clips.iter().position(Option::is_some),
                FollowActionType::PlayLast => clips.iter().rposition(Option::is_some),
                FollowActionType::PlayAny => {
                    let count = clips.iter().filter(|c| c.is_some()).count();
                    if count == 0 {
                        None
                    } else {
                        let rand_idx = (self.rng.next() % count as u64) as usize;
                        clips
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| c.is_some())
                            .nth(rand_idx)
                            .map(|(i, _)| i)
                    }
                }
                FollowActionType::PlayOther => {
                    let count = clips
                        .iter()
                        .enumerate()
                        .filter(|(i, c)| c.is_some() && Some(*i) != current_idx)
                        .count();
                    if count == 0 {
                        None
                    } else {
                        let rand_idx = (self.rng.next() % count as u64) as usize;
                        clips
                            .iter()
                            .enumerate()
                            .filter(|(i, c)| c.is_some() && Some(*i) != current_idx)
                            .nth(rand_idx)
                            .map(|(i, _)| i)
                    }
                }
                FollowActionType::Jump(target) => {
                    if target < num_slots && clips[target].is_some() {
                        Some(target)
                    } else {
                        None
                    }
                }
            };
            if is_quantization_disabled(self.state.quantization) {
                self.state.playing_clip_index[track_idx] = next_idx;
            } else {
                self.state.queued_clip_index[track_idx] = next_idx.or(Some(usize::MAX));
            }
        }
    }

    fn encode_clip_status_index(slot: Option<usize>) -> Option<u16> {
        match slot {
            None => None,
            Some(usize::MAX) => Some(u16::MAX),
            Some(idx) => Some(u16::try_from(idx).unwrap_or(u16::MAX - 1)),
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        let mut playing_clips = [None; 16];
        let mut queued_clips = [None; 16];
        let track_count = self.track_count.min(16);
        for i in 0..track_count {
            playing_clips[i] = Self::encode_clip_status_index(self.state.playing_clip_index[i]);
            queued_clips[i] = Self::encode_clip_status_index(self.state.queued_clip_index[i]);
        }
        Some(crate::status::StatusUpdate::ClipLauncherStatus(
            crate::status::ClipLauncherStatusData {
                node_id: crate::graph::NodeId::new(),
                playing_clips,
                queued_clips,
                track_count,
            },
        ))
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Swaps `incoming` into `self.state` in O(1) without cloning `Vec`s or dropping the old
    /// state on the real-time audio thread (caller retires `*incoming` via `DeferredDrop`).
    pub fn swap_state_in_place(&mut self, incoming: &mut ClipLauncherState) {
        let min_tracks = self.track_count.max(incoming.tracks.len());
        core::mem::swap(&mut self.state, incoming);
        if self.state.tracks.len() < min_tracks {
            self.state.tracks.resize(min_tracks, TrackSlot::default());
        }
        if self.state.playing_clip_index.len() < min_tracks {
            self.state.playing_clip_index.resize(min_tracks, None);
        }
        if self.state.queued_clip_index.len() < min_tracks {
            self.state.queued_clip_index.resize(min_tracks, None);
        }
        if self.state.recording_clip_index.len() < min_tracks {
            self.state.recording_clip_index.resize(min_tracks, None);
        }
        if self.state.clip_play_time_beats.len() < min_tracks {
            self.state.clip_play_time_beats.resize(min_tracks, 0.0);
        }
        if self.state.track_controlled.len() < min_tracks {
            self.state.track_controlled.resize(min_tracks, false);
        }
        if self.state.slot_stop_buttons.len() < min_tracks {
            self.state.slot_stop_buttons.resize(min_tracks, Vec::new());
        }
        self.track_count = self.state.tracks.len();
        self.cv_bufs
            .reserve(self.track_count.saturating_sub(self.cv_bufs.capacity()));
        self.vol_bufs
            .reserve(self.track_count.saturating_sub(self.vol_bufs.capacity()));
        self.len_bufs
            .reserve(self.track_count.saturating_sub(self.len_bufs.capacity()));
        self.clip_play_time_q64.resize(self.track_count, 0);
        self.last_synced_play_time_bits
            .resize(self.track_count, u64::MAX);
        self.last_synced_play_time_bits.fill(u64::MAX);
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::UpdateClipLauncher(mut boxed_state) => {
                self.swap_state_in_place(&mut boxed_state);
            }
            crate::graph::GraphMessage::Custom(custom) => {
                if let Some(state) = custom.as_any().downcast_ref::<ClipLauncherState>() {
                    let mut cloned = state.clone();
                    self.swap_state_in_place(&mut cloned);
                } else if let Some(msg) = custom.as_any().downcast_ref::<ClipLauncherMessage>() {
                    match msg {
                        ClipLauncherMessage::TriggerClip { track, slot } => {
                            self.trigger_clip(*track, *slot);
                        }
                        ClipLauncherMessage::RecordClip { track, slot } => {
                            self.record_clip(*track, *slot);
                        }
                        ClipLauncherMessage::StopTrack { track } => {
                            self.stop_track(*track);
                        }
                        ClipLauncherMessage::ResyncTrack { track } => {
                            self.resync_track(*track);
                        }
                        ClipLauncherMessage::SetQuantization { beats } => {
                            self.state.quantization = *beats;
                        }
                        ClipLauncherMessage::SetQuantizationMode(mode) => {
                            self.state.quantization_mode = *mode;
                            self.state.quantization = mode.to_beats();
                        }
                        ClipLauncherMessage::LaunchScene { scene } => {
                            for track_idx in 0..self.track_count {
                                if let Some(track) = self.state.tracks.get(track_idx)
                                    && track.clips.get(*scene).is_some_and(Option::is_some)
                                {
                                    self.trigger_clip(track_idx, *scene);
                                }
                            }
                        }
                        ClipLauncherMessage::DeleteClip { track, slot } => {
                            if let Some(track_slot) = self.state.tracks.get_mut(*track)
                                && let Some(clip) = track_slot.clips.get_mut(*slot)
                            {
                                *clip = None;
                                if self.state.playing_clip_index[*track] == Some(*slot) {
                                    self.stop_track(*track);
                                }
                            }
                        }
                        ClipLauncherMessage::SelectSlot { track, slot } => {
                            self.state.selected_track = *track;
                            self.state.selected_slot = *slot;
                        }
                        ClipLauncherMessage::StopScene(scene) => {
                            for track_idx in 0..self.track_count {
                                if self.state.playing_clip_index[track_idx] == Some(*scene) {
                                    self.stop_track(track_idx);
                                }
                            }
                        }
                        ClipLauncherMessage::SetTransportMode(mode) => {
                            self.state.transport_mode = *mode;
                            if *mode == TransportMode::Arrangement {
                                self.state.track_controlled.fill(false);
                            }
                        }
                        ClipLauncherMessage::SetClipPlayMode {
                            track,
                            slot,
                            play_mode,
                        } => {
                            let clip = self.state.ensure_slot(*track, *slot);
                            clip.play_mode = *play_mode;
                        }
                        ClipLauncherMessage::SetClipLoopLength {
                            track,
                            slot,
                            length_beats,
                        } => {
                            let clip = self.state.ensure_slot(*track, *slot);
                            let len_q32 =
                                crate::fast_math::f64_to_i64_q32_32_soft_free(*length_beats);
                            let start_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(
                                clip.loop_start_beats,
                            );
                            clip.loop_length_beats = *length_beats;
                            clip.loop_end_beats = crate::fast_math::i64_q32_32_to_f64_soft_free(
                                start_q32.saturating_add(len_q32),
                            );
                            if crate::fast_math::f64_is_finite_soft_free(*length_beats)
                                && crate::fast_math::f64_is_pos_soft_free(*length_beats)
                            {
                                let steps = crate::fast_math::q32_round_int(
                                    len_q32.saturating_mul(STEPS_PER_BEAT_I64),
                                )
                                .max(1);
                                clip.length_override = Some(steps as usize);
                            }
                        }
                        ClipLauncherMessage::SetClipFollowAction {
                            track,
                            slot,
                            action_type,
                            time_beats,
                        } => {
                            let clip = self.state.ensure_slot(*track, *slot);
                            let fa = clip.follow_action.get_or_insert_with(FollowAction::default);
                            fa.action_a = *action_type;
                            fa.time_beats = *time_beats;
                        }
                        ClipLauncherMessage::SetClipPatternIndex {
                            track,
                            slot,
                            pattern_index,
                        } => {
                            let clip = self.state.ensure_slot(*track, *slot);
                            clip.pattern_index = *pattern_index;
                        }
                        ClipLauncherMessage::QueueScene { scene } => {
                            let scheduled_beat = self.queue_scene(*scene);
                            crate::logging::debug!(
                                "[ClipLauncherNode] Queued scene {scene} for beat {scheduled_beat}"
                            );
                        }
                        ClipLauncherMessage::CancelQueuedScene => {
                            let cancelled = self.cancel_queued_scene();
                            crate::logging::debug!(
                                "[ClipLauncherNode] CancelQueuedScene: cancelled={cancelled}"
                            );
                        }
                        ClipLauncherMessage::SetSlotStopButton {
                            track,
                            slot,
                            enabled,
                        } => {
                            self.set_slot_stop_button_enabled(*track, *slot, *enabled);
                        }
                        ClipLauncherMessage::ReturnToArrangement => {
                            self.return_to_arrangement();
                        }
                    }
                }
            }
            message => {
                crate::logging::error!("[ClipLauncherNode] Unexpected message: {message:?}");
            }
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        self.state.set_parameter(name, value);
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        self.state.get_parameter(name)
    }

    fn evaluate_track_cv(
        &self,
        track_idx: usize,
        current_global_pos_q32: Option<i64>,
        play_time_q32: i64,
        any_arrangement_clips: bool,
    ) -> (f32, f32, f32) {
        match self.state.playing_clip_index[track_idx] {
            Some(c_idx) => {
                let Some(Some(clip)) = self
                    .state
                    .tracks
                    .get(track_idx)
                    .and_then(|t| t.clips.get(c_idx))
                else {
                    return (NO_PATTERN_OVERRIDE_CV, 0.0, NO_LENGTH_OVERRIDE_CV);
                };
                let fade_in_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(clip.fade_in_beats);
                let mut vol: f32 = if fade_in_q32 > 0 && play_time_q32 < fade_in_q32 {
                    let t = crate::fast_math::i64_q32_32_to_f32_soft_free(play_time_q32)
                        / crate::fast_math::i64_q32_32_to_f32_soft_free(fade_in_q32);
                    apply_fade_curve(clip.fade_curve, t)
                } else {
                    1.0
                };
                let fade_out_q32 =
                    crate::fast_math::f64_to_i64_q32_32_soft_free(clip.fade_out_beats);
                let loop_len_q32 =
                    crate::fast_math::f64_to_i64_q32_32_soft_free(clip.loop_length_beats);
                if fade_out_q32 > 0 && loop_len_q32 > 0 {
                    let time_to_end = loop_len_q32.saturating_sub(play_time_q32);
                    if time_to_end < fade_out_q32 && time_to_end >= 0 {
                        let t = crate::fast_math::i64_q32_32_to_f32_soft_free(time_to_end)
                            / crate::fast_math::i64_q32_32_to_f32_soft_free(fade_out_q32);
                        vol = vol.min(apply_fade_curve(clip.fade_curve, t));
                    }
                }
                let len_override = if !clip.dynamic_length_variations.is_empty() && loop_len_q32 > 0
                {
                    let iteration = play_time_q32.div_euclid(loop_len_q32).max(0) as usize;
                    let idx = iteration % clip.dynamic_length_variations.len();
                    clip.dynamic_length_variations[idx] as f32
                } else {
                    clip.length_override
                        .map_or(NO_LENGTH_OVERRIDE_CV, |l| l as f32)
                };
                (clip.pattern_index as f32, vol, len_override)
            }
            None => {
                if let Some(global_pos_q32) = current_global_pos_q32
                    && self.state.transport_mode == TransportMode::Arrangement
                    && any_arrangement_clips
                {
                    if let Some((_, clip, _offset)) = self
                        .state
                        .arrangement_slot_at_q32(track_idx, global_pos_q32)
                    {
                        (
                            clip.pattern_index as f32,
                            1.0,
                            clip.length_override
                                .map_or(NO_LENGTH_OVERRIDE_CV, |l| l as f32),
                        )
                    } else {
                        (CLIP_STOPPED_CV, 0.0, NO_LENGTH_OVERRIDE_CV)
                    }
                } else if self.state.transport_mode != TransportMode::Arrangement
                    && self.state.is_track_controlled(track_idx)
                {
                    (CLIP_STOPPED_CV, 0.0, NO_LENGTH_OVERRIDE_CV)
                } else {
                    (NO_PATTERN_OVERRIDE_CV, 0.0, NO_LENGTH_OVERRIDE_CV)
                }
            }
        }
    }

    #[inline]
    const fn sync_global_pos_from_state(&mut self) {
        if self.last_global_position.to_bits() != self.last_synced_global_pos_bits {
            self.last_global_pos_q64 =
                crate::fast_math::f64_to_i128_q64_soft_free(self.last_global_position);
            self.last_synced_global_pos_bits = self.last_global_position.to_bits();
        }
    }

    #[inline]
    const fn commit_global_pos_to_state(&mut self, pos_q64: i128) {
        self.last_global_pos_q64 = pos_q64;
        self.last_global_position = crate::fast_math::i128_q64_to_f64_soft_free(pos_q64);
        self.last_synced_global_pos_bits = self.last_global_position.to_bits();
    }

    fn sync_play_times_from_state(&mut self) {
        if self.clip_play_time_q64.len() < self.track_count {
            self.clip_play_time_q64.resize(self.track_count, 0);
            self.last_synced_play_time_bits
                .resize(self.track_count, u64::MAX);
        }
        for t in 0..self.track_count {
            let bits = self.state.clip_play_time_beats[t].to_bits();
            if bits != self.last_synced_play_time_bits[t] {
                self.clip_play_time_q64[t] =
                    crate::fast_math::f64_to_i128_q64_soft_free(self.state.clip_play_time_beats[t]);
                self.last_synced_play_time_bits[t] = bits;
            }
        }
    }

    fn commit_play_times_to_state(&mut self) {
        for t in 0..self.track_count {
            let f = crate::fast_math::i128_q64_to_f64_soft_free(self.clip_play_time_q64[t]);
            self.state.clip_play_time_beats[t] = f;
            self.last_synced_play_time_bits[t] = f.to_bits();
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ClipLauncherNodeInputs,
        outputs: &mut ClipLauncherNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.sync_global_pos_from_state();
        self.sync_play_times_from_state();

        let any_playing_or_queued = self.state.playing_clip_index.iter().any(Option::is_some)
            || self.state.queued_clip_index.iter().any(Option::is_some)
            || self.session_scene.queued_scene.is_some();
        let any_arrangement_clips = self.state.has_any_arrangement_clips();
        let any_arrangement_clip =
            self.state.transport_mode == TransportMode::Arrangement && any_arrangement_clips;

        let sr_f32 = crate::fast_math::sample_rate_f32_or(context.sample_rate, 1.0);
        let expected_delta_q64 =
            crate::fast_math::beats_delta_q64(1, context.transport.bpm, 1.0, sr_f32);
        let transport_base_q64 =
            crate::fast_math::f64_to_i128_q64_soft_free(context.transport.position);

        if !any_playing_or_queued && !any_arrangement_clip {
            if let Some(pos_buf) = inputs.position_in {
                let pos_slice = pos_buf.as_raw();
                let actual_frames = frames.min(pos_slice.len());
                if actual_frames > 0 {
                    let last_i = actual_frames - 1;
                    let pos_from_input_q64 = i128::from(
                        crate::fast_math::f32_to_i64_q32_32_soft_free(pos_slice[last_i]),
                    ) << crate::fast_math::Q32_SHIFT;
                    let transport_pos_q64 = transport_base_q64.saturating_add(
                        i128::from(last_i as i64).saturating_mul(expected_delta_q64),
                    );
                    let timeline_active = pos_from_input_q64 > 0
                        || (context.transport.loop_enabled && self.last_global_pos_q64 > 0);
                    let new_pos_q64 = if !timeline_active
                        && context.transport.playing
                        && transport_pos_q64 > pos_from_input_q64
                    {
                        transport_pos_q64
                    } else {
                        pos_from_input_q64
                    };
                    self.commit_global_pos_to_state(new_pos_q64);
                }
                pool.return_audio_buffer(pos_buf);
            } else if context.transport.playing && frames > 0 {
                let new_pos_q64 = self
                    .last_global_pos_q64
                    .saturating_add(i128::from(frames as i64).saturating_mul(expected_delta_q64));
                self.commit_global_pos_to_state(new_pos_q64);
            }

            #[cfg(feature = "std")]
            let emit_control = context.realtime_safety_checks
                && (crate::safety::is_in_real_time_context() || context.budget_micros > 0);
            #[cfg(not(feature = "std"))]
            let emit_control = context.realtime_safety_checks && context.budget_micros > 0;
            for track_idx in 0..self.track_count {
                let is_stopped_override = self.state.transport_mode != TransportMode::Arrangement
                    && self.state.is_track_controlled(track_idx);
                let pattern_val = if is_stopped_override {
                    CLIP_STOPPED_CV
                } else {
                    NO_PATTERN_OVERRIDE_CV
                };
                if emit_control {
                    if is_stopped_override {
                        let mut cv = pool.get_audio_buffer(frames, 1);
                        cv.fill(pattern_val);
                        outputs.set_pattern_cv_out_(track_idx, cv, pool);
                    } else {
                        outputs.batch.set(
                            outputs.port_0_idx + track_idx,
                            DataValue::Control(pattern_val),
                            pool,
                        );
                    }
                    outputs.batch.set(
                        outputs.port_1_idx + track_idx,
                        DataValue::Control(0.0),
                        pool,
                    );
                    outputs.batch.set(
                        outputs.port_2_idx + track_idx,
                        DataValue::Control(NO_LENGTH_OVERRIDE_CV),
                        pool,
                    );
                } else {
                    let mut cv = pool.get_audio_buffer(frames, 1);
                    cv.fill(pattern_val);
                    let vol = pool.get_audio_buffer_zeroed(frames, 1);
                    let mut len = pool.get_audio_buffer(frames, 1);
                    len.fill(NO_LENGTH_OVERRIDE_CV);
                    outputs.set_pattern_cv_out_(track_idx, cv, pool);
                    outputs.set_volume_cv_out_(track_idx, vol, pool);
                    outputs.set_length_cv_out_(track_idx, len, pool);
                }
            }
            return;
        }

        self.cv_bufs.clear();
        self.vol_bufs.clear();
        self.len_bufs.clear();
        for _ in 0..self.track_count {
            self.cv_bufs.push(pool.get_audio_buffer(frames, 1));
            self.vol_bufs.push(pool.get_audio_buffer(frames, 1));
            self.len_bufs.push(pool.get_audio_buffer(frames, 1));
        }

        if let Some(pos_buf) = inputs.position_in {
            let pos_slice = pos_buf.as_raw();
            let mut actual_frames = frames.min(pos_slice.len());
            for track_idx in 0..self.track_count {
                actual_frames = actual_frames.min(self.cv_bufs[track_idx].as_raw().len());
                actual_frames = actual_frames.min(self.vol_bufs[track_idx].as_raw().len());
                actual_frames = actual_frames.min(self.len_bufs[track_idx].as_raw().len());
            }

            let quant_q64 = crate::fast_math::f64_to_i128_q64_soft_free(self.state.quantization);
            let mut next_quant_q64 = if quant_q64 > 0 {
                (self.last_global_pos_q64.div_euclid(quant_q64) + 1).saturating_mul(quant_q64)
            } else {
                i128::MAX
            };
            let max_step_q64 = expected_delta_q64.saturating_mul(2);
            let mut last_global_q64 = self.last_global_pos_q64;
            let mut transport_pos_q64 = transport_base_q64;

            for (i, &pos_sample) in pos_slice.iter().enumerate().take(actual_frames) {
                let pos_from_input_q64 =
                    i128::from(crate::fast_math::f32_to_i64_q32_32_soft_free(pos_sample))
                        << crate::fast_math::Q32_SHIFT;
                let timeline_active = pos_from_input_q64 > 0
                    || (context.transport.loop_enabled && last_global_q64 > 0);
                let current_global_q64 = if !timeline_active
                    && context.transport.playing
                    && transport_pos_q64 > pos_from_input_q64
                {
                    transport_pos_q64
                } else {
                    pos_from_input_q64
                };
                transport_pos_q64 = transport_pos_q64.saturating_add(expected_delta_q64);

                let mut delta_beats_q64 = current_global_q64.saturating_sub(last_global_q64);
                if delta_beats_q64 <= 0 || delta_beats_q64 > max_step_q64 {
                    delta_beats_q64 = expected_delta_q64;
                }
                let prev_global_q64 = last_global_q64;
                last_global_q64 = current_global_q64;

                let (cross_boundary, sub_sample_offset_q64) = if quant_q64 > 0 {
                    if current_global_q64 < prev_global_q64 {
                        next_quant_q64 = (current_global_q64.div_euclid(quant_q64) + 1)
                            .saturating_mul(quant_q64);
                        (false, 0_i128)
                    } else if current_global_q64 >= next_quant_q64 {
                        let boundary_q64 =
                            if current_global_q64 < next_quant_q64.saturating_add(quant_q64) {
                                let b = next_quant_q64;
                                next_quant_q64 = next_quant_q64.saturating_add(quant_q64);
                                b
                            } else {
                                let curr_bar = current_global_q64.div_euclid(quant_q64);
                                next_quant_q64 = (curr_bar + 1).saturating_mul(quant_q64);
                                curr_bar.saturating_mul(quant_q64)
                            };
                        let offset = current_global_q64.saturating_sub(boundary_q64).max(0);
                        (true, offset)
                    } else {
                        (false, 0_i128)
                    }
                } else {
                    (false, 0_i128)
                };

                let current_global_q32 = (current_global_q64 >> crate::fast_math::Q32_SHIFT) as i64;

                for track_idx in 0..self.track_count {
                    let just_launched = self.step_track_pending_transitions(
                        track_idx,
                        current_global_q64,
                        cross_boundary,
                        sub_sample_offset_q64,
                    );

                    if let Some(playing_idx) = self.state.playing_clip_index[track_idx]
                        && let Some(track) = self.state.tracks.get(track_idx)
                        && let Some(Some(clip)) = track.clips.get(playing_idx)
                    {
                        let loop_len_q32 =
                            crate::fast_math::f64_to_i64_q32_32_soft_free(clip.loop_length_beats);
                        let play_mode = clip.play_mode;
                        let clip_id = clip.pattern_index;
                        let cycle_q32 = play_mode.cycle_beats_q32(loop_len_q32);
                        let has_follow_action = clip.follow_action.is_some();
                        let follow_action_opt = clip.follow_action;
                        let prev_play_q64 = self.clip_play_time_q64[track_idx];
                        if self.state.transport_mode == TransportMode::Arrangement {
                            self.clip_play_time_q64[track_idx] = match cycle_q32 {
                                Some(c_q32) if c_q32 > 0 => {
                                    let cycle_q64 =
                                        i128::from(c_q32) << crate::fast_math::Q32_SHIFT;
                                    current_global_q64 % cycle_q64
                                }
                                _ => current_global_q64,
                            };
                        } else if !just_launched {
                            let new_play_q64 = prev_play_q64.saturating_add(delta_beats_q64);
                            self.clip_play_time_q64[track_idx] = new_play_q64;
                            if let Some(c_q32) = cycle_q32
                                && c_q32 > 0
                            {
                                let cycle_q64 = i128::from(c_q32) << crate::fast_math::Q32_SHIFT;
                                self.handle_loop_wrap_if_crossed(
                                    track_idx,
                                    playing_idx,
                                    clip_id,
                                    cycle_q64,
                                    prev_play_q64,
                                    new_play_q64,
                                );
                            }
                        }
                        let play_time_q32 = (self.clip_play_time_q64[track_idx]
                            >> crate::fast_math::Q32_SHIFT)
                            as i64;
                        if let Some(follow_action) = follow_action_opt
                            && play_time_q32
                                >= crate::fast_math::f64_to_i64_q32_32_soft_free(
                                    follow_action.time_beats,
                                )
                        {
                            let total_chance = follow_action.chance_a + follow_action.chance_b;
                            let action = if total_chance > 0.0 {
                                let r = (self.rng.next() % 1000) as f32 / 1000.0 * total_chance;
                                if r < follow_action.chance_a {
                                    follow_action.action_a
                                } else {
                                    follow_action.action_b
                                }
                            } else {
                                follow_action.action_a
                            };
                            self.apply_follow_action(track_idx, action);
                            self.clip_play_time_q64[track_idx] = 0;
                        }
                        if !has_follow_action
                            && play_mode.is_finished_q32(play_time_q32, loop_len_q32)
                        {
                            self.record_one_shot_completion(track_idx, playing_idx, loop_len_q32);
                            self.stop_track(track_idx);
                            self.clip_play_time_q64[track_idx] = 0;
                        }
                    }

                    let play_time_q32 =
                        (self.clip_play_time_q64[track_idx] >> crate::fast_math::Q32_SHIFT) as i64;
                    let (pattern_val, vol_val, len_val) = self.evaluate_track_cv(
                        track_idx,
                        Some(current_global_q32),
                        play_time_q32,
                        any_arrangement_clips,
                    );
                    self.cv_bufs[track_idx].as_raw_mut()[i] = pattern_val;
                    self.vol_bufs[track_idx].as_raw_mut()[i] = vol_val;
                    self.len_bufs[track_idx].as_raw_mut()[i] = len_val;
                }
                self.advance_queued_scene_if_due(current_global_q64);
            }
            self.commit_global_pos_to_state(last_global_q64);
            self.commit_play_times_to_state();
            self.publish_runtime_snapshot();
            pool.return_audio_buffer(pos_buf);
        } else {
            for track_idx in 0..self.track_count {
                let play_time_q32 =
                    (self.clip_play_time_q64[track_idx] >> crate::fast_math::Q32_SHIFT) as i64;
                let (pattern_val, vol_val, len_val) =
                    self.evaluate_track_cv(track_idx, None, play_time_q32, any_arrangement_clips);
                self.cv_bufs[track_idx].fill(pattern_val);
                self.vol_bufs[track_idx].fill(vol_val);
                self.len_bufs[track_idx].fill(len_val);
            }
        }

        for i in (0..self.cv_bufs.len()).rev() {
            let len = self.len_bufs.swap_remove(i);
            let vol = self.vol_bufs.swap_remove(i);
            let cv = self.cv_bufs.swap_remove(i);
            outputs.set_pattern_cv_out_(i, cv, pool);
            outputs.set_volume_cv_out_(i, vol, pool);
            outputs.set_length_cv_out_(i, len, pool);
        }
    }
}

#[cfg(test)]
mod tests;
