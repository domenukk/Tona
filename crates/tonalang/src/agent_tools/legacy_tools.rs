use super::{
    AgentCompositionSubmission, AgentTaskMode, AudioRuntime, CompileTonalangReport,
    DeveloperAgentResponse, InspectStudioGraphReport, InspectedGraphConnection, InspectedGraphNode,
    LintMixTopologyReport, RenderAbAuditionDiffReport, SEVERITY_ERROR, ScaleNotesReport,
    SearchDspModulesReport, SessionBoundTool, StudioWorkspaceState, SurgicalEditParamReport,
    SurgicalEditTrackReport, ToolError, ToolRegistry, WorkspaceToolSessionHandle,
    active_workspace_session, compile, compute_scale_notes_vec, extract_document_lens,
    get_session_submission, get_session_tool_trace, lint_mix_topology_findings, llm_tool,
    module_registry, push_tool_trace, query_dsp_modules_typed, to_tool_json,
};

// ─── Legacy 9 #[llm_tool] Agent Tools & Direct Execution Helpers ────────────

#[must_use]
pub fn run_search_dsp_modules(query: String) -> SearchDspModulesReport {
    let matches = query_dsp_modules_typed(&query);
    push_tool_trace(
        "search_dsp_modules",
        "ok",
        format!("query='{query}' ({} matches)", matches.len()),
    );
    let total_registered_modules = module_registry().get_registered_modules().len();
    let matches_count = matches.len();
    let matches: Vec<_> = matches.into_iter().take(35).collect();
    SearchDspModulesReport {
        query,
        total_registered_modules,
        matches_count,
        matches,
    }
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_search_dsp_modules(query: String) -> Result<String, ToolError> {
    to_tool_json(&run_search_dsp_modules(query))
}

/// Search live DSP modules in ModuleRegistry by `query` keyword and return module names, categories, inputs, outputs, and parameter aliases.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn search_dsp_modules(
    /// Search keyword (e.g. "synth", "filter", "reverb", "delay", "drum", "eq", "compressor", or "all")
    query: String,
) -> Result<SearchDspModulesReport, ToolError> {
    Ok(run_search_dsp_modules(query))
}

#[must_use]
pub fn run_inspect_studio_graph(code: String) -> InspectStudioGraphReport {
    let res = compile(&code);
    let (nodes_count, connections_count) = res
        .graph
        .as_ref()
        .map_or((0, 0), |g| (g.nodes.len(), g.connections.len()));
    push_tool_trace(
        "inspect_studio_graph",
        "ok",
        format!("{nodes_count} nodes, {connections_count} connections"),
    );
    let nodes = res.graph.as_ref().map_or_else(Vec::new, |g| {
        g.nodes
            .iter()
            .map(|(id, n)| InspectedGraphNode {
                id: id.clone(),
                module_type: n.module_type.clone(),
                params: n
                    .params
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            })
            .collect()
    });
    let connections = res.graph.as_ref().map_or_else(Vec::new, |g| {
        g.connections
            .iter()
            .map(|c| InspectedGraphConnection {
                from: c.source_id.clone(),
                to: c.target_id.clone(),
                is_modulation: c.is_modulation,
                target_param: c.target_param.clone(),
            })
            .collect()
    });
    InspectStudioGraphReport {
        nodes_count,
        connections_count,
        nodes,
        connections,
        diagnostics: res.diagnostics,
    }
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_inspect_studio_graph(code: String) -> Result<String, ToolError> {
    to_tool_json(&run_inspect_studio_graph(code))
}

/// Parse and inspect Tona `code` AST and compiled audio graph nodes, parameters, routing connections, and diagnostics.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn inspect_studio_graph(
    /// Current `Tona` source code to parse and inspect
    code: String,
) -> Result<InspectStudioGraphReport, ToolError> {
    Ok(run_inspect_studio_graph(code))
}

