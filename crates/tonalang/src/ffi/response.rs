//! Strongly-typed `StudioBridgeResponse` envelope returned by `TonaNativeStudioInstance`.

use serde::{Deserialize, Serialize};

use crate::{
    collab::CollabServerEvent,
    lens::{ModuleCatalogEntry, TonaDocumentLens},
    presets::TonaPreset,
    runtime::{QuantizedJoinPlan, RuntimeTelemetryFrame},
    stdlib::StdlibEntry,
    types::CompletionItem,
};

fn default_save_state() -> String {
    String::from("saved_local")
}

/// Strongly-typed response envelope returned by `TonaNativeStudioInstance::execute_command`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StudioBridgeResponse {
    /// Emitted when an operation succeeds without returning additional data.
    Ok,
    /// Emitted when `retry_save`, `sync_outbox`, or `save_project` persists project state.
    ProjectSaved {
        success: bool,
        #[serde(default)]
        code: String,
        #[serde(default)]
        revision: u64,
    },
    /// Emitted when the script, AST lens, or studio project state is inspected or mutated.
    DocumentUpdated {
        code: String,
        revision: u64,
        sha256_hex: String,
        lens: Box<TonaDocumentLens>,
        telemetry: RuntimeTelemetryFrame,
        #[serde(default)]
        holding_last_known_good: bool,
        #[serde(default)]
        last_known_good_rev: u64,
        #[serde(default)]
        diagnostics: Vec<crate::ffi_studio_state::StudioCompileDiagnostic>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        studio_state: Option<Box<crate::ffi_studio_state::StudioStateSnapshot>>,
        #[serde(default = "default_save_state")]
        save_state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_error: Option<String>,
        #[serde(default)]
        workspace_files: alloc::collections::BTreeMap<String, String>,
        #[serde(default)]
        workspace_rev: u64,
        #[serde(default)]
        changed_files: Vec<String>,
        #[serde(default)]
        changed_slices: Vec<String>,
    },
    /// Emitted when the multi-file workspace lens or track files are inspected or mutated (`Track S.2`).
    WorkspaceUpdated {
        workspace_lens: Box<crate::lens::TonaWorkspaceLens>,
        master_source: String,
        track_sources: alloc::collections::BTreeMap<String, String>,
        #[serde(default)]
        workspace_files: alloc::collections::BTreeMap<String, String>,
        #[serde(default)]
        workspace_rev: u64,
        #[serde(default)]
        changed_files: Vec<String>,
        #[serde(default)]
        changed_slices: Vec<String>,
        revision: u64,
        telemetry: RuntimeTelemetryFrame,
    },
    /// Emitted for `GetTouchCompletions`.
    Completions { items: Vec<CompletionItem> },
    /// Emitted for transport jumps, punch-in FX, note auditioning, and 60 FPS telemetry ticks.
    Telemetry { telemetry: RuntimeTelemetryFrame },
    /// Emitted for `PlanQuantizedPeerJoin`.
    JoinPlan { plan: QuantizedJoinPlan },
    /// Emitted for `GetModuleCatalog`.
    Catalog {
        modules: Vec<ModuleCatalogEntry>,
        scales: Vec<String>,
        presets: Vec<TonaPreset>,
        library: Vec<StdlibEntry>,
    },
    /// Emitted for collaborative `#s=<hash>` operations.
    CollabEvent { event: Box<CollabServerEvent> },
    /// Emitted when `RunCoProducerAgent` completes.
    AgentReply {
        mode: String,
        agent_status: String,
        #[serde(alias = "agent_reply")]
        reply: String,
        proposed_code: Option<String>,
        #[serde(default)]
        proposed_patches: Vec<crate::agent_tools::ProposedAgentPatch>,
        tool_trace: Vec<crate::agent_tools::AgentToolTraceEntry>,
        model: String,
    },
    /// Emitted for `IngestTimingSyncSample`.
    TimingSyncResult {
        estimated_clock_offset_ms: f64,
        min_rtt_ms: f64,
    },
    /// Emitted for `LoadCustomSampleWav` and `GetMipmapWaveformPyramid` (`Track AV.1`).
    WaveformPyramidReady {
        track_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256_hex: Option<String>,
        sample_rate: f32,
        total_frames: usize,
        pyramid: Box<audio_engine::dsp::waveform_pyramid::MipmapWaveformPyramid>,
    },
    /// Emitted for `ExportSeekableTonaBundleV3` (`Track AW.1`).
    TonaBundleV3Exported {
        bundle_bytes: Vec<u8>,
        toc_entry_count: usize,
    },
    /// Emitted for `ExportProjectTreeZip` (plain-text `main.tona` + `tracks/*.tona` + `project.json` + `samples/*`).
    ProjectTreeZipExported {
        zip_bytes: Vec<u8>,
        entry_names: Vec<String>,
        root_dir_name: String,
        track_count: usize,
        sample_count: usize,
    },
    /// Emitted for `GetProjectTreeSnapshot`.
    ProjectTreeSnapshotReady {
        root_dir_name: String,
        main_source: String,
        track_files: alloc::collections::BTreeMap<String, String>,
        manifest_json: String,
        sample_paths: Vec<String>,
    },
    /// Emitted for `ExportAbletonAls` / `export_als_xml`.
    AbletonAlsExported {
        als_xml: String,
        als_bytes: Vec<u8>,
        track_count: usize,
        bpm: f64,
    },
    /// Emitted for `ExportMidiSmf` / `export_smf_midi`.
    MidiSmfExported {
        midi_bytes: Vec<u8>,
        track_count: usize,
        bpm: f64,
    },
    /// Emitted for `ExportVideo`.
    VideoExported {
        video_bytes: Vec<u8>,
        format: String,
        width: u32,
        height: u32,
        fps: f32,
        frame_count: usize,
        duration_seconds: f64,
    },
    /// Emitted for `RenderVideoStageFrame`.
    VideoStageFrameRendered {
        width: u32,
        height: u32,
        rgba_bytes: Vec<u8>,
        frame_index: u64,
        preset: String,
    },
    /// Emitted for `GetAudioRouteStatus`, `SetVideoSubsystemEnabled`, `SetCalibrationTestTone`, and `SetSpatialHeadTracking` (`Tracks AW.1, AX.2, AY.1`).
    AudioRouteStatus {
        active_output_device: String,
        effective_input_device: String,
        is_bluetooth_a2dp_output: bool,
        transport_state: String,
        sample_rate: u32,
        buffer_frames: u32,
        hardware_channels: usize,
        status_banner: Option<String>,
        video_subsystem_enabled: bool,
        video_dispatch_count: u64,
        subsystem_mask_bits: u8,
        calibration_test_tone_enabled: bool,
        spatial_head_quaternion: (f32, f32, f32, f32),
        spatial_output_mode: String,
        spatial_left_right_rms: (f32, f32),
    },
    /// Emitted for `GetRemoteVstSessionSnapshot` and `DispatchRemoteVstEvent` (`Track AX.2`).
    RemoteVstSnapshot {
        track_id: String,
        plugin_name: String,
        plugin_id: u32,
        active_tier: String,
        is_frozen: bool,
        frozen_vstem_hash: Option<String>,
        param_preview: Vec<f32>,
    },
    /// Emitted when offline audio rendering completes (`M5.9`).
    OfflineAudioRendered {
        wav_bytes: Vec<u8>,
        left: Vec<f32>,
        right: Vec<f32>,
        sample_rate: u32,
        bit_depth: u16,
        duration_seconds: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track_id: Option<String>,
    },
    /// Emitted when saving, deleting, or listing user device presets (`M39.5`).
    UserDevicePresets {
        presets: Vec<crate::ffi_studio_state::PersistedUserDevicePreset>,
        saved: bool,
    },
    /// Emitted when saving, deleting, or listing user song/template presets.
    UserSongPresets {
        presets: Vec<crate::ffi_studio_state::PersistedUserSongPreset>,
        saved: bool,
    },
    /// Emitted for `list_projects` (`M39.9`).
    ProjectsListed(crate::ffi_studio_state::ProjectManagerResponsePayload),
    /// Emitted for `create_project` (`M39.9`).
    ProjectCreated(crate::ffi_studio_state::ProjectManagerResponsePayload),
    /// Emitted for `switch_project` / `open_saved_project` (`M39.9`).
    ProjectSwitched(crate::ffi_studio_state::ProjectManagerResponsePayload),
    /// Emitted for `save_project_as` (`M39.9`).
    ProjectSavedAs(crate::ffi_studio_state::ProjectManagerResponsePayload),
    /// Emitted for `rename_project` (`M39.9`).
    ProjectRenamed(crate::ffi_studio_state::ProjectManagerResponsePayload),
    /// Emitted for `delete_project` (`M39.9`).
    ProjectDeleted(crate::ffi_studio_state::ProjectManagerResponsePayload),
    /// Emitted for `import_tona_file` (`M39.9`).
    TonaImported(crate::ffi_studio_state::ProjectManagerResponsePayload),
    /// Emitted when lossless FLAC export completes (`M39.9`).
    FlacAudioExported {
        flac_bytes: Vec<u8>,
        audio_bytes: Vec<u8>,
        format: String,
        mime_type: String,
        sample_rate: u32,
        bit_depth: u16,
        dither: String,
        normalize: String,
        duration_seconds: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track_id: Option<String>,
    },
    /// Emitted when multi-stem `.zip` archive export completes (`M39.9`).
    StemsZipExported {
        zip_bytes: Vec<u8>,
        entry_names: Vec<String>,
        format: String,
        mime_type: String,
        sample_rate: u32,
        bit_depth: u16,
        dither: String,
        normalize: String,
        duration_seconds: f64,
    },
    /// Emitted for `get_hover_info` (`M39.10`).
    HoverInfo {
        found: bool,
        line: usize,
        column: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        contents: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// Emitted for `get_definition_span` (`M39.10`).
    DefinitionSpan {
        found: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        definition: Option<crate::completion::DefinitionLocation>,
    },
    /// Emitted for `rebase_client_pending_edits` (`M39.10`).
    RebasedClientEdits {
        outcome: crate::collab::span_ot_dag::ClientRebaseOutcome,
    },
    /// Emitted for `diff_jj_commits` (`M41.10`).
    JjDiffComputed {
        from_rev: String,
        to_rev: String,
        unified_diff: String,
        changed_files: Vec<String>,
    },
    /// Emitted for `get_tonarack_patch`.
    #[serde(rename = "tonarack_patch_loaded")]
    TonaRackPatchLoaded {
        track_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patch_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patch_json: Option<String>,
    },
    /// Emitted for `get_missing_capabilities` / `get_required_capabilities` (`ML.107`).
    #[serde(rename = "capabilities_report")]
    CapabilitiesReport {
        missing_policy: String,
        capabilities: Box<crate::capabilities::RequiredCapabilities>,
        can_download_models: bool,
    },
    /// Emitted for `set_link_enabled` and `get_link_status` (first-party `MIT OR Apache-2.0` UDP LAN sync).
    LinkStatus(audio_engine::sync::LinkSyncStatusSnapshot),
    /// Emitted when a request fails validation or execution.
    Error { message: String },
}

impl StudioBridgeResponse {
    /// Returns `"saved_local"` when persistence succeeded or `"error"` when the last disk write failed (`M0.13`).
    #[must_use]
    pub const fn save_state(&self) -> &str {
        match self {
            Self::DocumentUpdated { save_state, .. } => save_state.as_str(),
            Self::Error { .. } => "error",
            _ => "saved_local",
        }
    }

    /// Returns the most recent persistence error message, if any (`M0.13`).
    #[must_use]
    pub fn save_error(&self) -> Option<&str> {
        match self {
            Self::DocumentUpdated { save_error, .. } => save_error.as_deref(),
            Self::Error { message } => Some(message.as_str()),
            _ => None,
        }
    }
}
