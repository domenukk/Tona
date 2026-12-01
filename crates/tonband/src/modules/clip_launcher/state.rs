use alloc::{string::String, vec, vec::Vec};

use serde::{Deserialize, Serialize};

use super::play_mode::ClipPlayMode;
use crate::{dsp::mixing::FadeCurve, graph::DataValue};

/// Sentinel CV value emitted on `pattern_cv_out_` when a track's clip has been
/// explicitly stopped (or an arrangement track is in an empty gap).
pub const CLIP_STOPPED_CV: f32 = -2.0;
/// Maximum number of section repeat markers tracked on the RT state without heap allocation.
pub const MAX_SECTION_MARKERS: usize = 16;
/// Maximum per-track runtime preset-override slots tracked on `ClipLauncherState`.
pub const MAX_LAUNCHER_TRACKS: usize = 16;

pub(super) const NO_PATTERN_OVERRIDE_CV: f32 = -1.0;
pub(super) const NO_LENGTH_OVERRIDE_CV: f32 = -1.0;
const DEFAULT_BEATS_PER_BAR_Q32: i64 = 4_i64 << crate::fast_math::Q32_SHIFT;
const MIN_CLIP_DURATION_BEATS_Q32: i64 = 1_i64 << (crate::fast_math::Q32_SHIFT - 2);
const STEPS_PER_BEAT_F32: f32 = 4.0;
pub(super) const STEPS_PER_BEAT_I64: i64 = 4;
const DEFAULT_STOP_BUTTON_ENABLED: bool = true;

const fn default_stop_button_enabled() -> bool {
    DEFAULT_STOP_BUTTON_ENABLED
}

/// Returns `true` iff `quantization <= 0.0` using pure integer IEEE-754 comparison (`0` soft-float).
#[inline]
#[must_use]
pub(super) const fn is_quantization_disabled(quantization: f64) -> bool {
    matches!(
        crate::fast_math::f64_partial_cmp_soft_free(quantization, 0.0),
        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
    )
}

#[must_use]
const fn parse_positive_u8_ascii(raw: &str) -> Option<u8> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut acc: u16 = 0;
    let mut idx = 0;
    while idx < bytes.len() {
        let b = bytes[idx];
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.saturating_mul(10).saturating_add((b - b'0') as u16);
        if acc > u8::MAX as u16 {
            return Some(u8::MAX);
        }
        idx += 1;
    }
    if acc == 0 { None } else { Some(acc as u8) }
}

/// Returns a clip name for the given slot index.
/// Uses pre-defined strings for common indices (0-15) to avoid `format!()`
/// heap allocation on the real-time audio thread.
#[must_use]
pub(super) fn clip_name_for_slot(slot_idx: usize) -> String {
    const NAMES: [&str; 16] = [
        "Clip 1", "Clip 2", "Clip 3", "Clip 4", "Clip 5", "Clip 6", "Clip 7", "Clip 8", "Clip 9",
        "Clip 10", "Clip 11", "Clip 12", "Clip 13", "Clip 14", "Clip 15", "Clip 16",
    ];
    if slot_idx < NAMES.len() {
        String::from(NAMES[slot_idx])
    } else {
        alloc::format!("Clip {}", slot_idx + 1)
    }
}

/// Discrete quantization mode for session clip launch boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QuantizationMode {
    None,
    Sixteenth, // 0.25 beats (1/16 bar in 4/4)
    Quarter,   // 1.0 beat (1/4 bar in 4/4)
    #[default]
    OneBar, // 4.0 beats
    TwoBars,   // 8.0 beats
    FourBars,  // 16.0 beats
}

impl QuantizationMode {
    #[must_use]
    pub const fn to_beats(self) -> f64 {
        match self {
            Self::None => 0.0,
            Self::Sixteenth => 0.25,
            Self::Quarter => 1.0,
            Self::OneBar => 4.0,
            Self::TwoBars => 8.0,
            Self::FourBars => 16.0,
        }
    }
}

/// `FollowActionType` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FollowActionType {
    Stop,
    Repeat,
    PlayNext,
    PlayPrevious,
    PlayFirst,
    PlayLast,
    PlayAny,
    PlayOther,
    Jump(usize), // jump to specific slot index
}

