use serde::{Deserialize, Serialize};

use super::{
    AgentRole, AgentTaskMode, AgentToolTraceEntry, ArrangementAndMixSummary, Diagnostic,
    ModuleRegistryQueryReport, ProposedAgentPatch, SessionBoundTool, StudioWorkspaceState,
    ToolCategory, ToolError, ToolRegistry, WorkspaceFileListReport, WorkspaceFileReadReport,
    WorkspaceToolSessionHandle, active_workspace_session, compile, compute_scale_notes_vec,
    get_active_workspace_state, get_session_submission, get_session_tool_trace, llm_tool,
    pluggable_runtime::probe_llm_models_over_tcp, push_tool_trace, query_module_registry_catalog,
    root_prompts, sanitize_untrusted_prompt_text, sync_thread_workspace_session, to_tool_json,
};

/// Configuration for a Co-Producer turn (`endpoint_url`, `model`, `context_clip_id`, `session_id`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoProducerRunConfig {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub endpoint_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub context_clip_id: Option<String>,
    #[serde(default)]
    pub task_mode: Option<AgentTaskMode>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub replace_workspace_if_empty: bool,
}

/// Persisted conversation exchange retained across multi-turn user prompts in a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoProducerConversationTurn {
    pub turn_id: String,
    pub user_prompt: String,
    pub assistant_reply: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_clip_id: Option<String>,
}

/// Strongly-typed response returned by [`crate::agent_tools::execute_developer_agent`] (`M7.2` / `M7.3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeveloperAgentResponse {
    pub status: String,
    pub backend: String,
    pub text: String,
    pub thought: String,
    pub code: String,
    pub summary: String,
    pub bpm: f64,
    pub root: String,
    pub scale: String,
    pub tools_called: Vec<AgentToolTraceEntry>,
    pub diagnostics: Vec<Diagnostic>,
    #[serde(default)]
    pub proposed_patches: Vec<ProposedAgentPatch>,
    #[serde(default)]
    pub stream_events: Vec<crate::agent_bootstrap::AgentStreamEvent>,
    #[serde(default)]
    pub stream_frames: Vec<crate::agent_bootstrap::AgentStreamFrame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Renders the canonical single-SSOT [`crate::prompts::render_coproducer_system_prompt`] template.
///
/// # Errors
/// Returns an error if template rendering fails.
pub fn render_root_coproducer_system_prompt(
    bpm: f64,
    root: &str,
    scale: &str,
    task_mode: AgentTaskMode,
    current_code: &str,
) -> Result<String, String> {
    crate::prompts::render_coproducer_system_prompt(bpm, root, scale, task_mode, current_code)
}

/// Span and scope parameters for [`render_inline_edit_prompt_with_span`].
#[derive(Debug, Clone, Copy)]
pub struct InlineEditPromptSpan<'a> {
    pub file_path: &'a str,
    pub base_rev: u64,
    pub start_line: usize,
    pub end_line: usize,
    pub track_id: &'a str,
    pub section_id: &'a str,
}

/// # Errors
/// Returns an error if template rendering fails.
pub fn render_inline_edit_prompt_with_span(
    span: &InlineEditPromptSpan<'_>,
    selected_code: &str,
    user_instruction: &str,
) -> Result<String, String> {
    root_prompts::inline_edit::Params::builder()
        .file_path(sanitize_untrusted_prompt_text(span.file_path))
        .base_rev(i64::try_from(span.base_rev).unwrap_or(1))
        .start_line(i64::try_from(span.start_line).unwrap_or(1))
        .end_line(i64::try_from(span.end_line).unwrap_or(1))
        .track_id(sanitize_untrusted_prompt_text(span.track_id))
        .section_id(sanitize_untrusted_prompt_text(span.section_id))
        .selected_code(sanitize_untrusted_prompt_text(selected_code))
        .user_instruction(sanitize_untrusted_prompt_text(user_instruction))
        .build()
        .render()
        .map_err(|e| format!("Failed to render prompts/inline_edit.tmpl.md: {e}"))
}

#[doc(hidden)]
pub type RenderInlineEditPromptFnPtr =
    fn(&str, u64, usize, usize, &str, &str, &str, &str) -> Result<String, String>;

#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct RenderInlineEditPromptFn;

impl core::ops::Deref for RenderInlineEditPromptFn {
    type Target = RenderInlineEditPromptFnPtr;

