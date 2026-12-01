//! HTTP handlers for `/api/agent/chat`, `/api/agent/cancel`, `/api/agent/status`,
//! `/api/agent/lint`, and strict multi-header/body `SharedRoomAgentPolicy` resolution.

use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};

use axum::{http::HeaderMap, response::Response};
use tonalang::{
    agent_tools::{
        SharedRoomAgentPolicy, StudioWorkspaceState, sanitize_http_client_agent_endpoint,
        with_proposal_only_workspace_tools,
    },
    collab::{CollabSessionManager, SessionRole},
    prompts::AgentTaskMode,
    server_hardening::{
        BlobQuotaConfig, DEFAULT_SERVER_SESSION_ID, STATUS_FORBIDDEN, ServerSessionSlot,
        SessionInstanceRegistry, with_server_plugin_sandbox,
    },
};

use super::{
    AGENT_CONFIG_REQUIRED_GUIDANCE, AGENT_STATUS_TOOLS, AgentCancelHttpRequest,
    AgentChatHttpRequest, AgentLintHttpRequest, AgentLintHttpResponse, AgentStatusResponse,
    CustomAgentEndpointPolicy, ServerSimpleErrorResponse, ServerStatusErrorResponse, StringOrU64,
    extract_command_session_probe, extract_request_session_id, header_str, json_response,
    non_empty_trimmed, raw_json_response, try_parse_json_dto,
};

pub const HEADER_X_TONA_AGENT_ROOM_POLICY: &str = "X-Tona-Agent-Room-Policy";
pub const HEADER_X_TONA_PEER_ID: &str = "X-Tona-Peer-Id";

static NEXT_HTTP_AGENT_TURN_SEQ: AtomicU64 = AtomicU64::new(1);

pub struct AgentHttpContext<'a> {
    pub collab_manager: &'a CollabSessionManager,
    pub session_registry: &'a SessionInstanceRegistry,
    pub endpoint_policy: CustomAgentEndpointPolicy,
    pub blob_quota: BlobQuotaConfig,
}

#[derive(serde::Serialize)]
struct AgentConfigRequiredHttpResponse<'a> {
    status: &'static str,
    agent_status: &'static str,
    config_required: bool,
    is_error: bool,
    mode: &'a str,
    model: &'static str,
    backend: &'static str,
    reply: &'static str,
    agent_reply: &'static str,
    text: &'static str,
    proposed_patches: &'static [()],
    tool_trace: &'static [()],
}

#[derive(serde::Serialize)]
struct AgentCancelHttpResponse<'a> {
    status: &'static str,
    cancelled: bool,
    session_id: &'a str,
    request_id: Option<&'a str>,
}

/// Appends `peer_id=<X-Tona-Peer-Id>` to `query` when the header is present and `query` does not
/// already carry a `peer_id=` parameter so `resolve_http_effective_role` inspects registered roles.
#[must_use]
pub fn query_with_header_peer_id<'a>(headers: &HeaderMap, query: &'a str) -> Cow<'a, str> {
    let Some(hdr_peer) = header_str(headers, HEADER_X_TONA_PEER_ID) else {
        return Cow::Borrowed(query);
    };
    let clean_q = query.strip_prefix('?').unwrap_or(query);
    let already_has_peer = clean_q.split('&').any(|pair| {
        pair.split_once('=')
            .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("peer_id"))
    });
    if already_has_peer {
        return Cow::Borrowed(query);
    }
    if clean_q.is_empty() {
        Cow::Owned(format!("peer_id={hdr_peer}"))
    } else {
        Cow::Owned(format!("{clean_q}&peer_id={hdr_peer}"))
    }
}

