mod compact_persistence;
pub mod domain_events;
pub mod live_and_sequencer_inputs;
pub mod mixer_event_types;
pub mod persistence;
pub mod projects_and_ide_inputs;
pub mod sample_and_preset_storage;

use alloc::collections::BTreeMap;

pub use domain_events::{
    AudioStemPlacementInput, CompTakeSegmentInput, StudioDomainEvent, TouchAutomationPointInput,
};
pub use live_and_sequencer_inputs::{
    ApplyExpressionCurveToSequenceInput, BackToArrangementInput, BakePunchInFxAtBeatInput,
    BindDrumRackPadSampleInput, CommitSessionRecordingInput, DeletePolyphonicNotesInput,
    HumanizeMelodicSequenceInput, LaunchClipSlotInput, LaunchSceneInput,
    LegatoMelodicSequenceInput, MorphToSectionInput, MovePolyphonicNotesInput, NoteOffEventInput,
    PastePolyphonicNotesInput, RecordPolyphonicMidiNotesInput, RemovePolyphonicNoteInput,
    ResizePolyphonicNotesInput, SessionRecordingSpanInput, SetCellFollowActionInput,
    SetDrumGrooveTemplateInput, SetDrumPatternBarsInput, SetDrumPatternSwingInput,
    SetDrumRackPadParamInput, SetDrumStepFlamInput, SetExtendedDrumStepInput,
    SetMelodicGridDivisionInput, SetPunchInPadInput, SetSessionRecordingArmedInput,
    SetStepMelodicRatchetInput, SetStepMicroTimingNudgeInput, StopClipTrackInput,
    StrumMelodicSequenceInput, SyncPolyphonicStepInput, UpdatePolyphonicNoteFieldsInput,
    UpdateTrackEqBandInput, UpsertPolyphonicNoteInput,
};
pub use mixer_event_types::{
    ClipWarpMarkerMutationInput, PersistedUserDevicePreset, PersistedUserSongPreset,
    SetClipCrossfadeInput, UserMacroMappingInput, WarpMarkerWireItemInput,
};
pub(crate) use persistence::*;
pub use projects_and_ide_inputs::{
    ClientPendingEditInput, CreateProjectInput, DeleteProjectInput, ExportFlacAudioInput,
    ExportStemsZipInput, HoverOrDefinitionInput, ImportTonaFileInput,
    ProjectManagerResponsePayload, RebaseClientPendingEditsInput, RenameProjectInput,
    SaveProjectAsInput, SavedProjectSummary, SwitchProjectInput,
};
pub(crate) use sample_and_preset_storage::*;
use serde::{Deserialize, Serialize};

pub use crate::ffi::ffi_collab_dispatch::{
    discover_models_from_proxy, resolve_llm_endpoint, resolve_llm_endpoint_with_ports,
};
use crate::workspace::{JjCommit, TonaJjRepo, TonaWorkspace};
pub(crate) use crate::{
    ffi::ffi_collab_dispatch::handle_configure_audio_device,
    ffi_studio_events::handle_dispatch_studio_event,
};

/// Keyframe auto-snapshot interval in revisions when syncing between live `WebSockets` and `jj`.
pub const JJ_AUTO_KEYFRAME_INTERVAL: u64 = 8;

/// File path inside `TonaJjRepo` working-copy tree storing structured studio metadata.
pub const JJ_PROJECT_META_TREE_PATH: &str = "project_meta.json";

/// File path of the authoritative master script inside the `TonaJjRepo` working-copy tree.
pub const JJ_MAIN_TREE_PATH: &str = crate::workspace::manifest::DEFAULT_MASTER_SOURCE;

/// Directory prefix of the per-track `.tona` stems inside the `TonaJjRepo` working-copy tree.
/// Stems are projections of [`JJ_MAIN_TREE_PATH`] and are re-derived from it after every
/// working-copy restore.
pub const JJ_TRACKS_TREE_PREFIX: &str = "tracks/";

pub(crate) use crate::studio_preferences::{
    deserialize_string_or_number, deserialize_string_or_number_opt,
};

/// Classifies how a studio mutation is synchronized across peers in the hybrid sync architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HybridSyncChannelKind {
    /// Sub-15ms real-time WebSocket channel (`TimingSync`, `TimingKeyframe`, `LiveSeek`,
    /// `PunchInFx`, 60 Hz continuous parameter gestures, peer cursor/touch presence, and
    /// incremental surgical text deltas between keyframes).
    LiveWebSocketEphemeral,
    /// Durable `TonaJjRepo` commit DAG + content-addressed SHA-256 asset CAS (`sample_cas_refs`)
    /// used for settled project mutations, multi-file `.tona` trees, binary audio assets,
    /// copy-on-write forks, 3-way AST merges, and periodic/explicit keyframe snapshots.
    JjTreeAndCasKeyframe,
}

