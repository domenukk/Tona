//! Stateless collaborative REST route dispatcher for `/api/sessions` and `/api/tona/*`.

use super::{
    CreateSessionRequest, CreateSnapshotPayload, DEFAULT_SNAPSHOT_LABEL, DEFAULT_SNAPSHOT_PEER_ID,
    ExtractLensPayload, HttpMethod, ROUTE_API_SESSIONS, ROUTE_API_TONA_CATALOG,
    ROUTE_API_TONA_LENS, ROUTE_API_TONA_TOUCH_COMPLETIONS, ROUTE_PREFIX_API_SESSIONS,
    ROUTE_PREFIX_API_TONA_SESSION, ROUTE_SUFFIX_EDIT, ROUTE_SUFFIX_OP, ROUTE_SUFFIX_SNAPSHOTS,
    STATUS_BAD_REQUEST, STATUS_CONFLICT, STATUS_FORBIDDEN, STATUS_INTERNAL_SERVER_ERROR,
    STATUS_NOT_FOUND, STATUS_OK, STATUS_SERVICE_UNAVAILABLE, TouchCompletionsPayload,
    serialize_collab_json,
    ws_loop::{parse_session_role_fail_closed, parse_ws_query_role_strict},
};
use crate::{
    collab::{
        CapabilityToken, CollabClientMessage, CollabServerEvent, CollabSessionError,
        CollabSessionManager, ServerEnvelope, SessionRejectReason, SessionRole, SurgicalSpanEditOp,
        current_unix_ms, normalize_session_hash, types,
    },
    lens::{
        extract_document_lens, get_module_library_catalog, get_supported_scales,
        get_touch_completions,
    },
    presets::get_presets,
};

const MS_PER_SECOND: u64 = 1_000;

/// Caller role, capability token, and CORS/Origin verdict extracted from HTTP request headers
/// for authenticated collaborative REST route dispatch.
#[derive(Debug, Clone, Default)]
pub struct CollabRestAuthContext {
    /// Decoded ASCII values of all `X-Tona-Role` request headers.
    pub role_headers: Vec<String>,
    /// `true` when any `X-Tona-Role` header failed ASCII decoding.
    pub has_invalid_role_header: bool,
    /// Decoded ASCII values of all `X-Tona-Capability` request headers.
    pub capability_headers: Vec<String>,
    /// `true` when any `X-Tona-Capability` header failed ASCII decoding.
    pub has_invalid_capability_header: bool,
    /// `true` when the request carried a disallowed or malformed `Origin` header.
    pub origin_denied: bool,
}

struct ResolvedRestAuth {
    effective_role: Option<SessionRole>,
    header_cap_role: Option<SessionRole>,
    body_capability: Option<CapabilityToken>,
    registered_peer_role: Option<SessionRole>,
    now_unix_s: u64,
}

fn parse_query_peer_id(query: &str) -> Option<String> {
    let clean = query.strip_prefix('?').unwrap_or(query);
    for pair in clean.split('&') {
        if let Some((raw_k, raw_v)) = pair.split_once('=')
            && raw_k.trim().eq_ignore_ascii_case("peer_id")
        {
            match super::ws_loop::percent_decode_query_component_strict(raw_v) {
                Ok(decoded) => {
                    let trimmed = decoded.trim();
                    if !trimmed.is_empty() {
                        return Some(String::from(trimmed));
                    }
                }
                Err(err) => {
                    tracing::debug!(error = %err, "Ignoring malformed peer_id query parameter");
                }
            }
        }
    }
    None
}

const fn is_mutating_rest_method(method: HttpMethod) -> bool {
    matches!(
        method,
        HttpMethod::Post | HttpMethod::Put | HttpMethod::Delete
    )
}