/// Probabilistic follow action triggered after `time_beats` of clip playback.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FollowAction {
    pub time_beats: f64,
    pub action_a: FollowActionType,
    pub action_b: FollowActionType,
    pub chance_a: f32,
    pub chance_b: f32,
}

impl Default for FollowAction {
    fn default() -> Self {
        Self {
            time_beats: 4.0,
            action_a: FollowActionType::Stop,
            action_b: FollowActionType::Stop,
            chance_a: 1.0,
            chance_b: 0.0,
        }
    }
}

/// Session clip slot metadata, loop bounds, fade curves, and automation lanes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipSlot {
    pub pattern_index: usize,
    pub name: String,
    pub loop_length_beats: f64,
    pub loop_start_beats: f64,
    pub loop_end_beats: f64,
    #[serde(default)]
    pub play_mode: ClipPlayMode,
    pub pitch_offset_semitones: f32,
    pub warp_mode: crate::data_model::arranger::WarpMode,
    pub follow_action: Option<FollowAction>,
    pub fade_in_beats: f64,
    pub fade_out_beats: f64,
    #[serde(default)]
    pub fade_curve: FadeCurve,
    pub automation_envelopes: Vec<crate::data_model::arranger::AutomationCurve>,
    pub length_override: Option<usize>,
    pub dynamic_length_variations: Vec<usize>,
    pub preset_override: Option<String>,
    /// Whether this slot acts as a stop button when empty during scene launches (default `true`).
    #[serde(default = "default_stop_button_enabled")]
    pub stop_button_enabled: bool,
}

impl Default for ClipSlot {
    fn default() -> Self {
        Self {
            pattern_index: 0,
            name: String::new(),
            loop_length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            play_mode: ClipPlayMode::default(),
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            follow_action: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            length_override: None,
            dynamic_length_variations: Vec::new(),
            preset_override: None,
            stop_button_enabled: DEFAULT_STOP_BUTTON_ENABLED,
        }
    }
}

/// `TrackSlot` struct.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TrackSlot {
    /// The `clips`.
    pub clips: Vec<Option<ClipSlot>>,
}

/// `TransportMode` enum representing Session vs Arrangement playback mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TransportMode {
    #[default]
    Session,
    Arrangement,
}

/// Session/Arrangement clip launcher runtime and slot state.
///
/// On bare-metal targets (`target_os = "none"`), `repr(align(32))` ensures `Arc<ClipLauncherState>`
/// propagates 32-byte alignment to `ArcInner<ClipLauncherState>` (`384 B`) so the platform allocator
/// can pin it in internal SRAM covered by the hardware Global Exclusive Monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(target_os = "none", repr(align(32)))]
#[serde(default)]
pub struct ClipLauncherState {
    pub tracks: Vec<TrackSlot>,
    pub playing_clip_index: Vec<Option<usize>>,
    pub queued_clip_index: Vec<Option<usize>>,
    pub recording_clip_index: Vec<Option<usize>>,
    pub clip_play_time_beats: Vec<f64>,
    pub selected_track: usize,
    pub selected_slot: usize,
    pub quantization_mode: QuantizationMode,
    pub quantization: f64,
    pub transport_mode: TransportMode,
    #[serde(default)]
    pub track_controlled: Vec<bool>,
    /// Per-track, per-scene stop-button flags for empty slots (unset slots default to `true`).
    #[serde(default)]
    pub slot_stop_buttons: Vec<Vec<bool>>,
    /// Fixed-capacity `(bar_index, repeat_count)` table for Song section repeats.
    #[serde(skip)]
    pub section_repeats: [(u16, u8); MAX_SECTION_MARKERS],
    /// Active entry count in `section_repeats`.
    #[serde(skip)]
    pub section_repeat_count: u8,
    /// Last encoder position seen while `[SONG]+Enc8` was held.
    #[serde(skip)]
    pub last_song_repeat_knob: Option<f32>,
    /// Currently applied `preset_override` slot index per track during playback.
    #[serde(skip)]
    pub applied_preset_slot: [Option<usize>; MAX_LAUNCHER_TRACKS],
    /// Saved pre-override engine discriminant per track.
    #[serde(skip)]
    pub track_base_engines: [Option<u8>; MAX_LAUNCHER_TRACKS],
}

