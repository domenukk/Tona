//! Strongly-typed HTTP JSON response payloads for `tona-server` endpoints.

use serde::Serialize;

#[derive(Serialize)]
pub struct TonaCompileHttpResponse<A, G> {
    pub is_valid: bool,
    pub diagnostics: Vec<tonalang::types::Diagnostic>,
    pub ast: A,
    pub graph: G,
}

#[derive(Serialize)]
pub struct TonaRenderSuccessResponse<'a> {
    pub status: &'static str,
    pub session_id: &'a str,
    pub duration_secs: f32,
    pub sample_rate: u32,
    pub samples_count: usize,
    pub bpm: f64,
    pub root_note: String,
    pub scale: String,
    pub nodes_count: usize,
    pub events_count: usize,
    pub left_peak: f32,
    pub right_peak: f32,
    pub peak: f32,
}

#[derive(Serialize)]
pub struct TonaRenderCompileErrorResponse {
    pub status: &'static str,
    pub diagnostics: Vec<tonalang::types::Diagnostic>,
}

#[derive(Serialize)]
pub struct SampleUploadSuccessResponse<'a> {
    pub status: &'static str,
    pub session_id: &'a str,
    pub sample: tonalang::runtime::DiskSampleMetadata,
    pub disk_samples: Vec<tonalang::runtime::DiskSampleMetadata>,
}

#[derive(Serialize)]
pub struct StandardDrumKitInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub instruments: &'static [&'static str],
}

pub const STANDARD_DRUM_KITS: &[StandardDrumKitInfo] = &[
    StandardDrumKitInfo {
        id: "808",
        name: "Sub-Boom Analog Kit",
        category: "Analog Drum Machine",
        instruments: &[
            "kick", "snare", "clap", "hat", "open_hat", "tom_low", "tom_hi", "rim", "cowbell",
        ],
    },
    StandardDrumKitInfo {
        id: "909",
        name: "Punchy Dance Kit",
        category: "Dance Drum Machine",
        instruments: &["kick", "snare", "clap", "hat", "open_hat", "ride", "crash"],
    },
    StandardDrumKitInfo {
        id: "latin",
        name: "Latin Percussion & Fuego",
        category: "Percussion",
        instruments: &[
            "kick", "snare", "conga", "bongo", "timbale", "guiro", "maraca", "shaker",
        ],
    },
    StandardDrumKitInfo {
        id: "acoustic",
        name: "Acoustic Studio Kit",
        category: "Organic Drums",
        instruments: &[
            "kick",
            "snare",
            "hat",
            "ride",
            "crash",
            "tom1",
            "tom2",
            "floor_tom",
        ],
    },
    StandardDrumKitInfo {
        id: "modular",
        name: "Eurorack Glitch & Industrial",
        category: "Modular DSP",
        instruments: &["kick", "snare", "metallic_zap", "fm_perc", "noise_burst"],
    },
];

#[derive(Serialize)]
pub struct SamplesListResponse {
    pub kits: &'static [StandardDrumKitInfo],
    pub disk_samples: Vec<tonalang::runtime::DiskSampleMetadata>,
}

#[derive(Serialize)]
pub struct AgentToolInfo {
    pub name: &'static str,
    pub description: &'static str,
}

pub const AGENT_STATUS_TOOLS: &[AgentToolInfo] = &[
    AgentToolInfo {
        name: "list_workspace_files",
        description: "List all workspace files with file paths, line counts, and active workspace revision",
    },
    AgentToolInfo {
        name: "read_workspace_file",
        description: "Read workspace file lines and AST summary",
    },
    AgentToolInfo {
        name: "get_arrangement_and_mix_summary",
        description: "Extract workspace arrangement and mix summary",
    },
    AgentToolInfo {
        name: "query_module_registry",
        description: "Query ModuleRegistry by category and query keyword",
    },
    AgentToolInfo {
        name: "propose_workspace_edit",
        description: "Propose line-range edit verified via tona_fmt, compiler, and audio dry-run",
    },
];

#[derive(Serialize)]
pub struct AgentStatusResponse {
    pub status: &'static str,
    pub service: &'static str,
    pub backend: &'static str,
    pub llm_endpoint: Option<String>,
    pub registered_dsp_modules: usize,
    pub models: Vec<String>,
    pub tools: &'static [AgentToolInfo],
}

#[derive(Serialize)]
pub struct TonaCompletionsHttpResponse<'a, T> {
    pub prefix: &'a str,
    pub count: usize,
    pub completions: Vec<T>,
}

#[derive(Serialize)]
pub struct AgentLintHttpResponse {
    pub findings: Vec<tonalang::agent_tools::MixTopologyFinding>,
}

#[derive(Serialize)]
pub struct StaticForbiddenResponse<'a> {
    pub error: &'static str,
    pub path: &'a str,
    pub message: &'a str,
}

#[derive(Serialize)]
pub struct StaticNotFoundResponse<'a> {
    pub error: &'static str,
    pub path: &'a str,
    pub tip: &'static str,
}

pub const HEALTH_FEATURES: &[&str] = &[
    "autocomplete",
    "live-eval",
    "presets",
    "dsp-engine",
    "touch-ui",
    "collab-ws",
    "lan-sync",
    "direct-ast-lens",
    "agent-streaming",
    "session-isolation",
];

#[derive(Serialize)]
pub struct HealthCheckResponse {
    pub status: &'static str,
    pub service: &'static str,
    pub version: &'static str,
    pub ws_base_url: String,
    pub active_session_slots: usize,
    pub features: &'static [&'static str],
}

#[derive(Serialize)]
pub struct PresetsHttpResponse<T> {
    pub count: usize,
    pub presets: Vec<T>,
}

#[derive(Serialize)]
pub struct StdlibCatalogHttpResponse<T> {
    pub count: usize,
    pub entries: Vec<T>,
}
