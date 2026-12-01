//! Strongly-typed request, summary, patch, and report models for the Studio Co-Producer tools.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{lens::ModuleParameterSpec, types::Diagnostic};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentToolTraceEntry {
    pub tool: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCompositionSubmission {
    pub summary: String,
    pub thought: String,
    pub text: String,
    pub code: String,
    pub tools_called: Vec<AgentToolTraceEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileEntry {
    pub path: String,
    pub line_count: usize,
    pub byte_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileListReport {
    pub rev: u64,
    pub files: Vec<WorkspaceFileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberedLineEntry {
    pub line_number: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileAstSummary {
    pub tracks: Vec<String>,
    pub sections: Vec<String>,
    pub blocks: Vec<String>,
    pub has_song_block: bool,
    pub has_mix_block: bool,
    pub has_live_block: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileReadReport {
    pub path: String,
    pub rev: u64,
    pub start_line: usize,
    pub end_line: usize,
    pub total_lines: usize,
    pub numbered_lines: String,
    pub lines: Vec<NumberedLineEntry>,
    pub ast_summary: WorkspaceFileAstSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTrackSummary {
    pub track_id: String,
    pub file_path: String,
    pub constructor: String,
    pub device_chain: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceSectionSummary {
    pub name: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub active_instruments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceMixRowSummary {
    pub target: String,
    pub gain_db: Option<f64>,
    pub pan: Option<f64>,
    pub muted: bool,
    pub sends: Vec<(String, f64)>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementAndMixSummary {
    pub rev: u64,
    pub bpm: f64,
    pub root: String,
    pub scale: String,
    pub tracks: Vec<WorkspaceTrackSummary>,
    pub sections: Vec<WorkspaceSectionSummary>,
    pub song_rows: Vec<String>,
    pub mix_rows: Vec<WorkspaceMixRowSummary>,
    pub live_rows: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleRegistryEntrySummary {
    pub constructor: String,
    pub category: String,
    pub description: String,
    pub aliases: Vec<String>,
    pub chain_methods: Vec<String>,
    pub parameters: Vec<ModuleParameterSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleRegistryQueryReport {
    pub category: String,
    pub query: String,
    pub total_registered: usize,
    pub matches: Vec<ModuleRegistryEntrySummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposedAgentPatch {
    pub path: String,
    pub base_rev: u64,
    pub start_line: usize,
    pub end_line: usize,
    pub explanation: String,
    pub original_source: String,
    pub formatted_source: String,
    pub unified_diff: String,
    pub peak_dbfs: f32,
    pub lufs: f32,
    pub event_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedEditRejection {
    pub path: String,
    pub base_rev: u64,
    pub current_rev: u64,
    pub message: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Strongly-typed finding returned by [`super::lint_mix_topology_findings`] and [`super::exec_lint_mix_topology`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixTopologyFinding {
    pub code: String,
    pub level: String,
    pub title: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<String>,
    pub auto_fix: String,
}

/// Strongly-typed report returned by [`super::exec_lint_mix_topology`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintMixTopologyReport {
    pub findings_count: usize,
    pub findings: Vec<MixTopologyFinding>,
}

/// Strongly-typed DSP module descriptor returned by [`super::query_dsp_modules_typed`] and [`super::exec_search_dsp_modules`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DspModuleDynamicEntry {
    pub name: String,
    pub category: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub parameter_aliases: Vec<String>,
}

/// Strongly-typed report returned by [`super::exec_search_dsp_modules`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchDspModulesReport {
    pub query: String,
    pub total_registered_modules: usize,
    pub matches_count: usize,
    pub matches: Vec<DspModuleDynamicEntry>,
}

/// Strongly-typed node summary inside [`InspectStudioGraphReport`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectedGraphNode {
    pub id: String,
    pub module_type: String,
    pub params: BTreeMap<String, serde_json::Value>,
}

/// Strongly-typed connection summary inside [`InspectStudioGraphReport`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectedGraphConnection {
    pub from: String,
    pub to: String,
    pub is_modulation: bool,
    pub target_param: Option<String>,
}

/// Strongly-typed report returned by [`super::exec_inspect_studio_graph`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectStudioGraphReport {
    pub nodes_count: usize,
    pub connections_count: usize,
    pub nodes: Vec<InspectedGraphNode>,
    pub connections: Vec<InspectedGraphConnection>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Strongly-typed report returned by [`super::exec_get_scale_notes`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaleNotesReport {
    pub root: String,
    pub scale: String,
    pub octave: i32,
    pub notes: Vec<String>,
    pub bass_notes_octave_2: Vec<String>,
    pub melody_array_syntax: String,
}

/// Strongly-typed report returned by [`super::exec_compile_tonalang`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompileTonalangReport {
    pub status: String,
    pub errors_count: usize,
    pub diagnostics: Vec<Diagnostic>,
    pub nodes_count: usize,
    pub connections_count: usize,
}

/// Strongly-typed report returned by [`super::exec_surgical_edit_param`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurgicalEditParamReport {
    pub status: String,
    pub target_node: String,
    pub param_name: String,
    pub new_value: f64,
    pub edit_start_byte: usize,
    pub edit_end_byte: usize,
    pub replacement_text: String,
    pub new_source: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Strongly-typed report returned by [`super::exec_surgical_edit_track`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurgicalEditTrackReport {
    pub status: String,
    pub relative_path: String,
    pub edit_start_byte: usize,
    pub edit_end_byte: usize,
    pub replacement_text: String,
    pub new_source: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Strongly-typed report returned by [`super::exec_render_ab_audition_diff`] (`M7.2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderAbAuditionDiffReport {
    pub status: String,
    pub start_beat: f64,
    pub frames: usize,
    pub rms_before: f32,
    pub rms_after: f32,
}
