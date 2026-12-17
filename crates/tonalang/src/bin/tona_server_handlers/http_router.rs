//! Axum HTTP/1.1 + WebSocket request router and bounded worker dispatch for `tona-server`.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, Method},
    response::Response,
};
use tokio::sync::{Semaphore, watch};
use tonalang::{
    collab::{
        CollabSessionManager, ROUTE_PREFIX_WS_SESSION, STATUS_NO_CONTENT,
        ws::{
            ClientPeerAddr, CollabDispatchOutcome, WsUpgradeContext, bad_host_header_response,
            check_request_header_caps, evaluate_origin_headers_strict, extract_strict_host_header,
            handle_collab_http_or_ws_request_with_origin, has_websocket_upgrade_header,
            is_collab_http_or_ws_path, upgrade_collab_ws_with_context,
        },
    },
    presets::get_presets,
    server_hardening::{
        BlobQuotaConfig, HEADER_X_FORWARDED_PROTO, OriginPolicyOutcome, PerIpConcurrencyPermit,
        ServerRateLimiters, route_requires_api_auth, sanitize_health_ws_authority,
        with_server_plugin_sandbox, ws_scheme_for_forwarded_proto,
    },
    stdlib,
};

use super::{
    AgentHttpContext, CustomAgentEndpointPolicy, HEALTH_FEATURES, HealthCheckResponse,
    LanSyncBridgeHandle, LanSyncUpdateRequest, PresetsHttpResponse, STANDARD_DRUM_KITS,
    SamplesListResponse, ServerSecurityConfig, ServerSimpleErrorResponse,
    ServerStatusErrorResponse, SessionInstanceRegistry, StaticDirOrigin, StdlibCatalogHttpResponse,
    attach_cors_for_origin, empty_status_response, forbidden_origin_response, handle_agent_cancel,
    handle_agent_chat, handle_agent_lint, handle_agent_status, handle_sample_upload,
    handle_static_or_not_found_with_query, handle_tona_blob_fetch, handle_tona_blob_upload,
    handle_tona_command, handle_tona_compile, handle_tona_completions, handle_tona_render,
    header_str, is_reserved_api_or_ws_path, json_response, read_request_body_bytes,
    read_request_body_string, too_many_requests_response, try_parse_json_dto,
    unauthorized_response, validate_sha256_path_segment, verify_request_api_auth,
    verify_ws_upgrade_auth, with_response_cors_origin,
};

/// Fixed concurrency bound for HTTP request worker tasks (`M22.1`).
pub const HTTP_WORKER_THREADS: usize = 16;
/// Bounded queue capacity providing natural backpressure under burst load (`M22.1`).
pub const HTTP_QUEUE_CAPACITY: usize = 64;
/// Upper bound on simultaneous WebSocket collaboration connections (`M22.7`).
const MAX_CONCURRENT_WS_SESSIONS: usize = 64;
const AUTH_RATE_LIMIT_MESSAGE: &str = "Too many failed authentication attempts; retry later";

struct WsSlotGuard(Arc<AtomicUsize>);

impl Drop for WsSlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_reserve_ws_slot(active: &AtomicUsize) -> Result<usize, usize> {
    let mut cur = active.load(Ordering::Acquire);
    loop {
        if cur >= MAX_CONCURRENT_WS_SESSIONS {
            return Err(cur);
        }
        match active.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(prev) => return Ok(prev),
            Err(actual) => cur = actual,
        }
    }
}

fn handle_samples_list() -> Response {
    let disk_samples = tonalang::runtime::discover_disk_samples();
    json_response(
        &SamplesListResponse {
            kits: STANDARD_DRUM_KITS,
            disk_samples,
        },
        200,
    )
}

fn cors_error_response(allowed_origin: Option<&str>, error: &str, status: u16) -> Response {
    with_response_cors_origin(allowed_origin, || {
        json_response(&ServerSimpleErrorResponse { error }, status)
    })
}

