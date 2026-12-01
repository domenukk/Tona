use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use super::{clock::SequencerClock, engine::SequencerEngine, recorder::SequencerRecorder};
use crate::events::{TimedCvEvent, TimedMidiEvent};

/// `SequencerNode` struct.
#[audio_node]
#[node(
    name = "Sequencer",
    doc = "docs/modules/sequencer.md",
    source,
    manual_process,
    dynamic_ports = "self.add_custom_ports",
    cannot_cluster
)]
#[inputs(
    midi_in(Midi, doc = "MIDI Input for Recording/Thru"),
    recording_in(Control, doc = "Live Print Recording State from Timeline"),
    pattern(Control, default = 0.0, min = 0.0, max = 15.0, doc = "Pattern Index Modulation"),
    pattern_len(Control, default = -1.0, min = -1.0, max = 128.0, doc = "Pattern Length Modulation"),
    track(Control, default = 0.0, min = 0.0, max = 15.0, doc = "Active Track Index Modulation"),
    recording(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Recording Toggle Modulation"),
    recording_mode_param(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Recording Mode Modulation"),
    multi_track_record_param(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Multi-Track Record Modulation"),
    groove_amount(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Groove Amount Modulation"),
    quantize(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Quantize Toggle Modulation"),
    quantize_grid(Control, default = 0.0, min = 0.0, max = 4.0, doc = "Quantize Grid Modulation")
)]
#[outputs(
    midi_out_(Midi, count = "self.track_count", required, doc = "MIDI output Track"),
    cv1_out_(
        Audio,
        count = "self.track_count",
        doc = "CV 1 automation output Track"
    ),
    cv2_out_(
        Audio,
        count = "self.track_count",
        doc = "CV 2 automation output Track"
    ),
    vol_out_(Audio, count = "self.track_count", doc = "Volume fade output Track")
)]
#[group(name = "track_in", count = "self.track_count")]
#[group_ports(length_in(Control, prefix = "length_in_", doc = "Length Override for Track"))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequencerNode {
    /// Default number of steps if not specified in pattern.
    pub default_steps: usize,
    /// Number of tracks.
    pub track_count: usize,
    /// Current step index (0..steps) - for UI sync.
    pub current_step: usize,

    // --- Modular Components ---
    /// The `clock`.
    pub clock: SequencerClock,
    /// The `engine`.
    pub engine: alloc::boxed::Box<SequencerEngine>,
    /// The `recorder`.
    pub recorder: SequencerRecorder,

    // --- State ---
    /// Current pattern index (`0..PATTERNS_PER_TRACK`, i.e. `0-15`).
    pub current_pattern_index: usize,
    /// Override pattern length (from parameters).
    pub length_override: Option<usize>,
    /// Active track for recording/Thru.
    pub active_track_index: usize,
    /// Song Mode enabled.
    pub song_mode: bool,
    /// Sequence of pattern indices for song mode.
    pub song_sequence: Vec<usize>,
    /// The `song_harmony`.
    pub song_harmony: Vec<Option<crate::data_model::sequencer::HarmonyMarker>>,
    /// Current position in the song sequence.
    pub song_position: usize,
    /// Probability preview mode.
    pub preview_mode: bool,

    /// The `current_cv`.
    pub current_cv: Vec<(f32, f32)>,
    /// The `sequence_data`.
    pub sequence_data: crate::data_model::SequencerData,
    /// The `automation_targets`.
    pub automation_targets: Vec<alloc::string::String>,

    /// Per-track current step index (for direction/random support).
    pub per_track_step: Vec<usize>,
    /// Per-track ping-pong direction (true = reverse).
    pub per_track_ping_pong_rev: Vec<bool>,

    /// Pending MIDI events injected via `GraphMessage`.
    #[serde(skip, default)]
    pub pending_midi: Vec<TimedMidiEvent>,

    // --- Macro Parameters ---
    pub pattern: f32,
    pub pattern_len: f32,
    pub track: f32,
    pub recording: f32,
    pub recording_mode_param: f32,
    pub multi_track_record_param: f32,
    pub groove_amount: f32,
    pub quantize: f32,
    pub quantize_grid: f32,
    /// Sequencer clock speed & direction multiplier (`-2.0..=2.0`, `0.0` = halted, `< 0.0` = reverse).
    #[serde(default = "default_transport_speed")]
    pub transport_speed: f32,

    // --- State caching ---
    pub last_recording: f32,
    pub last_pattern: f32,
    pub last_pattern_len: f32,
    pub last_track: f32,

    /// The `per_track_events`.
    #[serde(skip, default)]
    pub per_track_events: Vec<Vec<TimedMidiEvent>>,

    /// The `per_track_cv_events`.
    #[serde(skip, default)]
    pub per_track_cv_events: alloc::boxed::Box<Vec<Vec<TimedCvEvent>>>,

    /// The `per_track_step_offset`.
    pub per_track_step_offset: Vec<i64>,
    /// The `per_track_step_direction`.
    pub per_track_step_direction: Vec<i64>,

    /// The `recording_mode`.
    pub recording_mode: f32, // 0.0 = Pattern, 1.0 = Timeline
    /// The `multi_track_record`.
    pub multi_track_record: bool,

    /// The `cv1_lanes`.
    #[serde(skip, default)]
    pub cv1_lanes: alloc::boxed::Box<Vec<crate::data_model::AutomationLane<f32>>>,
    /// The `cv2_lanes`.
    #[serde(skip, default)]
    pub cv2_lanes: alloc::boxed::Box<Vec<crate::data_model::AutomationLane<f32>>>,
    /// The `current_position_beats`.
    #[serde(skip)]
    pub current_position_beats: f64,
    /// Scratch buffer for length overrides to avoid allocation.
    #[serde(skip, default)]
    pub length_overrides_scratch: alloc::boxed::Box<Vec<Option<usize>>>,
    /// Scratch buffer for per-track pattern overrides from `ClipLauncher` (`Some(-1)` = stopped).
    #[serde(skip, default)]
    pub pattern_overrides_scratch: alloc::boxed::Box<Vec<Option<i32>>>,
    /// Previous per-track pattern override, used to anchor step 0 when a clip launches.
    #[serde(skip, default)]
    pub last_pattern_overrides: alloc::boxed::Box<Vec<Option<i32>>>,
    /// Per-track last processed scaled absolute step index for tracks with `time_division != 1.0`.
    #[serde(skip, default)]
    #[doc(hidden)]
    pub per_track_last_abs_step: alloc::boxed::Box<Vec<Option<i64>>>,
    /// Per-track last observed `time_division` (`f32::to_bits`), enabling instant rescale on change.
    #[serde(skip, default)]
    #[doc(hidden)]
    pub per_track_last_time_div_bits: alloc::boxed::Box<Vec<u32>>,
}