#[must_use]
pub fn run_get_scale_notes(root: String, scale: String, octave: i32) -> ScaleNotesReport {
    let notes = compute_scale_notes_vec(&root, &scale, octave);
    let bass_notes_octave_2 = compute_scale_notes_vec(&root, &scale, 2);
    push_tool_trace(
        "get_scale_notes",
        "ok",
        format!("{root} {scale} oct={octave}"),
    );
    let melody_array_syntax = format!("[{}]", notes.join(" "));
    ScaleNotesReport {
        root,
        scale,
        octave,
        notes,
        bass_notes_octave_2,
        melody_array_syntax,
    }
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_get_scale_notes(root: String, scale: String, octave: i32) -> Result<String, ToolError> {
    to_tool_json(&run_get_scale_notes(root, scale, octave))
}

/// Compute diatonic scale notes, bass pitches, and melody array syntax for `root` note, `scale` mode, and target `octave`.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn get_scale_notes(
    /// Root note name (e.g. "C", "F#", "Eb", "Bb")
    root: String,
    /// Scale name (e.g. "minor", "major", "dorian", "phrygian", "lydian", "mixolydian")
    scale: String,
    /// Target octave (e.g. 4 for leads/chords, 2 for bass)
    octave: i32,
) -> Result<ScaleNotesReport, ToolError> {
    Ok(run_get_scale_notes(root, scale, octave))
}

#[must_use]
pub fn run_lint_mix_topology(code: String) -> LintMixTopologyReport {
    let findings = lint_mix_topology_findings(&code);
    push_tool_trace(
        "lint_mix_topology",
        "ok",
        format!("{} findings", findings.len()),
    );
    LintMixTopologyReport {
        findings_count: findings.len(),
        findings,
    }
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_lint_mix_topology(code: String) -> Result<String, ToolError> {
    to_tool_json(&run_lint_mix_topology(code))
}

/// Lint Tona `code` for mix topology issues, lowpass cutoff inversions, unkeyed sidechains, and unrouted instruments.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn lint_mix_topology(
    /// `Tona` source code to analyze
    code: String,
) -> Result<LintMixTopologyReport, ToolError> {
    Ok(run_lint_mix_topology(code))
}

#[must_use]
pub fn run_compile_tonalang(code: String) -> CompileTonalangReport {
    let res = compile(&code);
    let errors_count = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .count();
    let status = if errors_count == 0 { "valid" } else { "error" };
    let detail = format!(
        "{} diagnostics ({} errors)",
        res.diagnostics.len(),
        errors_count
    );
    push_tool_trace("compile_tonalang", status, detail);
    let (nodes_count, connections_count) = res
        .graph
        .as_ref()
        .map_or((0, 0), |g| (g.nodes.len(), g.connections.len()));
    CompileTonalangReport {
        status: status.to_string(),
        errors_count,
        diagnostics: res.diagnostics,
        nodes_count,
        connections_count,
    }
}

/// # Errors
/// Returns a [`ToolError`] if JSON serialization fails.
pub fn exec_compile_tonalang(code: String) -> Result<String, ToolError> {
    to_tool_json(&run_compile_tonalang(code))
}

/// Compile candidate Tona `code` and return AST diagnostics, node counts, and routing verification.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn compile_tonalang(
    /// Candidate `Tona` code to compile and verify
    code: String,
) -> Result<CompileTonalangReport, ToolError> {
    Ok(run_compile_tonalang(code))
}

/// # Errors
/// Returns a [`ToolError`] if the target parameter is not found or byte-span scrub fails.
pub fn run_surgical_edit_param(
    code: String,
    target_node: String,
    param_name: String,
    new_value: f64,
    unit: Option<String>,
) -> Result<SurgicalEditParamReport, ToolError> {
    let lens = extract_document_lens(&code);
    let matched = lens
        .in_code_values
        .iter()
        .find(|v| {
            v.owner_id.eq_ignore_ascii_case(&target_node)
                && v.param_name.eq_ignore_ascii_case(&param_name)
        })
        .or_else(|| {
            lens.in_code_values
                .iter()
                .find(|v| v.param_name.eq_ignore_ascii_case(&param_name))
        })
        .ok_or_else(|| {
            ToolError::new(format!(
                "Parameter '{param_name}' on '{target_node}' not found in in-code value lenses"
            ))
        })?;
    let eff_unit = unit.as_deref().or(matched.unit.as_deref());
    let ed = crate::lens::apply_value_scrub(
        &code,
        matched.span.start_byte,
        matched.span.end_byte,
        new_value,
        eff_unit,
    )
    .map_err(ToolError::new)?;
    push_tool_trace(
        "surgical_edit_param",
        "ok",
        format!("{target_node}.{param_name}={new_value}"),
    );
    Ok(SurgicalEditParamReport {
        status: "ok".to_string(),
        target_node,
        param_name,
        new_value,
        edit_start_byte: ed.edit_start_byte,
        edit_end_byte: ed.edit_end_byte,
        replacement_text: ed.replacement_text,
        new_source: ed.new_source,
        diagnostics: ed.diagnostics,
    })
}

