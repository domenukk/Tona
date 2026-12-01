use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::{
    ids::{
        Beat, ClipId, Db, DeviceId, MarkerId, NoteId, OpId, Pan, ParamId, Rev, SectionId,
        SliceVersion, TrackId,
    },
    server::{AgentMessageEntry, ChatMessageEntry, PeerEntry},
};

mod core_history;
pub mod preferences;
pub use core_history::StudioCore;
pub use preferences::{
    DeviceConfig, DeviceSampleRate, KeymapProfile, ProjectSettings, StudioPreferences, UserPrefs,
    apply_shortcut_binding_json, merge_preferences_json,
};

/// Default capacity for bounded undo/redo history.
pub const DEFAULT_MAX_HISTORY: usize = 64;

/// Tracks monotonic slice versions for each of the 10 state slices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SliceVersions {
    pub workspace: SliceVersion,
    pub arrangement: SliceVersion,
    pub tracks_mixer: SliceVersion,
    pub devices: SliceVersion,
    pub pattern_editor: SliceVersion,
    pub live: SliceVersion,
    pub transport: SliceVersion,
    pub collab: SliceVersion,
    pub agent_chat: SliceVersion,
    pub preferences: SliceVersion,
}

impl Default for SliceVersions {
    fn default() -> Self {
        Self {
            workspace: SliceVersion(1),
            arrangement: SliceVersion(1),
            tracks_mixer: SliceVersion(1),
            devices: SliceVersion(1),
            pattern_editor: SliceVersion(1),
            live: SliceVersion(1),
            transport: SliceVersion(1),
            collab: SliceVersion(1),
            agent_chat: SliceVersion(1),
            preferences: SliceVersion(1),
        }
    }
}

impl SliceVersions {
    pub const fn bump_workspace(&mut self) -> SliceVersion {
        self.workspace = SliceVersion(self.workspace.0 + 1);
        self.workspace
    }

    pub const fn bump_arrangement(&mut self) -> SliceVersion {
        self.arrangement = SliceVersion(self.arrangement.0 + 1);
        self.arrangement
    }

    pub const fn bump_tracks_mixer(&mut self) -> SliceVersion {
        self.tracks_mixer = SliceVersion(self.tracks_mixer.0 + 1);
        self.tracks_mixer
    }

    pub const fn bump_devices(&mut self) -> SliceVersion {
        self.devices = SliceVersion(self.devices.0 + 1);
        self.devices
    }

    pub const fn bump_pattern_editor(&mut self) -> SliceVersion {
        self.pattern_editor = SliceVersion(self.pattern_editor.0 + 1);
        self.pattern_editor
    }

    pub const fn bump_live(&mut self) -> SliceVersion {
        self.live = SliceVersion(self.live.0 + 1);
        self.live
    }

    pub const fn bump_transport(&mut self) -> SliceVersion {
        self.transport = SliceVersion(self.transport.0 + 1);
        self.transport
    }

    pub const fn bump_collab(&mut self) -> SliceVersion {
        self.collab = SliceVersion(self.collab.0 + 1);
        self.collab
    }

    pub const fn bump_agent_chat(&mut self) -> SliceVersion {
        self.agent_chat = SliceVersion(self.agent_chat.0 + 1);
        self.agent_chat
    }

    pub const fn bump_preferences(&mut self) -> SliceVersion {
        self.preferences = SliceVersion(self.preferences.0 + 1);
        self.preferences
    }