const _: () = assert!(crate::data_model::sequencer::PATTERNS_PER_TRACK == 16);

pub(crate) const PER_TRACK_EVENT_CAPACITY: usize = 64;
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
const EMBEDDED_PER_TRACK_EVENT_CAPACITY: usize = 16;
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
const EMBEDDED_PER_TRACK_CV_CAPACITY: usize = 8;
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
const PER_TRACK_CV_POINTS_CAPACITY: usize = PER_TRACK_EVENT_CAPACITY + 1;
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
const PER_TRACK_CV_POINTS_CAPACITY: usize = EMBEDDED_PER_TRACK_CV_CAPACITY + 1;
const RECORDING_NOTES_CAPACITY: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    16
} else {
    64
};

#[inline]
#[must_use]
pub(crate) const fn per_track_event_capacity() -> usize {
    #[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
    {
        EMBEDDED_PER_TRACK_EVENT_CAPACITY
    }
    #[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
    {
        PER_TRACK_EVENT_CAPACITY
    }
}

#[inline]
#[must_use]
pub(crate) const fn per_track_cv_capacity() -> usize {
    #[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
    {
        EMBEDDED_PER_TRACK_CV_CAPACITY
    }
    #[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
    {
        PER_TRACK_EVENT_CAPACITY
    }
}

