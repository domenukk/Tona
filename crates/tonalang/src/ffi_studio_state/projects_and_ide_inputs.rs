//! Strongly-typed FFI input and response DTOs for durable Multi-Project CRUD,
//! lossless FLAC / Stems ZIP mastering exports (`M39.9`), and IDE hover / Go-to-Definition /
//! client-side OT rebasing (`M39.10`).

use serde::{Deserialize, Serialize};

/// Durable metadata summary for a saved project persisted in `projects_catalog.json` (`M39.9`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedProjectSummary {
    pub project_id: String,
    pub title: String,
    pub bpm: f64,
    pub updated_at_ms: u64,
    pub revision: u64,
    pub is_active: bool,
}

/// Shared response body for all Multi-Project Manager CRUD operations (`M39.9`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectManagerResponsePayload {
    pub active_project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<SavedProjectSummary>,
    pub projects: Vec<SavedProjectSummary>,
    pub code: String,
    pub source: String,
    pub bpm: f64,
    pub revision: u64,
}

/// Input payload for `create_project` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateProjectInput {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `switch_project` / `open_saved_project` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SwitchProjectInput {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub session_hash: Option<String>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `save_project_as` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SaveProjectAsInput {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `rename_project` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RenameProjectInput {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `delete_project` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeleteProjectInput {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub session_hash: Option<String>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `import_tona_file` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportTonaFileInput {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub open_as_new_project: Option<bool>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `export_flac_audio` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportFlacAudioInput {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub duration_seconds: Option<f32>,
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub bit_depth: Option<u16>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub start_beat: Option<f64>,
    #[serde(default)]
    pub end_beat: Option<f64>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub dither: Option<String>,
    #[serde(default)]
    pub dither_mode: Option<String>,
    #[serde(default)]
    pub normalize: Option<String>,
    #[serde(default)]
    pub normalize_mode: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `export_stems_zip` (`M39.9`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportStemsZipInput {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub duration_seconds: Option<f32>,
    #[serde(default)]
    pub bit_depth: Option<u16>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub start_beat: Option<f64>,
    #[serde(default)]
    pub end_beat: Option<f64>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub dither: Option<String>,
    #[serde(default)]
    pub dither_mode: Option<String>,
    #[serde(default)]
    pub normalize: Option<String>,
    #[serde(default)]
    pub normalize_mode: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub event: Option<serde_json::Value>,
}

/// Input payload for `get_hover_info` and `get_definition_span` (`M39.10`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HoverOrDefinitionInput {
    #[serde(default)]
    pub line: Option<usize>,
    #[serde(default)]
    pub column: Option<usize>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub symbol: Option<String>,
}

fn default_pending_edit_path() -> String {
    String::from("main.tona")
}

/// Serializable client pending edit item accepted by `rebase_client_pending_edits` (`M39.10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientPendingEditInput {
    pub op_id: String,
    #[serde(default = "default_pending_edit_path")]
    pub relative_path: String,
    #[serde(default)]
    pub base_revision: u64,
    pub start_byte: usize,
    pub end_byte: usize,
    pub replacement_text: String,
}

/// Input payload for `rebase_client_pending_edits` (`M39.10`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RebaseClientPendingEditsInput {
    #[serde(default)]
    pub remote_source: Option<String>,
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub remote_revision: Option<u64>,
    #[serde(default)]
    pub remote_author_peer_id: Option<String>,
    #[serde(default)]
    pub remote_op_id: Option<String>,
    #[serde(default)]
    pub local_peer_id: Option<String>,
    #[serde(default)]
    pub remote_start_byte: Option<usize>,
    #[serde(default)]
    pub remote_end_byte: Option<usize>,
    #[serde(default)]
    pub remote_replacement_len: Option<usize>,
    #[serde(default)]
    pub local_cursor_byte: Option<usize>,
    #[serde(default)]
    pub pending_edits: Vec<ClientPendingEditInput>,
}