/// Authoritative per-track mixer and routing state owned by Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioTrackMixState {
    pub track_id: String,
    pub track_name: String,
    pub color_hex: String,
    pub volume_db: f64,
    pub pan: f64,
    pub muted: bool,
    pub soloed: bool,
    pub armed: bool,
    pub send_reverb: f64,
    pub send_delay: f64,
    pub output_bus: String,
    pub file_path: String,
}

pub use crate::studio_preferences::{
    DeviceConfig, ProjectSettings, StudioArrangementClipState, StudioAutomationPoint,
    StudioPreferences, StudioThemePaletteSpec, UserPrefs, default_time_signature,
};

/// Master tempo map breakpoint node owned by Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioTempoNodeState {
    pub bar: f64,
    pub bpm: f64,
    pub curve_to_next: String,
    #[serde(default = "default_time_signature")]
    pub time_signature: String,
}

/// Reply message inside a timeline comment pin thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioCommentReplyState {
    pub author_name: String,
    pub author_color_hex: String,
    pub body: String,
    pub is_agent: bool,
    pub proposed_code: Option<String>,
}

/// Timeline bar/beat anchored comment pin owned by Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioCommentPinState {
    pub pin_id: String,
    pub track_id: String,
    pub bar_position: f64,
    #[serde(default)]
    pub end_bar: f64,
    pub author_name: String,
    pub author_color_hex: String,
    pub summary: String,
    pub resolved: bool,
    pub replies: Vec<StudioCommentReplyState>,
}

/// Summary of a named `jj` snapshot bookmark in the project DAG (`Track AT.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjSnapshotSummary {
    pub bookmark_name: String,
    pub change_id: String,
    pub commit_id: String,
    pub description: String,
    pub timestamp_ms: u64,
}

/// Compiler or syntax diagnostic with exact 1-indexed line/column and 0-indexed UTF-8 byte span (`M0.18`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioCompileDiagnostic {
    pub line: usize,
    pub column: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub severity: String,
    pub message: String,
}

/// Algebraic 3-way musical conflict prompt serialized with both `snake_case` and `PascalCase`
/// field aliases so Dart and Rust parsers never fail (`M0.3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MusicalConflictPrompt {
    #[serde(default, alias = "ConflictId")]
    pub conflict_id: String,
    #[serde(default, alias = "TrackId")]
    pub track_id: String,
    #[serde(default, alias = "Beat")]
    pub beat: f64,
    #[serde(default, alias = "LocalPeerSummary")]
    pub local_peer_summary: String,
    #[serde(default, alias = "RemotePeerSummary")]
    pub remote_peer_summary: String,
    #[serde(default, alias = "Resolved")]
    pub resolved: bool,
    #[serde(default)]
    pub section_id: String,
    #[serde(default)]
    pub peer_name: String,
    #[serde(default)]
    pub local_diff: String,
    #[serde(default)]
    pub remote_diff: String,
    #[serde(default)]
    pub resolution_state: String,
    #[serde(rename = "SectionId", default)]
    pub section_id_pascal: String,
    #[serde(rename = "PeerName", default)]
    pub peer_name_pascal: String,
    #[serde(rename = "LocalDiff", default)]
    pub local_diff_pascal: String,
    #[serde(rename = "RemoteDiff", default)]
    pub remote_diff_pascal: String,
    #[serde(rename = "ResolutionState", default)]
    pub resolution_state_pascal: String,
    #[serde(default, alias = "ParameterName")]
    pub parameter_name: String,
    #[serde(default, alias = "SideALabel")]
    pub side_a_label: String,
    #[serde(default, alias = "SideAExpression")]
    pub side_a_expression: String,
    #[serde(default, alias = "SideBLabel")]
    pub side_b_label: String,
    #[serde(default, alias = "SideBExpression")]
    pub side_b_expression: String,
    #[serde(default, alias = "SideAPeer")]
    pub side_a_peer: String,
    #[serde(default, alias = "SideBPeer")]
    pub side_b_peer: String,
    #[serde(default, alias = "FilePath")]
    pub file_path: String,
    #[serde(default, alias = "BaseSource")]
    pub base_source: String,
    #[serde(default, alias = "SideASource")]
    pub side_a_source: String,
    #[serde(default, alias = "SideBSource")]
    pub side_b_source: String,
}

