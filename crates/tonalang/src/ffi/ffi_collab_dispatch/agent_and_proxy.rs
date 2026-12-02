//! Co-Producer Agent turn orchestration and LLM endpoint/model discovery.

use super::{StudioBridgeResponse, StudioInnerState};

fn build_agent_workspace_state(
    state: &StudioInnerState,
    effective_source: &str,
    has_override: bool,
) -> crate::agent_tools::StudioWorkspaceState {
    let existing = crate::agent_tools::get_active_workspace_state();
    let existing_matches = existing
        .files
        .get("main.tona")
        .is_some_and(|m| m.trim() == effective_source.trim());
    let effective_rev = if existing_matches {
        state.revision.max(existing.rev)
    } else {
        state.revision
    };

    if !has_override && existing_matches && existing.files.len() > 1 {
        let mut preserved = existing;
        preserved.rev = effective_rev.max(1);
        return preserved;
    }
    if !crate::workspace::discover_tracks_from_main_imports(effective_source).is_empty() {
        let mut built =
            crate::agent_tools::StudioWorkspaceState::new(effective_source, effective_rev);
        for (tid, track_src) in &state.workspace.track_sources {
            let rel = if tid.starts_with("tracks/") {
                tid.clone()
            } else {
                format!("tracks/{tid}.tona")
            };
            built = built.with_file(rel, track_src.clone());
        }
        return built;
    }
    match crate::workspace::lanes::explode_into_lane_files(effective_source) {
        Ok(lane_ws) if !lane_ws.lanes.is_empty() => {
            let mut built =
                crate::agent_tools::StudioWorkspaceState::new(effective_source, effective_rev);
            for lane in lane_ws.lanes {
                built = built.with_file(lane.path, lane.source);
            }
            built
        }
        Ok(_) => crate::agent_tools::StudioWorkspaceState::new(effective_source, effective_rev),
        Err(err) => {
            tracing::debug!(
                error = %err,
                "Failed to explode source into lane files for agent workspace; using monolithic main.tona"
            );
            crate::agent_tools::StudioWorkspaceState::new(effective_source, effective_rev)
        }
    }
}

pub fn handle_send_agent_prompt(
    state: &StudioInnerState,
    prompt: &str,
    source_override: Option<String>,
    config: &crate::agent_tools::CoProducerRunConfig,
) -> StudioBridgeResponse {
    let resolved_mode = config
        .task_mode
        .unwrap_or(crate::prompts::AgentTaskMode::Compose);
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return StudioBridgeResponse::AgentReply {
            mode: resolved_mode.as_str().to_string(),
            agent_status: String::from("error"),
            reply: String::from("Diagnostic error: Agent prompt cannot be empty."),
            proposed_code: None,
            proposed_patches: Vec::new(),
            tool_trace: Vec::new(),
            model: String::from("unconfigured"),
        };
    }

    let (formatted_turn, source_snapshot, bpm, root, scale) =
        crate::ffi_workspace_ext::prepare_coproducer_turn(state, trimmed);
    let has_override = source_override.is_some();
    let effective_source = source_override.unwrap_or(source_snapshot);
    let ws = build_agent_workspace_state(state, &effective_source, has_override);
    crate::agent_tools::set_active_workspace_state(ws);

    let has_explicit_overrides = config.endpoint_url.is_some()
        || config.model.is_some()
        || config.context_clip_id.is_some()
        || config.session_id.is_some()
        || config.request_id.is_some();

    let raw_reply = if has_explicit_overrides {
        let mut run_cfg = config.clone();
        run_cfg.task_mode = Some(resolved_mode);
        let resp = crate::agent_tools::execute_developer_agent_streaming_configured(
            &formatted_turn,
            &effective_source,
            bpm,
            &root,
            &scale,
            &run_cfg,
            |_| {},
        );
        StudioBridgeResponse::AgentReply {
            mode: resolved_mode.as_str().to_string(),
            agent_status: resp.status,
            reply: resp.text,
            proposed_code: Some(resp.code),
            proposed_patches: resp.proposed_patches,
            tool_trace: resp.tools_called,
            model: resp.backend,
        }
    } else {
        crate::ffi_workspace_ext::finish_coproducer_turn(
            resolved_mode,
            &formatted_turn,
            &effective_source,
            bpm,
            &root,
            &scale,
        )
    };

    match raw_reply {
        StudioBridgeResponse::AgentReply {
            mode,
            agent_status,
            reply,
            proposed_code,
            proposed_patches,
            tool_trace,
            model,
        } => {
            let is_err = agent_status.eq_ignore_ascii_case("error")
                || agent_status.eq_ignore_ascii_case("cancelled");
            let active_ws = crate::agent_tools::get_active_workspace_state();
            let resolved_patches = if proposed_patches.is_empty() {
                crate::agent_tools::get_staged_workspace_patches()
            } else {
                proposed_patches
            };
            let staged_recomposed = resolved_patches
                .last()
                .map(|p| active_ws.recompose_main_vs_with_patch(p));
            let baseline_main = active_ws.recompose_main_vs();
            let verified_code = if is_err {
                None
            } else {
                staged_recomposed.or_else(|| {
                    proposed_code.filter(|c| {
                        !c.trim().is_empty()
                            && c.trim() != effective_source.trim()
                            && c.trim() != baseline_main.trim()
                    })
                })
            };
            StudioBridgeResponse::AgentReply {
                mode,
                agent_status,
                reply,
                proposed_code: verified_code,
                proposed_patches: resolved_patches,
                tool_trace,
                model,
            }
        }
        other => other,
    }
}