fn resolve_rest_mutation_auth(
    manager: &CollabSessionManager,
    session_hash: &str,
    query: &str,
    body: &str,
    auth: &CollabRestAuthContext,
) -> Result<ResolvedRestAuth, (u16, String)> {
    let query_role = parse_ws_query_role_strict(query)
        .map_err(|msg| collab_error_json(STATUS_BAD_REQUEST, msg))?;

    let mut header_role: Option<SessionRole> = auth
        .has_invalid_role_header
        .then_some(SessionRole::ReadOnlyViewer);
    for raw_hdr in &auth.role_headers {
        let parsed = parse_session_role_fail_closed(raw_hdr);
        header_role = Some(header_role.map_or(parsed, |prev| prev.min(parsed)));
    }

    if auth.has_invalid_capability_header || auth.capability_headers.len() > 1 {
        return Err(collab_error_json(
            STATUS_FORBIDDEN,
            "Invalid or duplicate X-Tona-Capability header",
        ));
    }
    let now_unix_s = current_unix_ms() / MS_PER_SECOND;
    let header_cap_role = if let Some(raw_cap) = auth.capability_headers.first() {
        let cap_tok: CapabilityToken = serde_json::from_str(raw_cap.trim()).map_err(|err| {
            tracing::debug!(error = %err, "Rejected malformed X-Tona-Capability header JSON");
            collab_error_json(STATUS_FORBIDDEN, "Malformed X-Tona-Capability token")
        })?;
        let verified = manager
            .verify_capability_token(session_hash, &cap_tok, now_unix_s)
            .map_err(|err| {
                collab_error_json(
                    STATUS_FORBIDDEN,
                    &format!("CapabilityToken verification failed: {err}"),
                )
            })?;
        Some(verified)
    } else {
        None
    };

    let body_meta = super::ws_loop::parse_json_auth_meta_strict(body);
    if body_meta.invalid_capability_token {
        return Err(collab_error_json(
            STATUS_FORBIDDEN,
            "Malformed or duplicate capability_token in request payload",
        ));
    }
    let body_role = body_meta.role;
    let peer_id = parse_query_peer_id(query).or(body_meta.peer_id);
    let registered_peer_role = peer_id
        .as_deref()
        .and_then(|pid| manager.peer_session_role_if_exists(session_hash, pid));

    let effective_role = [
        query_role,
        header_role,
        body_role,
        header_cap_role,
        registered_peer_role,
    ]
    .into_iter()
    .flatten()
    .min();

    Ok(ResolvedRestAuth {
        effective_role,
        header_cap_role,
        body_capability: body_meta.capability_token,
        registered_peer_role,
        now_unix_s,
    })
}

fn verify_combined_role(
    manager: &CollabSessionManager,
    session_hash: &str,
    resolved: &ResolvedRestAuth,
) -> Result<Option<SessionRole>, (u16, String)> {
    let body_cap_role = if let Some(ref cap_tok) = resolved.body_capability {
        Some(
            manager
                .verify_capability_token(session_hash, cap_tok, resolved.now_unix_s)
                .map_err(|err| {
                    collab_error_json(
                        STATUS_FORBIDDEN,
                        &format!("CapabilityToken verification failed: {err}"),
                    )
                })?,
        )
    } else {
        None
    };
    let mut effective = [resolved.effective_role, body_cap_role]
        .into_iter()
        .flatten()
        .min();
    if effective == Some(SessionRole::Owner) {
        let has_verified_owner_cap = resolved.header_cap_role == Some(SessionRole::Owner)
            || body_cap_role == Some(SessionRole::Owner);
        let registered_owner = resolved.registered_peer_role == Some(SessionRole::Owner);
        let requires_verified_owner = manager.is_shared_collab_room(session_hash)
            || manager.session_has_registered_peers_or_roles(session_hash)
            || manager.session_agent_room_policy(session_hash)
                == crate::agent_tools::SharedRoomAgentPolicy::OwnerOnly;
        if requires_verified_owner && !has_verified_owner_cap && !registered_owner {
            effective = Some(SessionRole::Producer);
        }
    }
    Ok(effective)
}

fn require_existing_session_for_non_writer(
    manager: &CollabSessionManager,
    session_hash: &str,
    resolved: &ResolvedRestAuth,
) -> Result<(), (u16, String)> {
    if verify_combined_role(manager, session_hash, resolved)?.is_some_and(|r| !r.can_write_ast()) {
        match manager.session_exists(session_hash) {
            Ok(true) => {}
            Ok(false) => {
                return Err(collab_error_json(
                    STATUS_NOT_FOUND,
                    &format!(
                        "Session '{}' not found",
                        normalize_session_hash(session_hash)
                    ),
                ));
            }
            Err(err) => return Err(collab_error_json(STATUS_INTERNAL_SERVER_ERROR, &err)),
        }
    }
    Ok(())
}

