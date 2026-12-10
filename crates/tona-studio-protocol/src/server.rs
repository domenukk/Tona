use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::ids::{
    Beat, ClientSeq, ClipId, Db, DeviceId, MarkerId, NoteId, OpId, Pan, ParamId, Rev, SectionId,
    SliceVersion, TrackId,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerEnvelope {
    Snapshot {
        rev: Rev,
        epoch_ms: u64,
        source: String,
        slice_version: SliceVersion,
    },
    Delta {
        rev: Rev,
        op_id: OpId,
        client_seq: Option<ClientSeq>,
        description: String,
        patch: String,
    },
    Reject {
        client_seq: ClientSeq,
        code: u32,
        reason: String,
    },
    CompileDiagnostics {
        rev: Rev,
        diagnostics: Vec<DiagnosticItem>,
    },
    RealtimeTelemetry {
        playhead_beat: Beat,
        bpm: f64,
        is_playing: bool,
        cpu_load: f32,
        peak_db: Db,
        rms_db: Db,
        #[serde(default)]
        peak_l: Option<f32>,
        #[serde(default)]
        peak_r: Option<f32>,
        #[serde(default)]
        lufs: Option<f32>,
        #[serde(default)]
        track_peaks: BTreeMap<String, [f32; 2]>,
        #[serde(default)]
        active_source_spans: Vec<ActiveSourceSpanDto>,
    },
    AgentStream {
        request_id: String,
        chunk: String,
        is_done: bool,
        error: Option<String>,
    },
    SaveStatusChanged {
        status: SaveStatus,
    },
    StateDelta(StateDelta),
}

/// Active source byte span and expiration beat for real-time code editor highlighting (`M20.1`, `M22.2`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ActiveSourceSpanDto {
    pub start_byte: u32,
    pub end_byte: u32,
    pub until_beat: f64,
}

impl ActiveSourceSpanDto {
    #[inline]
    #[must_use]
    pub const fn new(start_byte: u32, end_byte: u32, until_beat: f64) -> Self {
        Self {
            start_byte,
            end_byte,
            until_beat,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticItem {
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub start_byte: u32,
    pub end_byte: u32,
    pub line: u32,
    pub column: u32,
}

impl DiagnosticItem {
    #[inline]
    #[must_use]
    pub const fn new(
        severity: DiagnosticSeverity,
        message: String,
        start_byte: u32,
        end_byte: u32,
        line: u32,
        column: u32,
    ) -> Self {
        Self {
            severity,
            message,
            start_byte,
            end_byte,
            line,
            column,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveStatus {
    Saving,
    SavedLocal { local_ops_count: u32 },
    Synced { rev: Rev, peer_count: u32 },
    Error { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainKind {
    Timeline,
    Mixer,
    Devices,
    Patterns,
    Sections,
    Live,
    Transport,
    Code,
    Collab,
    AgentChat,
    Preferences,
}

// ============================================================================
// 10 Versioned State Slices
// ============================================================================

/// 1. `WorkspaceSlice`: `Tona` source code and active document path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSlice {
    pub slice_version: SliceVersion,
    pub code_text: String,
    pub active_file: String,
}

impl WorkspaceSlice {
    #[must_use]
    pub const fn new(slice_version: SliceVersion, code_text: String, active_file: String) -> Self {
        Self {
            slice_version,
            code_text,
            active_file,
        }
    }
}

/// Arrangement timeline clip summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipSummary {
    pub id: ClipId,
    pub track_id: TrackId,
    pub name: String,
    pub start: Beat,
    pub duration: Beat,
    pub slip_offset: Beat,
    pub gain: Db,
    pub fade_in: Beat,
    pub fade_out: Beat,
    pub muted: bool,
    pub color_hex: String,
}

/// Arrangement timeline marker summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkerSummary {
    pub id: MarkerId,
    pub position: Beat,
    pub label: String,
    pub color_hex: Option<String>,
}

/// Structural arrangement section summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionSummary {
    pub id: SectionId,
    pub name: String,
    pub length_bars: f64,
}

/// 2. `ArrangementSlice`: Timeline clips, structural sections, and navigation markers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementSlice {
    pub slice_version: SliceVersion,
    pub clips: Vec<ClipSummary>,
    pub markers: Vec<MarkerSummary>,
    pub sections: Vec<SectionSummary>,
}

impl ArrangementSlice {
    #[must_use]
    pub const fn new(
        slice_version: SliceVersion,
        clips: Vec<ClipSummary>,
        markers: Vec<MarkerSummary>,
        sections: Vec<SectionSummary>,
    ) -> Self {
        Self {
            slice_version,
            clips,
            markers,
            sections,
        }
    }
}

/// Track mixer channel strip entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackMixerEntry {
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
}

/// 3. `TracksMixerSlice`: Mixer levels, pans, sends, and track routing flags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TracksMixerSlice {
    pub slice_version: SliceVersion,
    pub tracks: Vec<TrackMixerEntry>,
}

impl TracksMixerSlice {
    #[must_use]
    pub const fn new(slice_version: SliceVersion, tracks: Vec<TrackMixerEntry>) -> Self {
        Self {
            slice_version,
            tracks,
        }
    }
}

/// Device parameter key-value pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamEntry {
    pub id: ParamId,
    pub value: f32,
}