    pub const fn adopt_max(&mut self, other: Self) {
        if other.workspace.0 > self.workspace.0 {
            self.workspace = other.workspace;
        }
        if other.arrangement.0 > self.arrangement.0 {
            self.arrangement = other.arrangement;
        }
        if other.tracks_mixer.0 > self.tracks_mixer.0 {
            self.tracks_mixer = other.tracks_mixer;
        }
        if other.devices.0 > self.devices.0 {
            self.devices = other.devices;
        }
        if other.pattern_editor.0 > self.pattern_editor.0 {
            self.pattern_editor = other.pattern_editor;
        }
        if other.live.0 > self.live.0 {
            self.live = other.live;
        }
        if other.transport.0 > self.transport.0 {
            self.transport = other.transport;
        }
        if other.collab.0 > self.collab.0 {
            self.collab = other.collab;
        }
        if other.agent_chat.0 > self.agent_chat.0 {
            self.agent_chat = other.agent_chat;
        }
        if other.preferences.0 > self.preferences.0 {
            self.preferences = other.preferences;
        }
    }

    pub const fn bump_all(&mut self) {
        self.bump_workspace();
        self.bump_arrangement();
        self.bump_tracks_mixer();
        self.bump_devices();
        self.bump_pattern_editor();
        self.bump_live();
        self.bump_transport();
        self.bump_collab();
        self.bump_agent_chat();
        self.bump_preferences();
    }
}

/// Bumps every slice version in [`StudioState::slice_versions`] monotonically by `1`.
pub const fn bump_all_slices(state: &mut StudioState) {
    state.slice_versions.bump_all();
}

const fn default_ui_px_per_beat() -> f64 {
    64.0
}

fn default_ui_open_panels() -> Vec<String> {
    alloc::vec![
        String::from("timeline"),
        String::from("tracks"),
        String::from("mixer"),
    ]
}

/// Pure in-memory representation of project state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioState {
    pub revision: Rev,
    pub op_seq: u128,
    pub code_text: String,
    pub active_file: String,
    pub tracks: Vec<TrackState>,
    pub markers: Vec<MarkerState>,
    pub sections: Vec<SectionState>,
    pub scenes: Vec<SceneState>,
    pub transport: TransportState,
    pub slice_versions: SliceVersions,
    pub active_pattern_track: Option<TrackId>,
    pub active_pattern_clip: Option<ClipId>,
    pub collab_peers: Vec<PeerEntry>,
    pub collab_chat_messages: Vec<ChatMessageEntry>,
    pub agent_is_busy: bool,
    pub agent_messages: Vec<AgentMessageEntry>,
    pub agent_pending_diff: Option<String>,
    pub theme: String,
    pub preferences: StudioPreferences,
    pub preferences_json: String,
    #[serde(default)]
    pub workspace_files: BTreeMap<String, String>,
    #[serde(default)]
    pub workspace_rev: u64,
    #[serde(default)]
    pub last_changed_files: Vec<String>,
    #[serde(default)]
    pub scroll_start_beat: f64,
    #[serde(default = "default_ui_px_per_beat")]
    pub px_per_beat: f64,
    #[serde(default = "default_ui_open_panels")]
    pub open_panels: Vec<String>,
    #[serde(default)]
    pub active_track: Option<TrackId>,
    pub(super) next_id_counter: u32,
}

impl Default for StudioState {
    fn default() -> Self {
        let master_track = TrackState::new(TrackId(1), "Master", "master");
        Self {
            revision: Rev(1),
            op_seq: 1,
            code_text: String::new(),
            active_file: String::from("main.tona"),
            tracks: alloc::vec![master_track],
            markers: Vec::new(),
            sections: Vec::new(),
            scenes: Vec::new(),
            transport: TransportState::default(),
            slice_versions: SliceVersions::default(),
            active_pattern_track: None,
            active_pattern_clip: None,
            collab_peers: Vec::new(),
            collab_chat_messages: Vec::new(),
            agent_is_busy: false,
            agent_messages: Vec::new(),
            agent_pending_diff: None,
            theme: String::from("dark"),
            preferences: StudioPreferences::default(),
            preferences_json: String::from("{}"),
            workspace_files: BTreeMap::new(),
            workspace_rev: 1,
            last_changed_files: Vec::new(),
            scroll_start_beat: 0.0,
            px_per_beat: default_ui_px_per_beat(),
            open_panels: default_ui_open_panels(),
            active_track: None,
            next_id_counter: 10,
        }
    }
}

