//! Strongly-typed HTTP JSON request DTOs and domain enums for `tona-server` (`ML.82`).

use serde::{Deserialize, de::DeserializeOwned};

/// Tracks whether `static_dir` came from the default Flutter web path or an explicit `--static-dir` CLI flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticDirOrigin {
    Default,
    ExplicitCli,
}

/// Policy controlling whether HTTP `/api/agent/chat` honors non-loopback client `endpoint_url` overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomAgentEndpointPolicy {
    LoopbackOnly,
    AllowRemote,
}

/// Accepts either a JSON string or an unsigned integer for `context_clip_id` (`"clip_1"` or `99`).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum StringOrU64 {
    Text(String),
    Number(u64),
}

impl StringOrU64 {
    #[must_use]
    pub fn into_non_empty_string(self) -> Option<String> {
        match self {
            Self::Text(raw) => {
                let trimmed = raw.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            Self::Number(num) => Some(num.to_string()),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct TonaCompileHttpRequest {
    #[serde(default, alias = "source")]
    pub code: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct TonaRenderHttpRequest {
    #[serde(default, alias = "session_hash", alias = "s")]
    pub session_id: Option<String>,
    #[serde(default, alias = "source")]
    pub code: Option<String>,
    #[serde(default, alias = "duration_seconds", alias = "duration_secs")]
    pub duration: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct SampleUploadJsonRequest {
    #[serde(default, alias = "session_hash", alias = "s")]
    pub session_id: Option<String>,
    #[serde(default, alias = "file_name", alias = "filename")]
    pub name: Option<String>,
    #[serde(default)]
    pub bytes: Vec<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AgentLintHttpRequest {
    #[serde(default, alias = "source")]
    pub code: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct AgentChatHttpRequest {
    #[serde(default, alias = "session_hash", alias = "s")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default, alias = "source")]
    pub code: Option<String>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub scale: Option<String>,
    #[serde(default, alias = "turn_id")]
    pub request_id: Option<String>,
    #[serde(default, alias = "task_mode")]
    pub mode: Option<String>,
    #[serde(default, alias = "endpoint", alias = "agent_endpoint_url")]
    pub endpoint_url: Option<String>,
    #[serde(default, alias = "model_name")]
    pub model: Option<String>,
    #[serde(default)]
    pub context_clip_id: Option<StringOrU64>,
    #[serde(default)]
    pub agent_room_policy: Option<String>,
    #[serde(default)]
    pub shared_room: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AgentCancelHttpRequest {
    #[serde(default, alias = "session_hash", alias = "s")]
    pub session_id: Option<String>,
    #[serde(default, alias = "turn_id")]
    pub request_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct CommandSessionProbe {
    pub session_id: Option<String>,
    pub peer_id: Option<String>,
    pub has_op: bool,
    pub agent_room_policies: Vec<String>,
    pub has_invalid_agent_room_policy: bool,
}

/// Robust single-pass JSON probe extracting `session_id`, `peer_id`/`author`, `op` presence, and
/// ALL `agent_room_policy` fields independently so unrelated type mismatches (e.g. `"s": 123`) or
/// duplicate keys never silently drop `agent_room_policy` or session binding.
#[must_use]
pub fn extract_command_session_probe(body: &str) -> CommandSessionProbe {
    struct ProbeVisitor;

    impl<'de> serde::de::Visitor<'de> for ProbeVisitor {
        type Value = CommandSessionProbe;

        fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("a JSON object command payload")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut out = CommandSessionProbe::default();
            let mut sid_priority: u8 = 0;
            while let Some(key) = map.next_key::<String>()? {
                match key.as_str() {
                    "session_id" | "session_hash" | "s" => {
                        let prio = match key.as_str() {
                            "session_id" => 3_u8,
                            "session_hash" => 2_u8,
                            _ => 1_u8,
                        };
                        let val: serde_json::Value = map.next_value()?;
                        if prio >= sid_priority
                            && let Some(raw) = val.as_str().map(str::trim).filter(|s| !s.is_empty())
                        {
                            out.session_id = Some(String::from(raw));
                            sid_priority = prio;
                        }
                    }
                    "peer_id" | "author" => {
                        let val: serde_json::Value = map.next_value()?;
                        if out.peer_id.is_none()
                            && let Some(raw) = val.as_str().map(str::trim).filter(|s| !s.is_empty())
                        {
                            out.peer_id = Some(String::from(raw));
                        }
                    }
                    "op" => {
                        out.has_op = true;
                        let val: serde_json::Value = map.next_value()?;
                        if out.peer_id.is_none()
                            && let Some(obj) = val.as_object()
                            && let Some(raw) = obj
                                .get("peer_id")
                                .or_else(|| obj.get("author"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        {
                            out.peer_id = Some(String::from(raw));
                        }
                    }
                    "agent_room_policy" => {
                        let val: serde_json::Value = map.next_value()?;
                        if !val.is_null() {
                            match val.as_str() {
                                Some(raw) => {
                                    let trimmed = raw.trim();
                                    if trimmed.is_empty() {
                                        out.has_invalid_agent_room_policy = true;
                                    } else {
                                        out.agent_room_policies.push(String::from(trimmed));
                                    }
                                }
                                None => {
                                    out.has_invalid_agent_room_policy = true;
                                }
                            }
                        }
                    }
                    _ => {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
            }
            Ok(out)
        }
    }

    let trimmed = body.trim_start();
    if !trimmed.starts_with('{') {
        return CommandSessionProbe::default();
    }
    let mut de = serde_json::Deserializer::from_str(trimmed);
    serde::Deserializer::deserialize_map(&mut de, ProbeVisitor).unwrap_or_else(|err| {
        tracing::debug!(error = %err, "CommandSessionProbe JSON scan fell back to defaults");
        CommandSessionProbe::default()
    })
}

/// Parses `body` into `T` when `body` starts with `{`, logging and returning `None` otherwise.
#[must_use]
pub fn try_parse_json_dto<T: DeserializeOwned>(body: &str) -> Option<T> {
    if !body.trim_start().starts_with('{') {
        return None;
    }
    match serde_json::from_str::<T>(body) {
        Ok(dto) => Some(dto),
        Err(err) => {
            tracing::debug!(error = %err, "Optional JSON request DTO did not match; treating as raw payload");
            None
        }
    }
}

/// User-facing inline setup guidance returned when no LLM endpoint URL is configured (`M40.1`).
pub const AGENT_CONFIG_REQUIRED_GUIDANCE: &str = "AI Co-Producer needs a compatible OpenAI or Gemini API endpoint. Open Studio Settings -> AI Co-Producer to enter your Endpoint URL and model name, or configure TONA_LLM_ENDPOINT or OPENAI_BASE_URL on the server.";

/// Returns `Some(trimmed)` when `opt` contains non-whitespace characters.
#[must_use]
pub fn non_empty_trimmed(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Authenticated caller context threaded into HTTP bridge command execution.
#[derive(Debug)]
pub struct BridgeCommandAuth<'a> {
    pub headers: &'a axum::http::HeaderMap,
    pub effective_role: Option<tonalang::collab::SessionRole>,
    pub body_agent_room_policies: &'a [String],
    pub has_invalid_body_agent_room_policy: bool,
}

fn current_slot_workspace_files(
    slot: &tonalang::server_hardening::ServerSessionSlot,
    collab_manager: &tonalang::collab::CollabSessionManager,
) -> (String, std::collections::BTreeMap<String, String>) {
    match collab_manager.get_session(&slot.session_id) {
        Ok(Some(view)) => (view.source, view.files),
        Ok(None) => {
            let ws = slot.tool_session.workspace();
            let main = match slot
                .studio_instance
                .execute_command(tonalang::ffi::StudioBridgeRequest::GetLens)
            {
                tonalang::ffi::StudioBridgeResponse::DocumentUpdated { code, .. } => code,
                _ => ws
                    .files
                    .get("main.tona")
                    .cloned()
                    .unwrap_or_else(String::new),
            };
            (main, ws.files)
        }
        Err(err) => {
            tracing::warn!(
                session_id = %slot.session_id,
                error = %err,
                "Failed loading session view for Jammer RBAC inspection"
            );
            let ws = slot.tool_session.workspace();
            let main = ws
                .files
                .get("main.tona")
                .cloned()
                .unwrap_or_else(String::new);
            (main, ws.files)
        }
    }
}

/// Rejects destructive AST/track deletions submitted by [`tonalang::collab::SessionRole::Jammer`]
/// over `POST /api/tona/command`.
///
/// # Errors
/// Returns a rejection reason string when the command wipes the script or removes a track.
pub fn check_jammer_bridge_command_allowed(
    cmd: &tonalang::ffi::StudioBridgeRequest,
    slot: &tonalang::server_hardening::ServerSessionSlot,
    collab_manager: &tonalang::collab::CollabSessionManager,
) -> Result<(), String> {
    use tonalang::{collab::is_destructive_ast_deletion, ffi::StudioBridgeRequest};
    let (cur_main, cur_files) = current_slot_workspace_files(slot, collab_manager);
    let resolve_file = |rel: &str| -> String {
        let trimmed = rel.trim();
        let path = if trimmed.is_empty() {
            "main.tona"
        } else {
            trimmed
        };
        cur_files.get(path).cloned().unwrap_or_else(|| {
            if path == "main.tona" {
                cur_main.clone()
            } else {
                String::new()
            }
        })
    };
    match cmd {
        StudioBridgeRequest::LoadScript { code, .. }
        | StudioBridgeRequest::LoadScriptWithFiles { code, .. }
        | StudioBridgeRequest::LoadRemoteScript { code, .. } => {
            if is_destructive_ast_deletion(&cur_main, 0, cur_main.len(), code) {
                return Err(String::from(
                    "Role Jammer is not permitted to delete tracks or wipe the script",
                ));
            }
        }
        StudioBridgeRequest::LoadWorkspaceFiles {
            master_source,
            track_sources,
        } => {
            let existing_main = resolve_file("main.tona");
            if is_destructive_ast_deletion(&existing_main, 0, existing_main.len(), master_source) {
                return Err(String::from(
                    "Role Jammer is not permitted to destructively edit main.tona",
                ));
            }
            for (path, old_src) in &cur_files {
                if let Some(stem) = path
                    .strip_prefix("tracks/")
                    .and_then(|rest| rest.strip_suffix(".tona"))
                {
                    let new_src = track_sources
                        .get(stem)
                        .or_else(|| track_sources.get(path.as_str()));
                    match new_src {
                        None => {
                            return Err(format!(
                                "Role Jammer is not permitted to delete track file '{path}'"
                            ));
                        }
                        Some(updated)
                            if is_destructive_ast_deletion(old_src, 0, old_src.len(), updated) =>
                        {
                            return Err(format!(
                                "Role Jammer is not permitted to destructively edit '{path}'"
                            ));
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        StudioBridgeRequest::ApplySurgicalEdit {
            start_byte,
            end_byte,
            replacement_text,
            relative_path,
        } => {
            let old_src = resolve_file(relative_path.as_deref().unwrap_or("main.tona"));
            if is_destructive_ast_deletion(&old_src, *start_byte, *end_byte, replacement_text) {
                return Err(String::from(
                    "Role Jammer is not permitted to perform destructive AST deletion",
                ));
            }
        }
        StudioBridgeRequest::ApplyWorkspaceSurgicalEdit {
            relative_path,
            start_byte,
            end_byte,
            replacement_text,
        } => {
            let old_src = resolve_file(relative_path);
            if is_destructive_ast_deletion(&old_src, *start_byte, *end_byte, replacement_text) {
                return Err(String::from(
                    "Role Jammer is not permitted to perform destructive AST deletion",
                ));
            }
        }
        StudioBridgeRequest::ApplyWorkspaceFileEdit {
            relative_path,
            content,
            start_byte,
            end_byte,
            replacement_text,
            main_source,
        } => {
            let old_src = resolve_file(relative_path);
            if let Some(new_src) = content
                && is_destructive_ast_deletion(&old_src, 0, old_src.len(), new_src)
            {
                return Err(String::from(
                    "Role Jammer is not permitted to destructively edit workspace file",
                ));
            }
            if let Some(repl) = replacement_text {
                const DEFAULT_SPAN_START_BYTE: usize = 0;
                let s = start_byte.unwrap_or(DEFAULT_SPAN_START_BYTE);
                let e = end_byte.unwrap_or(old_src.len());
                if is_destructive_ast_deletion(&old_src, s, e, repl) {
                    return Err(String::from(
                        "Role Jammer is not permitted to perform destructive AST deletion",
                    ));
                }
            }
            if let Some(new_main) = main_source {
                let old_main = resolve_file("main.tona");
                if is_destructive_ast_deletion(&old_main, 0, old_main.len(), new_main) {
                    return Err(String::from(
                        "Role Jammer is not permitted to destructively edit main.tona",
                    ));
                }
            }
        }
        StudioBridgeRequest::CollabSurgicalEdit { op, .. } => {
            let rel_path = op.relative_path();
            let old_src = resolve_file(rel_path);
            let (check_start, check_end) = match collab_manager.get_session(&slot.session_id) {
                Ok(Some(view)) => match tonalang::collab::rebase_span_for_file_against_history(
                    rel_path,
                    op.start_byte,
                    op.end_byte,
                    op.base_revision,
                    view.revision,
                    &view.history,
                ) {
                    Ok(span) => span,
                    Err(err) => {
                        tracing::debug!(error = %err, "CollabSurgicalEdit Jammer rebase fallback to raw span");
                        (op.start_byte, op.end_byte)
                    }
                },
                Ok(None) => (op.start_byte, op.end_byte),
                Err(err) => {
                    tracing::warn!(error = %err, "Failed loading session history for Jammer CollabSurgicalEdit check");
                    (op.start_byte, op.end_byte)
                }
            };
            if is_destructive_ast_deletion(&old_src, check_start, check_end, &op.replacement_text) {
                return Err(String::from(
                    "Role Jammer is not permitted to perform destructive AST deletion",
                ));
            }
        }
        StudioBridgeRequest::DispatchStudioEvent { event } => {
            use tonalang::ffi_studio_state::StudioDomainEvent;
            match event {
                StudioDomainEvent::ApplySurgicalEdit {
                    start_byte,
                    end_byte,
                    replacement_text,
                    relative_path,
                } => {
                    let old_src = resolve_file(relative_path.as_deref().unwrap_or("main.tona"));
                    if is_destructive_ast_deletion(
                        &old_src,
                        *start_byte,
                        *end_byte,
                        replacement_text,
                    ) {
                        return Err(String::from(
                            "Role Jammer is not permitted to perform destructive AST deletion",
                        ));
                    }
                }
                StudioDomainEvent::ApplyWorkspaceFileEdit {
                    relative_path,
                    content,
                    start_byte,
                    end_byte,
                    replacement_text,
                } => {
                    let old_src = resolve_file(relative_path);
                    if let Some(new_src) = content
                        && is_destructive_ast_deletion(&old_src, 0, old_src.len(), new_src)
                    {
                        return Err(String::from(
                            "Role Jammer is not permitted to destructively edit workspace file",
                        ));
                    }
                    if let Some(repl) = replacement_text {
                        const DEFAULT_SPAN_START_BYTE: usize = 0;
                        let s = start_byte.unwrap_or(DEFAULT_SPAN_START_BYTE);
                        let e = end_byte.unwrap_or(old_src.len());
                        if is_destructive_ast_deletion(&old_src, s, e, repl) {
                            return Err(String::from(
                                "Role Jammer is not permitted to perform destructive AST deletion",
                            ));
                        }
                    }
                }
                StudioDomainEvent::CommitAgentMutation {
                    mutated_source: Some(new_src),
                    ..
                } if is_destructive_ast_deletion(&cur_main, 0, cur_main.len(), new_src) => {
                    return Err(String::from(
                        "Role Jammer is not permitted to destructively replace the script",
                    ));
                }
                _ => {}
            }
        }
        _ => {}
    }
    Ok(())
}

fn normalize_http_track_key(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() || trimmed == "main.tona" {
        return String::from("main.tona");
    }
    let has_ext = std::path::Path::new(trimmed)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("tona") || e.eq_ignore_ascii_case("vs"));
    if trimmed.starts_with("tracks/") && has_ext {
        String::from(trimmed)
    } else if has_ext {
        format!("tracks/{trimmed}")
    } else {
        format!("tracks/{trimmed}.tona")
    }
}

/// Validates session track locks and in-source `// role_lock:` directives for mutating HTTP
/// `POST /api/tona/command` requests (`ApplySurgicalEdit`, `LoadScript`, `ApplyWorkspaceSurgicalEdit`,
/// `LoadWorkspaceFiles`, `ApplyWorkspaceFileEdit`, `CollabSurgicalEdit`, and `DispatchStudioEvent`).
///
/// # Errors
/// Returns a rejection reason string when the caller is not authorized to mutate a locked track.
pub fn check_bridge_command_track_locks(
    cmd: &tonalang::ffi::StudioBridgeRequest,
    slot: &tonalang::server_hardening::ServerSessionSlot,
    collab_manager: &tonalang::collab::CollabSessionManager,
    caller_peer_id: Option<&str>,
    caller_role: Option<tonalang::collab::SessionRole>,
) -> Result<(), String> {
    use tonalang::{
        collab::BridgeFileEditLockCheck, ffi::StudioBridgeRequest,
        ffi_studio_state::StudioDomainEvent,
    };
    let (_cur_main, cur_files) = current_slot_workspace_files(slot, collab_manager);
    let check_span = |rel_path: &str, s: usize, e: usize, repl: &str| {
        collab_manager.check_bridge_file_edit_track_locks(&BridgeFileEditLockCheck {
            session_hash: &slot.session_id,
            peer_id: caller_peer_id,
            caller_role,
            rel_path,
            start_byte: s,
            end_byte: e,
            replacement_text: repl,
        })
    };
    match cmd {
        StudioBridgeRequest::LoadScript { code, .. }
        | StudioBridgeRequest::LoadScriptWithFiles { code, .. }
        | StudioBridgeRequest::LoadRemoteScript { code, .. } => {
            let mut next_files = cur_files;
            next_files.insert(String::from("main.tona"), code.clone());
            collab_manager.check_bridge_files_replacement_track_locks(
                &slot.session_id,
                caller_peer_id,
                caller_role,
                &next_files,
            )?;
        }
        StudioBridgeRequest::LoadWorkspaceFiles {
            master_source,
            track_sources,
        } => {
            let mut next_files = std::collections::BTreeMap::new();
            next_files.insert(String::from("main.tona"), master_source.clone());
            for (k, v) in track_sources {
                let norm = normalize_http_track_key(k);
                if norm != "main.tona" {
                    next_files.insert(norm, v.clone());
                }
            }
            collab_manager.check_bridge_files_replacement_track_locks(
                &slot.session_id,
                caller_peer_id,
                caller_role,
                &next_files,
            )?;
        }
        StudioBridgeRequest::ApplySurgicalEdit {
            start_byte,
            end_byte,
            replacement_text,
            relative_path,
        } => {
            check_span(
                relative_path.as_deref().unwrap_or("main.tona"),
                *start_byte,
                *end_byte,
                replacement_text,
            )?;
        }
        StudioBridgeRequest::ApplyWorkspaceSurgicalEdit {
            relative_path,
            start_byte,
            end_byte,
            replacement_text,
        } => {
            check_span(relative_path, *start_byte, *end_byte, replacement_text)?;
        }
        StudioBridgeRequest::ApplyWorkspaceFileEdit {
            relative_path,
            content,
            start_byte,
            end_byte,
            replacement_text,
            main_source,
        } => {
            let norm_path = normalize_http_track_key(relative_path);
            if let Some(new_src) = content {
                let mut next_files = cur_files.clone();
                next_files.insert(norm_path, new_src.clone());
                if let Some(new_main) = main_source {
                    next_files.insert(String::from("main.tona"), new_main.clone());
                }
                collab_manager.check_bridge_files_replacement_track_locks(
                    &slot.session_id,
                    caller_peer_id,
                    caller_role,
                    &next_files,
                )?;
            } else if let Some(repl) = replacement_text {
                const DEFAULT_SPAN_START_BYTE: usize = 0;
                let old_len = cur_files.get(&norm_path).map_or(0, String::len);
                check_span(
                    &norm_path,
                    start_byte.unwrap_or(DEFAULT_SPAN_START_BYTE),
                    end_byte.unwrap_or(old_len),
                    repl,
                )?;
            }
            if content.is_none()
                && let Some(new_main) = main_source
            {
                let mut next_files = cur_files;
                next_files.insert(String::from("main.tona"), new_main.clone());
                collab_manager.check_bridge_files_replacement_track_locks(
                    &slot.session_id,
                    caller_peer_id,
                    caller_role,
                    &next_files,
                )?;
            }
        }
        StudioBridgeRequest::CollabSurgicalEdit { op, .. } => {
            let effective_peer = if op.peer_id.trim().is_empty() {
                caller_peer_id
            } else {
                Some(op.peer_id.as_str())
            };
            let rel_path = op.relative_path();
            let (check_start, check_end) = match collab_manager.get_session(&slot.session_id) {
                Ok(Some(view)) => match tonalang::collab::rebase_span_for_file_against_history(
                    rel_path,
                    op.start_byte,
                    op.end_byte,
                    op.base_revision,
                    view.revision,
                    &view.history,
                ) {
                    Ok(span) => span,
                    Err(err) => {
                        tracing::debug!(error = %err, "CollabSurgicalEdit lock rebase fallback to raw span");
                        (op.start_byte, op.end_byte)
                    }
                },
                Ok(None) => (op.start_byte, op.end_byte),
                Err(err) => {
                    tracing::warn!(error = %err, "Failed loading session history for CollabSurgicalEdit lock check");
                    (op.start_byte, op.end_byte)
                }
            };
            collab_manager.check_bridge_file_edit_track_locks(&BridgeFileEditLockCheck {
                session_hash: &slot.session_id,
                peer_id: effective_peer,
                caller_role,
                rel_path,
                start_byte: check_start,
                end_byte: check_end,
                replacement_text: &op.replacement_text,
            })?;
        }
        StudioBridgeRequest::DispatchStudioEvent { event } => match event {
            StudioDomainEvent::ApplySurgicalEdit {
                start_byte,
                end_byte,
                replacement_text,
                relative_path,
            } => {
                check_span(
                    relative_path.as_deref().unwrap_or("main.tona"),
                    *start_byte,
                    *end_byte,
                    replacement_text,
                )?;
            }
            StudioDomainEvent::ApplyWorkspaceFileEdit {
                relative_path,
                content,
                start_byte,
                end_byte,
                replacement_text,
            } => {
                let norm_path = normalize_http_track_key(relative_path);
                if let Some(new_src) = content {
                    let mut next_files = cur_files;
                    next_files.insert(norm_path, new_src.clone());
                    collab_manager.check_bridge_files_replacement_track_locks(
                        &slot.session_id,
                        caller_peer_id,
                        caller_role,
                        &next_files,
                    )?;
                } else if let Some(repl) = replacement_text {
                    const DEFAULT_SPAN_START_BYTE: usize = 0;
                    let old_len = cur_files.get(&norm_path).map_or(0, String::len);
                    check_span(
                        &norm_path,
                        start_byte.unwrap_or(DEFAULT_SPAN_START_BYTE),
                        end_byte.unwrap_or(old_len),
                        repl,
                    )?;
                }
            }
            StudioDomainEvent::CommitAgentMutation {
                mutated_source: Some(new_src),
                ..
            } => {
                let mut next_files = cur_files;
                next_files.insert(String::from("main.tona"), new_src.clone());
                collab_manager.check_bridge_files_replacement_track_locks(
                    &slot.session_id,
                    caller_peer_id,
                    caller_role,
                    &next_files,
                )?;
            }
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{AGENT_CONFIG_REQUIRED_GUIDANCE, AgentChatHttpRequest};

    #[test]
    fn m40_1_agent_chat_request_accepts_canonical_keys_and_guidance_is_brand_clean() {
        let canonical = r#"{
            "cmd": "run_co_producer_agent",
            "request_id": "turn_42",
            "prompt": "add warm pad chords",
            "mode": "Compose",
            "code": "bpm: 124\npad = PolySynth()\n",
            "bpm": 124.0,
            "root": "F",
            "scale": "minor",
            "session_id": "collab_alpha",
            "endpoint_url": "https://api.openai.com/v1",
            "model": "gpt-4o-mini",
            "context_clip_id": "clip_7"
        }"#;
        let parsed: AgentChatHttpRequest =
            serde_json::from_str(canonical).expect("canonical single-key request must parse");
        assert_eq!(parsed.session_id.as_deref(), Some("collab_alpha"));
        assert_eq!(
            parsed.code.as_deref(),
            Some(
                r#"bpm: 124
pad = PolySynth()
"#
            )
        );
        assert_eq!(parsed.prompt.as_deref(), Some("add warm pad chords"));
        assert_eq!(parsed.mode.as_deref(), Some("Compose"));
        assert_eq!(
            parsed.endpoint_url.as_deref(),
            Some("https://api.openai.com/v1")
        );
        assert_eq!(parsed.model.as_deref(), Some("gpt-4o-mini"));

        // Proves why Flutter MUST never send duplicate `code`+`source` or `session_id`+`session_hash`.
        let dup_code = r#"{"prompt":"hi","code":"bpm: 120","source":"bpm: 120"}"#;
        assert!(serde_json::from_str::<AgentChatHttpRequest>(dup_code).is_err());
        let dup_session = r#"{"prompt":"hi","session_id":"s1","session_hash":"s1"}"#;
        assert!(serde_json::from_str::<AgentChatHttpRequest>(dup_session).is_err());

        assert!(AGENT_CONFIG_REQUIRED_GUIDANCE.contains("Studio Settings"));
        assert!(AGENT_CONFIG_REQUIRED_GUIDANCE.contains("TONA_LLM_ENDPOINT"));
        assert!(AGENT_CONFIG_REQUIRED_GUIDANCE.contains("OPENAI_BASE_URL"));
        assert!(!AGENT_CONFIG_REQUIRED_GUIDANCE.contains("/home/"));
    }
}