/// Audio device / plugin in a track FX chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceEntry {
    pub id: DeviceId,
    pub device_type: String,
    pub slot_index: u32,
    pub bypassed: bool,
    pub params: Vec<ParamEntry>,
}

/// Track modulation routing entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModulatorEntry {
    pub id: u32,
    pub modulator_type: String,
    pub target_device_id: DeviceId,
    pub target_param_id: ParamId,
    pub depth: f32,
}

/// Individual breakpoint on an automation lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationPointEntry {
    pub position: Beat,
    pub value: f32,
    pub curve_type: String,
    pub tension: f32,
}

/// Automation lane attached to a parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationLaneEntry {
    pub lane_id: u32,
    pub points: Vec<AutomationPointEntry>,
}

/// Per-track device container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackDevicesEntry {
    pub track_id: TrackId,
    pub devices: Vec<DeviceEntry>,
    pub modulators: Vec<ModulatorEntry>,
    pub automation_lanes: Vec<AutomationLaneEntry>,
}

/// 4. `DevicesSlice`: FX chains, device parameters, modulators, and automation lanes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevicesSlice {
    pub slice_version: SliceVersion,
    pub track_devices: Vec<TrackDevicesEntry>,
}

impl DevicesSlice {
    #[must_use]
    pub const fn new(slice_version: SliceVersion, track_devices: Vec<TrackDevicesEntry>) -> Self {
        Self {
            slice_version,
            track_devices,
        }
    }
}

/// Musical note entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteEntry {
    pub id: NoteId,
    pub pitch: u8,
    pub start: Beat,
    pub duration: Beat,
    pub velocity: u8,
}

/// Individual drum step state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrumStepEntry {
    pub voice: u8,
    pub step: u16,
    pub active: bool,
    pub velocity: u8,
}

/// Drum pattern sequencer entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrumPatternEntry {
    pub pattern_index: u32,
    pub steps: Vec<DrumStepEntry>,
}

/// 5. `PatternEditorSlice`: Piano roll notes and drum sequencer step patterns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternEditorSlice {
    pub slice_version: SliceVersion,
    pub active_track_id: Option<TrackId>,
    pub active_clip_id: Option<ClipId>,
    pub notes: Vec<NoteEntry>,
    pub drum_patterns: Vec<DrumPatternEntry>,
}

impl PatternEditorSlice {
    #[must_use]
    pub const fn new(
        slice_version: SliceVersion,
        active_track_id: Option<TrackId>,
        active_clip_id: Option<ClipId>,
        notes: Vec<NoteEntry>,
        drum_patterns: Vec<DrumPatternEntry>,
    ) -> Self {
        Self {
            slice_version,
            active_track_id,
            active_clip_id,
            notes,
            drum_patterns,
        }
    }
}

/// Live performance scene row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneEntry {
    pub index: u32,
    pub action: Option<String>,
    pub duration_beats: Option<Beat>,
}

/// Live performance clip slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipSlotEntry {
    pub slot_index: u32,
    pub clip_id: Option<ClipId>,
    pub is_playing: bool,
}

/// Track live performance slots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSlotsEntry {
    pub track_id: TrackId,
    pub slots: Vec<ClipSlotEntry>,
    pub active_slot: Option<u32>,
    pub in_session_mode: bool,
}

/// 6. `LiveSlice`: Session scenes, clip launcher slots, and follow actions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveSlice {
    pub slice_version: SliceVersion,
    pub scenes: Vec<SceneEntry>,
    pub tracks_slots: Vec<TrackSlotsEntry>,
    #[serde(default)]
    pub cell_follow_actions: alloc::collections::BTreeMap<String, String>,
}

