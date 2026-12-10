mod tona_server_handlers;

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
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
            bind_nonblocking_std_listener, check_request_header_caps,
            evaluate_origin_headers_strict, extract_strict_host_header,
            handle_collab_http_or_ws_request_with_origin, has_websocket_upgrade_header,
            is_collab_http_or_ws_path, serve_hardened_http1_router, upgrade_collab_ws_with_context,
        },
    },
    presets::get_presets,
    server_hardening::{
        BlobQuotaConfig, DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW, DEFAULT_AUTH_FAILURE_WINDOW_SECS,
        DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP, DEFAULT_RENDER_LIMIT_PER_WINDOW,
        DEFAULT_RENDER_WINDOW_SECS, ENV_TONA_SERVER_AUTH_RATE_LIMIT, ENV_TONA_SERVER_AUTH_TOKEN,
        ENV_TONA_SERVER_MAX_BINARY_BODY_BYTES, ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES,
        ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES, ENV_TONA_SERVER_MAX_SESSION_SLOTS,
        ENV_TONA_SERVER_MAX_TEXT_BODY_BYTES, ENV_TONA_SERVER_RENDER_CONCURRENCY_PER_IP,
        ENV_TONA_SERVER_RENDER_RATE_LIMIT, HEADER_X_FORWARDED_PROTO, MAX_BINARY_UPLOAD_BODY_BYTES,
        MAX_GLOBAL_BLOB_QUOTA_BYTES, MAX_SESSION_BLOB_QUOTA_BYTES, MAX_TEXT_REQUEST_BODY_BYTES,
        OriginPolicyOutcome, ServerRateLimiters, route_requires_api_auth,
        sanitize_health_ws_authority, with_server_plugin_sandbox, ws_scheme_for_forwarded_proto,
    },
    stdlib,
};

use self::tona_server_handlers::{
    AgentHttpContext, CliParseOutcome, CustomAgentEndpointPolicy, HEALTH_FEATURES,
    HealthCheckResponse, LanSyncBridgeHandle, LanSyncUpdateRequest, PresetsHttpResponse,
    STANDARD_DRUM_KITS, SamplesListResponse, ServerSecurityConfig, ServerSimpleErrorResponse,
    ServerStatusErrorResponse, SessionInstanceRegistry, StaticDirOrigin, StdlibCatalogHttpResponse,
    attach_cors_for_origin, empty_status_response, forbidden_origin_response, format_cli_usage,
    format_startup_banner, handle_agent_cancel, handle_agent_chat, handle_agent_lint,
    handle_agent_status, handle_sample_upload, handle_static_or_not_found_with_query,
    handle_tona_blob_fetch, handle_tona_blob_upload, handle_tona_command, handle_tona_compile,
    handle_tona_completions, handle_tona_render, header_str, json_response, non_empty_env,
    parse_cli_args_from, parse_positive_usize_env, read_request_body_bytes,
    read_request_body_string, resolve_custom_agent_endpoint_policy,
    resolve_default_server_storage_dir, resolve_effective_cors_origins, too_many_requests_response,
    unauthorized_response, validate_env_auth_token_result, validate_server_bind_auth_policy,
    validate_sha256_path_segment, verify_request_api_auth, verify_ws_upgrade_auth,
    with_response_cors_origin,
};

/// Fixed concurrency bound for HTTP request worker tasks (`M22.1`).
const HTTP_WORKER_THREADS: usize = 16;
/// Bounded queue capacity providing natural backpressure under burst load (`M22.1`).
const HTTP_QUEUE_CAPACITY: usize = 64;
/// Upper bound on simultaneous WebSocket collaboration connections (`M22.7`).
const MAX_CONCURRENT_WS_SESSIONS: usize = 64;
/// Number of async I/O reactor threads driving Hyper HTTP/1.1 + WebSocket sockets.
const SERVER_IO_REACTOR_THREADS: usize = 4;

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