/// Resolves the effective [`SharedRoomAgentPolicy`] across persisted session policy, ALL
/// `X-Tona-Agent-Room-Policy` header values (including comma-folded duplicates), and ALL JSON
/// body `agent_room_policy` values, applying the strictest policy (`Disabled > OwnerOnly > Everyone`).
///
/// # Errors
/// Returns an error string when any header or body policy value is non-ASCII or unrecognized.
pub fn resolve_effective_agent_room_policy(
    collab_manager: &CollabSessionManager,
    session_id: &str,
    headers: &HeaderMap,
    body_policies: &[String],
    has_invalid_body_policy: bool,
) -> Result<SharedRoomAgentPolicy, String> {
    if has_invalid_body_policy {
        return Err(String::from(
            "Invalid agent_room_policy value in request body (expected 'everyone', 'owner_only', or 'disabled')",
        ));
    }
    let mut policy = collab_manager.session_agent_room_policy(session_id);
    for raw_hdr_val in headers.get_all(HEADER_X_TONA_AGENT_ROOM_POLICY) {
        let hdr_str = raw_hdr_val.to_str().map_err(|err| {
            tracing::debug!(error = %err, "Rejected non-ASCII X-Tona-Agent-Room-Policy header");
            String::from("Invalid non-ASCII X-Tona-Agent-Room-Policy header")
        })?;
        for part in hdr_str.split(',') {
            policy = policy.stricter(SharedRoomAgentPolicy::parse_str(part)?);
        }
    }
    for raw_body in body_policies {
        policy = policy.stricter(SharedRoomAgentPolicy::parse_str(raw_body)?);
    }
    Ok(policy)
}

pub(super) fn build_workspace_state_with_files(
    main_code: &str,
    revision: u64,
    workspace_files: &BTreeMap<String, String>,
) -> StudioWorkspaceState {
    let mut ws = StudioWorkspaceState::new(main_code.to_string(), revision.max(1));
    for (k, v) in workspace_files {
        if k != "main.tona" {
            ws = ws.with_file(k.clone(), v.clone());
        }
    }
    ws
}