pub(crate) fn new_preallocated_cv_lane() -> crate::data_model::AutomationLane<f32> {
    crate::data_model::AutomationLane {
        points: Vec::with_capacity(PER_TRACK_CV_POINTS_CAPACITY),
        ..Default::default()
    }
}

impl Default for SequencerNode {
    fn default() -> Self {
        Self {
            current_cv: vec![(0.0, 0.0); 16],
            default_steps: 32,
            track_count: 16,
            current_step: usize::MAX,
            clock: SequencerClock::new(),
            engine: alloc::boxed::Box::new(SequencerEngine::new()),
            recorder: SequencerRecorder::new(),
            current_pattern_index: 0,
            length_override: None,
            active_track_index: 0,
            song_mode: false,
            song_sequence: vec![0, 1, 0, 2],
            song_harmony: vec![None, None, None, None],
            song_position: 0,
            preview_mode: false,
            sequence_data: crate::data_model::SequencerData::default(),
            automation_targets: Vec::new(),
            per_track_step: vec![0; 16],
            per_track_ping_pong_rev: vec![false; 16],
            pending_midi: Vec::with_capacity(per_track_event_capacity()),
            #[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
            per_track_events: (0..16)
                .map(|_| Vec::with_capacity(PER_TRACK_EVENT_CAPACITY))
                .collect(),
            #[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
            per_track_events: (0..16)
                .map(|_| Vec::with_capacity(EMBEDDED_PER_TRACK_EVENT_CAPACITY))
                .collect(),
            #[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
            per_track_cv_events: alloc::boxed::Box::new(
                (0..16)
                    .map(|_| Vec::with_capacity(PER_TRACK_EVENT_CAPACITY))
                    .collect(),
            ),
            #[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
            per_track_cv_events: alloc::boxed::Box::new(
                (0..16)
                    .map(|_| Vec::with_capacity(EMBEDDED_PER_TRACK_CV_CAPACITY))
                    .collect(),
            ),
            per_track_step_offset: vec![0; 16],
            per_track_step_direction: vec![1; 16],
            recording_mode: 0.0,
            multi_track_record: false,
            pattern: 0.0,
            pattern_len: -1.0,
            track: 0.0,
            recording: 0.0,
            recording_mode_param: 0.0,
            multi_track_record_param: 0.0,
            groove_amount: 0.0,
            quantize: 0.0,
            quantize_grid: 0.0,
            transport_speed: default_transport_speed(),
            last_recording: 0.0,
            last_pattern: -1.0, // Initialize to -1 so that 0.0 triggers an update on first run if needed
            last_pattern_len: -2.0,
            last_track: -1.0,
            cv1_lanes: alloc::boxed::Box::new(
                (0..16).map(|_| new_preallocated_cv_lane()).collect(),
            ),
            cv2_lanes: alloc::boxed::Box::new(
                (0..16).map(|_| new_preallocated_cv_lane()).collect(),
            ),
            current_position_beats: 0.0,
            length_overrides_scratch: alloc::boxed::Box::new(vec![None; 16]),
            pattern_overrides_scratch: alloc::boxed::Box::new(vec![None; 16]),
            last_pattern_overrides: alloc::boxed::Box::new(vec![None; 16]),
            per_track_last_abs_step: alloc::boxed::Box::new(vec![None; 16]),
            per_track_last_time_div_bits: alloc::boxed::Box::new(vec![1.0_f32.to_bits(); 16]),
        }
    }
}
pub(crate) const DEFAULT_TRANSPORT_SPEED: f32 = 1.0;
pub(crate) const MIN_TRANSPORT_SPEED: f32 = -2.0;
pub(crate) const MAX_TRANSPORT_SPEED: f32 = 2.0;
pub(crate) const HALT_SPEED_EPSILON: f32 = 1e-4;
const TRACK_TARGET_PREFIX: &str = "track:";
const TRACK_TARGET_SEP: char = ':';

#[inline]
const fn seen_mask_mask_set(mask: &mut u64, bit_index: usize) {
    if bit_index < u64::BITS as usize {
        *mask |= 1u64 << bit_index;
    }
}

const fn default_transport_speed() -> f32 {
    DEFAULT_TRANSPORT_SPEED
}