impl LiveSlice {
    #[must_use]
    pub const fn new(
        slice_version: SliceVersion,
        scenes: Vec<SceneEntry>,
        tracks_slots: Vec<TrackSlotsEntry>,
    ) -> Self {
        Self {
            slice_version,
            scenes,
            tracks_slots,
            cell_follow_actions: alloc::collections::BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn with_cell_follow_actions(
        mut self,
        cell_follow_actions: alloc::collections::BTreeMap<String, String>,
    ) -> Self {
        self.cell_follow_actions = cell_follow_actions;
        self
    }
}

/// 7. `TransportSlice`: BPM, time signature, loop region, and playhead position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportSlice {
    pub slice_version: SliceVersion,
    pub bpm: f64,
    pub time_signature_numerator: u8,
    pub time_signature_denominator: u8,
    pub loop_start: Beat,
    pub loop_end: Beat,
    pub loop_enabled: bool,
    pub playhead: Beat,
    pub is_playing: bool,
}

impl TransportSlice {
    #[must_use]
    pub const fn new(
        slice_version: SliceVersion,
        bpm: f64,
        time_signature: (u8, u8),
        loop_region: (Beat, Beat, bool),
        playhead: Beat,
        is_playing: bool,
    ) -> Self {
        Self {
            slice_version,
            bpm,
            time_signature_numerator: time_signature.0,
            time_signature_denominator: time_signature.1,
            loop_start: loop_region.0,
            loop_end: loop_region.1,
            loop_enabled: loop_region.2,
            playhead,
            is_playing,
        }
    }
}

/// Connected peer state in a collaboration session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerEntry {
    pub peer_id: String,
    pub display_name: String,
    pub color_hex: String,
    pub cursor_byte: u32,
    pub active_section: Option<String>,
    pub active_track: Option<TrackId>,
}

/// Chat message exchanged in a collaboration session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessageEntry {
    pub id: String,
    pub sender_id: String,
    pub text: String,
    pub timestamp_ms: u64,
}

/// 8. `CollabSlice`: Peer presence, cursors, and in-studio collaborative chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollabSlice {
    pub slice_version: SliceVersion,
    pub peers: Vec<PeerEntry>,
    pub chat_messages: Vec<ChatMessageEntry>,
}

impl CollabSlice {
    #[must_use]
    pub const fn new(
        slice_version: SliceVersion,
        peers: Vec<PeerEntry>,
        chat_messages: Vec<ChatMessageEntry>,
    ) -> Self {
        Self {
            slice_version,
            peers,
            chat_messages,
        }
    }
}

/// Message turn in AI co-producer chat history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentMessageEntry {
    pub id: String,
    pub role: String,
    pub content: String,
    pub timestamp_ms: u64,
}

/// 9. `AgentChatSlice`: AI co-producer turn history, busy status, and pending diffs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentChatSlice {
    pub slice_version: SliceVersion,
    pub is_busy: bool,
    pub messages: Vec<AgentMessageEntry>,
    pub pending_diff: Option<String>,
}

impl AgentChatSlice {
    #[must_use]
    pub const fn new(
        slice_version: SliceVersion,
        is_busy: bool,
        messages: Vec<AgentMessageEntry>,
        pending_diff: Option<String>,
    ) -> Self {
        Self {
            slice_version,
            is_busy,
            messages,
            pending_diff,
        }
    }
}

/// Authoritative Rust-backed theme palette specification for the Studio UI (`Arcade Neon` & presets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioThemePaletteSpec {
    pub theme_id: String,
    pub display_name: String,
    pub description: String,
    pub background_hex: String,
    pub surface_hex: String,
    pub interactive_surface_hex: String,
    pub card_hex: String,
    pub border_hex: String,
    pub divider_hex: String,
    pub primary_text_hex: String,
    pub secondary_text_hex: String,
    pub muted_text_hex: String,
    pub accent_cyan_hex: String,
    pub accent_amber_hex: String,
    pub accent_teal_hex: String,
    pub accent_lavender_hex: String,
    pub accent_rose_hex: String,
    pub accent_emerald_hex: String,
    pub knob_body_hex: String,
    pub knob_indicator_hex: String,
    pub fader_track_hex: String,
    pub fader_cap_hex: String,
    pub meter_green_hex: String,
    pub meter_yellow_hex: String,
    pub meter_red_hex: String,
    pub peer_cursor_hexes: Vec<String>,
}