    fn deref(&self) -> &Self::Target {
        const FN: RenderInlineEditPromptFnPtr =
            |file_path,
             base_rev,
             start_line,
             end_line,
             track_id,
             section_id,
             selected_code,
             user_instruction| {
                render_inline_edit_prompt_with_span(
                    &InlineEditPromptSpan {
                        file_path,
                        base_rev,
                        start_line,
                        end_line,
                        track_id,
                        section_id,
                    },
                    selected_code,
                    user_instruction,
                )
            };
        &FN
    }
}

pub use RenderInlineEditPromptFn as render_inline_edit_prompt;

/// # Errors
/// Returns an error if template rendering fails.
pub fn render_agent_system_prompt(
    role: AgentRole,
    bpm: f64,
    root: &str,
    scale: &str,
    active_section: &str,
    stem_names: &[&str],
    current_code: &str,
) -> Result<String, String> {
    use root_prompts::agent_system::{Params, ParamsRole};
    let mapped_role = match role {
        AgentRole::CoProducer => ParamsRole::CoProducer,
        AgentRole::MixEngineer => ParamsRole::MixEngineer,
        AgentRole::LivePerformer => ParamsRole::LivePerformer,
    };
    let stems = stem_names
        .iter()
        .map(|s| sanitize_untrusted_prompt_text(s))
        .collect::<Vec<_>>();
    Params::builder()
        .role(mapped_role)
        .bpm(bpm)
        .root(sanitize_untrusted_prompt_text(root))
        .scale(sanitize_untrusted_prompt_text(scale))
        .scale_notes_oct4(compute_scale_notes_vec(root, scale, 4).join(" "))
        .scale_notes_oct2(compute_scale_notes_vec(root, scale, 2).join(" "))
        .active_section(sanitize_untrusted_prompt_text(active_section))
        .stem_names(stems)
        .current_code(sanitize_untrusted_prompt_text(current_code))
        .build()
        .render()
        .map_err(|e| format!("Failed to render prompts/agent_system.tmpl.md: {e}"))
}

/// # Errors
/// Returns an error if template rendering fails.
pub fn render_tools_prompt(category: ToolCategory) -> Result<String, String> {
    use root_prompts::tools::{Params, ParamsCategory};
    let mapped = match category {
        ToolCategory::Workspace => ParamsCategory::Workspace,
        ToolCategory::Inspect => ParamsCategory::Inspect,
        ToolCategory::Theory => ParamsCategory::Theory,
        ToolCategory::Patch => ParamsCategory::Patch,
        ToolCategory::LiveFx => ParamsCategory::LiveFx,
        ToolCategory::Verify => ParamsCategory::Verify,
    };
    Params::builder()
        .category(mapped)
        .build()
        .render()
        .map_err(|e| format!("Failed to render prompts/tools.tmpl.md: {e}"))
}

// ─── M7.2 Live Workspace #[llm_tool] Tools & Execution Helpers ──────────────

#[must_use]
pub fn run_list_workspace_files() -> WorkspaceFileListReport {
    let r = get_active_workspace_state().list_workspace_files();
    push_tool_trace(
        "list_workspace_files",
        "ok",
        format!("rev={} ({} files)", r.rev, r.files.len()),
    );
    r
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_list_workspace_files() -> Result<String, ToolError> {
    to_tool_json(&run_list_workspace_files())
}

/// List all workspace files with file paths, line counts, and active workspace revision.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn list_workspace_files() -> Result<WorkspaceFileListReport, ToolError> {
    Ok(run_list_workspace_files())
}

/// # Errors
/// Returns a [`ToolError`] if `path` does not exist or the optional line range is invalid.
pub fn run_read_workspace_file_optional(
    path: Option<String>,
    start_line: Option<usize>,
    end_line: Option<usize>,
) -> Result<WorkspaceFileReadReport, ToolError> {
    let resolved_path = path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main.tona");
    match get_active_workspace_state().read_workspace_file(resolved_path, start_line, end_line) {
        Ok(r) => {
            let detail = format!("{} lines {}..{}", r.path, r.start_line, r.end_line);
            push_tool_trace("read_workspace_file", "ok", detail);
            Ok(r)
        }
        Err(err) => {
            push_tool_trace("read_workspace_file", "error", err.clone());
            Err(ToolError::new(err))
        }
    }
}