/// `ClipLauncherMessage` enum.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClipLauncherMessage {
    TriggerClip {
        track: usize,
        slot: usize,
    },
    RecordClip {
        track: usize,
        slot: usize,
    },
    StopTrack {
        track: usize,
    },
    ResyncTrack {
        track: usize,
    },
    LaunchScene {
        scene: usize,
    },
    QueueScene {
        scene: usize,
    },
    CancelQueuedScene,
    SetSlotStopButton {
        track: usize,
        slot: usize,
        enabled: bool,
    },
    ReturnToArrangement,
    SelectSlot {
        track: usize,
        slot: usize,
    },
    SetQuantization {
        beats: f64,
    },
    SetQuantizationMode(QuantizationMode),
    DeleteClip {
        track: usize,
        slot: usize,
    },
    StopScene(usize),
    SetTransportMode(TransportMode),
    SetClipPlayMode {
        track: usize,
        slot: usize,
        play_mode: ClipPlayMode,
    },
    SetClipLoopLength {
        track: usize,
        slot: usize,
        length_beats: f64,
    },
    SetClipFollowAction {
        track: usize,
        slot: usize,
        action_type: FollowActionType,
        time_beats: f64,
    },
    SetClipPatternIndex {
        track: usize,
        slot: usize,
        pattern_index: usize,
    },
}

impl Default for ClipLauncherState {
    fn default() -> Self {
        Self {
            tracks: vec![TrackSlot::default(); 16],
            playing_clip_index: vec![None; 16],
            queued_clip_index: vec![None; 16],
            recording_clip_index: vec![None; 16],
            clip_play_time_beats: vec![0.0; 16],
            selected_track: 0,
            selected_slot: 0,
            quantization_mode: QuantizationMode::OneBar,
            quantization: 4.0,
            transport_mode: TransportMode::Session,
            track_controlled: vec![false; 16],
            slot_stop_buttons: vec![Vec::new(); 16],
            section_repeats: [(0, 1); MAX_SECTION_MARKERS],
            section_repeat_count: 0,
            last_song_repeat_knob: None,
            applied_preset_slot: [None; MAX_LAUNCHER_TRACKS],
            track_base_engines: [None; MAX_LAUNCHER_TRACKS],
        }
    }
}

impl ClipLauncherState {
    /// Ensures that a `ClipSlot` exists at `(track_idx, slot_idx)` and returns a mutable reference to it.
    pub fn ensure_slot(&mut self, track_idx: usize, slot_idx: usize) -> &mut ClipSlot {
        if self.tracks.len() <= track_idx {
            self.tracks.resize(track_idx + 1, TrackSlot::default());
        }
        let track = &mut self.tracks[track_idx];
        if track.clips.len() <= slot_idx {
            track.clips.resize(slot_idx + 1, None);
        }
        track.clips[slot_idx].get_or_insert_with(ClipSlot::default)
    }

    #[must_use]
    pub fn get_slot(&self, track_idx: usize, slot_idx: usize) -> Option<&ClipSlot> {
        self.tracks
            .get(track_idx)
            .and_then(|t| t.clips.get(slot_idx))
            .and_then(|c| c.as_ref())
    }

    /// Returns whether the slot at `(track_idx, slot_idx)` has its scene stop button enabled.
    ///
    /// Populated slots consult `ClipSlot::stop_button_enabled`; empty slots consult
    /// `slot_stop_buttons` and default to `true` (Ableton/Maolan semantics).
    #[must_use]
    pub fn slot_stop_button_enabled(&self, track_idx: usize, slot_idx: usize) -> bool {
        if let Some(clip) = self.get_slot(track_idx, slot_idx) {
            return clip.stop_button_enabled;
        }
        match self
            .slot_stop_buttons
            .get(track_idx)
            .and_then(|slots| slots.get(slot_idx))
        {
            Some(&enabled) => enabled,
            None => DEFAULT_STOP_BUTTON_ENABLED,
        }
    }