/// # Errors
/// Returns a [`ToolError`] if the target parameter is not found or byte-span scrub fails.
pub fn exec_surgical_edit_param(
    code: String,
    target_node: String,
    param_name: String,
    new_value: f64,
    unit: Option<String>,
) -> Result<String, ToolError> {
    run_surgical_edit_param(code, target_node, param_name, new_value, unit)
        .and_then(|r| to_tool_json(&r))
}

/// Surgically update `param_name` on `target_node` in Tona `code` to `new_value` with optional `unit` using exact AST byte-span replacement.
#[llm_tool(effect = "mutating", provenance = "workspace_local", sanitize)]
pub async fn surgical_edit_param(
    /// Current `Tona` source code to edit
    code: String,
    /// Target instrument, effect node, or `"global"` scope identifier
    target_node: String,
    /// Parameter name to update (e.g. `"cutoff"`, `"res"`, `"bpm"`)
    param_name: String,
    /// New numeric value for the parameter
    new_value: f64,
    /// Optional unit suffix (e.g. `"hz"`, `"ms"`, `"db"`, `"bars"`)
    unit: Option<String>,
) -> Result<SurgicalEditParamReport, ToolError> {
    run_surgical_edit_param(code, target_node, param_name, new_value, unit)
}

/// # Errors
/// Returns a [`ToolError`] if no inspection tool was called first or `code` fails compilation.
pub fn exec_submit_composition(
    summary: String,
    thought: String,
    explanation: String,
    code: String,
) -> Result<String, ToolError> {
    if get_session_tool_trace().is_empty() {
        return Err(ToolError::new(
            "REJECTED: You MUST call at least one inspection or theory tool (`inspect_studio_graph`, `search_dsp_modules`, `get_scale_notes`, `lint_mix_topology`, `surgical_edit_param`, or `compile_tonalang`) BEFORE calling `submit_composition`!",
        ));
    }
    let canonical_code = code
        .replace("-> master", "-> out")
        .replace("> master", "> out");
    let res = compile(&canonical_code);
    let error_diags: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| format!("Line {}: {}", d.line, d.message))
        .collect();
    if !error_diags.is_empty() {
        return Err(ToolError::new(format!(
            "SYNTAX ERROR: Your submitted Tona code failed compilation:\n{}\nPlease fix these syntax errors and call `submit_composition` again.",
            error_diags.join("\n")
        )));
    }
    push_tool_trace("submit_composition", "ok", format!("summary='{summary}'"));
    let session = active_workspace_session();
    session.set_submission(Some(AgentCompositionSubmission {
        summary: summary.clone(),
        thought,
        text: explanation,
        code: canonical_code,
        tools_called: session.tool_trace(),
    }));
    Ok(format!(
        "Composition '{summary}' verified (0 syntax errors) and recorded."
    ))
}

/// Submit verified Tona `code` with badge `summary`, engineering `thought`, and user-facing `explanation` after zero-error compilation.
#[llm_tool(
    effect = "mutating",
    provenance = "workspace_local",
    sanitize,
    response = r#"
---
params:
  - message = untrusted str
---
{{ message }}
"#
)]
pub async fn submit_composition(
    /// Short 3-6 word badge summary of the composition update (e.g. "Acid Bass & Sidechain")
    summary: String,
    /// Musical and DSP engineering reasoning explaining the sound design choices
    thought: String,
    /// User-facing markdown explanation of what was added or improved
    explanation: String,
    /// Complete, valid `Tona` source code using `out` as the terminal output bus
    code: String,
) -> Result<SubmitCompositionResponse, ToolError> {
    exec_submit_composition(summary, thought, explanation, code)
        .map(|message| SubmitCompositionResponse { message })
}

/// # Errors
/// Returns a [`ToolError`] if the byte span is invalid or replacement fails.
pub fn run_surgical_edit_track(
    relative_path: String,
    track_source: String,
    start_byte: usize,
    end_byte: usize,
    replacement_text: String,
) -> Result<SurgicalEditTrackReport, ToolError> {
    let ed = crate::lens::apply_surgical_replacement(
        &track_source,
        start_byte,
        end_byte,
        replacement_text,
    )
    .map_err(ToolError::new)?;
    push_tool_trace(
        "surgical_edit_track",
        "ok",
        format!("{relative_path} [{start_byte}..{end_byte}]"),
    );
    Ok(SurgicalEditTrackReport {
        status: "ok".to_string(),
        relative_path,
        edit_start_byte: ed.edit_start_byte,
        edit_end_byte: ed.edit_end_byte,
        replacement_text: ed.replacement_text,
        new_source: ed.new_source,
        diagnostics: ed.diagnostics,
    })
}