impl SequencerNode {
    /// Parameter name controlling sequencer clock rate and step direction (`-2.0..=2.0`).
    pub const PARAM_TRANSPORT_SPEED: &'static str = "transport_speed";
    const PARAM_PLAYBACK_SPEED: &'static str = "playback_speed";

    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-allocates all runtime event, CV, scratch, and engine buffers off the real-time thread
    /// (crucial after `serde` deserialization where `#[serde(skip, default)]` buffers start empty).
    pub fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {
        self.ensure_track_capacity();
        let event_cap = per_track_event_capacity();
        let cv_cap = per_track_cv_capacity();
        if self.pending_midi.capacity() < event_cap {
            self.pending_midi
                .reserve(event_cap - self.pending_midi.len());
        }
        for events in &mut self.per_track_events {
            if events.capacity() < event_cap {
                events.reserve(event_cap - events.len());
            }
        }
        for cv_events in &mut *self.per_track_cv_events {
            if cv_events.capacity() < cv_cap {
                cv_events.reserve(cv_cap - cv_events.len());
            }
        }
        for lane in self.cv1_lanes.iter_mut().chain(self.cv2_lanes.iter_mut()) {
            if lane.points.capacity() < PER_TRACK_CV_POINTS_CAPACITY {
                lane.points
                    .reserve(PER_TRACK_CV_POINTS_CAPACITY - lane.points.len());
            }
        }
        if self.recorder.recording_notes.capacity() < RECORDING_NOTES_CAPACITY {
            self.recorder
                .recording_notes
                .reserve(RECORDING_NOTES_CAPACITY - self.recorder.recording_notes.len());
        }
        self.engine.ensure_rt_capacities(self.track_count);
        if !self.automation_targets_up_to_date() {
            self.automation_targets = self.collect_unique_automation_targets();
        }
    }

    /// Formats a per-track disambiguated automation lane target (`"track:<idx>:<param>"`).
    #[must_use]
    pub fn format_track_automation_target(track_idx: usize, param: &str) -> alloc::string::String {
        alloc::format!("{TRACK_TARGET_PREFIX}{track_idx}{TRACK_TARGET_SEP}{param}")
    }

    /// Parses `"track:<idx>:<param>"` into `(Some(idx), "<param>")`, or `(None, target)` for bare targets.
    #[must_use]
    pub fn parse_automation_target(target: &str) -> (Option<usize>, &str) {
        if let Some(rest) = target.strip_prefix(TRACK_TARGET_PREFIX)
            && let Some((idx_str, param_name)) = rest.split_once(TRACK_TARGET_SEP)
            && !param_name.is_empty()
            && let Ok(track_idx) = idx_str.parse::<usize>()
        {
            return (Some(track_idx), param_name);
        }
        (None, target)
    }

    /// Normalizes a track-scoped automation target via [`Self::format_track_automation_target`],
    /// leaving legacy bare parameter targets unchanged.
    #[must_use]
    pub(crate) fn canonicalize_automation_target(target: &str) -> alloc::string::String {
        if let (Some(track_idx), param_name) = Self::parse_automation_target(target) {
            Self::format_track_automation_target(track_idx, param_name)
        } else {
            alloc::string::String::from(target)
        }
    }

    /// Returns `true` if `existing` matches `raw_target` after canonicalization (`0` heap allocs).
    #[inline]
    #[must_use]
    pub(crate) fn canonical_target_matches(existing: &str, raw_target: &str) -> bool {
        match (
            Self::parse_automation_target(existing),
            Self::parse_automation_target(raw_target),
        ) {
            ((Some(a_idx), a_param), (Some(b_idx), b_param)) => {
                a_idx == b_idx && a_param == b_param
            }
            ((None, a_bare), (None, b_bare)) => a_bare == b_bare,
            _ => false,
        }
    }