    /// Sets whether the slot at `(track_idx, slot_idx)` has its scene stop button enabled.
    ///
    /// Updates both `slot_stop_buttons` (for empty slots) and any populated `ClipSlot`.
    pub fn set_slot_stop_button_enabled(
        &mut self,
        track_idx: usize,
        slot_idx: usize,
        enabled: bool,
    ) {
        if self.slot_stop_buttons.len() <= track_idx {
            self.slot_stop_buttons.resize(track_idx + 1, Vec::new());
        }
        let row = &mut self.slot_stop_buttons[track_idx];
        if row.len() <= slot_idx {
            row.resize(slot_idx + 1, DEFAULT_STOP_BUTTON_ENABLED);
        }
        row[slot_idx] = enabled;
        if let Some(Some(clip)) = self
            .tracks
            .get_mut(track_idx)
            .and_then(|track| track.clips.get_mut(slot_idx))
        {
            clip.stop_button_enabled = enabled;
        }
    }

    pub fn mark_track_controlled(&mut self, track_idx: usize) {
        if self.track_controlled.len() <= track_idx {
            self.track_controlled.resize(track_idx + 1, false);
        }
        self.track_controlled[track_idx] = true;
    }

    pub fn release_track_control(&mut self, track_idx: usize) {
        if let Some(controlled) = self.track_controlled.get_mut(track_idx) {
            *controlled = false;
        }
    }

    #[must_use]
    pub fn is_track_controlled(&self, track_idx: usize) -> bool {
        self.track_controlled
            .get(track_idx)
            .is_some_and(|&controlled| controlled)
    }

    pub fn trigger_clip(&mut self, track_idx: usize, slot_idx: usize) {
        if track_idx >= self.playing_clip_index.len() {
            return;
        }
        if self.get_slot(track_idx, slot_idx).is_none() {
            let clip = self.ensure_slot(track_idx, slot_idx);
            clip.pattern_index = slot_idx;
            clip.name = clip_name_for_slot(slot_idx);
        }
        if self.playing_clip_index[track_idx] == Some(slot_idx) {
            if is_quantization_disabled(self.quantization) {
                self.mark_track_controlled(track_idx);
                self.playing_clip_index[track_idx] = None;
                self.clip_play_time_beats[track_idx] = 0.0;
                self.queued_clip_index[track_idx] = None;
            } else {
                self.queued_clip_index[track_idx] = Some(usize::MAX);
            }
        } else if is_quantization_disabled(self.quantization) {
            self.mark_track_controlled(track_idx);
            self.playing_clip_index[track_idx] = Some(slot_idx);
            self.clip_play_time_beats[track_idx] = 0.0;
            self.queued_clip_index[track_idx] = None;
        } else {
            self.queued_clip_index[track_idx] = Some(slot_idx);
        }
    }

    pub fn stop_track(&mut self, track_idx: usize) {
        if track_idx < self.playing_clip_index.len() {
            if self.transport_mode == TransportMode::Arrangement {
                self.release_track_control(track_idx);
            } else {
                self.mark_track_controlled(track_idx);
            }
            self.playing_clip_index[track_idx] = None;
            self.queued_clip_index[track_idx] = None;
            self.recording_clip_index[track_idx] = None;
            self.clip_play_time_beats[track_idx] = 0.0;
        }
    }

    pub fn resync_track(&mut self, track_idx: usize) {
        if track_idx < self.playing_clip_index.len() {
            self.release_track_control(track_idx);
            self.playing_clip_index[track_idx] = None;
            self.queued_clip_index[track_idx] = None;
            self.recording_clip_index[track_idx] = None;
            self.clip_play_time_beats[track_idx] = 0.0;
        }
    }

    /// Splits a section marker label (e.g. `"Intro x2"`) into `("Intro", 2)`.
    #[must_use]
    pub fn parse_section_repeat_suffix(label: &str) -> (&str, u8) {
        let trimmed = label.trim_end();
        if let Some(xpos) = trimmed.rfind(" x") {
            let suffix = &trimmed[xpos + 2..];
            if let Some(count) = parse_positive_u8_ascii(suffix) {
                return (trimmed[..xpos].trim_end(), count);
            }
        }
        (trimmed, 1)
    }