#[derive(Clone)]
pub struct ServerWorkerState {
    pub bound_addr: Option<SocketAddr>,
    pub static_dir: Arc<PathBuf>,
    pub static_dir_origin: StaticDirOrigin,
    pub collab_manager: CollabSessionManager,
    pub lan_sync: LanSyncBridgeHandle,
    pub session_registry: SessionInstanceRegistry,
    pub security: Arc<ServerSecurityConfig>,
    pub endpoint_policy: CustomAgentEndpointPolicy,
    pub blob_quota: BlobQuotaConfig,
    pub rate_limiters: Arc<ServerRateLimiters>,
    pub active_ws_count: Arc<AtomicUsize>,
    pub worker_semaphore: Arc<Semaphore>,
    pub queue_semaphore: Arc<Semaphore>,
    pub shutdown_flag: Arc<AtomicBool>,
    pub shutdown_rx: watch::Receiver<bool>,
}

impl ServerWorkerState {
    #[must_use]
    const fn agent_ctx(&self) -> AgentHttpContext<'_> {
        AgentHttpContext {
            collab_manager: &self.collab_manager,
            session_registry: &self.session_registry,
            endpoint_policy: self.endpoint_policy,
            blob_quota: self.blob_quota,
        }
    }

    async fn read_text_body(
        &self,
        headers: &HeaderMap,
        body: Body,
        allowed_origin: Option<&str>,
    ) -> Result<String, Box<Response>> {
        read_request_body_string(
            headers,
            body,
            self.security.max_text_body_bytes,
            allowed_origin,
        )
        .await
    }

    async fn read_binary_body(
        &self,
        headers: &HeaderMap,
        body: Body,
        allowed_origin: Option<&str>,
    ) -> Result<Vec<u8>, Box<Response>> {
        read_request_body_bytes(
            headers,
            body,
            self.security.max_binary_body_bytes,
            allowed_origin,
        )
        .await
    }

    /// Single-SSOT authentication + sliding-window failure rate-limit guard for HTTP & WebSocket.
    fn enforce_auth_rate_limited(
        &self,
        client_ip: IpAddr,
        allowed_origin: Option<&str>,
        verify_fn: impl FnOnce(&str) -> bool,
    ) -> Option<Response> {
        let expected_token = self.security.auth_token.as_deref()?;
        let now = Instant::now();
        if let Some(retry_after) = self.rate_limiters.auth_failures.is_limited(client_ip, now) {
            return Some(too_many_requests_response(
                allowed_origin,
                retry_after,
                AUTH_RATE_LIMIT_MESSAGE,
            ));
        }
        if !verify_fn(expected_token) {
            if let Err(retry_after) = self
                .rate_limiters
                .auth_failures
                .record_event(client_ip, now)
            {
                return Some(too_many_requests_response(
                    allowed_origin,
                    retry_after,
                    AUTH_RATE_LIMIT_MESSAGE,
                ));
            }
            return Some(unauthorized_response(allowed_origin));
        }
        None
    }

    /// Single-SSOT sliding-window rate limit + per-IP concurrency permit for offline renders.
    fn acquire_render_permit(
        &self,
        client_ip: IpAddr,
        allowed_origin: Option<&str>,
        window_msg: &str,
        concurrency_msg: &str,
    ) -> Result<PerIpConcurrencyPermit, Box<Response>> {
        if let Err(retry_after) = self
            .rate_limiters
            .render_window
            .check_and_record(client_ip, Instant::now())
        {
            return Err(Box::new(too_many_requests_response(
                allowed_origin,
                retry_after,
                window_msg,
            )));
        }
        self.rate_limiters
            .render_concurrency
            .try_acquire(client_ip)
            .map_err(|retry_after| {
                Box::new(too_many_requests_response(
                    allowed_origin,
                    retry_after,
                    concurrency_msg,
                ))
            })
    }

    async fn run_blocking<F>(&self, allowed_origin: Option<String>, work: F) -> Response
    where
        F: FnOnce() -> Response + Send + 'static,
    {
        let Ok(_queue_permit) = Arc::clone(&self.queue_semaphore).try_acquire_owned() else {
            return cors_error_response(
                allowed_origin.as_deref(),
                "Server request queue full",
                503,
            );
        };
        let Ok(_worker_permit) = Arc::clone(&self.worker_semaphore).acquire_owned().await else {
            return cors_error_response(allowed_origin.as_deref(), "Server shutting down", 503);
        };
        match tokio::task::spawn_blocking(move || {
            with_response_cors_origin(allowed_origin.as_deref(), || {
                with_server_plugin_sandbox(work)
            })
        })
        .await
        {
            Ok(resp) => resp,
            Err(err) => {
                eprintln!("[tona_server] Worker task panicked: {err}");
                json_response(
                    &ServerSimpleErrorResponse {
                        error: "Internal Server Error",
                    },
                    500,
                )
            }
        }
    }

    async fn run_with_agent_ctx<F>(&self, allowed_origin: Option<String>, work: F) -> Response
    where
        F: FnOnce(&AgentHttpContext<'_>) -> Response + Send + 'static,
    {
        let worker_state = self.clone();
        self.run_blocking(allowed_origin, move || {
            let ctx = worker_state.agent_ctx();
            work(&ctx)
        })
        .await
    }
}