/// Resolves the caller's effective [`SessionRole`] from query, headers, capability token, registered
/// peer role, and JSON body.
///
/// # Errors
/// Returns `(status, json_body)` if any role query parameter is malformed or capability verification fails.
pub fn resolve_http_effective_role(
    manager: &CollabSessionManager,
    session_hash: &str,
    query: &str,
    body: &str,
    auth: &CollabRestAuthContext,
) -> Result<Option<SessionRole>, (u16, String)> {
    let resolved = resolve_rest_mutation_auth(manager, session_hash, query, body, auth)?;
    verify_combined_role(manager, session_hash, &resolved)
}

/// Validates caller write RBAC for mutating HTTP endpoints (`POST /api/tona/command`, `/api/agent/chat`, `/api/samples/upload`, `PUT /api/tona/blobs`).
///
/// # Errors
/// Returns `(status, json_body)` when capability verification fails or role cannot write AST.
pub fn verify_http_write_rbac(
    manager: &CollabSessionManager,
    session_hash: &str,
    query: &str,
    body: &str,
    auth: &CollabRestAuthContext,
) -> Result<(), (u16, String)> {
    if let Some(role) = resolve_http_effective_role(manager, session_hash, query, body, auth)?
        && !role.can_write_ast()
    {
        return Err(collab_error_json(
            STATUS_FORBIDDEN,
            &format!("Role {role:?} is not permitted to mutate session state"),
        ));
    }
    Ok(())
}

fn session_limit_or_default_status(err_msg: &str, default_status: u16) -> u16 {
    if err_msg.starts_with("Active collaborative session limit exceeded") {
        STATUS_SERVICE_UNAVAILABLE
    } else {
        default_status
    }
}

fn dispatch_authenticated_op_record(
    manager: &CollabSessionManager,
    session_hash: &str,
    record: types::OpLogRecord,
    resolved: &ResolvedRestAuth,
) -> (u16, String) {
    let op_id_fallback = record.op_id.clone();
    match manager.handle_authenticated_client_message(
        session_hash,
        resolved.effective_role,
        resolved.body_capability.as_ref(),
        resolved.now_unix_s,
        CollabClientMessage::SubmitOp { record },
    ) {
        Ok(CollabServerEvent::PermissionDenied { reason, .. }) => (
            STATUS_FORBIDDEN,
            serialize_collab_json(&ServerEnvelope::Reject {
                op_id: op_id_fallback,
                reason: SessionRejectReason::PermissionDenied,
                message: reason,
            }),
        ),
        Ok(CollabServerEvent::ServerOpCommitted(committed)) => (
            STATUS_OK,
            serialize_collab_json(&ServerEnvelope::OpCommitted(committed)),
        ),
        Ok(CollabServerEvent::Reject {
            op_id,
            reason,
            message,
        }) => (
            STATUS_FORBIDDEN,
            serialize_collab_json(&ServerEnvelope::Reject {
                op_id,
                reason,
                message,
            }),
        ),
        Ok(CollabServerEvent::GovernanceUpdated {
            op_id,
            author,
            server_rev,
            peer_roles,
            track_locks,
        }) => (
            STATUS_OK,
            serialize_collab_json(&ServerEnvelope::GovernanceUpdated {
                op_id,
                author,
                server_rev,
                peer_roles,
                track_locks,
            }),
        ),
        Ok(CollabServerEvent::LocalAuditionUpdated {
            op_id,
            peer_id,
            track_id,
            solo,
            server_rev,
        }) => (
            STATUS_OK,
            serialize_collab_json(&ServerEnvelope::LocalAuditionUpdated {
                op_id,
                peer_id,
                track_id,
                solo,
                server_rev,
            }),
        ),
        Ok(other) => (STATUS_OK, serialize_collab_json(&other)),
        Err(e) => collab_error_json(
            session_limit_or_default_status(&e, STATUS_INTERNAL_SERVER_ERROR),
            &e,
        ),
    }
}

fn format_authenticated_event_response(
    result: Result<CollabServerEvent, String>,
    err_status: u16,
) -> (u16, String) {
    match result {
        Ok(
            ref
            ev @ (CollabServerEvent::PermissionDenied { .. } | CollabServerEvent::Reject { .. }),
        ) => (STATUS_FORBIDDEN, serialize_collab_json(ev)),
        Ok(ev) => (STATUS_OK, serialize_collab_json(&ev)),
        Err(e) => collab_error_json(session_limit_or_default_status(&e, err_status), &e),
    }
}