impl Default for StudioThemePaletteSpec {
    fn default() -> Self {
        Self::arcade_pop()
    }
}

impl StudioThemePaletteSpec {
    /// Playful, high-contrast Arcade Neon workstation palette (distinct from [`Self::nordic_obsidian`]).
    #[must_use]
    pub fn arcade_pop() -> Self {
        Self {
            theme_id: String::from("arcadePop"),
            display_name: String::from("Arcade Neon"),
            description: String::from(
                "Playful high-contrast electric violet, mint, sunshine gold, and coral controls on deep indigo",
            ),
            background_hex: String::from("#120E24"),
            surface_hex: String::from("#1B1535"),
            interactive_surface_hex: String::from("#29214D"),
            card_hex: String::from("#211A40"),
            border_hex: String::from("#3B316B"),
            divider_hex: String::from("#302859"),
            primary_text_hex: String::from("#F8F6FF"),
            secondary_text_hex: String::from("#C4BDE8"),
            muted_text_hex: String::from("#9C94CC"),
            accent_cyan_hex: String::from("#00F5D4"),
            accent_amber_hex: String::from("#FFD166"),
            accent_teal_hex: String::from("#06D6A0"),
            accent_lavender_hex: String::from("#C77DFF"),
            accent_rose_hex: String::from("#FF5C8A"),
            accent_emerald_hex: String::from("#06D6A0"),
            knob_body_hex: String::from("#2B2352"),
            knob_indicator_hex: String::from("#00F5D4"),
            fader_track_hex: String::from("#141028"),
            fader_cap_hex: String::from("#00F5D4"),
            meter_green_hex: String::from("#06D6A0"),
            meter_yellow_hex: String::from("#FFD166"),
            meter_red_hex: String::from("#FF5C8A"),
            peer_cursor_hexes: alloc::vec![
                String::from("#00F5D4"),
                String::from("#FF5C8A"),
                String::from("#FFD166"),
                String::from("#06D6A0"),
                String::from("#C77DFF"),
            ],
        }
    }

    /// Default warm studio graphite-obsidian workstation palette with WCAG AA contrast.
    #[must_use]
    pub fn nordic_obsidian() -> Self {
        Self {
            theme_id: String::from("nordicObsidian"),
            display_name: String::from("Nordic Obsidian"),
            description: String::from(
                "Warm matte studio graphite workstation with WCAG AA labels and calm amber, sky, mint, and coral accents",
            ),
            background_hex: String::from("#161618"),
            surface_hex: String::from("#1E1E22"),
            interactive_surface_hex: String::from("#2D2D34"),
            card_hex: String::from("#242429"),
            border_hex: String::from("#383841"),
            divider_hex: String::from("#2A2A31"),
            primary_text_hex: String::from("#F3F0EA"),
            secondary_text_hex: String::from("#C7C2B8"),
            muted_text_hex: String::from("#A19B90"),
            accent_cyan_hex: String::from("#5BC0EB"),
            accent_amber_hex: String::from("#F4B942"),
            accent_teal_hex: String::from("#38D399"),
            accent_lavender_hex: String::from("#B692F6"),
            accent_rose_hex: String::from("#F06A54"),
            accent_emerald_hex: String::from("#38D399"),
            knob_body_hex: String::from("#18181B"),
            knob_indicator_hex: String::from("#F4B942"),
            fader_track_hex: String::from("#111113"),
            fader_cap_hex: String::from("#D6D1C7"),
            meter_green_hex: String::from("#38D399"),
            meter_yellow_hex: String::from("#F4B942"),
            meter_red_hex: String::from("#F06A54"),
            peer_cursor_hexes: alloc::vec![
                String::from("#F4B942"),
                String::from("#5BC0EB"),
                String::from("#F06A54"),
                String::from("#38D399"),
                String::from("#B692F6"),
            ],
        }
    }