fn client_ip_from_request(req: &Request) -> IpAddr {
    req.extensions()
        .get::<ClientPeerAddr>()
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |peer| peer.0.ip())
}

async fn handle_websocket_upgrade(
    state: &ServerWorkerState,
    req: Request,
    client_ip: IpAddr,
    path: &str,
    query: &str,
    allowed_origin: Option<&str>,
) -> Response {
    if let Some(auth_err) = state.enforce_auth_rate_limited(client_ip, allowed_origin, |tok| {
        verify_ws_upgrade_auth(req.headers(), query, tok)
    }) {
        return auth_err;
    }
    match try_reserve_ws_slot(&state.active_ws_count) {
        Ok(_) => {
            let guard: Arc<dyn Send + Sync> =
                Arc::new(WsSlotGuard(Arc::clone(&state.active_ws_count)));
            let Some(hash_part) = path.strip_prefix(ROUTE_PREFIX_WS_SESSION) else {
                return cors_error_response(allowed_origin, "Not Found", 404);
            };
            match upgrade_collab_ws_with_context(
                req,
                hash_part,
                query,
                WsUpgradeContext {
                    manager: &state.collab_manager,
                    max_text_body_bytes: state.security.max_text_body_bytes,
                    allowed_cors_origin: allowed_origin,
                    shutdown_flag: Arc::clone(&state.shutdown_flag),
                    shutdown_rx: Some(state.shutdown_rx.clone()),
                    slot_guard: Some(guard),
                },
            )
            .await
            {
                Ok(resp) => resp,
                Err(ws_err) => {
                    eprintln!("[tona_server] WebSocket upgrade error: {ws_err}");
                    cors_error_response(allowed_origin, &ws_err, 500)
                }
            }
        }
        Err(cur) => {
            eprintln!(
                "[tona_server] Rejecting WebSocket upgrade: active sessions {cur} >= {MAX_CONCURRENT_WS_SESSIONS}"
            );
            cors_error_response(
                allowed_origin,
                "Too many concurrent WebSocket sessions",
                503,
            )
        }
    }
}