    /// Synchronizes Song `section_markers` (`(bar, name)`) into the zero-alloc RT repeat table.
    pub fn sync_section_markers<S: AsRef<str>>(&mut self, markers: &[(usize, S)]) {
        let mut count = 0_usize;
        for (bar, name) in markers.iter().take(MAX_SECTION_MARKERS) {
            let (_, repeats) = Self::parse_section_repeat_suffix(name.as_ref());
            let bar_u16 = (*bar).min(usize::from(u16::MAX)) as u16;
            self.section_repeats[count] = (bar_u16, repeats.max(1));
            count += 1;
        }
        self.section_repeats[..count].sort_unstable_by_key(|&(bar, _)| bar);
        self.section_repeat_count = count as u8;
    }

    /// Returns `true` if any track has at least one populated clip slot.
    #[must_use]
    pub fn has_any_arrangement_clips(&self) -> bool {
        self.tracks
            .iter()
            .any(|t| t.clips.iter().any(Option::is_some))
    }

    /// Returns the total unexpanded score length in Q31.32 beats (`0` soft-float).
    #[must_use]
    pub fn arrangement_end_beats_q32(&self) -> i64 {
        let mut max_end = 0_i64;
        for track in &self.tracks {
            let Some(last_some) = track.clips.iter().rposition(Option::is_some) else {
                continue;
            };
            let mut end = 0_i64;
            for clip_opt in &track.clips[..=last_some] {
                end =
                    end.saturating_add(clip_opt.as_ref().map_or(DEFAULT_BEATS_PER_BAR_Q32, |c| {
                        crate::fast_math::f64_to_i64_q32_32_soft_free(c.loop_length_beats)
                            .max(MIN_CLIP_DURATION_BEATS_Q32)
                    }));
            }
            if end > max_end {
                max_end = end;
            }
        }
        max_end
    }

    /// Returns the total unexpanded score length in beats across all populated tracks.
    #[must_use]
    pub fn arrangement_end_beats(&self) -> f64 {
        crate::fast_math::i64_q32_32_to_f64_soft_free(self.arrangement_end_beats_q32())
    }

    /// Maps monotonic global timeline Q31.32 beat into score Q31.32 beat (`0` soft-float).
    #[must_use]
    pub fn map_arrangement_beat_q32(&self, global_beat_q32: i64) -> i64 {
        let beat = global_beat_q32.max(0);
        let count = usize::from(self.section_repeat_count).min(MAX_SECTION_MARKERS);
        if count == 0 {
            return beat;
        }
        let arr_end = self.arrangement_end_beats_q32();
        let mut timeline_cursor = 0_i64;
        let mut score_cursor = 0_i64;
        for idx in 0..count {
            let (bar_u16, repeats_u8) = self.section_repeats[idx];
            let score_start = i64::from(bar_u16).saturating_mul(DEFAULT_BEATS_PER_BAR_Q32);
            let score_end = if idx + 1 < count {
                i64::from(self.section_repeats[idx + 1].0).saturating_mul(DEFAULT_BEATS_PER_BAR_Q32)
            } else {
                arr_end.max(score_start.saturating_add(DEFAULT_BEATS_PER_BAR_Q32))
            };
            if score_start > score_cursor {
                let gap = score_start - score_cursor;
                if beat < timeline_cursor.saturating_add(gap) {
                    return score_cursor.saturating_add(beat - timeline_cursor);
                }
                timeline_cursor = timeline_cursor.saturating_add(gap);
                score_cursor = score_start;
            }
            let section_len = score_end.saturating_sub(score_start).max(0);
            if section_len > 0 {
                let expanded_span = section_len.saturating_mul(i64::from(repeats_u8.max(1)));
                if beat < timeline_cursor.saturating_add(expanded_span) {
                    return score_start.saturating_add((beat - timeline_cursor) % section_len);
                }
                timeline_cursor = timeline_cursor.saturating_add(expanded_span);
                score_cursor = score_end;
            }
        }
        score_cursor.saturating_add(beat.saturating_sub(timeline_cursor))
    }