/// Algebraic 3-way merge conflict entry exposed to the Studio UI (`Track AX.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioMergeConflictState {
    pub file_path: String,
    pub base_source: String,
    pub side_a_source: String,
    pub side_b_source: String,
}

/// Content-addressed `jj` commit + asset CAS bundle for peer keyframe/asset synchronization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjSyncBundle {
    pub head_change_id: String,
    pub head_commit_id: String,
    pub commits: Vec<JjCommit>,
    pub sample_cas_refs: BTreeMap<String, String>,
    pub keyframe_revision: u64,
    pub keyframe_source: String,
}

/// Audit log entry emitted whenever a `StudioDomainEvent` or script mutation is processed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioEventLogEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub description: String,
    pub sync_channel: HybridSyncChannelKind,
    pub jj_change_id: String,
    pub jj_commit_id: String,
    pub jj_op_id: usize,
}

/// Structured project metadata stored alongside `.tona` files inside `TonaJjRepo` and on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioProjectMetadata {
    pub track_mix_states: Vec<StudioTrackMixState>,
    pub arrangement_clips: BTreeMap<String, Vec<StudioArrangementClipState>>,
    pub master_tempo_map: Vec<StudioTempoNodeState>,
    pub comment_pins: Vec<StudioCommentPinState>,
    pub workspace_track_files: Vec<String>,
    pub preferences_json: String,
    pub sample_cas_refs: BTreeMap<String, String>,
}

fn default_save_state() -> String {
    String::from("saved_local")
}

/// Snapshot returned over FFI / HTTP so Flutter projects 100% of its UI from Rust state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioStateSnapshot {
    pub revision: u64,
    pub jj_working_copy_change_id: String,
    pub jj_working_copy_commit_id: String,
    pub jj_op_count: usize,
    pub forked_from_change_id: Option<String>,
    pub last_keyframe_revision: u64,
    pub metadata: StudioProjectMetadata,
    pub recent_events: Vec<StudioEventLogEntry>,
    pub latest_sync_bundle: Option<JjSyncBundle>,
    #[serde(default)]
    pub jj_snapshots: Vec<JjSnapshotSummary>,
    #[serde(default)]
    pub active_conflicts: Vec<StudioMergeConflictState>,
    #[serde(default)]
    pub merge_conflicts: Vec<MusicalConflictPrompt>,
    #[serde(default)]
    pub musical_conflicts: Vec<MusicalConflictPrompt>,
    #[serde(default)]
    pub active_peers: Vec<crate::collab::PeerPresence>,
    #[serde(default)]
    pub active_track_id: Option<String>,
    #[serde(default)]
    pub active_track_file: String,
    #[serde(default)]
    pub current_beat: f64,
    #[serde(default)]
    pub deep_link_mode: String,
    #[serde(default)]
    pub holding_last_known_good: bool,
    #[serde(default)]
    pub last_known_good_rev: u64,
    #[serde(default)]
    pub last_known_good_source: String,
    #[serde(default)]
    pub last_known_good_lens_json: String,
    #[serde(default)]
    pub diagnostics: Vec<StudioCompileDiagnostic>,
    #[serde(default = "default_save_state")]
    pub save_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_error: Option<String>,
    #[serde(default)]
    pub active_theme_spec: StudioThemePaletteSpec,
    #[serde(default)]
    pub session_env: crate::workspace::TonaSessionEnv,
    #[serde(default)]
    pub session_env_vars: BTreeMap<String, String>,
    #[serde(default)]
    pub workspace_files: BTreeMap<String, String>,
    #[serde(default)]
    pub workspace_rev: u64,
    #[serde(default)]
    pub changed_files: Vec<String>,
    #[serde(default)]
    pub changed_slices: Vec<String>,
    #[serde(default)]
    pub clip_warp_markers: BTreeMap<String, Vec<crate::lens::modulators::WarpMarkerPointSpec>>,
    #[serde(default)]
    pub cell_follow_actions: BTreeMap<String, String>,
}

/// Full on-disk persistence envelope saved atomically to `<storage_dir>/studio_state.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedStudioState {
    pub source: String,
    pub revision: u64,
    pub sha256_hex: String,
    pub workspace: TonaWorkspace,
    pub jj_repo: TonaJjRepo,
    pub metadata: StudioProjectMetadata,
    pub event_log: Vec<StudioEventLogEntry>,
    pub last_keyframe_revision: u64,
}