/// # Errors
/// Returns a [`ToolError`] if the byte span is invalid or replacement fails.
pub fn exec_surgical_edit_track(
    relative_path: String,
    track_source: String,
    start_byte: usize,
    end_byte: usize,
    replacement_text: String,
) -> Result<String, ToolError> {
    run_surgical_edit_track(
        relative_path,
        track_source,
        start_byte,
        end_byte,
        replacement_text,
    )
    .and_then(|r| to_tool_json(&r))
}

/// Surgically replace byte span `start_byte` to `end_byte` in `track_source` on `relative_path` with `replacement_text`.
#[llm_tool(effect = "mutating", provenance = "workspace_local", sanitize)]
pub async fn surgical_edit_track(
    /// Relative track file path (e.g. "tracks/02_bass.tona")
    relative_path: String,
    /// Current track Tona source code
    track_source: String,
    /// Inclusive start byte offset
    start_byte: usize,
    /// Exclusive end byte offset
    end_byte: usize,
    /// Replacement Tona text snippet
    replacement_text: String,
) -> Result<SurgicalEditTrackReport, ToolError> {
    run_surgical_edit_track(
        relative_path,
        track_source,
        start_byte,
        end_byte,
        replacement_text,
    )
}

/// # Errors
/// Returns a [`ToolError`] if either `before_source` or `after_source` fails to compile.
pub fn run_render_ab_audition_diff(
    before_source: String,
    after_source: String,
    start_beat: f64,
) -> Result<RenderAbAuditionDiffReport, ToolError> {
    let g_before = compile(&before_source)
        .graph
        .ok_or_else(|| ToolError::new("Failed to compile before_source"))?;
    let g_after = compile(&after_source)
        .graph
        .ok_or_else(|| ToolError::new("Failed to compile after_source"))?;
    let sr = 22_050.0_f32;
    let frames =
        (((8.0 * 60.0 / g_before.bpm.max(20.0)) * f64::from(sr)).round() as usize).max(256);
    let render_rms = |graph| {
        let mut rt = AudioRuntime::new(sr);
        rt.enable_spectrum = false;
        rt.load_graph(graph, false);
        rt.play();
        let (l, r) = rt.render_cue_solo_block(start_beat.max(0.0), frames);
        ((l.iter()
            .zip(&r)
            .map(|(&x, &y)| f64::from(x) * f64::from(x) + f64::from(y) * f64::from(y))
            .sum::<f64>()
            / ((l.len() * 2).max(1) as f64))
            .sqrt()) as f32
    };
    let (rms_before, rms_after) = (render_rms(g_before), render_rms(g_after));
    push_tool_trace(
        "render_ab_audition_diff",
        "ok",
        format!("beat={start_beat:.1} rms={rms_before:.4}->{rms_after:.4}"),
    );
    Ok(RenderAbAuditionDiffReport {
        status: "ok".to_string(),
        start_beat,
        frames,
        rms_before,
        rms_after,
    })
}

/// # Errors
/// Returns a [`ToolError`] if either `before_source` or `after_source` fails to compile.
pub fn exec_render_ab_audition_diff(
    before_source: String,
    after_source: String,
    start_beat: f64,
) -> Result<String, ToolError> {
    run_render_ab_audition_diff(before_source, after_source, start_beat)
        .and_then(|r| to_tool_json(&r))
}

/// Render 2-bar Cue-Bus A/B audio audition diff between `before_source` and `after_source` starting at `start_beat`.
#[llm_tool(effect = "mutating", provenance = "workspace_local", sanitize)]
pub async fn render_ab_audition_diff(
    /// Original Tona source code before edit
    before_source: String,
    /// Modified Tona source code after edit
    after_source: String,
    /// Start beat for the 2-bar warm Cue-Bus audition window
    start_beat: f64,
) -> Result<RenderAbAuditionDiffReport, ToolError> {
    run_render_ab_audition_diff(before_source, after_source, start_beat)
}

/// Creates a legacy 9-tool registry bound to an isolated [`WorkspaceToolSessionHandle`] (`M7.2`).
#[must_use]
pub fn create_tonalang_tool_registry_for_session(
    session: WorkspaceToolSessionHandle,
) -> ToolRegistry {
    ToolRegistry::new()
        .with_tool(SessionBoundTool::new(SearchDspModules, session.clone()))
        .with_tool(SessionBoundTool::new(InspectStudioGraph, session.clone()))
        .with_tool(SessionBoundTool::new(GetScaleNotes, session.clone()))
        .with_tool(SessionBoundTool::new(LintMixTopology, session.clone()))
        .with_tool(SessionBoundTool::new(CompileTonalang, session.clone()))
        .with_tool(SessionBoundTool::new(SurgicalEditParam, session.clone()))
        .with_tool(SessionBoundTool::new(SurgicalEditTrack, session.clone()))
        .with_tool(SessionBoundTool::new(RenderAbAuditionDiff, session.clone()))
        .with_tool(SessionBoundTool::new(SubmitComposition, session))
}