/// Dispatches collaborative session, Direct-AST lens, and module catalog HTTP REST requests.
/// Returns `Some((http_status, json_string))` when `path` matches a handled route.
#[must_use]
pub fn dispatch_collab_rest_call(
    manager: &CollabSessionManager,
    method: &str,
    path: &str,
    query: &str,
    body: &str,
) -> Option<(u16, String)> {
    dispatch_collab_rest_call_typed(
        manager,
        HttpMethod::from_ascii_str(method),
        path,
        query,
        body,
    )
}

#[derive(serde::Serialize)]
struct SessionsListPayload<T> {
    sessions: Vec<T>,
}

#[derive(serde::Serialize)]
struct CollabErrorPayload<'a> {
    error: &'a str,
}

#[derive(serde::Serialize)]
struct TouchCompletionsPayloadOut<T> {
    completions: Vec<T>,
}

#[derive(serde::Serialize)]
struct TonaCatalogPayloadOut<M, S, P> {
    count: usize,
    modules: Vec<M>,
    scales: S,
    presets: Vec<P>,
}

#[derive(serde::Serialize)]
struct SessionSnapshotsPayloadOut<W> {
    session_hash: String,
    wal_entries: Vec<W>,
}

fn collab_error_json(status: u16, msg: &str) -> (u16, String) {
    (
        status,
        serialize_collab_json(&CollabErrorPayload { error: msg }),
    )
}

fn dispatch_read_only_session_get(manager: &CollabSessionManager, raw_hash: &str) -> (u16, String) {
    match manager.get_session(raw_hash) {
        Ok(Some(view)) => (STATUS_OK, serialize_collab_json(&view)),
        Ok(None) => collab_error_json(
            STATUS_NOT_FOUND,
            &format!("Session '{}' not found", normalize_session_hash(raw_hash)),
        ),
        Err(e) => collab_error_json(STATUS_INTERNAL_SERVER_ERROR, &e),
    }
}

/// Dispatches collaborative session, Direct-AST lens, and module catalog HTTP REST requests with strongly-typed [`HttpMethod`].
#[must_use]
pub fn dispatch_collab_rest_call_typed(
    manager: &CollabSessionManager,
    method: HttpMethod,
    path: &str,
    query: &str,
    body: &str,
) -> Option<(u16, String)> {
    dispatch_collab_rest_call_with_auth(
        manager,
        method,
        path,
        query,
        body,
        &CollabRestAuthContext::default(),
    )
}