impl StudioState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the workspace files (`main.tona` + `tracks/<lane>.tona`) derived via `LaneWorkspace` (`M13.2`, `M13.5`).
    #[must_use]
    pub fn workspace_files(&self) -> BTreeMap<String, String> {
        if !self.workspace_files.is_empty() {
            return self.workspace_files.clone();
        }
        #[cfg(feature = "tonalang")]
        if !self.code_text.trim().is_empty() {
            return tonalang::lens::workspace_files_from_source(&self.code_text);
        }
        let mut files = BTreeMap::new();
        files.insert(String::from("main.tona"), self.code_text.clone());
        files
    }

    pub const fn bump_revision(&mut self) -> Rev {
        self.revision = Rev(self.revision.0 + 1);
        self.revision
    }

    pub const fn next_op_id(&mut self) -> OpId {
        let op = OpId(self.op_seq);
        self.op_seq += 1;
        op
    }

    pub const fn next_track_id(&mut self) -> TrackId {
        self.next_id_counter += 1;
        TrackId(self.next_id_counter)
    }

    pub const fn next_clip_id(&mut self) -> ClipId {
        self.next_id_counter += 1;
        ClipId(self.next_id_counter)
    }

    pub const fn next_device_id(&mut self) -> DeviceId {
        self.next_id_counter += 1;
        DeviceId(self.next_id_counter)
    }

    pub const fn next_marker_id(&mut self) -> MarkerId {
        self.next_id_counter += 1;
        MarkerId(self.next_id_counter)
    }

    pub const fn next_section_id(&mut self) -> SectionId {
        self.next_id_counter += 1;
        SectionId(self.next_id_counter)
    }

    pub const fn next_note_id(&mut self) -> NoteId {
        self.next_id_counter += 1;
        NoteId(self.next_id_counter)
    }

    pub const fn next_modulator_id(&mut self) -> u32 {
        self.next_id_counter += 1;
        self.next_id_counter
    }

    #[must_use]
    pub fn find_track_index(&self, id: TrackId) -> Option<usize> {
        let has_non_master = self
            .tracks
            .iter()
            .any(|t| !t.name.eq_ignore_ascii_case("master"));
        if let Some(idx) = self.tracks.iter().position(|t| {
            let is_unused_master_placeholder = !self.code_text.is_empty()
                && has_non_master
                && t.name.eq_ignore_ascii_case("master")
                && t.clips.is_empty()
                && t.devices.is_empty();
            t.id == id && !is_unused_master_placeholder
        }) {
            return Some(idx);
        }
        if has_non_master && id.0 >= 1 {
            let ordinal = (id.0 - 1) as usize;
            if let Some((idx, _)) = self
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.name.eq_ignore_ascii_case("master"))
                .nth(ordinal)
            {
                return Some(idx);
            }
        }
        self.tracks.iter().position(|t| t.id == id)
    }

    #[must_use]
    pub fn find_track(&self, id: TrackId) -> Option<&TrackState> {
        let idx = self.find_track_index(id)?;
        self.tracks.get(idx)
    }

    pub fn find_track_mut(&mut self, id: TrackId) -> Option<&mut TrackState> {
        let idx = self.find_track_index(id)?;
        self.tracks.get_mut(idx)
    }

    #[must_use]
    pub fn find_clip(&self, track_id: TrackId, clip_id: ClipId) -> Option<&ClipState> {
        let track = self.find_track(track_id)?;
        if let Some(exact) = track.clips.iter().find(|c| c.id == clip_id) {
            return Some(exact);
        }
        if !self.code_text.is_empty() {
            if clip_id.0 >= 1 {
                let idx = (clip_id.0 - 1) as usize;
                if let Some(by_idx) = track.clips.get(idx) {
                    return Some(by_idx);
                }
            }
            if track.clips.len() == 1 {
                return Some(&track.clips[0]);
            }
        }
        None
    }

    pub fn find_clip_mut(&mut self, track_id: TrackId, clip_id: ClipId) -> Option<&mut ClipState> {
        let resolved_cid = self.find_clip(track_id, clip_id).map(|c| c.id)?;
        self.find_track_mut(track_id)?
            .clips
            .iter_mut()
            .find(|c| c.id == resolved_cid)
    }

    #[must_use]
    pub fn find_clip_anywhere(&self, clip_id: ClipId) -> Option<(&TrackState, &ClipState)> {
        for track in &self.tracks {
            if let Some(clip) = track.clips.iter().find(|c| c.id == clip_id) {
                return Some((track, clip));
            }
        }
        None
    }

    #[must_use]
    pub fn find_device(&self, track_id: TrackId, device_id: DeviceId) -> Option<&DeviceState> {
        self.find_track(track_id)?
            .devices
            .iter()
            .find(|d| d.id == device_id)
    }

    pub fn find_device_mut(
        &mut self,
        track_id: TrackId,
        device_id: DeviceId,
    ) -> Option<&mut DeviceState> {
        self.find_track_mut(track_id)?
            .devices
            .iter_mut()
            .find(|d| d.id == device_id)
    }

    #[must_use]
    pub fn find_marker(&self, id: MarkerId) -> Option<&MarkerState> {
        self.markers.iter().find(|m| m.id == id)
    }

    pub fn find_marker_mut(&mut self, id: MarkerId) -> Option<&mut MarkerState> {
        self.markers.iter_mut().find(|m| m.id == id)
    }

    #[must_use]
    pub fn find_section(&self, id: SectionId) -> Option<&SectionState> {
        self.sections.iter().find(|s| s.id == id)
    }

    pub fn find_section_mut(&mut self, id: SectionId) -> Option<&mut SectionState> {
        self.sections.iter_mut().find(|s| s.id == id)
    }
}