#[derive(Clone)]
struct ServerWorkerState {
    bound_addr: Option<SocketAddr>,
    static_dir: Arc<PathBuf>,
    static_dir_origin: StaticDirOrigin,
    collab_manager: CollabSessionManager,
    lan_sync: LanSyncBridgeHandle,
    session_registry: SessionInstanceRegistry,
    security: Arc<ServerSecurityConfig>,
    endpoint_policy: CustomAgentEndpointPolicy,
    blob_quota: BlobQuotaConfig,
    rate_limiters: Arc<ServerRateLimiters>,
    active_ws_count: Arc<AtomicUsize>,
    worker_semaphore: Arc<Semaphore>,
    queue_semaphore: Arc<Semaphore>,
    shutdown_flag: Arc<AtomicBool>,
}

fn client_ip_from_request(req: &Request) -> IpAddr {
    req.extensions()
        .get::<ClientPeerAddr>()
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |peer| peer.0.ip())
}

fn is_websocket_upgrade_request(headers: &HeaderMap) -> bool {
    has_websocket_upgrade_header(headers)
}

async fn run_blocking_worker<F>(
    state: &ServerWorkerState,
    allowed_origin: Option<String>,
    work: F,
) -> Response
where
    F: FnOnce() -> Response + Send + 'static,
{
    let Ok(_queue_permit) = Arc::clone(&state.queue_semaphore).try_acquire_owned() else {
        return with_response_cors_origin(allowed_origin.as_deref(), || {
            json_response(
                &ServerSimpleErrorResponse {
                    error: "Server request queue full",
                },
                503,
            )
        });
    };
    let Ok(_worker_permit) = Arc::clone(&state.worker_semaphore).acquire_owned().await else {
        return with_response_cors_origin(allowed_origin.as_deref(), || {
            json_response(
                &ServerSimpleErrorResponse {
                    error: "Server shutting down",
                },
                503,
            )
        });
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

async fn handle_axum_request(State(state): State<ServerWorkerState>, req: Request) -> Response {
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
    let is_ws_upgrade = is_websocket_upgrade_request(req.headers());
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
        if let Some(ref expected_token) = state.security.auth_token {
            let now = Instant::now();
            if let Some(retry_after) = state.rate_limiters.auth_failures.is_limited(client_ip, now)
            {
                return too_many_requests_response(
                    allowed_origin.as_deref(),
                    retry_after,
                    "Too many failed authentication attempts; retry later",
                );
            }
            if !verify_ws_upgrade_auth(req.headers(), &query, expected_token) {
                if let Err(retry_after) = state
                    .rate_limiters
                    .auth_failures
                    .record_event(client_ip, now)
                {
                    return too_many_requests_response(
                        allowed_origin.as_deref(),
                        retry_after,
                        "Too many failed authentication attempts; retry later",
                    );
                }
                return unauthorized_response(allowed_origin.as_deref());
            }
        }
        return match try_reserve_ws_slot(&state.active_ws_count) {
            Ok(_) => {
                let guard: Arc<dyn Send + Sync> =
                    Arc::new(WsSlotGuard(Arc::clone(&state.active_ws_count)));
                let Some(hash_part) = path.strip_prefix(ROUTE_PREFIX_WS_SESSION) else {
                    return with_response_cors_origin(allowed_origin.as_deref(), || {
                        json_response(&ServerSimpleErrorResponse { error: "Not Found" }, 404)
                    });
                };
                match upgrade_collab_ws_with_context(
                    req,
                    hash_part,
                    &query,
                    WsUpgradeContext {
                        manager: &state.collab_manager,
                        max_text_body_bytes: state.security.max_text_body_bytes,
                        allowed_cors_origin: allowed_origin.as_deref(),
                        shutdown_flag: Arc::clone(&state.shutdown_flag),
                        shutdown_rx: None,
                        slot_guard: Some(guard),
                    },
                )
                .await
                {
                    Ok(resp) => resp,
                    Err(ws_err) => {
                        eprintln!("[tona_server] WebSocket upgrade error: {ws_err}");
                        with_response_cors_origin(allowed_origin.as_deref(), || {
                            json_response(&ServerSimpleErrorResponse { error: &ws_err }, 500)
                        })
                    }
                }
            }
            Err(cur) => {
                eprintln!(
                    "[tona_server] Rejecting WebSocket upgrade: active sessions {cur} >= {MAX_CONCURRENT_WS_SESSIONS}"
                );
                with_response_cors_origin(allowed_origin.as_deref(), || {
                    json_response(
                        &ServerSimpleErrorResponse {
                            error: "Too many concurrent WebSocket sessions",
                        },
                        503,
                    )
                })
            }
        };
    }

    if let Some(ref expected_token) = state.security.auth_token
        && route_requires_api_auth(is_mutating_method, &path)
    {
        let now = Instant::now();
        if let Some(retry_after) = state.rate_limiters.auth_failures.is_limited(client_ip, now) {
            return too_many_requests_response(
                allowed_origin.as_deref(),
                retry_after,
                "Too many failed authentication attempts; retry later",
            );
        }
        if !verify_request_api_auth(req.headers(), expected_token) {
            if let Err(retry_after) = state
                .rate_limiters
                .auth_failures
                .record_event(client_ip, now)
            {
                return too_many_requests_response(
                    allowed_origin.as_deref(),
                    retry_after,
                    "Too many failed authentication attempts; retry later",
                );
            }
            return unauthorized_response(allowed_origin.as_deref());
        }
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
                return with_response_cors_origin(allowed_origin.as_deref(), || {
                    json_response(&ServerSimpleErrorResponse { error: &err }, 500)
                });
            }
        }
    }

    dispatch_standard_http_route(req, client_ip, &state, path, query, allowed_origin).await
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
        return match method {
            Method::PUT | Method::POST => {
                let raw_bytes = match read_request_body_bytes(
                    &headers,
                    body,
                    state.security.max_binary_body_bytes,
                    allowed_origin.as_deref(),
                )
                .await
                {
                    Ok(b) => b,
                    Err(err_resp) => return *err_resp,
                };
                let worker_state = state.clone();
                run_blocking_worker(state, allowed_origin, move || {
                    let ctx = AgentHttpContext {
                        collab_manager: &worker_state.collab_manager,
                        session_registry: &worker_state.session_registry,
                        endpoint_policy: worker_state.endpoint_policy,
                        blob_quota: worker_state.blob_quota,
                    };
                    handle_tona_blob_upload(&headers, &expected_sha, &query, &raw_bytes, &ctx)
                })
                .await
            }
            Method::GET | Method::HEAD => {
                let is_head = method == Method::HEAD;
                let worker_state = state.clone();
                run_blocking_worker(state, allowed_origin, move || {
                    let ctx = AgentHttpContext {
                        collab_manager: &worker_state.collab_manager,
                        session_registry: &worker_state.session_registry,
                        endpoint_policy: worker_state.endpoint_policy,
                        blob_quota: worker_state.blob_quota,
                    };
                    handle_tona_blob_fetch(&headers, &expected_sha, &query, is_head, &ctx)
                })
                .await
            }
            _ => with_response_cors_origin(allowed_origin.as_deref(), || {
                json_response(
                    &ServerSimpleErrorResponse {
                        error: "Method Not Allowed",
                    },
                    405,
                )
            }),
        };
    }

    match (method.clone(), path.as_str()) {
        (Method::GET, "/api/sync/lan") => {
            let snap = state.lan_sync.status();
            with_response_cors_origin(allowed_origin.as_deref(), || json_response(&snap, 200))
        }
        (Method::POST, "/api/sync/lan") => {
            let text_body = match read_request_body_string(
                &headers,
                body,
                state.security.max_text_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            let req_dto: LanSyncUpdateRequest = if text_body.trim().is_empty() {
                LanSyncUpdateRequest::default()
            } else {
                match serde_json::from_str(&text_body) {
                    Ok(v) => v,
                    Err(err) => {
                        return with_response_cors_origin(allowed_origin.as_deref(), || {
                            json_response(
                                &ServerSimpleErrorResponse {
                                    error: &format!("Invalid LAN sync JSON payload: {err}"),
                                },
                                400,
                            )
                        });
                    }
                }
            };
            match state.lan_sync.apply_update(&req_dto) {
                Ok(snap) => with_response_cors_origin(allowed_origin.as_deref(), || {
                    json_response(&snap, 200)
                }),
                Err(err) => with_response_cors_origin(allowed_origin.as_deref(), || {
                    json_response(&ServerSimpleErrorResponse { error: &err }, 400)
                }),
            }
        }
        (Method::GET, "/api/health") => {
            let host_for_health = extract_strict_host_header(&headers).unwrap_or_else(|err| {
                tracing::debug!(reason = %err, "Invalid Host header during /api/health fallback");
                None
            });
            let host_authority = sanitize_health_ws_authority(
                host_for_health,
                state.bound_addr,
                &state.security.cors_origins,
            );
            let ws_scheme =
                ws_scheme_for_forwarded_proto(header_str(&headers, HEADER_X_FORWARDED_PROTO));
            let active_slots = state.session_registry.active_slot_count();
            with_response_cors_origin(allowed_origin.as_deref(), || {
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
        (Method::POST, "/api/tona/command" | "/api/vibe/command") => {
            let text_body = match read_request_body_string(
                &headers,
                body,
                state.security.max_text_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            let is_render_cmd = tona_server_handlers::try_parse_json_dto::<
                tonalang::ffi::StudioBridgeRequest,
            >(&text_body)
            .is_some_and(|cmd| cmd.is_server_rate_limited_render_command());
            let render_permit = if is_render_cmd {
                if let Err(retry_after) = state
                    .rate_limiters
                    .render_window
                    .check_and_record(client_ip, Instant::now())
                {
                    return too_many_requests_response(
                        allowed_origin.as_deref(),
                        retry_after,
                        "Too many render requests on /api/tona/command; retry later",
                    );
                }
                match state
                    .rate_limiters
                    .render_concurrency
                    .try_acquire(client_ip)
                {
                    Ok(permit) => Some(permit),
                    Err(retry_after) => {
                        return too_many_requests_response(
                            allowed_origin.as_deref(),
                            retry_after,
                            "Too many concurrent render requests from this IP",
                        );
                    }
                }
            } else {
                None
            };
            let worker_state = state.clone();
            run_blocking_worker(state, allowed_origin, move || {
                let _held_render_permit = render_permit;
                let ctx = AgentHttpContext {
                    collab_manager: &worker_state.collab_manager,
                    session_registry: &worker_state.session_registry,
                    endpoint_policy: worker_state.endpoint_policy,
                    blob_quota: worker_state.blob_quota,
                };
                handle_tona_command(&headers, &query, &text_body, &ctx)
            })
            .await
        }
        (Method::GET, "/api/tona/completions" | "/api/vibe/completions") => {
            run_blocking_worker(state, allowed_origin, move || {
                handle_tona_completions(&query)
            })
            .await
        }
        (Method::POST, "/api/tona/compile" | "/api/vibe/compile") => {
            let text_body = match read_request_body_string(
                &headers,
                body,
                state.security.max_text_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            run_blocking_worker(state, allowed_origin, move || {
                handle_tona_compile(text_body)
            })
            .await
        }
        (Method::POST, "/api/tona/render" | "/api/vibe/render") => {
            if let Err(retry_after) = state
                .rate_limiters
                .render_window
                .check_and_record(client_ip, Instant::now())
            {
                return too_many_requests_response(
                    allowed_origin.as_deref(),
                    retry_after,
                    "Too many /api/tona/render requests; retry later",
                );
            }
            let render_permit = match state
                .rate_limiters
                .render_concurrency
                .try_acquire(client_ip)
            {
                Ok(permit) => permit,
                Err(retry_after) => {
                    return too_many_requests_response(
                        allowed_origin.as_deref(),
                        retry_after,
                        "Too many concurrent /api/tona/render requests from this IP",
                    );
                }
            };
            let text_body = match read_request_body_string(
                &headers,
                body,
                state.security.max_text_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            let registry = state.session_registry.clone();
            run_blocking_worker(state, allowed_origin, move || {
                let _held_render_permit = render_permit;
                handle_tona_render(&headers, &query, text_body, &registry)
            })
            .await
        }
        (Method::GET, "/api/tona/presets" | "/api/vibe/presets") => {
            run_blocking_worker(state, allowed_origin, || {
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
            run_blocking_worker(state, allowed_origin, || {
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
            run_blocking_worker(state, allowed_origin, handle_samples_list).await
        }
        (Method::POST, "/api/samples/upload") => {
            let raw_body = match read_request_body_bytes(
                &headers,
                body,
                state.security.max_binary_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            let worker_state = state.clone();
            run_blocking_worker(state, allowed_origin, move || {
                let ctx = AgentHttpContext {
                    collab_manager: &worker_state.collab_manager,
                    session_registry: &worker_state.session_registry,
                    endpoint_policy: worker_state.endpoint_policy,
                    blob_quota: worker_state.blob_quota,
                };
                handle_sample_upload(&headers, &query, raw_body, &ctx)
            })
            .await
        }
        (Method::GET, "/api/agent/status") => {
            run_blocking_worker(state, allowed_origin, handle_agent_status).await
        }
        (Method::POST, "/api/agent/lint") => {
            let text_body = match read_request_body_string(
                &headers,
                body,
                state.security.max_text_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            run_blocking_worker(state, allowed_origin, move || handle_agent_lint(&text_body)).await
        }
        (
            Method::POST,
            "/api/agent/chat" | "/api/copilot/chat" | "/api/tona/agent" | "/api/vibe/agent",
        ) => {
            let text_body = match read_request_body_string(
                &headers,
                body,
                state.security.max_text_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            let worker_state = state.clone();
            run_blocking_worker(state, allowed_origin, move || {
                let ctx = AgentHttpContext {
                    collab_manager: &worker_state.collab_manager,
                    session_registry: &worker_state.session_registry,
                    endpoint_policy: worker_state.endpoint_policy,
                    blob_quota: worker_state.blob_quota,
                };
                handle_agent_chat(&headers, &query, &text_body, &ctx)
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
            let text_body = match read_request_body_string(
                &headers,
                body,
                state.security.max_text_body_bytes,
                allowed_origin.as_deref(),
            )
            .await
            {
                Ok(b) => b,
                Err(err_resp) => return *err_resp,
            };
            let collab_mgr = state.collab_manager.clone();
            run_blocking_worker(state, allowed_origin, move || {
                handle_agent_cancel(&headers, &query, &text_body, &collab_mgr)
            })
            .await
        }
        (Method::GET | Method::HEAD, _) => {
            let is_head = method == Method::HEAD;
            let static_dir = Arc::clone(&state.static_dir);
            let static_dir_origin = state.static_dir_origin;
            run_blocking_worker(state, allowed_origin, move || {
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
        _ => with_response_cors_origin(allowed_origin.as_deref(), || {
            json_response(
                &ServerSimpleErrorResponse {
                    error: "Method Not Allowed",
                },
                405,
            )
        }),
    }
}

fn main() {
    let raw_args: Vec<String> = std::env::args().collect();
    let cfg = match parse_cli_args_from(&raw_args) {
        CliParseOutcome::Help => {
            print!("{}", format_cli_usage());
            return;
        }
        CliParseOutcome::Version => {
            println!("tona-server {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        CliParseOutcome::Error(msg) => {
            eprintln!("{msg}\n\n{}", format_cli_usage());
            std::process::exit(1);
        }
        CliParseOutcome::Run(c) => c,
    };

    let resolved_auth_token = match cfg.cli_auth_token.clone() {
        Some(cli_tok) => Some(cli_tok),
        None => match validate_env_auth_token_result(std::env::var(ENV_TONA_SERVER_AUTH_TOKEN)) {
            Ok(env_tok) => env_tok,
            Err(err_msg) => {
                eprintln!("❌ Invalid authentication configuration: {err_msg}");
                std::process::exit(1);
            }
        },
    };
    if let Err(bind_err) = validate_server_bind_auth_policy(&cfg, resolved_auth_token.as_deref()) {
        eprintln!("❌ {bind_err}");
        std::process::exit(1);
    }
    let resolved_cors_origins = match resolve_effective_cors_origins(&cfg.cors_origins) {
        Ok(origins) => origins,
        Err(cors_err) => {
            eprintln!("❌ Invalid CORS configuration: {cors_err}");
            std::process::exit(1);
        }
    };

    let storage_dir = match cfg.cli_storage_dir {
        Some(dir) => dir,
        None => match resolve_default_server_storage_dir() {
            Ok(dir) => dir,
            Err(err) => {
                eprintln!("❌ {err} (or pass --data-dir <DIR>)");
                std::process::exit(1);
            }
        },
    };
    if let Err(err) = std::fs::create_dir_all(&storage_dir) {
        eprintln!(
            "❌ Failed to create durable storage directory '{}': {err}",
            storage_dir.display()
        );
        std::process::exit(1);
    }

    let bind_addr = format!("{}:{}", cfg.host, cfg.port);
    let collab_storage_dir = non_empty_env("TONA_SESSION_STORAGE_DIR")
        .map_or_else(|| storage_dir.clone(), PathBuf::from);
    let collab_manager = match tonalang::collab::CollabServer::with_storage(collab_storage_dir) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("❌ Failed to initialize CollabSessionManager: {e}");
            std::process::exit(1);
        }
    };

    let (std_listener, bound_addr) = match bind_nonblocking_std_listener(&bind_addr) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("❌ {e}");
            std::process::exit(1);
        }
    };

    println!(
        "{}",
        format_startup_banner(
            &bound_addr.to_string(),
            &cfg.static_dir,
            &storage_dir,
            HTTP_WORKER_THREADS
        )
    );

    seed_startup_open_files(&collab_manager, &bound_addr.to_string(), &cfg.open_files);

    let studio_storage = non_empty_env("TONA_STUDIO_STORAGE_DIR")
        .map_or_else(|| storage_dir.join("studio"), PathBuf::from);
    let http_registry = match non_empty_env(ENV_TONA_SERVER_MAX_SESSION_SLOTS) {
        Some(_) => {
            let max_slots = parse_positive_usize_env(
                ENV_TONA_SERVER_MAX_SESSION_SLOTS,
                tonalang::server_hardening::MAX_ACTIVE_SESSION_SLOTS,
            );
            SessionInstanceRegistry::with_max_slots(
                studio_storage,
                collab_manager.clone(),
                max_slots,
            )
        }
        None => SessionInstanceRegistry::new(studio_storage, collab_manager.clone()),
    };
    let security = Arc::new(ServerSecurityConfig {
        auth_token: resolved_auth_token,
        max_text_body_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_TEXT_BODY_BYTES,
            MAX_TEXT_REQUEST_BODY_BYTES,
        ),
        max_binary_body_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_BINARY_BODY_BYTES,
            MAX_BINARY_UPLOAD_BODY_BYTES,
        ),
        cors_origins: resolved_cors_origins,
    });
    let blob_quota = BlobQuotaConfig {
        max_session_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES,
            MAX_SESSION_BLOB_QUOTA_BYTES as usize,
        ) as u64,
        max_global_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES,
            MAX_GLOBAL_BLOB_QUOTA_BYTES as usize,
        ) as u64,
    };
    let rate_limiters = Arc::new(ServerRateLimiters::new(
        parse_positive_usize_env(
            ENV_TONA_SERVER_AUTH_RATE_LIMIT,
            DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW,
        ),
        Duration::from_secs(DEFAULT_AUTH_FAILURE_WINDOW_SECS),
        parse_positive_usize_env(
            ENV_TONA_SERVER_RENDER_RATE_LIMIT,
            DEFAULT_RENDER_LIMIT_PER_WINDOW,
        ),
        Duration::from_secs(DEFAULT_RENDER_WINDOW_SECS),
        parse_positive_usize_env(
            ENV_TONA_SERVER_RENDER_CONCURRENCY_PER_IP,
            DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP,
        ),
    ));
    let lan_sync = match LanSyncBridgeHandle::new(cfg.lan_sync_port, cfg.lan_sync_enabled) {
        Ok(h) => h,
        Err(err) => {
            eprintln!("❌ {err}");
            std::process::exit(1);
        }
    };
    let relay_lan_sync = lan_sync.clone();
    let relay_collab = collab_manager.clone();
    let worker_state = ServerWorkerState {
        bound_addr: Some(bound_addr),
        static_dir: Arc::new(cfg.static_dir),
        static_dir_origin: cfg.static_dir_origin,
        collab_manager,
        lan_sync,
        session_registry: http_registry,
        security,
        endpoint_policy: resolve_custom_agent_endpoint_policy(),
        blob_quota,
        rate_limiters,
        active_ws_count: Arc::new(AtomicUsize::new(0)),
        worker_semaphore: Arc::new(Semaphore::new(HTTP_WORKER_THREADS)),
        queue_semaphore: Arc::new(Semaphore::new(HTTP_WORKER_THREADS + HTTP_QUEUE_CAPACITY)),
        shutdown_flag: Arc::new(AtomicBool::new(false)),
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(SERVER_IO_REACTOR_THREADS)
        .max_blocking_threads(HTTP_WORKER_THREADS + 8)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("❌ Failed to build Tokio runtime for tona-server: {err}");
            std::process::exit(1);
        }
    };

    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut relay_shutdown = shutdown_rx.clone();
    rt.block_on(async move {
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(50));
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let relayed_in = relay_lan_sync.relay_remote_changes_to_rooms(&relay_collab);
                        let relayed_out = relay_lan_sync.relay_room_changes_to_lan(&relay_collab);
                        if relayed_in > 0 || relayed_out {
                            tracing::debug!(
                                rooms = relayed_in,
                                outbound_lan = relayed_out,
                                "Relayed bidirectional LAN sync transport keyframe"
                            );
                        }
                    }
                    _ = relay_shutdown.changed() => {
                        break;
                    }
                }
            }
        });
        let router = Router::new()
            .fallback(handle_axum_request)
            .with_state(worker_state);
        if let Err(err) = serve_hardened_http1_router(std_listener, router, shutdown_rx).await {
            eprintln!("❌ tona-server HTTP listener exited with error: {err}");
            std::process::exit(1);
        }
    });
}

fn slugify_session_id_from_path(path: &std::path::Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("song");
    let mut slug = String::with_capacity(stem.len());
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if (ch == '_' || ch == '-' || ch == ' ') && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        "song".to_string()
    } else {
        trimmed.to_string()
    }
}

fn seed_startup_open_files(
    collab_manager: &CollabSessionManager,
    bind_addr: &str,
    open_files: &[PathBuf],
) {
    for path in open_files {
        let source = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                eprintln!(
                    "Warning: could not read --open file '{}': {err}",
                    path.display()
                );
                continue;
            }
        };
        let slug = slugify_session_id_from_path(path);
        let title =
            tonalang::collab::extract_song_title_from_source(&source).unwrap_or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&slug)
                    .replace(['_', '-'], " ")
            });
        match collab_manager.try_create_or_get_session_with_files(
            Some(&slug),
            Some(&title),
            Some(&source),
            None,
        ) {
            Ok(view) => {
                if view.source != source {
                    const CLI_OPEN_PEER_ID: &str = "cli-open";
                    let outcome = collab_manager.apply_surgical_edit(
                        &view.session_hash,
                        tonalang::collab::SurgicalSpanEditOp {
                            peer_id: String::from(CLI_OPEN_PEER_ID),
                            base_revision: view.revision,
                            start_byte: 0,
                            end_byte: view.source.len(),
                            replacement_text: source,
                            description: format!("Loaded {} via --open", path.display()),
                        },
                    );
                    if let Err(err) = outcome {
                        eprintln!(
                            "Warning: failed to update existing session '{}' from '{}': {err}",
                            view.session_hash,
                            path.display()
                        );
                    }
                }
                println!(
                    "Opened:    {} -> http://{bind_addr}/?s={}#s={}",
                    path.display(),
                    view.session_hash,
                    view.session_hash
                );
            }
            Err(err) => {
                eprintln!(
                    "Warning: failed to seed --open file '{}' as session '{slug}': {err}",
                    path.display()
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tonalang::server_hardening::extract_ws_query_auth_token;

    use super::{
        CliParseOutcome, StaticDirOrigin, parse_cli_args_from, validate_env_auth_token_result,
    };

    #[test]
    fn cli_auth_token_trimming_rejection_and_ws_query_roundtrip() {
        let args = vec![
            "tona-server".to_string(),
            "--port".to_string(),
            "4123".to_string(),
            "--auth-token".to_string(),
            "  unit-tok-99  ".to_string(),
        ];
        match parse_cli_args_from(&args) {
            CliParseOutcome::Run(cfg) => {
                assert_eq!(cfg.port, 4123);
                assert_eq!(cfg.static_dir_origin, StaticDirOrigin::Default);
                assert_eq!(cfg.cli_auth_token.as_deref(), Some("unit-tok-99"));
            }
            other => panic!("expected CliParseOutcome::Run, got {other:?}"),
        }
        assert!(matches!(
            parse_cli_args_from(&[
                "tona-server".to_string(),
                "--auth-token".to_string(),
                "   ".to_string()
            ]),
            CliParseOutcome::Error(_)
        ));
        assert!(matches!(
            parse_cli_args_from(&["tona-server".to_string(), "--auth-token=   ".to_string()]),
            CliParseOutcome::Error(_)
        ));
        assert!(validate_env_auth_token_result(Ok("   ".to_string())).is_err());
        assert_eq!(
            validate_env_auth_token_result(Ok("  env-tok  ".to_string())).expect("valid env tok"),
            Some("env-tok".to_string())
        );
        assert_eq!(
            extract_ws_query_auth_token("auth_token=unit-tok-99").as_deref(),
            Some("unit-tok-99")
        );
    }

    #[test]
    fn cli_open_flag_and_positional_tona_files_parse_cleanly() {
        let args = vec![
            "tona-server".to_string(),
            "--open".to_string(),
            "/tmp/my_song.tona".to_string(),
            "--open=/tmp/second.tona".to_string(),
            "/tmp/third_track.tona".to_string(),
        ];
        match parse_cli_args_from(&args) {
            CliParseOutcome::Run(cfg) => {
                assert_eq!(cfg.open_files.len(), 3);
                assert_eq!(cfg.open_files[0].to_string_lossy(), "/tmp/my_song.tona");
                assert_eq!(cfg.open_files[1].to_string_lossy(), "/tmp/second.tona");
                assert_eq!(cfg.open_files[2].to_string_lossy(), "/tmp/third_track.tona");
            }
            other => panic!("expected CliParseOutcome::Run, got {other:?}"),
        }
    }

    #[test]
    fn open_file_upgrades_placeholder_title_on_existing_persisted_session() {
        let tmp_dir =
            std::env::temp_dir().join(format!("tona_open_title_upgrade_{}", std::process::id()));
        if tmp_dir.exists() {
            std::fs::remove_dir_all(&tmp_dir).expect("clean stale temp dir");
        }
        let song_path = tmp_dir.join("neon_arcade_1994_vaporwave.tona");
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
        std::fs::write(
            &song_path,
            "// Neon Arcade 1994 — Slowed Vaporwave\nbpm: 76\n",
        )
        .expect("write temp song");

        let server =
            tonalang::collab::CollabServer::with_storage(tmp_dir.join("sessions")).expect("srv");
        let created = server
            .try_create_or_get_session_with_files(
                Some("neon_arcade_1994_vaporwave"),
                None,
                Some("bpm: 120\n"),
                None,
            )
            .expect("seed placeholder");
        assert_eq!(created.title, tonalang::collab::DEFAULT_SESSION_TITLE);

        // Fresh server instance reloads placeholder record from disk, then --open upgrades its title.
        let reloaded =
            tonalang::collab::CollabServer::with_storage(tmp_dir.join("sessions")).expect("srv2");
        super::seed_startup_open_files(
            &reloaded,
            "127.0.0.1:3000",
            std::slice::from_ref(&song_path),
        );
        let updated = reloaded
            .get_session("neon_arcade_1994_vaporwave")
            .expect("get session")
            .expect("updated session");
        assert_eq!(updated.title, "Neon Arcade 1994");
        std::fs::remove_dir_all(&tmp_dir).expect("clean temp dir");
    }
}