    /// Maps monotonic global timeline beat into score beat honoring section repeat counts.
    #[must_use]
    pub fn map_arrangement_beat(&self, global_beat: f64) -> f64 {
        crate::fast_math::i64_q32_32_to_f64_soft_free(
            self.map_arrangement_beat_q32(crate::fast_math::f64_to_i64_q32_32_soft_free(
                global_beat,
            )),
        )
    }

    /// Resolves `(slot_idx, &ClipSlot, local_beat_offset_q32)` at Q31.32 `beat_q32` (`0` soft-float).
    #[must_use]
    pub fn arrangement_slot_at_q32(
        &self,
        track_idx: usize,
        beat_q32: i64,
    ) -> Option<(usize, &ClipSlot, i64)> {
        let track = self.tracks.get(track_idx)?;
        if !track.clips.iter().any(Option::is_some) {
            return None;
        }
        let score_beat = self.map_arrangement_beat_q32(beat_q32);
        let mut cursor = 0_i64;
        for (slot_idx, clip_opt) in track.clips.iter().enumerate() {
            if let Some(clip) = clip_opt {
                let len = crate::fast_math::f64_to_i64_q32_32_soft_free(clip.loop_length_beats)
                    .max(MIN_CLIP_DURATION_BEATS_Q32);
                if score_beat >= cursor && score_beat < cursor.saturating_add(len) {
                    return Some((slot_idx, clip, score_beat - cursor));
                }
                cursor = cursor.saturating_add(len);
            } else {
                if score_beat >= cursor
                    && score_beat < cursor.saturating_add(DEFAULT_BEATS_PER_BAR_Q32)
                {
                    return None;
                }
                cursor = cursor.saturating_add(DEFAULT_BEATS_PER_BAR_Q32);
            }
        }
        None
    }

    /// Resolves `(slot_idx, &ClipSlot, local_beat_offset)` on `track_idx` at `beat` in Arrangement mode.
    #[must_use]
    pub fn arrangement_slot_at(
        &self,
        track_idx: usize,
        beat: f64,
    ) -> Option<(usize, &ClipSlot, f64)> {
        let beat_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(beat);
        self.arrangement_slot_at_q32(track_idx, beat_q32)
            .map(|(slot_idx, clip, off_q32)| {
                (
                    slot_idx,
                    clip,
                    crate::fast_math::i64_q32_32_to_f64_soft_free(off_q32),
                )
            })
    }

    #[must_use]
    pub fn arrangement_clip_at(&self, track_idx: usize, beat: f64) -> Option<(&ClipSlot, f64)> {
        self.arrangement_slot_at(track_idx, beat)
            .map(|(_, clip, offset)| (clip, offset))
    }

    /// Returns the currently active `(slot_idx, &ClipSlot)` for `track_idx` across Session or Arrangement.
    #[must_use]
    pub fn active_slot_and_clip(
        &self,
        track_idx: usize,
        global_beat: f64,
    ) -> Option<(usize, &ClipSlot)> {
        if let Some(slot_idx) = self.playing_clip_index.get(track_idx).copied().flatten() {
            return self
                .get_slot(track_idx, slot_idx)
                .map(|clip| (slot_idx, clip));
        }
        if self.transport_mode == TransportMode::Arrangement {
            return self
                .arrangement_slot_at(track_idx, global_beat)
                .map(|(slot_idx, clip, _)| (slot_idx, clip));
        }
        None
    }
}