/// # Errors
/// Returns a [`ToolError`] if `path` does not exist or the line range is invalid.
pub fn run_read_workspace_file(
    path: String,
    start_line: usize,
    end_line: usize,
) -> Result<WorkspaceFileReadReport, ToolError> {
    run_read_workspace_file_optional(Some(path), Some(start_line), Some(end_line))
}

/// # Errors
/// Returns a [`ToolError`] if `path` does not exist or the line range is invalid.
pub fn exec_read_workspace_file(
    path: String,
    start_line: usize,
    end_line: usize,
) -> Result<String, ToolError> {
    run_read_workspace_file(path, start_line, end_line).and_then(|r| to_tool_json(&r))
}

/// Read workspace file at `path` (optionally bounded by 1-based `start_line` and `end_line`; defaults to full file) and return numbered lines with an AST summary of tracks, sections, and blocks.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn read_workspace_file(
    /// Workspace relative file path (defaults to "main.tona" when omitted)
    path: Option<String>,
    /// Optional 1-based inclusive start line number (defaults to 1 when omitted)
    start_line: Option<usize>,
    /// Optional 1-based inclusive end line number (defaults to file end when omitted)
    end_line: Option<usize>,
) -> Result<WorkspaceFileReadReport, ToolError> {
    run_read_workspace_file_optional(path, start_line, end_line)
}

/// Strongly-typed parameter struct for the `read_workspace_file` tool with `#[serde(default)]` optional range fields.
pub type ReadWorkspaceFileArgs = ReadWorkspaceFileParams;

#[must_use]
pub fn run_get_arrangement_and_mix_summary() -> ArrangementAndMixSummary {
    let s = get_active_workspace_state().get_arrangement_and_mix_summary();
    let detail = format!(
        "{} tracks, {} sections, {} song rows, {} mix rows",
        s.tracks.len(),
        s.sections.len(),
        s.song_rows.len(),
        s.mix_rows.len()
    );
    push_tool_trace("get_arrangement_and_mix_summary", "ok", detail);
    s
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_get_arrangement_and_mix_summary() -> Result<String, ToolError> {
    to_tool_json(&run_get_arrangement_and_mix_summary())
}

/// Extract the workspace arrangement and mix summary including tracks, device chains, sections, song timeline rows, mix rows, and active compile diagnostics.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn get_arrangement_and_mix_summary() -> Result<ArrangementAndMixSummary, ToolError> {
    Ok(run_get_arrangement_and_mix_summary())
}

#[must_use]
pub fn run_query_module_registry(category: String, query: String) -> ModuleRegistryQueryReport {
    let r = query_module_registry_catalog(&category, &query);
    let detail = format!(
        "category='{category}' query='{query}' ({} matches)",
        r.matches.len()
    );
    push_tool_trace("query_module_registry", "ok", detail);
    r
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_query_module_registry(category: String, query: String) -> Result<String, ToolError> {
    to_tool_json(&run_query_module_registry(category, query))
}

/// Query ModuleRegistry by optional `category` and `query` keyword to retrieve valid constructors, chained methods, parameter names, defaults, and units.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn query_module_registry(
    /// Optional module category filter (e.g. "Synth", "Drum", "Filter", "Effect", "Dynamics", "Modulator", "Mastering", or "all"; defaults to "all")
    category: Option<String>,
    /// Optional search keyword for module name, alias, or parameter (e.g. "saw", "ladder", "reverb", "cutoff", or "all"; defaults to "")
    query: Option<String>,
) -> Result<ModuleRegistryQueryReport, ToolError> {
    let resolved_category = category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| String::from("all"), String::from);
    let resolved_query = query.map_or_else(String::new, |q| q.trim().to_owned());
    Ok(run_query_module_registry(resolved_category, resolved_query))
}

/// Strongly-typed parameter struct for the `query_module_registry` tool with `#[serde(default)]` optional filter fields.
pub type QueryModuleRegistryArgs = QueryModuleRegistryParams;