    /// Returns `true` when `self.automation_targets` already contains the exact deduplicated set
    /// of canonical automation targets present in `self.sequence_data` (`0` heap allocations).
    #[must_use]
    pub(crate) fn automation_targets_up_to_date(&self) -> bool {
        let mut seen_mask_low: u64 = 0;
        let can_track_mask = self.automation_targets.len() <= u64::BITS as usize;

        for track_data in &self.sequence_data.tracks {
            for pattern in track_data
                .patterns
                .iter()
                .chain(track_data.fill_patterns.iter())
            {
                for (target, _) in pattern
                    .automation_lanes
                    .iter()
                    .chain(pattern.automation_lanes_b.iter())
                    .chain(pattern.fill_automation_lanes.iter())
                {
                    let Some(pos) = self
                        .automation_targets
                        .iter()
                        .position(|existing| Self::canonical_target_matches(existing, target))
                    else {
                        return false;
                    };
                    if can_track_mask {
                        seen_mask_mask_set(&mut seen_mask_low, pos);
                    }
                }
            }
        }

        if can_track_mask {
            let expected_mask = if self.automation_targets.len() == u64::BITS as usize {
                u64::MAX
            } else {
                (1u64 << self.automation_targets.len()) - 1
            };
            seen_mask_low == expected_mask
        } else {
            false
        }
    }

    /// Collects deduplicated automation targets across all tracks' `patterns` and `fill_patterns`
    /// (covering `automation_lanes`, `automation_lanes_b`, and `fill_automation_lanes`).
    #[must_use]
    pub(crate) fn collect_unique_automation_targets(&self) -> Vec<alloc::string::String> {
        let mut unique_targets = Vec::new();
        let mut push_unique = |raw_target: &str| {
            let canonical = Self::canonicalize_automation_target(raw_target);
            if !unique_targets.iter().any(|s| s == &canonical) {
                unique_targets.push(canonical);
            }
        };

        for track_data in &self.sequence_data.tracks {
            for pattern in track_data
                .patterns
                .iter()
                .chain(track_data.fill_patterns.iter())
            {
                for (target, _) in pattern
                    .automation_lanes
                    .iter()
                    .chain(pattern.automation_lanes_b.iter())
                    .chain(pattern.fill_automation_lanes.iter())
                {
                    push_unique(target.as_ref());
                }
            }
        }
        unique_targets
    }