crate::impl_node_state!(ClipLauncherState, "ClipLauncher", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "selected_track" => Some(0),
            "selected_slot" => Some(1),
            "play_mode" => Some(2),
            "loop_length" => Some(3),
            "follow_action_type" => Some(4),
            "follow_action_time" => Some(5),
            "pattern_index" => Some(6),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.selected_track = value as usize,
            1 => self.selected_slot = value as usize,
            2 => {
                let Some(play_mode) = ClipPlayMode::from_param(value) else {
                    crate::logging::error!(
                        "[ClipLauncherNode] play_mode {value} names no clip play mode"
                    );
                    return;
                };
                let sel_track = self.selected_track;
                let sel_slot = self.selected_slot;
                self.ensure_slot(sel_track, sel_slot).play_mode = play_mode;
            }
            3 => {
                if !(value.is_finite() && value > 0.0) {
                    crate::logging::error!(
                        "[ClipLauncherNode] loop_length must be a positive beat count, got {value}"
                    );
                    return;
                }
                let sel_track = self.selected_track;
                let sel_slot = self.selected_slot;
                let clip = self.ensure_slot(sel_track, sel_slot);
                let len_beats = crate::fast_math::f32_to_f64_soft_free(value);
                let start_q32 =
                    crate::fast_math::f64_to_i64_q32_32_soft_free(clip.loop_start_beats);
                let len_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(value);
                clip.loop_length_beats = len_beats;
                clip.loop_end_beats = crate::fast_math::i64_q32_32_to_f64_soft_free(
                    start_q32.saturating_add(len_q32),
                );
                clip.length_override =
                    Some(libm::roundf((value * STEPS_PER_BEAT_F32).max(1.0)) as usize);
            }
            4 => {
                let sel_track = self.selected_track;
                let sel_slot = self.selected_slot;
                let clip = self.ensure_slot(sel_track, sel_slot);
                let action_type = match value as u32 {
                    0 => FollowActionType::Stop,
                    1 => FollowActionType::PlayNext,
                    2 => FollowActionType::PlayPrevious,
                    3 => FollowActionType::PlayFirst,
                    4 => FollowActionType::PlayLast,
                    5 => FollowActionType::PlayAny,
                    6 => FollowActionType::PlayOther,
                    _ => FollowActionType::Repeat,
                };
                clip.follow_action
                    .get_or_insert_with(FollowAction::default)
                    .action_a = action_type;
            }
            5 => {
                let sel_track = self.selected_track;
                let sel_slot = self.selected_slot;
                let clip = self.ensure_slot(sel_track, sel_slot);
                let time_beats = crate::fast_math::f32_to_f64_soft_free(value.max(0.25));
                clip.follow_action
                    .get_or_insert_with(FollowAction::default)
                    .time_beats = time_beats;
            }
            6 => {
                let sel_track = self.selected_track;
                let sel_slot = self.selected_slot;
                let clip = self.ensure_slot(sel_track, sel_slot);
                clip.pattern_index = value as usize;
            }
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        let sel_track = self.selected_track;
        let sel_slot = self.selected_slot;
        match idx {
            0 => Some(sel_track as f32),
            1 => Some(sel_slot as f32),
            2 => {
                let clip = self.get_slot(sel_track, sel_slot)?;
                Some(f32::from(clip.play_mode.index()))
            }
            3 => {
                let clip = self.get_slot(sel_track, sel_slot)?;
                Some(crate::fast_math::f64_to_f32_soft_free(
                    clip.loop_length_beats,
                ))
            }
            4 => {
                let clip = self.get_slot(sel_track, sel_slot)?;
                let fa = clip.follow_action.as_ref()?;
                let v = match fa.action_a {
                    FollowActionType::Stop => 0.0,
                    FollowActionType::Repeat => 0.5,
                    FollowActionType::PlayNext => 1.0,
                    FollowActionType::PlayPrevious => 2.0,
                    FollowActionType::PlayFirst => 3.0,
                    FollowActionType::PlayLast => 4.0,
                    FollowActionType::PlayAny => 5.0,
                    FollowActionType::PlayOther => 6.0,
                    FollowActionType::Jump(_) => 7.0,
                };
                Some(v)
            }
            5 => {
                let clip = self.get_slot(sel_track, sel_slot)?;
                let fa = clip.follow_action.as_ref()?;
                Some(crate::fast_math::f64_to_f32_soft_free(fa.time_beats))
            }
            6 => {
                let clip = self.get_slot(sel_track, sel_slot)?;
                Some(clip.pattern_index as f32)
            }
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let (Some(v), Some(idx)) = (value.as_control(), self.parameter_index(name)) {
            self.set_parameter_fast(idx, v);
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        let idx = self.parameter_index(name)?;
        self.get_parameter_fast(idx).map(DataValue::Control)
    }
});