/// Authoritative per-track mixer and arrangement state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackState {
    pub id: TrackId,
    pub name: String,
    pub track_type: String,
    pub volume: Db,
    pub pan: Pan,
    pub muted: bool,
    pub soloed: bool,
    pub armed: bool,
    pub sends: Vec<Db>,
    pub color_hex: String,
    pub clips: Vec<ClipState>,
    pub devices: Vec<DeviceState>,
    pub modulators: Vec<ModulatorState>,
    pub automation_lanes: Vec<AutomationLaneState>,
    pub drum_patterns: Vec<DrumPatternState>,
    pub clip_slots: Vec<ClipSlotState>,
    pub active_clip_slot: Option<u32>,
    pub in_session_mode: bool,
}

impl TrackState {
    #[must_use]
    pub fn new(id: TrackId, name: impl Into<String>, track_type: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            track_type: track_type.into(),
            volume: Db(0.0),
            pan: Pan(0.0),
            muted: false,
            soloed: false,
            armed: false,
            sends: Vec::new(),
            color_hex: String::from("#3b82f6"),
            clips: Vec::new(),
            devices: Vec::new(),
            modulators: Vec::new(),
            automation_lanes: Vec::new(),
            drum_patterns: Vec::new(),
            clip_slots: Vec::new(),
            active_clip_slot: None,
            in_session_mode: false,
        }
    }
}

const FNV1A_32_OFFSET_BASIS: u32 = 2_166_136_261;
const FNV1A_32_PRIME: u32 = 16_777_619;
const DETERMINISTIC_CLIP_ID_MODULUS: u32 = 900_000_000;

/// Computes a deterministic, collision-resistant `ClipId` in `1..=900_000_000` using FNV-1a 32-bit
/// over `"{track_name}:{source_clip_id}"` (`[P0-5]`).
#[must_use]
pub fn deterministic_clip_id(track_name: &str, source_clip_id: &str) -> ClipId {
    let mut hash = FNV1A_32_OFFSET_BASIS;
    for &b in track_name.as_bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(FNV1A_32_PRIME);
    }
    hash ^= u32::from(b':');
    hash = hash.wrapping_mul(FNV1A_32_PRIME);
    for &b in source_clip_id.as_bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(FNV1A_32_PRIME);
    }
    ClipId((hash % DETERMINISTIC_CLIP_ID_MODULUS) + 1)
}