#[must_use]
pub fn create_tonalang_tool_registry() -> ToolRegistry {
    create_tonalang_tool_registry_for_session(active_workspace_session())
}

/// Executes the production Co-Producer agent via the real-time streaming session (`M7.2` / `M7.3`).
#[must_use]
pub fn execute_developer_agent(
    prompt: &str,
    current_code: &str,
    bpm: f64,
    root: &str,
    scale: &str,
) -> DeveloperAgentResponse {
    execute_developer_agent_streaming(prompt, current_code, bpm, root, scale, |_| {})
}

/// Executes the production Co-Producer streaming session and forwards events to `on_event` (`M7.3`).
#[must_use]
pub fn execute_developer_agent_streaming<F>(
    prompt: &str,
    current_code: &str,
    bpm: f64,
    root: &str,
    scale: &str,
    on_event: F,
) -> DeveloperAgentResponse
where
    F: FnMut(&crate::agent_bootstrap::AgentStreamEvent),
{
    execute_developer_agent_streaming_with_mode(
        prompt,
        current_code,
        bpm,
        root,
        scale,
        AgentTaskMode::Compose,
        on_event,
    )
}

/// Executes the production Co-Producer streaming session in `task_mode`, preserving any multi-file
/// [`StudioWorkspaceState`] (`tracks/*.tona` + `rev`) bound on the active session handle.
#[must_use]
pub fn execute_developer_agent_streaming_with_mode<F>(
    prompt: &str,
    current_code: &str,
    bpm: f64,
    root: &str,
    scale: &str,
    task_mode: AgentTaskMode,
    mut on_event: F,
) -> DeveloperAgentResponse
where
    F: FnMut(&crate::agent_bootstrap::AgentStreamEvent),
{
    let caller_session = active_workspace_session();
    caller_session.reset_trace_and_submission();
    let existing_ws = caller_session.workspace();

    let header_code = if current_code.trim().is_empty() {
        existing_ws
            .files
            .get("main.tona")
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                format!(
                    r#"bpm: {bpm}
root: {root}
scale: #{scale}
"#
                )
            })
    } else {
        current_code.to_string()
    };

    let preserve_existing = current_code.trim().is_empty()
        || existing_ws
            .files
            .get("main.tona")
            .is_some_and(|m| m.trim() == header_code.trim());

    let mut workspace = if preserve_existing {
        let mut ws = existing_ws;
        ws.files
            .insert(String::from("main.tona"), header_code.clone());
        ws.staged_patches.clear();
        ws
    } else {
        StudioWorkspaceState::new(header_code.clone(), 1)
    };
    let initial_rev = workspace.rev;
    caller_session.set_workspace(workspace.clone());

    let turn_id = "turn-live-coproducer".to_string();
    let (mut stream_events, mut stream_frames) = (Vec::new(), Vec::new());
    let live_res = crate::agent_bootstrap::run_live_agy_bridge_streaming_session(
        &mut workspace,
        &turn_id,
        prompt,
        task_mode,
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
    caller_session.set_workspace(workspace.clone());
    super::sync_thread_workspace_session(&caller_session);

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
                let (t, th, sm, fb) =
                    extract_fallback_submission(&summary.final_reply, &header_code, "streaming");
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
                status: "success".to_string(),
                backend: "agy-bridge (streaming)".to_string(),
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
        Err(err) => DeveloperAgentResponse {
            status: "error".to_string(),
            backend: "agy-bridge (ERROR)".to_string(),
            text: format!("agy-bridge LLM Error: {err}"),
            thought: String::new(),
            code: workspace.recompose_main_vs(),
            summary: "Co-Producer Error".to_string(),
            bpm,
            root: root.to_string(),
            scale: scale.to_string(),
            tools_called: get_session_tool_trace(),
            diagnostics: Vec::new(),
            proposed_patches: Vec::new(),
            stream_events,
            stream_frames,
            error: Some(err),
        },
    }
}

use crate::ffi::ffi_collab_dispatch::extract_fallback_submission;