/// # Errors
/// Returns a [`ToolError`] if revision mismatches, range is invalid, or compilation fails.
pub fn run_propose_workspace_edit(
    path: String,
    base_rev: u64,
    start_line: usize,
    end_line: usize,
    replacement: String,
    explanation: String,
) -> Result<ProposedAgentPatch, ToolError> {
    let edit_result = active_workspace_session().with_workspace_mut(|ws| {
        ws.propose_workspace_edit(
            &path,
            base_rev,
            start_line,
            end_line,
            &replacement,
            &explanation,
        )
    });
    match edit_result {
        Ok(p) => {
            let detail = format!(
                "{} rev={} peak={:.1}dBFS lufs={:.1} events={}",
                p.path, p.base_rev, p.peak_dbfs, p.lufs, p.event_count
            );
            push_tool_trace("propose_workspace_edit", "ok", detail);
            Ok(p)
        }
        Err(rejection) => {
            push_tool_trace("propose_workspace_edit", "error", rejection.message.clone());
            Err(ToolError::new(
                serde_json::to_string(&rejection).unwrap_or_else(|err| {
                    tracing::warn!(error = %err, "Failed to serialize ProposedEditRejection");
                    rejection.message.clone()
                }),
            ))
        }
    }
}

/// # Errors
/// Returns a [`ToolError`] if revision mismatches, range is invalid, or compilation fails.
pub fn exec_propose_workspace_edit(
    path: String,
    base_rev: u64,
    start_line: usize,
    end_line: usize,
    replacement: String,
    explanation: String,
) -> Result<String, ToolError> {
    run_propose_workspace_edit(
        path,
        base_rev,
        start_line,
        end_line,
        replacement,
        explanation,
    )
    .and_then(|p| to_tool_json(&p))
}

/// Propose a line-range edit on `path` at `base_rev` replacing 1-based `start_line` through `end_line` with `replacement` and `explanation`, running `tona-fmt`, strict compilation, and dry-run audio verification.
#[llm_tool(effect = "mutating", provenance = "workspace_local", sanitize)]
pub async fn propose_workspace_edit(
    /// Target workspace file path (e.g. "main.tona" or "tracks/bass.tona")
    path: String,
    /// Expected active workspace revision number
    base_rev: u64,
    /// 1-based inclusive start line number to replace
    start_line: usize,
    /// 1-based inclusive end line number to replace
    end_line: usize,
    /// Replacement Tona lines
    replacement: String,
    /// Concise musical and DSP engineering explanation for the diff card
    explanation: String,
) -> Result<ProposedAgentPatch, ToolError> {
    run_propose_workspace_edit(
        path,
        base_rev,
        start_line,
        end_line,
        replacement,
        explanation,
    )
}

/// Wire value allowing all authorized room writers to run the AI Co-Producer (`P0-8`).
pub const AGENT_ROOM_POLICY_EVERYONE: &str = "everyone";
/// Wire value restricting AI Co-Producer invocation to the room owner (`P0-8`).
pub const AGENT_ROOM_POLICY_OWNER_ONLY: &str = "owner_only";
/// Wire value disabling AI Co-Producer execution inside a collaborative room (`P0-8`).
pub const AGENT_ROOM_POLICY_DISABLED: &str = "disabled";

/// Collaborative room policy governing who may invoke the AI Co-Producer (`P0-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedRoomAgentPolicy {
    #[default]
    Everyone,
    OwnerOnly,
    Disabled,
}

impl SharedRoomAgentPolicy {
    /// Parses a wire policy string (`"everyone"`, `"owner_only"`, `"disabled"`).
    ///
    /// # Errors
    /// Returns an error string for unrecognized policy strings (fail-loudly).
    pub fn parse_str(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            AGENT_ROOM_POLICY_EVERYONE => Ok(Self::Everyone),
            AGENT_ROOM_POLICY_OWNER_ONLY => Ok(Self::OwnerOnly),
            AGENT_ROOM_POLICY_DISABLED => Ok(Self::Disabled),
            other => Err(format!(
                "Invalid agent_room_policy '{other}' (expected 'everyone', 'owner_only', or 'disabled')"
            )),
        }
    }

    /// Returns the stricter of `self` and `other` (`Disabled > OwnerOnly > Everyone`).
    #[must_use]
    pub const fn stricter(self, other: Self) -> Self {
        match (self, other) {
            (Self::Disabled, _) | (_, Self::Disabled) => Self::Disabled,
            (Self::OwnerOnly, _) | (_, Self::OwnerOnly) => Self::OwnerOnly,
            (Self::Everyone, Self::Everyone) => Self::Everyone,
        }
    }
}