/// Arrangement timeline clip state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipState {
    pub id: ClipId,
    pub track_id: TrackId,
    pub name: String,
    #[serde(default)]
    pub source_clip_id: String,
    pub start: Beat,
    pub duration: Beat,
    pub slip_offset: Beat,
    pub gain: Db,
    pub fade_in: Beat,
    pub fade_out: Beat,
    pub muted: bool,
    pub color_hex: String,
    pub notes: Vec<NoteState>,
}

impl ClipState {
    #[must_use]
    pub fn new(
        id: ClipId,
        track_id: TrackId,
        name: impl Into<String>,
        start: Beat,
        duration: Beat,
    ) -> Self {
        let name_str = name.into();
        let source_clip_id = name_str.clone();
        Self {
            id,
            track_id,
            name: name_str,
            source_clip_id,
            start,
            duration,
            slip_offset: Beat(0.0),
            gain: Db(0.0),
            fade_in: Beat(0.0),
            fade_out: Beat(0.0),
            muted: false,
            color_hex: String::from("#60a5fa"),
            notes: Vec::new(),
        }
    }
}

/// Musical note inside a MIDI clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteState {
    pub id: NoteId,
    pub pitch: u8,
    pub start: Beat,
    pub duration: Beat,
    pub velocity: u8,
    pub expressions: BTreeMap<String, f32>,
}

impl NoteState {
    #[must_use]
    pub const fn new(id: NoteId, pitch: u8, start: Beat, duration: Beat, velocity: u8) -> Self {
        Self {
            id,
            pitch,
            start,
            duration,
            velocity,
            expressions: BTreeMap::new(),
        }
    }
}

/// Timeline marker state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkerState {
    pub id: MarkerId,
    pub position: Beat,
    pub label: String,
    pub color_hex: Option<String>,
}

impl MarkerState {
    #[must_use]
    pub fn new(id: MarkerId, position: Beat, label: impl Into<String>) -> Self {
        Self {
            id,
            position,
            label: label.into(),
            color_hex: None,
        }
    }
}

/// Structural arrangement section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionState {
    pub id: SectionId,
    pub name: String,
    pub length_bars: f64,
}

impl SectionState {
    #[must_use]
    pub fn new(id: SectionId, name: impl Into<String>, length_bars: f64) -> Self {
        Self {
            id,
            name: name.into(),
            length_bars,
        }
    }
}

/// Audio device or plugin inserted into a track FX chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceState {
    pub id: DeviceId,
    pub device_type: String,
    pub slot_index: u32,
    pub bypassed: bool,
    pub params: BTreeMap<ParamId, f32>,
    pub default_params: BTreeMap<ParamId, f32>,
}

impl DeviceState {
    #[must_use]
    pub fn new(id: DeviceId, device_type: impl Into<String>, slot_index: u32) -> Self {
        Self {
            id,
            device_type: device_type.into(),
            slot_index,
            bypassed: false,
            params: BTreeMap::new(),
            default_params: BTreeMap::new(),
        }
    }
}

/// Track modulation routing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModulatorState {
    pub id: u32,
    pub modulator_type: String,
    pub target_device_id: DeviceId,
    pub target_param_id: ParamId,
    pub depth: f32,
}

/// Automation lane attached to a track parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationLaneState {
    pub lane_id: u32,
    pub points: Vec<AutomationPointState>,
}

/// Individual breakpoint on an automation lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationPointState {
    pub position: Beat,
    pub value: f32,
    pub curve_type: String,
    pub tension: f32,
}

mod drum_steps_map_serde {
    use alloc::{collections::BTreeMap, format, string::String};
    use core::fmt;