    /// Warm matte charcoal-obsidian dark studio palette with phosphor amber/coral accents and WCAG AA contrast.
    #[must_use]
    pub fn ableton_dark() -> Self {
        Self {
            theme_id: String::from("abletonDark"),
            display_name: String::from("Obsidian Studio"),
            description: String::from(
                "Warm matte charcoal-obsidian workstation with backlit amber and coral controls",
            ),
            background_hex: String::from("#121110"),
            surface_hex: String::from("#1B1917"),
            interactive_surface_hex: String::from("#24211D"),
            card_hex: String::from("#1F1C19"),
            border_hex: String::from("#322E28"),
            divider_hex: String::from("#26231F"),
            primary_text_hex: String::from("#F5F1E8"),
            secondary_text_hex: String::from("#C8C0B4"),
            muted_text_hex: String::from("#9D9589"),
            accent_cyan_hex: String::from("#5AC8FA"),
            accent_amber_hex: String::from("#F5CF58"),
            accent_teal_hex: String::from("#34D399"),
            accent_lavender_hex: String::from("#B794F4"),
            accent_rose_hex: String::from("#E86A38"),
            accent_emerald_hex: String::from("#34D399"),
            knob_body_hex: String::from("#181614"),
            knob_indicator_hex: String::from("#F5CF58"),
            fader_track_hex: String::from("#070707"),
            fader_cap_hex: String::from("#F5CF58"),
            meter_green_hex: String::from("#34D399"),
            meter_yellow_hex: String::from("#F5CF58"),
            meter_red_hex: String::from("#E86A38"),
            peer_cursor_hexes: alloc::vec![
                String::from("#F5CF58"),
                String::from("#E86A38"),
                String::from("#5AC8FA"),
                String::from("#34D399"),
                String::from("#B794F4"),
            ],
        }
    }

    /// Resolves a theme palette specification by preset identifier.
    #[must_use]
    pub fn resolve_by_id(id: &str) -> Self {
        match id {
            "abletonDark" | "ableton_dark" => Self::ableton_dark(),
            "nordicObsidian" | "nordic_obsidian" => Self::nordic_obsidian(),
            _ => Self::arcade_pop(),
        }
    }
}

/// 10. `PreferencesSlice`: Studio preferences, keybindings, and active theme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreferencesSlice {
    pub slice_version: SliceVersion,
    pub theme: String,
    pub preferences_json: String,
}

impl PreferencesSlice {
    #[must_use]
    pub const fn new(slice_version: SliceVersion, theme: String, preferences_json: String) -> Self {
        Self {
            slice_version,
            theme,
            preferences_json,
        }
    }
}

// ============================================================================
// StudioSlice Enum & Granular StateDelta
// ============================================================================

/// Typed payload wrapper for any of the 10 versioned state slices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioSlice {
    Workspace(WorkspaceSlice),
    Arrangement(ArrangementSlice),
    TracksMixer(TracksMixerSlice),
    Devices(DevicesSlice),
    PatternEditor(PatternEditorSlice),
    Live(LiveSlice),
    Transport(TransportSlice),
    Collab(CollabSlice),
    AgentChat(AgentChatSlice),
    Preferences(PreferencesSlice),
}

impl StudioSlice {
    #[must_use]
    pub const fn slice_version(&self) -> SliceVersion {
        match self {
            Self::Workspace(s) => s.slice_version,
            Self::Arrangement(s) => s.slice_version,
            Self::TracksMixer(s) => s.slice_version,
            Self::Devices(s) => s.slice_version,
            Self::PatternEditor(s) => s.slice_version,
            Self::Live(s) => s.slice_version,
            Self::Transport(s) => s.slice_version,
            Self::Collab(s) => s.slice_version,
            Self::AgentChat(s) => s.slice_version,
            Self::Preferences(s) => s.slice_version,
        }
    }
}

/// Granular state delta carrying only the slices modified by an intent or command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateDelta {
    pub rev: Rev,
    pub last_applied_client_seq: Option<ClientSeq>,
    pub changed_slices: Vec<StudioSlice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_id: Option<OpId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affected_domain: Option<DomainKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
}

impl StateDelta {
    #[must_use]
    pub const fn new_slices(
        rev: Rev,
        last_applied_client_seq: Option<ClientSeq>,
        changed_slices: Vec<StudioSlice>,
    ) -> Self {
        Self {
            rev,
            last_applied_client_seq,
            changed_slices,
            op_id: None,
            description: None,
            affected_domain: None,
            patch: None,
        }
    }

    #[must_use]
    pub fn new(op_id: OpId, description: impl Into<String>, affected_domain: DomainKind) -> Self {
        Self {
            rev: Rev(0),
            last_applied_client_seq: None,
            changed_slices: Vec::new(),
            op_id: Some(op_id),
            description: Some(description.into()),
            affected_domain: Some(affected_domain),
            patch: None,
        }
    }

    #[must_use]
    pub fn with_patch(mut self, patch: impl Into<String>) -> Self {
        self.patch = Some(patch.into());
        self
    }
}