pub(super) fn sync_explicit_main_code_to_slot(
    slot: &ServerSessionSlot,
    collab_manager: &CollabSessionManager,
    explicit_code: &str,
    label: &str,
) {
    let prev_ws = slot.tool_session.workspace();
    let has_imports =
        !tonalang::workspace::discover_tracks_from_main_imports(explicit_code).is_empty();
    let track_sources: BTreeMap<String, String> = if has_imports {
        prev_ws
            .files
            .iter()
            .filter_map(|(k, v)| {
                k.strip_prefix("tracks/")
                    .and_then(|rest| {
                        rest.strip_suffix(".tona")
                            .or_else(|| rest.strip_suffix(".vs"))
                    })
                    .map(|stem| (stem.to_string(), v.clone()))
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    let cmd = if track_sources.is_empty() {
        tonalang::ffi::StudioBridgeRequest::LoadScript {
            code: explicit_code.to_string(),
            quantized: true,
        }
    } else {
        tonalang::ffi::StudioBridgeRequest::LoadWorkspaceFiles {
            master_source: explicit_code.to_string(),
            track_sources,
        }
    };
    let (authoritative_code, revision, mut next_files) =
        match with_server_plugin_sandbox(|| slot.studio_instance.execute_command(cmd)) {
            tonalang::ffi::StudioBridgeResponse::DocumentUpdated {
                code,
                revision,
                workspace_files,
                ..
            } => (code, revision, workspace_files),
            tonalang::ffi::StudioBridgeResponse::WorkspaceUpdated {
                master_source,
                revision,
                workspace_files,
                ..
            } => (master_source, revision, workspace_files),
            tonalang::ffi::StudioBridgeResponse::Error { message } => {
                eprintln!("[tona_server] {label}: {message}");
                (
                    explicit_code.to_string(),
                    prev_ws.rev.saturating_add(1),
                    if has_imports {
                        prev_ws.files
                    } else {
                        BTreeMap::new()
                    },
                )
            }
            _ => (
                explicit_code.to_string(),
                prev_ws.rev.saturating_add(1),
                if has_imports {
                    prev_ws.files
                } else {
                    BTreeMap::new()
                },
            ),
        };
    next_files.insert(String::from("main.tona"), authoritative_code.clone());
    if let Err(err) = collab_manager.try_sync_authoritative_workspace_files(
        &slot.session_id,
        &authoritative_code,
        &next_files,
        label,
    ) {
        eprintln!("[tona_server] Failed to sync explicit source ({label}): {err}");
    }
    slot.tool_session
        .set_workspace(build_workspace_state_with_files(
            &authoritative_code,
            revision,
            &next_files,
        ));
    slot.record_synced_collab(collab_manager);
}

pub(super) fn sync_agent_workspace_mutation(
    slot: &ServerSessionSlot,
    collab_manager: &CollabSessionManager,
    prev_ws: &StudioWorkspaceState,
    updated_ws: &StudioWorkspaceState,
) {
    if updated_ws.files == prev_ws.files {
        return;
    }
    let Some(new_main) = updated_ws.files.get("main.tona").cloned() else {
        return;
    };
    let has_imports = !tonalang::workspace::discover_tracks_from_main_imports(&new_main).is_empty();
    let track_sources: BTreeMap<String, String> = if has_imports {
        updated_ws
            .files
            .iter()
            .filter_map(|(k, v)| {
                k.strip_prefix("tracks/")
                    .and_then(|rest| {
                        rest.strip_suffix(".tona")
                            .or_else(|| rest.strip_suffix(".vs"))
                    })
                    .map(|stem| (stem.to_string(), v.clone()))
            })
            .collect()
    } else {
        BTreeMap::new()
    };

    let cmd = if track_sources.is_empty() {
        tonalang::ffi::StudioBridgeRequest::LoadScript {
            code: new_main.clone(),
            quantized: true,
        }
    } else {
        tonalang::ffi::StudioBridgeRequest::LoadWorkspaceFiles {
            master_source: new_main.clone(),
            track_sources,
        }
    };
    let (authoritative_code, mut authoritative_files) =
        match with_server_plugin_sandbox(|| slot.studio_instance.execute_command(cmd)) {
            tonalang::ffi::StudioBridgeResponse::DocumentUpdated {
                code,
                workspace_files,
                ..
            } => (code, workspace_files),
            tonalang::ffi::StudioBridgeResponse::WorkspaceUpdated {
                master_source,
                workspace_files,
                ..
            } => (master_source, workspace_files),
            tonalang::ffi::StudioBridgeResponse::Error { message } => {
                eprintln!("[tona_server] Agent chat studio sync warning: {message}");
                (
                    new_main,
                    if has_imports {
                        updated_ws.files.clone()
                    } else {
                        BTreeMap::new()
                    },
                )
            }
            _ => (
                new_main,
                if has_imports {
                    updated_ws.files.clone()
                } else {
                    BTreeMap::new()
                },
            ),
        };
    authoritative_files.insert(String::from("main.tona"), authoritative_code.clone());
    if let Err(err) = collab_manager.try_sync_authoritative_workspace_files(
        &slot.session_id,
        &authoritative_code,
        &authoritative_files,
        "Agent chat workspace edit",
    ) {
        eprintln!("[tona_server] Failed to sync agent edit to collab_manager: {err}");
    }
    slot.record_synced_collab(collab_manager);
}

fn parse_agent_task_mode_opt(raw_mode: Option<&str>) -> Option<AgentTaskMode> {
    let raw = non_empty_trimmed(raw_mode)?;
    let quoted = serde_json::to_string(&raw).map_err(|err| {
        tracing::debug!(error = %err, "Failed quoting agent task mode");
        err
    });
    let Ok(json_str) = quoted else {
        return None;
    };
    match serde_json::from_str::<AgentTaskMode>(&json_str) {
        Ok(mode) => Some(mode),
        Err(err) => {
            tracing::debug!(error = %err, "Ignoring unrecognized agent task mode");
            None
        }
    }
}

#[must_use]
pub fn handle_agent_chat(
    headers: &HeaderMap,
    query: &str,
    body: &str,
    ctx: &AgentHttpContext<'_>,
) -> Response {
    let probe = extract_command_session_probe(body);
    let Ok(dto) = serde_json::from_str::<AgentChatHttpRequest>(body) else {
        return json_response(
            &ServerSimpleErrorResponse {
                error: "Invalid request body",
            },
            400,
        );
    };
    let session_id = extract_request_session_id(headers, query, dto.session_id.as_deref());
    let target_sid = session_id.as_deref().unwrap_or(DEFAULT_SERVER_SESSION_ID);
    let effective_query = query_with_header_peer_id(headers, query);
    let rest_auth = tonalang::collab::ws::extract_collab_rest_auth_context(headers, false);
    let effective_role = match tonalang::collab::ws::resolve_http_effective_role(
        ctx.collab_manager,
        target_sid,
        &effective_query,
        body,
        &rest_auth,
    ) {
        Ok(role_opt) => role_opt,
        Err((status, err_json)) => return raw_json_response(err_json, status),
    };
    if let Some(role) = effective_role
        && !role.can_write_ast()
    {
        let msg = format!("Role {role:?} is not permitted to invoke AI Co-Producer");
        return json_response(
            &ServerStatusErrorResponse {
                status: "forbidden",
                message: &msg,
            },
            STATUS_FORBIDDEN,
        );
    }
    let mut body_policies = probe.agent_room_policies;
    if let Some(dto_pol) = non_empty_trimmed(dto.agent_room_policy.as_deref())
        && !body_policies.iter().any(|p| p == &dto_pol)
    {
        body_policies.push(dto_pol);
    }
    let room_policy = match resolve_effective_agent_room_policy(
        ctx.collab_manager,
        target_sid,
        headers,
        &body_policies,
        probe.has_invalid_agent_room_policy,
    ) {
        Ok(p) => p,
        Err(policy_err) => {
            return json_response(&ServerSimpleErrorResponse { error: &policy_err }, 400);
        }
    };
    match room_policy {
        SharedRoomAgentPolicy::Disabled => {
            return json_response(
                &ServerStatusErrorResponse {
                    status: "forbidden",
                    message: "AI Co-Producer is disabled by agent_room_policy",
                },
                STATUS_FORBIDDEN,
            );
        }
        SharedRoomAgentPolicy::OwnerOnly if effective_role != Some(SessionRole::Owner) => {
            return json_response(
                &ServerStatusErrorResponse {
                    status: "forbidden",
                    message: "AI Co-Producer is restricted to room Owner by agent_room_policy",
                },
                STATUS_FORBIDDEN,
            );
        }
        SharedRoomAgentPolicy::OwnerOnly | SharedRoomAgentPolicy::Everyone => {}
    }

    let allow_remote = ctx.endpoint_policy == CustomAgentEndpointPolicy::AllowRemote;
    let sanitized_endpoint =
        match sanitize_http_client_agent_endpoint(dto.endpoint_url.as_deref(), allow_remote) {
            Ok(ep) => ep,
            Err(ssrf_err) => {
                return json_response(&ServerSimpleErrorResponse { error: &ssrf_err }, 400);
            }
        };

    let pre_synced_slot = if let Some(ref explicit_code) = dto.code {
        let slot = match ctx
            .session_registry
            .get_or_create_slot(session_id.as_deref())
        {
            Ok(s) => s,
            Err(err) => {
                return json_response(&ServerSimpleErrorResponse { error: &err }, 500);
            }
        };
        sync_explicit_main_code_to_slot(
            &slot,
            ctx.collab_manager,
            explicit_code,
            "HTTP agent chat explicit code",
        );
        Some(slot)
    } else {
        None
    };

    let raw_mode =
        non_empty_trimmed(dto.mode.as_deref()).unwrap_or_else(|| String::from("Compose"));
    if sanitized_endpoint.is_none() && tonalang::agent_tools::try_resolve_llm_endpoint().is_err() {
        return json_response(
            &AgentConfigRequiredHttpResponse {
                status: "config_required",
                agent_status: "config_required",
                config_required: true,
                is_error: false,
                mode: &raw_mode,
                model: "unconfigured",
                backend: "unconfigured",
                reply: AGENT_CONFIG_REQUIRED_GUIDANCE,
                agent_reply: AGENT_CONFIG_REQUIRED_GUIDANCE,
                text: AGENT_CONFIG_REQUIRED_GUIDANCE,
                proposed_patches: &[],
                tool_trace: &[],
            },
            200,
        );
    }

    let slot = match pre_synced_slot {
        Some(s) => s,
        None => match ctx
            .session_registry
            .get_or_create_slot(session_id.as_deref())
        {
            Ok(s) => s,
            Err(err) => {
                return json_response(&ServerSimpleErrorResponse { error: &err }, 500);
            }
        },
    };

    let is_shared_room = dto.shared_room == Some(true)
        || ctx.collab_manager.is_shared_collab_room(&slot.session_id)
        || room_policy != SharedRoomAgentPolicy::Everyone;

    let prev_ws = slot.tool_session.workspace();
    let explicit_empty_code_str = dto.code.as_ref().filter(|s| s.trim().is_empty()).cloned();
    let prompt_owned = non_empty_trimmed(dto.prompt.as_deref()).or(dto.text);
    let prompt = prompt_owned.as_deref().unwrap_or("");
    let explicit_empty_code = explicit_empty_code_str.is_some();
    let code_owned = if explicit_empty_code {
        Some(String::new())
    } else {
        dto.code.or_else(|| prev_ws.files.get("main.tona").cloned())
    };
    let code = code_owned.as_deref().unwrap_or("");
    let bpm = dto.bpm.unwrap_or(120.0);
    let root = non_empty_trimmed(dto.root.as_deref()).unwrap_or_else(|| String::from("C"));
    let scale = non_empty_trimmed(dto.scale.as_deref()).unwrap_or_else(|| String::from("minor"));
    let seq = NEXT_HTTP_AGENT_TURN_SEQ.fetch_add(1, Ordering::Relaxed);
    let request_id = non_empty_trimmed(dto.request_id.as_deref())
        .unwrap_or_else(|| format!("turn-http-{}-{seq}", slot.session_id));
    let task_mode = parse_agent_task_mode_opt(Some(raw_mode.as_str()));
    let run_cfg = tonalang::agent_tools::CoProducerRunConfig {
        session_id: Some(slot.session_id.clone()),
        endpoint_url: sanitized_endpoint,
        model: non_empty_trimmed(dto.model.as_deref()),
        context_clip_id: dto
            .context_clip_id
            .and_then(StringOrU64::into_non_empty_string),
        task_mode,
        request_id: Some(request_id.clone()),
        replace_workspace_if_empty: explicit_empty_code,
    };

    tonalang::agent_tools::sync_thread_workspace_session(&slot.tool_session);
    let agent_resp = with_proposal_only_workspace_tools(is_shared_room, || {
        tonalang::agent_tools::execute_developer_agent_streaming_configured(
            prompt,
            code,
            bpm,
            &root,
            &scale,
            &run_cfg,
            |ev| {
                if let Err(e) =
                    ctx.collab_manager
                        .broadcast_agent_stream(&slot.session_id, &request_id, ev)
                {
                    eprintln!("[tona_server] Failed to broadcast agent stream event: {e}");
                }
            },
        )
    });
    if is_shared_room {
        // Proposal-only safety: preserve the shared room files untouched until a collaborator
        // explicitly reviews and clicks Apply on a proposed patch.
        let mut preserved = prev_ws;
        preserved
            .staged_patches
            .clone_from(&agent_resp.proposed_patches);
        slot.tool_session.set_workspace(preserved);
    } else {
        let mut updated_ws = tonalang::agent_tools::get_active_workspace_state();
        if let Some(empty_src) = explicit_empty_code_str
            && updated_ws.rev == prev_ws.rev
            && updated_ws.staged_patches.is_empty()
        {
            updated_ws
                .files
                .insert(String::from("main.tona"), empty_src);
        }
        slot.tool_session.set_workspace(updated_ws.clone());
        sync_agent_workspace_mutation(&slot, ctx.collab_manager, &prev_ws, &updated_ws);
    }

    let status_code = if agent_resp.status == "error" {
        502
    } else {
        200
    };
    json_response(&agent_resp, status_code)
}

#[must_use]
pub fn handle_agent_cancel(
    headers: &HeaderMap,
    query: &str,
    body: &str,
    collab_manager: &CollabSessionManager,
) -> Response {
    let parsed = try_parse_json_dto::<AgentCancelHttpRequest>(body);
    let body_sid = parsed.as_ref().and_then(|p| p.session_id.as_deref());
    let effective_session_id = extract_request_session_id(headers, query, body_sid)
        .unwrap_or_else(|| String::from(DEFAULT_SERVER_SESSION_ID));
    let effective_query = query_with_header_peer_id(headers, query);
    let rest_auth = tonalang::collab::ws::extract_collab_rest_auth_context(headers, false);
    let effective_role = match tonalang::collab::ws::resolve_http_effective_role(
        collab_manager,
        &effective_session_id,
        &effective_query,
        body,
        &rest_auth,
    ) {
        Ok(role_opt) => role_opt,
        Err((status, err_json)) => return raw_json_response(err_json, status),
    };
    if let Some(role) = effective_role
        && !role.can_write_ast()
    {
        let msg = format!("Role {role:?} is not permitted to cancel AI Co-Producer turns");
        return json_response(
            &ServerStatusErrorResponse {
                status: "forbidden",
                message: &msg,
            },
            STATUS_FORBIDDEN,
        );
    }
    let request_id = parsed
        .as_ref()
        .and_then(|p| non_empty_trimmed(p.request_id.as_deref()));
    let cancelled = tonalang::agent_tools::cancel_coproducer_session(
        Some(effective_session_id.as_str()),
        request_id.as_deref(),
    );
    if cancelled {
        let req_id = request_id.as_deref().unwrap_or("turn-cancelled");
        let cancel_ev = tonalang::agent_bootstrap::AgentStreamEvent::TurnError {
            message: String::from("Cancelled by user"),
        };
        if let Err(err) =
            collab_manager.broadcast_agent_stream(&effective_session_id, req_id, &cancel_ev)
        {
            tracing::debug!(error = %err, "Broadcast notice on /api/agent/cancel");
        }
    }
    json_response(
        &AgentCancelHttpResponse {
            status: "cancelled",
            cancelled,
            session_id: &effective_session_id,
            request_id: request_id.as_deref(),
        },
        200,
    )
}

#[must_use]
pub fn handle_agent_status() -> Response {
    let (llm_endpoint, models) = match tonalang::agent_tools::try_resolve_llm_endpoint() {
        Ok(endpoint_url) => {
            let discovered = tonalang::agent_tools::discover_llm_models(&endpoint_url);
            (Some(endpoint_url), discovered)
        }
        Err(err) => {
            tracing::debug!(error = %err, "No LLM endpoint configured for /api/agent/status");
            (None, Vec::new())
        }
    };
    json_response(
        &AgentStatusResponse {
            status: "ready",
            service: "Tona Developer Agent",
            backend: "agy-bridge",
            llm_endpoint,
            registered_dsp_modules: tonalang::module_registry().get_registered_modules().len(),
            models,
            tools: AGENT_STATUS_TOOLS,
        },
        200,
    )
}

#[must_use]
pub fn handle_agent_lint(body: &str) -> Response {
    let code =
        try_parse_json_dto::<AgentLintHttpRequest>(body).map_or_else(String::new, |dto| dto.code);
    let findings = tonalang::agent_tools::lint_mix_topology_findings(&code);
    json_response(&AgentLintHttpResponse { findings }, 200)
}