    /// Resolves the active automation lane for `track_idx`, honoring per-track clip overrides,
    /// global `fill_mode` (`fill_patterns` with fallback to `patterns`), `fill_active`, and
    /// A/B variations via [`crate::data_model::Pattern::active_automation_lanes`].
    #[must_use]
    pub(crate) fn find_active_track_automation_lane<'a>(
        &'a self,
        track_idx: usize,
        target: &str,
        allow_bare_param: Option<&str>,
    ) -> Option<(
        &'a crate::data_model::Pattern,
        &'a crate::data_model::AutomationLane<f32>,
    )> {
        let current_override = self
            .pattern_overrides_scratch
            .get(track_idx)
            .copied()
            .flatten();
        let pat_idx = match current_override {
            Some(idx) if idx < 0 => return None,
            Some(idx) => idx as usize,
            None => self.current_pattern_index,
        };
        let track = self.sequence_data.tracks.get(track_idx)?;

        let find_in_pattern =
            |pattern: &'a crate::data_model::Pattern| -> Option<&'a crate::data_model::AutomationLane<f32>> {
                let matches_lane = |lane_target: &str| {
                    lane_target == target
                        || allow_bare_param.is_some_and(|param| lane_target == param)
                        || Self::canonicalize_automation_target(lane_target) == target
                };
                if pattern.fill_active {
                    for (t, lane) in &pattern.fill_automation_lanes {
                        if matches_lane(t.as_ref()) {
                            return Some(lane);
                        }
                    }
                }
                for (t, lane) in pattern.active_automation_lanes() {
                    if matches_lane(t.as_ref()) {
                        return Some(lane);
                    }
                }
                None
            };

        if self.sequence_data.fill_mode
            && let Some(fill_pat) = track.fill_patterns.get(pat_idx)
            && let Some(lane) = find_in_pattern(fill_pat)
        {
            return Some((fill_pat, lane));
        }

        let pat = track.patterns.get(pat_idx)?;
        let lane = find_in_pattern(pat)?;
        Some((pat, lane))
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                Self::PARAM_TRANSPORT_SPEED | Self::PARAM_PLAYBACK_SPEED => {
                    self.transport_speed = v.clamp(MIN_TRANSPORT_SPEED, MAX_TRANSPORT_SPEED);
                }
                _ => {}
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            Self::PARAM_TRANSPORT_SPEED | Self::PARAM_PLAYBACK_SPEED => {
                Some(crate::graph::DataValue::Control(self.transport_speed))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT_TRACK_COUNT: usize = 16;
    const DEFAULT_STEPS: usize = 32;

    #[test]
    fn test_sequencer_node_default_values() {
        let node = SequencerNode::default();
        assert_eq!(node.default_steps, DEFAULT_STEPS);
        assert_eq!(node.track_count, DEFAULT_TRACK_COUNT);
        assert_eq!(
            node.current_step,
            usize::MAX,
            "Initial step should be sentinel MAX"
        );
        assert_eq!(node.current_pattern_index, 0);
        assert_eq!(node.active_track_index, 0);
        assert!(!node.song_mode);
        assert!(!node.preview_mode);
        assert!(!node.multi_track_record);
        assert_eq!(node.recording_mode, 0.0);
    }

    #[test]
    fn test_sequencer_node_new_equals_default() {
        let node_new = SequencerNode::new();
        let node_default = SequencerNode::default();
        assert_eq!(node_new.default_steps, node_default.default_steps);
        assert_eq!(node_new.track_count, node_default.track_count);
        assert_eq!(node_new.current_step, node_default.current_step);
        assert_eq!(
            node_new.current_pattern_index,
            node_default.current_pattern_index
        );
    }

    #[test]
    fn test_sequencer_node_default_song_sequence() {
        let node = SequencerNode::default();
        assert_eq!(node.song_sequence, vec![0, 1, 0, 2]);
        assert_eq!(node.song_harmony.len(), 4);
        assert!(node.song_harmony.iter().all(|h| h.is_none()));
    }

    #[test]
    fn test_sequencer_node_per_track_buffers_initialized() {
        let node = SequencerNode::default();
        assert_eq!(node.per_track_step.len(), DEFAULT_TRACK_COUNT);
        assert!(node.per_track_step.iter().all(|&s| s == 0));
        assert_eq!(node.per_track_ping_pong_rev.len(), DEFAULT_TRACK_COUNT);
        assert!(node.per_track_ping_pong_rev.iter().all(|&r| !r));
        assert_eq!(node.per_track_step_offset.len(), DEFAULT_TRACK_COUNT);
        assert!(node.per_track_step_offset.iter().all(|&o| o == 0));
        assert_eq!(node.per_track_step_direction.len(), DEFAULT_TRACK_COUNT);
        assert!(node.per_track_step_direction.iter().all(|&d| d == 1));
    }

    #[test]
    fn test_sequencer_node_cv_lanes_initialized() {
        let node = SequencerNode::default();
        assert_eq!(node.current_cv.len(), DEFAULT_TRACK_COUNT);
        assert!(node.current_cv.iter().all(|&(a, b)| a == 0.0 && b == 0.0));
        assert_eq!(node.cv1_lanes.len(), DEFAULT_TRACK_COUNT);
        assert_eq!(node.cv2_lanes.len(), DEFAULT_TRACK_COUNT);
    }

    #[test]
    fn test_sequencer_node_parameter_defaults() {
        let node = SequencerNode::default();
        assert_eq!(node.pattern, 0.0);
        assert_eq!(node.pattern_len, -1.0);
        assert_eq!(node.track, 0.0);
        assert_eq!(node.recording, 0.0);
        assert_eq!(node.groove_amount, 0.0);
        assert_eq!(node.quantize, 0.0);
        assert_eq!(node.quantize_grid, 0.0);
    }

    #[test]
    fn test_sequencer_node_last_params_trigger_first_update() {
        let node = SequencerNode::default();
        // last_pattern starts at -1.0 so that setting pattern to 0.0 triggers an update
        assert_eq!(node.last_pattern, -1.0);
        assert_eq!(node.last_pattern_len, -2.0);
        assert_eq!(node.last_track, -1.0);
        assert_eq!(node.last_recording, 0.0);
    }

    #[test]
    fn test_sequencer_node_length_override_initially_none() {
        let node = SequencerNode::default();
        assert!(node.length_override.is_none());
    }

    #[test]
    fn test_sequencer_node_pending_midi_empty() {
        let node = SequencerNode::default();
        assert_eq!(node.pending_midi.len(), 0);
        assert_eq!(node.per_track_events.len(), DEFAULT_TRACK_COUNT);
        assert!(
            node.per_track_events
                .iter()
                .all(|e| e.is_empty() && e.capacity() >= PER_TRACK_EVENT_CAPACITY)
        );
        assert_eq!(node.per_track_cv_events.len(), DEFAULT_TRACK_COUNT);
        assert!(
            node.per_track_cv_events
                .iter()
                .all(|e| e.is_empty() && e.capacity() >= PER_TRACK_EVENT_CAPACITY)
        );
    }

    #[test]
    fn test_sequencer_node_sequence_data_default_track_count() {
        let node = SequencerNode::default();
        assert_eq!(node.sequence_data.tracks.len(), DEFAULT_TRACK_COUNT);
        for track in &node.sequence_data.tracks {
            assert_eq!(
                track.patterns.len(),
                crate::data_model::sequencer::PATTERNS_PER_TRACK,
                "Each track should have PATTERNS_PER_TRACK pattern slots"
            );
        }
    }

    #[test]
    fn test_song_mode_default_sequence() {
        let node = SequencerNode::default();
        assert!(!node.song_mode, "Song mode should be off by default");
        assert_eq!(
            node.song_sequence,
            vec![0, 1, 0, 2],
            "Default song sequence should be [A, B, A, C]"
        );
        assert_eq!(node.song_position, 0);
    }

    #[test]
    fn test_song_mode_song_sequence_pattern_indexing() {
        let node = SequencerNode {
            song_mode: true,
            song_sequence: alloc::vec![0, 1, 2, 3],
            ..Default::default()
        };

        // At position 0, pattern should be 0 (A)
        assert_eq!(node.song_sequence[0], 0);
        // At position 3, pattern should be 3 (D)
        assert_eq!(node.song_sequence[3], 3);
    }

    #[test]
    fn test_song_mode_position_wraps() {
        let node = SequencerNode {
            song_mode: true,
            song_sequence: alloc::vec![0, 1, 2],
            ..Default::default()
        };

        // Simulate position wrapping
        for i in 0..6 {
            let pattern_idx = node.song_sequence[i % node.song_sequence.len()];
            let expected = [0, 1, 2, 0, 1, 2][i];
            assert_eq!(
                pattern_idx, expected,
                "At position {i}, pattern should be {expected}"
            );
        }
    }

    #[test]
    fn test_song_mode_harmony_markers_aligned() {
        let node = SequencerNode::default();
        assert_eq!(
            node.song_harmony.len(),
            node.song_sequence.len(),
            "Harmony markers should have same length as song sequence"
        );
    }

    #[test]
    fn test_sequencer_node_recording_mode_switching() {
        let mut node = SequencerNode::default();
        assert_eq!(
            node.recording_mode, 0.0,
            "Default recording mode should be 0 (pattern)"
        );
        node.recording_mode = 1.0;
        assert!(
            (node.recording_mode - 1.0).abs() < 1e-6,
            "Should be able to set recording mode to 1 (timeline)"
        );
    }

    #[test]
    fn test_sequencer_node_pattern_switching() {
        let mut node = SequencerNode::default();
        assert_eq!(node.current_pattern_index, 0);

        // Switching pattern should update the index
        node.current_pattern_index = 2;
        assert_eq!(node.current_pattern_index, 2);

        // Pattern index should be in valid range (0..PATTERNS_PER_TRACK)
        node.current_pattern_index = crate::data_model::sequencer::PATTERNS_PER_TRACK - 1;
        assert_eq!(node.current_pattern_index, 15);
    }

    #[test]
    fn test_sequencer_node_multi_track_record() {
        let mut node = SequencerNode::default();
        assert!(!node.multi_track_record);
        node.multi_track_record = true;
        assert!(node.multi_track_record);
    }
}