thread_local! {
    static PROPOSAL_ONLY_WORKSPACE_TOOLS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct ProposalOnlyWorkspaceToolsGuard(bool);

impl Drop for ProposalOnlyWorkspaceToolsGuard {
    fn drop(&mut self) {
        PROPOSAL_ONLY_WORKSPACE_TOOLS.with(|flag| flag.set(self.0));
    }
}

/// Returns `true` when the active Co-Producer turn is restricted to proposal-only tools (`P0-8`).
#[must_use]
pub fn is_proposal_only_workspace_tools_active() -> bool {
    PROPOSAL_ONLY_WORKSPACE_TOOLS.with(std::cell::Cell::get)
}

/// Runs `f` with proposal-only workspace tool restriction enabled or disabled (`P0-8`).
pub fn with_proposal_only_workspace_tools<R>(proposal_only: bool, f: impl FnOnce() -> R) -> R {
    let prev = PROPOSAL_ONLY_WORKSPACE_TOOLS.with(|flag| {
        let old = flag.get();
        flag.set(proposal_only);
        old
    });
    let _guard = ProposalOnlyWorkspaceToolsGuard(prev);
    f()
}

/// Creates a workspace tool registry bound to `session`, omitting direct `EditWorkspaceFile`
/// when `proposal_only` is `true` so shared rooms only receive reviewable `ProposeWorkspaceEdit` diffs (`P0-8`).
#[must_use]
pub fn create_workspace_tool_registry_for_mode(
    session: WorkspaceToolSessionHandle,
    proposal_only: bool,
) -> ToolRegistry {
    let mut registry = ToolRegistry::new()
        .with_tool(SessionBoundTool::new(ListWorkspaceFiles, session.clone()))
        .with_tool(SessionBoundTool::new(ReadWorkspaceFile, session.clone()))
        .with_tool(SessionBoundTool::new(
            GetArrangementAndMixSummary,
            session.clone(),
        ))
        .with_tool(SessionBoundTool::new(QueryModuleRegistry, session.clone()))
        .with_tool(SessionBoundTool::new(
            super::direct_and_listen::ListenWorkspaceAudio,
            session.clone(),
        ));
    if !proposal_only {
        registry = registry.with_tool(SessionBoundTool::new(
            super::direct_and_listen::EditWorkspaceFile,
            session.clone(),
        ));
    }
    registry.with_tool(SessionBoundTool::new(ProposeWorkspaceEdit, session))
}

/// Creates a workspace tool registry bound to an isolated [`WorkspaceToolSessionHandle`] (`M7.2`, `P0-8`).
#[must_use]
pub fn create_workspace_tool_registry_for_session(
    session: WorkspaceToolSessionHandle,
) -> ToolRegistry {
    create_workspace_tool_registry_for_mode(session, is_proposal_only_workspace_tools_active())
}

#[must_use]
pub fn create_workspace_tool_registry() -> ToolRegistry {
    create_workspace_tool_registry_for_session(active_workspace_session())
}

// ─── LLM Endpoint Discovery, Scale Theory & Mix Topology Helpers ────────────

pub const LLM_ENDPOINT_ENV_KEYS: &[&str] = &["TONA_LLM_ENDPOINT", "OPENAI_BASE_URL"];

pub use crate::server_hardening::{
    sanitize_http_client_agent_endpoint, validate_and_normalize_endpoint_url,
};

/// Resolves the Co-Producer LLM endpoint strictly from explicit user config or environment.
///
/// Checks `explicit_endpoint_url` first, then `LLM_ENDPOINT_ENV_KEYS`, failing loudly if unset.
/// Never performs localhost TCP port probing (`studio_concept.md §5`).
///
/// # Errors
///
/// Returns a configuration error if no endpoint URL is configured or if the scheme is invalid.
pub fn resolve_configured_llm_endpoint(
    explicit_endpoint_url: Option<&str>,
) -> Result<String, String> {
    if let Some(raw) = explicit_endpoint_url
        && !raw.trim().is_empty()
    {
        return validate_and_normalize_endpoint_url(raw, "endpoint_url");
    }
    for &env_key in LLM_ENDPOINT_ENV_KEYS {
        match std::env::var(env_key) {
            Ok(env_url) => {
                if !env_url.trim().is_empty() {
                    return validate_and_normalize_endpoint_url(&env_url, env_key);
                }
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => {
                tracing::warn!(
                    env_key,
                    "LLM endpoint URL environment variable contains invalid UTF-8"
                );
            }
        }
    }
    Err(String::from(
        "Configuration error: no Co-Producer LLM endpoint configured. Set endpoint_url in Studio Settings or set TONA_LLM_ENDPOINT or OPENAI_BASE_URL.",
    ))
}

/// Resolves the configured Co-Producer LLM endpoint from environment variables without port probing.
///
/// # Errors
///
/// Returns a configuration error if no endpoint environment variable is set.
pub fn try_resolve_llm_endpoint() -> Result<String, String> {
    resolve_configured_llm_endpoint(None)
}

/// Resolves the configured Co-Producer LLM endpoint without TCP port scanning (`_ignored_ports` is unused).
///
/// # Errors
///
/// Returns a configuration error if no endpoint environment variable is set.
pub fn try_resolve_llm_endpoint_with_ports(_ignored_ports: &[u16]) -> Result<String, String> {
    resolve_configured_llm_endpoint(None)
}

#[must_use]
pub fn discover_llm_models(endpoint_url: &str) -> Vec<String> {
    let mut discovered = Vec::new();
    for env_key in [
        "TONA_AGENT_MODELS",
        "TONA_AGENT_MODEL",
        "OPENAI_MODEL",
        "GEMINI_MODEL",
    ] {
        match std::env::var(env_key) {
            Ok(val) => {
                for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if !discovered.iter().any(|existing| existing == item) {
                        discovered.push(item.to_string());
                    }
                }
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => {
                tracing::warn!(env_key, "Model override env var contains invalid UTF-8");
            }
        }
    }
    if !discovered.is_empty() {
        return discovered;
    }
    let trimmed = endpoint_url.trim();
    if trimmed.is_empty() {
        return discovered;
    }
    let Ok(valid_endpoint) = validate_and_normalize_endpoint_url(trimmed, "endpoint_url") else {
        return discovered;
    };
    let Some(host_port) = valid_endpoint
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .filter(|s| !s.is_empty())
    else {
        return discovered;
    };
    probe_llm_models_over_tcp(host_port, &mut discovered);
    discovered.sort_by_key(|m| {
        let lower = m.to_ascii_lowercase();
        u8::from(!(lower.contains("fast") || lower.contains("mini") || lower.contains("flash")))
    });
    discovered
}

/// Cancels any active Co-Producer turn matching `session_id` and/or `request_id`.
#[must_use]
pub fn cancel_coproducer_session(session_id: Option<&str>, request_id: Option<&str>) -> bool {
    crate::agent_bootstrap::StreamingCoProducerSession::cancel_live_session(session_id, request_id)
}

/// Returns the persisted multi-turn conversation history for `session_id`.
#[must_use]
pub fn get_coproducer_session_history(session_id: &str) -> Vec<CoProducerConversationTurn> {
    crate::agent_bootstrap::StreamingCoProducerSession::live_session_history(session_id)
}

/// Clears the persisted multi-turn conversation history and cached handle for `session_id`.
pub fn clear_coproducer_session_history(session_id: &str) {
    crate::agent_bootstrap::StreamingCoProducerSession::clear_live_session(session_id);
}

/// Executes a configured Co-Producer streaming turn honoring `endpoint_url`, `model`,
/// `context_clip_id`, `session_id` multi-turn history, and mid-stream cancellation (`M37.1b`).
#[must_use]
pub fn execute_developer_agent_streaming_configured<F>(
    prompt: &str,
    current_code: &str,
    bpm: f64,
    root: &str,
    scale: &str,
    config: &CoProducerRunConfig,
    mut on_event: F,
) -> DeveloperAgentResponse
where
    F: FnMut(&crate::agent_bootstrap::AgentStreamEvent),
{
    let caller_session = active_workspace_session();
    caller_session.reset_trace_and_submission();
    let existing_ws = caller_session.workspace();

    let blank_header = format!(
        r#"bpm: {bpm}
root: {root}
scale: #{scale}
"#
    );
    let explicit_empty = current_code.trim().is_empty() && config.replace_workspace_if_empty;
    let header_code = if explicit_empty {
        blank_header
    } else if current_code.trim().is_empty() {
        existing_ws
            .files
            .get("main.tona")
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(blank_header)
    } else {
        current_code.to_string()
    };

    let preserve_existing = !explicit_empty
        && (current_code.trim().is_empty()
            || existing_ws
                .files
                .get("main.tona")
                .is_some_and(|m| m.trim() == header_code.trim()));

    let base_rev = existing_ws.rev.max(1);
    let mut workspace = if preserve_existing {
        let mut ws = existing_ws;
        ws.files
            .insert(String::from("main.tona"), header_code.clone());
        ws.staged_patches.clear();
        ws
    } else {
        StudioWorkspaceState::new(header_code.clone(), base_rev)
    };
    let initial_rev = workspace.rev;
    let proposal_only = is_proposal_only_workspace_tools_active();
    let pre_turn_files = workspace.files.clone();
    caller_session.set_workspace(workspace.clone());

    let turn_id = config
        .request_id
        .clone()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| String::from("turn-live-coproducer"));
    let (mut stream_events, mut stream_frames) = (Vec::new(), Vec::new());
    let live_res = crate::agent_bootstrap::StreamingCoProducerSession::run_live_with_config(
        &mut workspace,
        &turn_id,
        prompt,
        config,
        |ev| {
            on_event(ev);
            match ev.to_server_envelope_frame(&turn_id) {
                Ok(frame) => stream_frames.push(frame),
                Err(err) => {
                    tracing::warn!(
                        turn_id = %turn_id,
                        error = %err,
                        "Failed to serialize agent stream event frame"
                    );
                }
            }
            stream_events.push(ev.clone());
        },
    );

    let finished_session = active_workspace_session();
    caller_session.copy_state_from(&finished_session);
    if proposal_only {
        workspace.files = pre_turn_files;
        workspace.rev = initial_rev;
    }
    caller_session.set_workspace(workspace.clone());
    sync_thread_workspace_session(&caller_session);

    let model_label = config
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("auto"))
        .map_or_else(
            || String::from("agy-bridge (streaming)"),
            ToString::to_string,
        );

    match live_res {
        Ok(summary) => {
            let (text, thought, summary_badge, code, tools_called) = if let Some(sub) =
                get_session_submission()
            {
                (
                    sub.text,
                    sub.thought,
                    sub.summary,
                    sub.code,
                    sub.tools_called,
                )
            } else {
                let direct_ws_code =
                    (workspace.rev > initial_rev).then(|| workspace.recompose_main_vs());
                let patch_code = direct_ws_code.or_else(|| {
                    summary
                        .proposed_patches
                        .last()
                        .map(|p| workspace.recompose_main_vs_with_patch(p))
                });
                let (t, th, sm, fb) = crate::ffi::ffi_collab_dispatch::extract_fallback_submission(
                    &summary.final_reply,
                    &header_code,
                    &model_label,
                );
                (
                    t,
                    th,
                    sm,
                    patch_code.unwrap_or(fb),
                    get_session_tool_trace(),
                )
            };
            let proposed_patches = if summary.proposed_patches.is_empty() {
                workspace.staged_patches.clone()
            } else {
                summary.proposed_patches
            };
            DeveloperAgentResponse {
                status: String::from("success"),
                backend: model_label,
                text,
                thought,
                diagnostics: compile(&code).diagnostics,
                code,
                summary: summary_badge,
                bpm,
                root: root.to_string(),
                scale: scale.to_string(),
                tools_called,
                proposed_patches,
                stream_events,
                stream_frames,
                error: None,
            }
        }
        Err(err) => {
            let is_cancelled = err.to_ascii_lowercase().contains("cancel");
            DeveloperAgentResponse {
                status: if is_cancelled {
                    String::from("cancelled")
                } else {
                    String::from("error")
                },
                backend: if is_cancelled {
                    model_label
                } else {
                    String::from("agy-bridge (ERROR)")
                },
                text: if is_cancelled {
                    String::from("Agent turn cancelled.")
                } else {
                    format!("agy-bridge LLM Error: {err}")
                },
                thought: String::new(),
                code: workspace.recompose_main_vs(),
                summary: if is_cancelled {
                    String::from("Cancelled")
                } else {
                    String::from("Co-Producer Error")
                },
                bpm,
                root: root.to_string(),
                scale: scale.to_string(),
                tools_called: get_session_tool_trace(),
                diagnostics: Vec::new(),
                proposed_patches: Vec::new(),
                stream_events,
                stream_frames,
                error: Some(err),
            }
        }
    }
}