pub async fn handle_axum_request(State(state): State<ServerWorkerState>, req: Request) -> Response {
    if let Some(header_err) = check_request_header_caps(req.uri(), req.headers()) {
        return header_err;
    }

    let host_opt = match extract_strict_host_header(req.headers()) {
        Ok(host) => host,
        Err(reason) => return bad_host_header_response(reason),
    };

    let (origin_outcome, origin_malformed) = evaluate_origin_headers_strict(
        req.headers(),
        host_opt,
        state.bound_addr,
        &state.security.cors_origins,
    );
    if origin_malformed {
        return forbidden_origin_response();
    }
    let allowed_origin = match origin_outcome {
        OriginPolicyOutcome::Allowed(ref origin) => Some(origin.clone()),
        OriginPolicyOutcome::NoOrigin | OriginPolicyOutcome::Denied => None,
    };

    if *req.method() == Method::OPTIONS {
        if matches!(origin_outcome, OriginPolicyOutcome::Denied) {
            return forbidden_origin_response();
        }
        let mut resp = empty_status_response(STATUS_NO_CONTENT);
        attach_cors_for_origin(&mut resp, allowed_origin.as_deref());
        return resp;
    }

    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let is_ws_upgrade = has_websocket_upgrade_header(req.headers());
    let is_mutating_method = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::DELETE | Method::PATCH
    );

    if (is_mutating_method || is_ws_upgrade || path == "/ws" || path.starts_with("/ws/"))
        && matches!(origin_outcome, OriginPolicyOutcome::Denied)
    {
        return forbidden_origin_response();
    }

    let client_ip = client_ip_from_request(&req);
    if is_ws_upgrade {
        return handle_websocket_upgrade(
            &state,
            req,
            client_ip,
            &path,
            &query,
            allowed_origin.as_deref(),
        )
        .await;
    }

    if route_requires_api_auth(is_mutating_method, &path)
        && let Some(auth_err) =
            state.enforce_auth_rate_limited(client_ip, allowed_origin.as_deref(), |tok| {
                verify_request_api_auth(req.headers(), tok)
            })
    {
        return auth_err;
    }

    if is_collab_http_or_ws_path(&path) {
        match handle_collab_http_or_ws_request_with_origin(
            req,
            &state.collab_manager,
            state.security.max_text_body_bytes,
            allowed_origin.as_deref(),
        )
        .await
        {
            Ok(CollabDispatchOutcome::Handled(resp)) => return resp,
            Ok(CollabDispatchOutcome::Unhandled(unhandled)) => {
                return dispatch_standard_http_route(
                    unhandled,
                    client_ip,
                    &state,
                    path,
                    query,
                    allowed_origin,
                )
                .await;
            }
            Err(err) => {
                eprintln!("[tona_server] Collab handler error: {err}");
                return cors_error_response(allowed_origin.as_deref(), &err, 500);
            }
        }
    }

    dispatch_standard_http_route(req, client_ip, &state, path, query, allowed_origin).await
}

async fn dispatch_blob_route(
    state: &ServerWorkerState,
    method: Method,
    headers: HeaderMap,
    body: Body,
    raw_sha: &str,
    query: String,
    allowed_origin: Option<String>,
) -> Response {
    let Some(expected_sha) = validate_sha256_path_segment(raw_sha) else {
        return with_response_cors_origin(allowed_origin.as_deref(), || {
            json_response(
                &ServerStatusErrorResponse {
                    status: "error",
                    message: "Invalid SHA-256 hex digest in /api/tona/blobs/<sha256>",
                },
                400,
            )
        });
    };
    match method {
        Method::PUT | Method::POST => {
            let raw_bytes = match state
                .read_binary_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            state
                .run_with_agent_ctx(allowed_origin, move |ctx| {
                    handle_tona_blob_upload(&headers, &expected_sha, &query, &raw_bytes, ctx)
                })
                .await
        }
        Method::GET | Method::HEAD => {
            let is_head = method == Method::HEAD;
            state
                .run_with_agent_ctx(allowed_origin, move |ctx| {
                    handle_tona_blob_fetch(&headers, &expected_sha, &query, is_head, ctx)
                })
                .await
        }
        _ => cors_error_response(allowed_origin.as_deref(), "Method Not Allowed", 405),
    }
}