    use serde::{
        Deserializer, Serializer,
        de::{self, MapAccess, Visitor},
        ser::SerializeMap,
    };

    use super::DrumStepState;

    pub fn serialize<S>(
        steps: &BTreeMap<(u8, u16), DrumStepState>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(Some(steps.len()))?;
        for (&(pad, step), val) in steps {
            let key = format!("{pad}:{step}");
            map.serialize_entry(&key, val)?;
        }
        map.end()
    }

    struct DrumStepsVisitor;

    impl<'de> Visitor<'de> for DrumStepsVisitor {
        type Value = BTreeMap<(u8, u16), DrumStepState>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map keyed by \"pad:step\" strings")
        }

        fn visit_map<M>(self, mut access: M) -> Result<Self::Value, M::Error>
        where
            M: MapAccess<'de>,
        {
            let mut out = BTreeMap::new();
            while let Some((raw_key, val)) = access.next_entry::<String, DrumStepState>()? {
                let (pad_str, step_str) = raw_key.split_once(':').ok_or_else(|| {
                    de::Error::custom(format!(
                        "invalid DrumPatternState step key '{raw_key}': expected '<pad>:<step>'"
                    ))
                })?;
                let pad = pad_str.parse::<u8>().map_err(|err| {
                    de::Error::custom(format!(
                        "invalid pad index '{pad_str}' in DrumPatternState step key '{raw_key}': {err}"
                    ))
                })?;
                let step = step_str.parse::<u16>().map_err(|err| {
                    de::Error::custom(format!(
                        "invalid step index '{step_str}' in DrumPatternState step key '{raw_key}': {err}"
                    ))
                })?;
                out.insert((pad, step), val);
            }
            Ok(out)
        }
    }

    pub fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<BTreeMap<(u8, u16), DrumStepState>, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_map(DrumStepsVisitor)
    }
}

/// Drum sequencer pattern attached to a track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrumPatternState {
    pub pattern_index: u32,
    #[serde(with = "drum_steps_map_serde")]
    pub steps: BTreeMap<(u8, u16), DrumStepState>,
    pub euclid_configs: BTreeMap<u8, EuclidConfig>,
}

impl DrumPatternState {
    #[must_use]
    pub const fn new(pattern_index: u32) -> Self {
        Self {
            pattern_index,
            steps: BTreeMap::new(),
            euclid_configs: BTreeMap::new(),
        }
    }
}

/// Individual drum step state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrumStepState {
    pub active: bool,
    pub velocity: u8,
}

/// Parameters for Euclidean rhythm calculation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EuclidConfig {
    pub hits: u16,
    pub steps: u16,
    pub rotation: u16,
}

/// Live performance scene row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneState {
    pub index: u32,
    pub follow_action: Option<FollowActionState>,
}

/// Follow action triggered when a scene or clip finishes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowActionState {
    pub action: String,
    pub duration_beats: Beat,
}

/// Live performance clip slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipSlotState {
    pub slot_index: u32,
    pub clip_id: Option<ClipId>,
    pub is_playing: bool,
}

const fn default_metronome_volume_db() -> f32 {
    -6.0
}

/// Global transport and timing state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportState {
    pub bpm: f64,
    pub time_signature: (u8, u8),
    pub loop_region: (Beat, Beat),
    pub loop_enabled: bool,
    pub playhead: Beat,
    pub is_playing: bool,
    #[serde(default)]
    pub is_recording: bool,
    #[serde(default)]
    pub metronome_enabled: bool,
    #[serde(default = "default_metronome_volume_db")]
    pub metronome_volume_db: f32,
}

impl Default for TransportState {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            time_signature: (4, 4),
            loop_region: (Beat(0.0), Beat(16.0)),
            loop_enabled: false,
            playhead: Beat(0.0),
            is_playing: false,
            is_recording: false,
            metronome_enabled: false,
            metronome_volume_db: default_metronome_volume_db(),
        }
    }
}