pub fn handle_cancel_agent_prompt(
    state: &StudioInnerState,
    session_hash: Option<&str>,
    request_id: Option<&str>,
) -> StudioBridgeResponse {
    if let (Some(active), Some(requested)) = (
        state.active_session_hash.as_deref(),
        session_hash.map(str::trim).filter(|s| !s.is_empty()),
    ) && crate::collab::normalize_session_hash(active)
        != crate::collab::normalize_session_hash(requested)
    {
        return StudioBridgeResponse::Error {
            message: String::from(
                "Cross-session CancelCoProducerAgent rejected: session_hash does not match active session",
            ),
        };
    }
    let effective_sid = session_hash
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(state.active_session_hash.as_deref());
    let _cancelled = crate::agent_tools::cancel_coproducer_session(effective_sid, request_id);
    StudioBridgeResponse::AgentReply {
        mode: crate::prompts::AgentTaskMode::Compose.as_str().to_string(),
        agent_status: String::from("cancelled"),
        reply: String::from("Agent turn cancelled."),
        proposed_code: None,
        proposed_patches: Vec::new(),
        tool_trace: Vec::new(),
        model: String::from("cancelled"),
    }
}

/// Resolves the configured Co-Producer LLM endpoint URL without TCP port probing.
///
/// # Errors
///
/// Returns an error string if no endpoint is configured.
pub fn resolve_llm_endpoint() -> Result<String, String> {
    crate::agent_tools::try_resolve_llm_endpoint()
}

/// Resolves the configured Co-Producer LLM endpoint URL without TCP port probing (`candidate_ports` is unused).
///
/// # Errors
///
/// Returns an error string if no endpoint is configured.
pub fn resolve_llm_endpoint_with_ports(candidate_ports: &[u16]) -> Result<String, String> {
    crate::agent_tools::try_resolve_llm_endpoint_with_ports(candidate_ports)
}

/// Dynamically discovers available models from the configured LLM endpoint (`GET /v1/models`).
///
/// # Errors
///
/// Returns an error string if the endpoint URL is empty or unreachable, or if zero models are returned.
pub fn discover_models_from_proxy(endpoint_url: &str) -> Result<Vec<String>, String> {
    let trimmed = endpoint_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Configuration error: LLM endpoint URL is empty".to_string());
    }
    let models = crate::agent_tools::discover_llm_models(trimmed);
    if models.is_empty() {
        return Err(format!(
            "Configuration error: LLM endpoint '{trimmed}/v1/models' is unreachable or returned zero models. Verify TONA_LLM_ENDPOINT or OPENAI_BASE_URL."
        ));
    }
    Ok(models)
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct FallbackSubmissionJson {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thought: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    code: Option<String>,
}

fn extract_fenced_block<'a>(text: &'a str, fence_open: &str) -> Option<&'a str> {
    const FENCE_CLOSE: &str = "```";
    let start = text.find(fence_open)?;
    let after_open = &text[start + fence_open.len()..];
    if !after_open.is_empty() && !after_open.starts_with(|c: char| c.is_ascii_whitespace()) {
        return None;
    }
    let end = after_open.find(FENCE_CLOSE)?;
    Some(after_open[..end].trim())
}

#[must_use]
pub fn extract_fallback_submission(
    full_text: &str,
    current_code: &str,
    model_name: &str,
) -> (String, String, String, String) {
    const JSON_FENCE_OPEN: &str = "```json";
    const TONA_FENCE_OPEN: &str = "```tona";
    const TONALANG_FENCE_OPEN: &str = "```tonalang";

    let (mut r_text, mut r_thought, mut r_summary, mut code) = (
        full_text.to_string(),
        format!("Executed via agy-bridge ({model_name})"),
        "Live Co-Producer Update".to_string(),
        current_code.to_string(),
    );
    let mut raw = full_text.trim();
    if let Some(fenced_json) = extract_fenced_block(raw, JSON_FENCE_OPEN) {
        raw = fenced_json;
    } else if let (Some(fb), Some(lb)) = (raw.find('{'), raw.rfind('}'))
        && fb < lb
    {
        raw = &raw[fb..=lb];
    }
    match serde_json::from_str::<FallbackSubmissionJson>(raw) {
        Ok(p) => {
            r_text = p.text.unwrap_or(r_text);
            r_thought = p.thought.unwrap_or(r_thought);
            r_summary = p.summary.unwrap_or(r_summary);
            code = p.code.unwrap_or(code);
        }
        Err(err) => {
            tracing::debug!(
                error = %err,
                "Fallback agent response is not structured JSON; scanning for fenced tona block"
            );
            if let Some(fenced_code) = extract_fenced_block(full_text, TONA_FENCE_OPEN)
                .or_else(|| extract_fenced_block(full_text, TONALANG_FENCE_OPEN))
            {
                code = fenced_code.to_string();
            }
        }
    }
    if r_text.trim().is_empty() {
        r_text.clone_from(&r_summary);
    }
    (r_text, r_thought, r_summary, code)
}

#[cfg(test)]
mod tests {
    use super::extract_fallback_submission;

    #[test]
    fn extract_fallback_submission_preserves_master_routing_verbatim() {
        let (_, _, _, code) = extract_fallback_submission(
            r#"```tona
lead > master
```"#,
            "bpm: 120\n",
            "test-backend",
        );
        assert_eq!(code, "lead > master");
    }
}