/// Dispatches collaborative REST routes with RBAC, `Origin` validation, and read-only `GET`s.
///
/// Verifies caller roles from `role` query parameters, `X-Tona-Role`, `X-Tona-Capability`, and
/// body `capability_token` fields before permitting state-mutating requests.
#[must_use]
pub fn dispatch_collab_rest_call_with_auth(
    manager: &CollabSessionManager,
    method: HttpMethod,
    path: &str,
    query: &str,
    body: &str,
    auth: &CollabRestAuthContext,
) -> Option<(u16, String)> {
    if auth.origin_denied && is_mutating_rest_method(method) {
        return Some(collab_error_json(STATUS_FORBIDDEN, "Origin not allowed"));
    }
    if let Err(query_err) = parse_ws_query_role_strict(query) {
        return Some(collab_error_json(STATUS_BAD_REQUEST, query_err));
    }

    match (method, path) {
        (HttpMethod::Get, ROUTE_API_SESSIONS) => match manager.list_sessions() {
            Ok(sessions) => Some((
                STATUS_OK,
                serialize_collab_json(&SessionsListPayload { sessions }),
            )),
            Err(e) => Some(collab_error_json(STATUS_INTERNAL_SERVER_ERROR, &e)),
        },

        (HttpMethod::Post, ROUTE_API_SESSIONS) => {
            let payload: CreateSessionRequest = match serde_json::from_str(body) {
                Ok(p) => p,
                Err(e) => {
                    return Some(collab_error_json(
                        STATUS_BAD_REQUEST,
                        &format!("Invalid JSON payload: {e}"),
                    ));
                }
            };
            let target_hash = payload.hash.as_deref().unwrap_or("new_session");
            let resolved = match resolve_rest_mutation_auth(manager, target_hash, query, body, auth)
            {
                Ok(r) => r,
                Err(resp) => return Some(resp),
            };
            let create_role = match verify_combined_role(manager, target_hash, &resolved) {
                Ok(r) => r,
                Err(resp) => return Some(resp),
            };
            if let Some(role) = create_role
                && !role.can_write_ast()
            {
                return Some(collab_error_json(
                    STATUS_FORBIDDEN,
                    &format!("Role {role:?} is not permitted to create collaborative sessions"),
                ));
            }
            let effective_source = payload
                .source
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| payload.code.as_deref().filter(|s| !s.trim().is_empty()));
            match manager.try_create_or_get_session_with_files(
                payload.hash.as_deref(),
                payload.title.as_deref(),
                effective_source,
                payload.files.as_ref(),
            ) {
                Ok(view) => Some((STATUS_OK, serialize_collab_json(&view))),
                Err(err @ CollabSessionError::SessionLimitExceeded { .. }) => Some(
                    collab_error_json(STATUS_SERVICE_UNAVAILABLE, &err.to_string()),
                ),
                Err(CollabSessionError::Storage(e)) => {
                    Some(collab_error_json(STATUS_BAD_REQUEST, &e))
                }
            }
        }

        (HttpMethod::Post, ROUTE_API_TONA_LENS) => {
            let payload: ExtractLensPayload = match serde_json::from_str(body) {
                Ok(p) => p,
                Err(e) => {
                    return Some(collab_error_json(
                        STATUS_BAD_REQUEST,
                        &format!("Invalid JSON payload: {e}"),
                    ));
                }
            };
            let code = payload.code.as_deref().unwrap_or(body);
            let lens = extract_document_lens(code);
            Some((STATUS_OK, serialize_collab_json(&lens)))
        }

        (HttpMethod::Post, ROUTE_API_TONA_TOUCH_COMPLETIONS) => {
            let payload: TouchCompletionsPayload = match serde_json::from_str(body) {
                Ok(p) => p,
                Err(e) => {
                    return Some(collab_error_json(
                        STATUS_BAD_REQUEST,
                        &format!("Invalid JSON payload: {e}"),
                    ));
                }
            };
            let completions = get_touch_completions(&payload.code, payload.cursor_byte);
            Some((
                STATUS_OK,
                serialize_collab_json(&TouchCompletionsPayloadOut { completions }),
            ))
        }

        (HttpMethod::Get, ROUTE_API_TONA_CATALOG) => {
            let modules = get_module_library_catalog();
            let scales = get_supported_scales();
            let presets = get_presets();
            Some((
                STATUS_OK,
                serialize_collab_json(&TonaCatalogPayloadOut {
                    count: modules.len(),
                    modules,
                    scales,
                    presets,
                }),
            ))
        }

        _ => dispatch_session_subroute(manager, method, path, query, body, auth),
    }
}

fn dispatch_session_subroute(
    manager: &CollabSessionManager,
    method: HttpMethod,
    path: &str,
    query: &str,
    body: &str,
    auth: &CollabRestAuthContext,
) -> Option<(u16, String)> {
    if let Some(session_id) = path.strip_prefix(ROUTE_PREFIX_API_TONA_SESSION) {
        let id = session_id.trim_end_matches('/');
        if id.is_empty() || id.contains('/') {
            return None;
        }
        match method {
            HttpMethod::Get => return Some(dispatch_read_only_session_get(manager, id)),
            HttpMethod::Post => {
                let resolved = match resolve_rest_mutation_auth(manager, id, query, body, auth) {
                    Ok(r) => r,
                    Err(resp) => return Some(resp),
                };
                if let Err(resp) = require_existing_session_for_non_writer(manager, id, &resolved) {
                    return Some(resp);
                }
                match serde_json::from_str::<types::OpLogRecord>(body) {
                    Ok(record) => {
                        return Some(dispatch_authenticated_op_record(
                            manager, id, record, &resolved,
                        ));
                    }
                    Err(err) => {
                        tracing::debug!(
                            error = %err,
                            "Session POST body was not an OpLogRecord; trying CollabClientMessage"
                        );
                    }
                }
                return match serde_json::from_str::<CollabClientMessage>(body) {
                    Ok(msg) => {
                        let res = manager.handle_authenticated_client_message(
                            id,
                            resolved.effective_role,
                            resolved.body_capability.as_ref(),
                            resolved.now_unix_s,
                            msg,
                        );
                        Some(format_authenticated_event_response(res, STATUS_BAD_REQUEST))
                    }
                    Err(err) => Some(collab_error_json(
                        STATUS_BAD_REQUEST,
                        &format!("Invalid session op payload: {err}"),
                    )),
                };
            }
            _ => {}
        }
    }

    let rest = path.strip_prefix(ROUTE_PREFIX_API_SESSIONS)?;
    dispatch_api_sessions_subroute(manager, method, rest, query, body, auth)
}