fn handle_health_check(
    state: &ServerWorkerState,
    headers: &HeaderMap,
    allowed_origin: Option<&str>,
) -> Response {
    let host_for_health = extract_strict_host_header(headers).unwrap_or_else(|err| {
        tracing::debug!(reason = %err, "Invalid Host header during /api/health fallback");
        None
    });
    let host_authority = sanitize_health_ws_authority(
        host_for_health,
        state.bound_addr,
        &state.security.cors_origins,
    );
    let ws_scheme = ws_scheme_for_forwarded_proto(header_str(headers, HEADER_X_FORWARDED_PROTO));
    let active_slots = state.session_registry.active_slot_count();
    with_response_cors_origin(allowed_origin, || {
        json_response(
            &HealthCheckResponse {
                status: "ok",
                service: "Tona Modern Web Server",
                version: env!("CARGO_PKG_VERSION"),
                ws_base_url: format!("{ws_scheme}://{host_authority}"),
                active_session_slots: active_slots,
                features: HEALTH_FEATURES,
            },
            200,
        )
    })
}

async fn dispatch_standard_http_route(
    req: Request,
    client_ip: IpAddr,
    state: &ServerWorkerState,
    path: String,
    query: String,
    allowed_origin: Option<String>,
) -> Response {
    let (parts, body) = req.into_parts();
    let method = parts.method;
    let headers = parts.headers;

    if let Some(raw_sha) = path
        .strip_prefix("/api/tona/blobs/")
        .or_else(|| path.strip_prefix("/api/vibe/blobs/"))
    {
        return dispatch_blob_route(state, method, headers, body, raw_sha, query, allowed_origin)
            .await;
    }

    match (method.clone(), path.as_str()) {
        (Method::GET, "/api/sync/lan") => {
            let snap = state.lan_sync.status();
            with_response_cors_origin(allowed_origin.as_deref(), || json_response(&snap, 200))
        }
        (Method::POST, "/api/sync/lan") => {
            let text_body = match state
                .read_text_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            let req_dto: LanSyncUpdateRequest = if text_body.trim().is_empty() {
                LanSyncUpdateRequest::default()
            } else {
                match serde_json::from_str(&text_body) {
                    Ok(v) => v,
                    Err(err) => {
                        return cors_error_response(
                            allowed_origin.as_deref(),
                            &format!("Invalid LAN sync JSON payload: {err}"),
                            400,
                        );
                    }
                }
            };
            match state.lan_sync.apply_update(&req_dto) {
                Ok(snap) => with_response_cors_origin(allowed_origin.as_deref(), || {
                    json_response(&snap, 200)
                }),
                Err(err) => cors_error_response(allowed_origin.as_deref(), &err, 400),
            }
        }
        (Method::GET, "/api/health") => {
            handle_health_check(state, &headers, allowed_origin.as_deref())
        }
        (Method::POST, "/api/tona/command" | "/api/vibe/command") => {
            let text_body = match state
                .read_text_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            let is_render_cmd =
                try_parse_json_dto::<tonalang::ffi::StudioBridgeRequest>(&text_body)
                    .is_some_and(|cmd| cmd.is_server_rate_limited_render_command());
            let render_permit = if is_render_cmd {
                match state.acquire_render_permit(
                    client_ip,
                    allowed_origin.as_deref(),
                    "Too many render requests on /api/tona/command; retry later",
                    "Too many concurrent render requests from this IP",
                ) {
                    Ok(permit) => Some(permit),
                    Err(resp) => return *resp,
                }
            } else {
                None
            };
            state
                .run_with_agent_ctx(allowed_origin, move |ctx| {
                    let _held_render_permit = render_permit;
                    handle_tona_command(&headers, &query, &text_body, ctx)
                })
                .await
        }
        (Method::GET, "/api/tona/completions" | "/api/vibe/completions") => {
            state
                .run_blocking(allowed_origin, move || handle_tona_completions(&query))
                .await
        }
        (Method::POST, "/api/tona/compile" | "/api/vibe/compile") => {
            let text_body = match state
                .read_text_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            state
                .run_blocking(allowed_origin, move || handle_tona_compile(text_body))
                .await
        }
        (Method::POST, "/api/tona/render" | "/api/vibe/render") => {
            let render_permit = match state.acquire_render_permit(
                client_ip,
                allowed_origin.as_deref(),
                "Too many /api/tona/render requests; retry later",
                "Too many concurrent /api/tona/render requests from this IP",
            ) {
                Ok(permit) => permit,
                Err(resp) => return *resp,
            };
            let text_body = match state
                .read_text_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            let registry = state.session_registry.clone();
            state
                .run_blocking(allowed_origin, move || {
                    let _held_render_permit = render_permit;
                    handle_tona_render(&headers, &query, text_body, &registry)
                })
                .await
        }
        (Method::GET, "/api/tona/presets" | "/api/vibe/presets") => {
            state
                .run_blocking(allowed_origin, || {
                    let presets = get_presets();
                    json_response(
                        &PresetsHttpResponse {
                            count: presets.len(),
                            presets,
                        },
                        200,
                    )
                })
                .await
        }
        (Method::GET, "/api/tona/stdlib" | "/api/vibe/stdlib") => {
            state
                .run_blocking(allowed_origin, || {
                    let entries = stdlib::catalog();
                    json_response(
                        &StdlibCatalogHttpResponse {
                            count: entries.len(),
                            entries,
                        },
                        200,
                    )
                })
                .await
        }
        (Method::GET, "/api/samples") => {
            state
                .run_blocking(allowed_origin, handle_samples_list)
                .await
        }
        (Method::POST, "/api/samples/upload") => {
            let raw_body = match state
                .read_binary_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            state
                .run_with_agent_ctx(allowed_origin, move |ctx| {
                    handle_sample_upload(&headers, &query, raw_body, ctx)
                })
                .await
        }
        (Method::GET, "/api/agent/status") => {
            state
                .run_blocking(allowed_origin, handle_agent_status)
                .await
        }
        (Method::POST, "/api/agent/lint") => {
            let text_body = match state
                .read_text_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            state
                .run_blocking(allowed_origin, move || handle_agent_lint(&text_body))
                .await
        }
        (
            Method::POST,
            "/api/agent/chat" | "/api/copilot/chat" | "/api/tona/agent" | "/api/vibe/agent",
        ) => {
            let text_body = match state
                .read_text_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            state
                .run_with_agent_ctx(allowed_origin, move |ctx| {
                    handle_agent_chat(&headers, &query, &text_body, ctx)
                })
                .await
        }
        (
            Method::POST,
            "/api/agent/cancel"
            | "/api/copilot/cancel"
            | "/api/tona/agent/cancel"
            | "/api/vibe/agent/cancel",
        ) => {
            let text_body = match state
                .read_text_body(&headers, body, allowed_origin.as_deref())
                .await
            {
                Ok(b) => b,
                Err(resp) => return *resp,
            };
            let collab_mgr = state.collab_manager.clone();
            state
                .run_blocking(allowed_origin, move || {
                    handle_agent_cancel(&headers, &query, &text_body, &collab_mgr)
                })
                .await
        }
        (Method::GET | Method::HEAD, _) if is_reserved_api_or_ws_path(&path) => {
            cors_error_response(allowed_origin.as_deref(), "Not Found", 404)
        }
        (Method::GET | Method::HEAD, _) => {
            let is_head = method == Method::HEAD;
            let static_dir = Arc::clone(&state.static_dir);
            let static_dir_origin = state.static_dir_origin;
            state
                .run_blocking(allowed_origin, move || {
                    handle_static_or_not_found_with_query(
                        &headers,
                        &path,
                        &query,
                        is_head,
                        &static_dir,
                        static_dir_origin,
                    )
                })
                .await
        }
        _ => cors_error_response(allowed_origin.as_deref(), "Method Not Allowed", 405),
    }
}