fn dispatch_api_sessions_subroute(
    manager: &CollabSessionManager,
    method: HttpMethod,
    rest: &str,
    query: &str,
    body: &str,
    auth: &CollabRestAuthContext,
) -> Option<(u16, String)> {
    if let Some(hash) = rest.strip_suffix(ROUTE_SUFFIX_OP)
        && method == HttpMethod::Post
    {
        let record = match serde_json::from_str::<types::OpLogRecord>(body) {
            Ok(rec) => rec,
            Err(e) => {
                return Some(collab_error_json(
                    STATUS_BAD_REQUEST,
                    &format!("Invalid OpLogRecord payload: {e}"),
                ));
            }
        };
        let resolved = match resolve_rest_mutation_auth(manager, hash, query, body, auth) {
            Ok(r) => r,
            Err(resp) => return Some(resp),
        };
        return Some(dispatch_authenticated_op_record(
            manager, hash, record, &resolved,
        ));
    }

    if let Some(hash) = rest.strip_suffix(ROUTE_SUFFIX_EDIT)
        && method == HttpMethod::Post
    {
        let op = match serde_json::from_str::<SurgicalSpanEditOp>(body) {
            Ok(parsed) => parsed,
            Err(e) => {
                return Some(collab_error_json(
                    STATUS_BAD_REQUEST,
                    &format!("Invalid edit payload: {e}"),
                ));
            }
        };
        let resolved = match resolve_rest_mutation_auth(manager, hash, query, body, auth) {
            Ok(r) => r,
            Err(resp) => return Some(resp),
        };
        let res = manager.handle_authenticated_client_message(
            hash,
            resolved.effective_role,
            resolved.body_capability.as_ref(),
            resolved.now_unix_s,
            CollabClientMessage::SurgicalEdit { op },
        );
        return Some(format_authenticated_event_response(res, STATUS_CONFLICT));
    }

    if let Some(hash) = rest.strip_suffix(ROUTE_SUFFIX_SNAPSHOTS) {
        if method == HttpMethod::Post {
            let payload: CreateSnapshotPayload = match serde_json::from_str(body) {
                Ok(p) => p,
                Err(e) => {
                    return Some(collab_error_json(
                        STATUS_BAD_REQUEST,
                        &format!("Invalid JSON payload: {e}"),
                    ));
                }
            };
            let resolved = match resolve_rest_mutation_auth(manager, hash, query, body, auth) {
                Ok(r) => r,
                Err(resp) => return Some(resp),
            };
            let peer_id = payload
                .peer_id
                .unwrap_or_else(|| DEFAULT_SNAPSHOT_PEER_ID.to_string());
            let label = payload
                .label
                .unwrap_or_else(|| DEFAULT_SNAPSHOT_LABEL.to_string());
            let res = manager.handle_authenticated_client_message(
                hash,
                resolved.effective_role,
                resolved.body_capability.as_ref(),
                resolved.now_unix_s,
                CollabClientMessage::CreateSnapshot { peer_id, label },
            );
            let err_status = match res {
                Err(ref msg) if msg.contains("not found") => STATUS_NOT_FOUND,
                _ => STATUS_BAD_REQUEST,
            };
            return Some(format_authenticated_event_response(res, err_status));
        } else if method == HttpMethod::Get {
            match manager.session_exists(hash) {
                Ok(true) => {}
                Ok(false) => {
                    return Some(collab_error_json(
                        STATUS_NOT_FOUND,
                        &format!("Session '{}' not found", normalize_session_hash(hash)),
                    ));
                }
                Err(err) => return Some(collab_error_json(STATUS_INTERNAL_SERVER_ERROR, &err)),
            }
            let wal = match manager.storage().read_wal_entries(hash) {
                Ok(entries) => entries,
                Err(err) => {
                    tracing::warn!(session_hash = %hash, error = %err, "Failed to read WAL entries");
                    Vec::new()
                }
            };
            return Some((
                STATUS_OK,
                serialize_collab_json(&SessionSnapshotsPayloadOut {
                    session_hash: normalize_session_hash(hash),
                    wal_entries: wal,
                }),
            ));
        }
    }

    if !rest.is_empty() && !rest.contains('/') && method == HttpMethod::Get {
        return Some(dispatch_read_only_session_get(manager, rest));
    }
    None
}
