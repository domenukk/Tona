//! Single-Port Collaborative HTTP + WebSocket Server (`axum` + `hyper` + `tokio`)
//! for `#s=<hash>` Sessions.

mod http_adapter;
mod rest_dispatch;
mod ws_loop;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
};

use axum::{
    Router,
    extract::{Request, State},
    http::Method,
    response::Response,
};
pub use http_adapter::{
    AxumBodyReadError, ClientPeerAddr, CollabDispatchOutcome, HTTP_READ_TIMEOUT,
    HTTP_WRITE_TIMEOUT, MAX_CONCURRENT_TCP_CONNECTIONS, MAX_HTTP_HEADER_LINE_BYTES,
    MAX_HTTP_HEADERS_COUNT, MAX_HTTP1_PARSE_BUF_BYTES, MAX_TOTAL_BODY_READ_DURATION,
    STATUS_REQUEST_HEADER_FIELDS_TOO_LARGE, STATUS_REQUEST_TIMEOUT, STATUS_SERVICE_UNAVAILABLE,
    WsUpgradeContext, axum_body_read_error_response, bad_host_header_response,
    bind_loopback_only_std_listener, bind_nonblocking_std_listener, check_content_length_cap,
    check_request_header_caps, evaluate_origin_headers_strict, extract_collab_rest_auth_context,
    extract_strict_host_header, handle_collab_http_or_ws_request,
    handle_collab_http_or_ws_request_bounded, handle_collab_http_or_ws_request_with_origin,
    has_websocket_upgrade_header, is_collab_http_or_ws_path, read_axum_body_bytes_bounded,
    read_axum_body_bytes_bounded_with_timeouts, read_axum_body_utf8_bounded,
    serve_hardened_http1_router, serve_hardened_http1_router_with_max_connections,
    upgrade_collab_ws_with_context,
};
pub use rest_dispatch::{
    CollabRestAuthContext, dispatch_collab_rest_call, dispatch_collab_rest_call_typed,
    dispatch_collab_rest_call_with_auth, resolve_http_effective_role, verify_http_write_rbac,
};
use tokio::sync::watch;
pub(super) use ws_loop::client_message_peer_id;

use self::http_adapter::{
    attach_collab_cors_headers, build_bytes_response, forbidden_collab_origin_response,
    handle_collab_request_internal,
};
use super::{CollabSessionManager, normalize_session_hash};

/// Canonical HTTP request method for collaborative REST dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
    Other,
}

impl std::str::FromStr for HttpMethod {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_ascii_str(s))
    }
}

impl HttpMethod {
    /// Returns the uppercase ASCII method name string slice.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Other => "OTHER",
        }
    }

    /// Parses an HTTP method string slice into [`HttpMethod`].
    #[must_use]
    pub fn from_ascii_str(s: &str) -> Self {
        match s {
            "GET" => Self::Get,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            "DELETE" => Self::Delete,
            _ => Self::Other,
        }
    }

    /// Converts an [`axum::http::Method`] reference into [`HttpMethod`].
    #[must_use]
    pub const fn from_axum(method: &Method) -> Self {
        match *method {
            Method::GET => Self::Get,
            Method::POST => Self::Post,
            Method::PUT => Self::Put,
            Method::DELETE => Self::Delete,
            _ => Self::Other,
        }
    }
}

/// HTTP 101 Switching Protocols status code.
pub const STATUS_SWITCHING_PROTOCOLS: u16 = 101;
/// HTTP 200 OK status code.
pub const STATUS_OK: u16 = 200;
/// HTTP 204 No Content status code.
pub const STATUS_NO_CONTENT: u16 = 204;
/// HTTP 400 Bad Request status code.
pub const STATUS_BAD_REQUEST: u16 = 400;
/// HTTP 403 Forbidden status code.
pub const STATUS_FORBIDDEN: u16 = 403;
/// HTTP 404 Not Found status code.
pub const STATUS_NOT_FOUND: u16 = 404;
/// HTTP 409 Conflict status code.
pub const STATUS_CONFLICT: u16 = 409;
/// HTTP 500 Internal Server Error status code.
pub const STATUS_INTERNAL_SERVER_ERROR: u16 = 500;

/// REST API route for listing or creating collaborative sessions.
pub const ROUTE_API_SESSIONS: &str = "/api/sessions";
/// REST API route prefix for session-specific operations.
pub const ROUTE_PREFIX_API_SESSIONS: &str = "/api/sessions/";
/// REST API route prefix for Vibe session-specific operations.
pub const ROUTE_PREFIX_API_TONA_SESSION: &str = "/api/tona/session/";
/// REST API route for Direct-AST document lens extraction.
pub const ROUTE_API_TONA_LENS: &str = "/api/tona/lens";
/// REST API route for predictive touch code completions.
pub const ROUTE_API_TONA_TOUCH_COMPLETIONS: &str = "/api/tona/touch_completions";
/// REST API route for module catalog and scales query.
pub const ROUTE_API_TONA_CATALOG: &str = "/api/tona/catalog";
/// WebSocket route prefix for single-port session upgrades.
pub const ROUTE_PREFIX_WS_SESSION: &str = "/ws/session/";

/// Route suffix for submitting an [`crate::collab::OpLogRecord`].
pub const ROUTE_SUFFIX_OP: &str = "/op";
/// Route suffix for submitting a surgical edit operation.
pub const ROUTE_SUFFIX_EDIT: &str = "/edit";
/// Route suffix for snapshots and WAL entries.
pub const ROUTE_SUFFIX_SNAPSHOTS: &str = "/snapshots";

/// HTTP header name for Content-Type.
pub const HEADER_CONTENT_TYPE: &str = "Content-Type";
/// HTTP header value for application/json.
pub const HEADER_CONTENT_TYPE_JSON: &str = "application/json";
/// HTTP header name for Access-Control-Allow-Origin.
pub const HEADER_CORS_ALLOW_ORIGIN: &str = "Access-Control-Allow-Origin";
/// HTTP header value wildcard for CORS.
pub const HEADER_CORS_WILDCARD: &str = "*";
/// HTTP header name for Access-Control-Allow-Methods.
pub const HEADER_CORS_ALLOW_METHODS: &str = "Access-Control-Allow-Methods";
/// HTTP header value for allowed CORS methods.
pub const CORS_ALLOWED_METHODS: &str = "GET, POST, OPTIONS, PUT, DELETE";
/// HTTP header name for Access-Control-Allow-Headers.
pub const HEADER_CORS_ALLOW_HEADERS: &str = "Access-Control-Allow-Headers";
/// HTTP header value for allowed CORS headers.
pub const CORS_ALLOWED_HEADERS: &str = "Content-Type, Authorization, X-Tona-Auth-Token, X-Tona-Role, X-Tona-Capability, X-Requested-With, X-Tona-Session-Id, X-Session-Id";
/// HTTP header name specifying caller collaborative role on REST endpoints.
pub const HEADER_X_TONA_ROLE: &str = "X-Tona-Role";
/// HTTP header name carrying an HMAC-signed JSON `CapabilityToken` on REST endpoints.
pub const HEADER_X_TONA_CAPABILITY: &str = "X-Tona-Capability";
/// HTTP header name for Sec-WebSocket-Key.
pub const HEADER_SEC_WEBSOCKET_KEY: &str = "Sec-WebSocket-Key";
/// HTTP header name for Sec-WebSocket-Accept.
pub const HEADER_SEC_WEBSOCKET_ACCEPT: &str = "Sec-WebSocket-Accept";
/// HTTP header name for Upgrade.
pub const HEADER_UPGRADE: &str = "Upgrade";
/// HTTP header name for Connection.
pub const HEADER_CONNECTION: &str = "Connection";
/// HTTP header value for WebSocket protocol.
pub const HEADER_VALUE_WEBSOCKET: &str = "websocket";

pub const KEY_SESSIONS: &str = "sessions";
pub const KEY_ERROR: &str = "error";
pub const KEY_HASH: &str = "hash";
pub const KEY_TITLE: &str = "title";
pub const KEY_CODE: &str = "code";
pub const KEY_CURSOR_BYTE: &str = "cursor_byte";
pub const KEY_COMPLETIONS: &str = "completions";
pub const KEY_COUNT: &str = "count";
pub const KEY_MODULES: &str = "modules";
pub const KEY_SCALES: &str = "scales";
pub const KEY_PRESETS: &str = "presets";
pub const KEY_PEER_ID: &str = "peer_id";
pub const KEY_LABEL: &str = "label";
pub const KEY_SESSION_HASH: &str = "session_hash";
pub const KEY_WAL_ENTRIES: &str = "wal_entries";

pub const DEFAULT_SNAPSHOT_PEER_ID: &str = "anonymous";
pub const DEFAULT_SNAPSHOT_LABEL: &str = "Manual Snapshot";
pub const EMPTY_JSON_OBJECT: &str = "{}";

pub(super) const HEADER_VARY: &str = "Vary";

/// JSON request body DTO for `POST /api/sessions` (`M41.13`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub struct CreateSessionRequest {
    #[serde(default)]
    pub hash: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub files: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(serde::Deserialize, Default)]
struct ExtractLensPayload {
    #[serde(default)]
    code: Option<String>,
}

#[derive(serde::Deserialize, Default)]
struct TouchCompletionsPayload {
    #[serde(default)]
    code: String,
    #[serde(default)]
    cursor_byte: usize,
}

#[derive(serde::Deserialize, Default)]
struct CreateSnapshotPayload {
    #[serde(default)]
    peer_id: Option<String>,
    #[serde(default)]
    label: Option<String>,
}

/// Target upper-bound latency (`15 ms`) for draining WebSocket broadcast channels with `0` network `Ping`s.
pub const WS_READ_POLL_TIMEOUT_MS: u64 = 15;

/// Maximum simultaneous in-flight request/WS slots held by [`CollabServerHandle`].
pub const MAX_COLLAB_CONCURRENT_THREADS: usize = 64;

/// Maximum number of stored `/cloud/<key>` blobs held in memory by [`CollabServerHandle`].
pub const MAX_CLOUD_OBJECTS_COUNT: usize = 1_024;

/// Maximum total byte footprint of in-memory `/cloud/<key>` blobs (`64 MiB`).
pub const MAX_CLOUD_OBJECTS_TOTAL_BYTES: usize = 64 * 1024 * 1024;

const COLLAB_TOKIO_WORKER_THREADS: usize = 4;

struct ActiveThreadSlotGuard(Arc<AtomicUsize>);

impl Drop for ActiveThreadSlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_thread_slot(counter: &Arc<AtomicUsize>) -> Option<ActiveThreadSlotGuard> {
    let mut cur = counter.load(Ordering::Acquire);
    loop {
        if cur >= MAX_COLLAB_CONCURRENT_THREADS {
            return None;
        }
        match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Some(ActiveThreadSlotGuard(Arc::clone(counter))),
            Err(actual) => cur = actual,
        }
    }
}

#[derive(Debug, Default)]
struct BoundedCloudObjectStore {
    entries: HashMap<String, Vec<u8>>,
    total_bytes: usize,
}

impl BoundedCloudObjectStore {
    fn try_insert(&mut self, key: String, value: Vec<u8>) -> Result<(), &'static str> {
        let prev_len = self.entries.get(&key).map_or(0, Vec::len);
        if prev_len == 0 && self.entries.len() >= MAX_CLOUD_OBJECTS_COUNT {
            return Err("Cloud object store entry count limit reached");
        }
        let next_total = self
            .total_bytes
            .saturating_sub(prev_len)
            .checked_add(value.len())
            .filter(|&sum| sum <= MAX_CLOUD_OBJECTS_TOTAL_BYTES)
            .ok_or("Cloud object store byte capacity exceeded")?;
        self.total_bytes = next_total;
        self.entries.insert(key, value);
        Ok(())
    }

    fn get_cloned(&self, key: &str) -> Option<Vec<u8>> {
        self.entries.get(key).cloned()
    }
}

pub(super) fn serialize_collab_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|err| {
        tracing::warn!(error = %err, "Failed to serialize collab JSON payload");
        EMPTY_JSON_OBJECT.to_string()
    })
}

#[derive(serde::Serialize)]
struct CollabBodyLimitErrorResponse<'a> {
    status: &'static str,
    error: &'a str,
    message: &'a str,
}

#[derive(serde::Serialize)]
struct CloudStoredResponse {
    status: &'static str,
}

#[derive(serde::Serialize)]
struct SimpleCollabError<'a> {
    error: &'a str,
}

#[derive(Clone)]
struct CollabServerAppState {
    manager: CollabSessionManager,
    cloud_objects: Arc<Mutex<BoundedCloudObjectStore>>,
    active_slots: Arc<AtomicUsize>,
    bound_addr: SocketAddr,
    shutdown_flag: Arc<AtomicBool>,
    shutdown_rx: watch::Receiver<bool>,
}

/// Canonical alias for a running collaborative HTTP + WebSocket server handle.
pub type CollabWsServer = CollabServerHandle;

/// Handle to a running single-port collaborative HTTP + WebSocket server instance (`axum`).
pub struct CollabServerHandle {
    local_addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    shutdown_tx: Option<watch::Sender<bool>>,
    manager: CollabSessionManager,
    http_join_handle: Option<JoinHandle<()>>,
}

impl core::fmt::Debug for CollabServerHandle {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CollabServerHandle")
            .field("local_addr", &self.local_addr)
            .field("shutdown", &self.shutdown)
            .field("manager", &self.manager)
            .finish_non_exhaustive()
    }
}

impl CollabServerHandle {
    /// Binds and spawns a loopback-only single-port collaborative HTTP + WebSocket server.
    ///
    /// # Errors
    /// Returns [`std::io::ErrorKind::PermissionDenied`] if `bind_addr` is non-loopback (directing
    /// callers to `tona-server --auth-token`), or any socket/runtime startup I/O failure.
    pub fn try_bind(bind_addr: &str, manager: CollabSessionManager) -> std::io::Result<Self> {
        Self::try_spawn(bind_addr, manager)
    }

    /// Spawns a loopback-only single-port collaborative HTTP + WebSocket server.
    ///
    /// # Errors
    /// Returns [`std::io::ErrorKind::PermissionDenied`] if `bind_addr` resolves to any non-loopback
    /// address (explaining to use `tona-server --auth-token`), or any socket/thread I/O failure.
    pub fn try_spawn(bind_addr: &str, manager: CollabSessionManager) -> std::io::Result<Self> {
        let (std_listener, local_addr) = bind_loopback_only_std_listener(bind_addr)?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let app_state = CollabServerAppState {
            manager: manager.clone(),
            cloud_objects: Arc::new(Mutex::new(BoundedCloudObjectStore::default())),
            active_slots: Arc::new(AtomicUsize::new(0)),
            bound_addr: local_addr,
            shutdown_flag: Arc::clone(&shutdown),
            shutdown_rx: shutdown_rx.clone(),
        };

        let http_join_handle = thread::Builder::new()
            .name(String::from("tona-collab-axum"))
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(COLLAB_TOKIO_WORKER_THREADS)
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(err) => {
                        eprintln!("[collab::ws] Failed to build Tokio runtime: {err}");
                        return;
                    }
                };
                rt.block_on(async move {
                    let router = Router::new()
                        .fallback(handle_collab_axum_entry)
                        .with_state(app_state);
                    if let Err(err) =
                        serve_hardened_http1_router(std_listener, router, shutdown_rx).await
                    {
                        eprintln!("[collab::ws] Server loop exited with error: {err}");
                    }
                });
            })?;

        Ok(Self {
            local_addr,
            shutdown,
            shutdown_tx: Some(shutdown_tx),
            manager,
            http_join_handle: Some(http_join_handle),
        })
    }

    /// Binds and spawns a single-port collaborative HTTP + WebSocket server on loopback `bind_addr`.
    ///
    /// # Errors
    /// Returns an error string if `bind_addr` is non-loopback (`PermissionDenied`; use
    /// `tona-server --auth-token`) or the TCP listener / Tokio runtime cannot initialize.
    pub fn bind(bind_addr: &str, manager: CollabSessionManager) -> Result<Self, String> {
        Self::try_bind(bind_addr, manager).map_err(|err| format!("{}: {err}", err.kind()))
    }

    /// Spawns a single-port collaborative HTTP + WebSocket server bound to loopback `bind_addr`.
    ///
    /// # Errors
    /// Returns an error string if `bind_addr` is non-loopback (`PermissionDenied`; use
    /// `tona-server --auth-token`) or the listener cannot bind.
    pub fn spawn(bind_addr: &str, manager: CollabSessionManager) -> Result<Self, String> {
        Self::try_spawn(bind_addr, manager).map_err(|err| format!("{}: {err}", err.kind()))
    }

    /// Returns the bound HTTP + WebSocket socket address (`127.0.0.1:<port>`).
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns the base `http://127.0.0.1:<port>` URL.
    #[must_use]
    pub fn http_base_url(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    /// Returns the single-port WebSocket URL (`ws://127.0.0.1:<port>/ws/session/<hash>`) for a session hash.
    #[must_use]
    pub fn ws_session_url(&self, session_hash: &str) -> String {
        let norm = normalize_session_hash(session_hash);
        format!("ws://{}/ws/session/{norm}", self.local_addr)
    }

    /// Returns a reference to the underlying `CollabSessionManager`.
    #[must_use]
    pub const fn manager(&self) -> &CollabSessionManager {
        &self.manager
    }

    /// Signals the single-port server to stop accepting connections and joins the runtime thread.
    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(tx) = self.shutdown_tx.take()
            && let Err(err) = tx.send(true)
        {
            tracing::debug!(error = %err, "CollabServerHandle shutdown channel already closed");
        }
        if let Some(handle) = self.http_join_handle.take()
            && let Err(_panic_payload) = handle.join()
        {
            eprintln!("[collab::ws] Server loop thread panicked during shutdown");
        }
    }
}

impl Drop for CollabServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn handle_collab_axum_entry(
    State(state): State<CollabServerAppState>,
    req: Request,
) -> Response {
    if let Some(header_err_resp) = check_request_header_caps(req.uri(), req.headers()) {
        return header_err_resp;
    }

    let Some(slot_guard) = try_acquire_thread_slot(&state.active_slots) else {
        let json = serialize_collab_json(&SimpleCollabError {
            error: "Too many concurrent collaboration requests",
        });
        return build_bytes_response(
            STATUS_SERVICE_UNAVAILABLE,
            Some(HEADER_CONTENT_TYPE_JSON),
            json.into_bytes(),
        );
    };

    let host_opt = match extract_strict_host_header(req.headers()) {
        Ok(host) => host,
        Err(reason) => return bad_host_header_response(reason),
    };

    let (origin_outcome, origin_malformed) =
        evaluate_origin_headers_strict(req.headers(), host_opt, Some(state.bound_addr), &[]);
    if origin_malformed {
        return forbidden_collab_origin_response();
    }
    let allowed_origin = match origin_outcome {
        crate::server_hardening::OriginPolicyOutcome::Allowed(ref origin) => Some(origin.clone()),
        crate::server_hardening::OriginPolicyOutcome::NoOrigin
        | crate::server_hardening::OriginPolicyOutcome::Denied => None,
    };

    if req.method() == Method::OPTIONS {
        if matches!(
            origin_outcome,
            crate::server_hardening::OriginPolicyOutcome::Denied
        ) {
            return forbidden_collab_origin_response();
        }
        let mut resp = build_bytes_response(STATUS_NO_CONTENT, None, Vec::new());
        attach_collab_cors_headers(resp.headers_mut(), allowed_origin.as_deref(), true);
        return resp;
    }

    let path = req.uri().path().to_string();
    let is_mutating_or_ws = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::DELETE | Method::PATCH
    ) || path.starts_with(ROUTE_PREFIX_WS_SESSION)
        || has_websocket_upgrade_header(req.headers());
    if is_mutating_or_ws
        && matches!(
            origin_outcome,
            crate::server_hardening::OriginPolicyOutcome::Denied
        )
    {
        return forbidden_collab_origin_response();
    }

    if let Some(cloud_key) = path.strip_prefix("/cloud/") {
        if let Some(cloud_resp) = handle_cloud_object_route(
            req.method().clone(),
            cloud_key,
            req,
            &state,
            allowed_origin.as_deref(),
        )
        .await
        {
            return cloud_resp;
        }
        let not_found = serialize_collab_json(&SimpleCollabError { error: "Not Found" });
        return build_bytes_response(
            STATUS_NOT_FOUND,
            Some(HEADER_CONTENT_TYPE_JSON),
            not_found.into_bytes(),
        );
    }

    let slot_arc: Arc<dyn Send + Sync> = Arc::new(slot_guard);
    match handle_collab_request_internal(
        req,
        WsUpgradeContext {
            manager: &state.manager,
            max_text_body_bytes: crate::server_hardening::MAX_TEXT_REQUEST_BODY_BYTES,
            allowed_cors_origin: allowed_origin.as_deref(),
            shutdown_flag: Arc::clone(&state.shutdown_flag),
            shutdown_rx: Some(state.shutdown_rx.clone()),
            slot_guard: Some(slot_arc),
        },
    )
    .await
    {
        Ok(CollabDispatchOutcome::Handled(resp)) => resp,
        Ok(CollabDispatchOutcome::Unhandled(_unhandled)) => {
            let json = serialize_collab_json(&SimpleCollabError { error: "Not Found" });
            build_bytes_response(
                STATUS_NOT_FOUND,
                Some(HEADER_CONTENT_TYPE_JSON),
                json.into_bytes(),
            )
        }
        Err(err) => {
            eprintln!("[collab::ws] Request handler error: {err}");
            let json = serialize_collab_json(&SimpleCollabError { error: &err });
            build_bytes_response(
                STATUS_INTERNAL_SERVER_ERROR,
                Some(HEADER_CONTENT_TYPE_JSON),
                json.into_bytes(),
            )
        }
    }
}

async fn handle_cloud_object_route(
    method: Method,
    cloud_key: &str,
    req: Request,
    state: &CollabServerAppState,
    allowed_origin: Option<&str>,
) -> Option<Response> {
    match method {
        Method::PUT | Method::POST => {
            if let Err(err) = check_content_length_cap(
                req.headers(),
                crate::server_hardening::MAX_BINARY_UPLOAD_BODY_BYTES,
            ) {
                return Some(axum_body_read_error_response(err, allowed_origin, false));
            }
            let body_bytes = match read_axum_body_bytes_bounded(
                req.into_body(),
                crate::server_hardening::MAX_BINARY_UPLOAD_BODY_BYTES,
            )
            .await
            {
                Ok(bytes) => bytes,
                Err(err) => {
                    return Some(axum_body_read_error_response(err, allowed_origin, false));
                }
            };
            let insert_res = match state.cloud_objects.lock() {
                Ok(mut guard) => guard.try_insert(cloud_key.to_string(), body_bytes),
                Err(poisoned) => poisoned
                    .into_inner()
                    .try_insert(cloud_key.to_string(), body_bytes),
            };
            if let Err(limit_msg) = insert_res {
                let payload = serialize_collab_json(&CollabBodyLimitErrorResponse {
                    status: "error",
                    error: "Payload Too Large",
                    message: limit_msg,
                });
                return Some(build_bytes_response(
                    crate::server_hardening::STATUS_PAYLOAD_TOO_LARGE,
                    Some(HEADER_CONTENT_TYPE_JSON),
                    payload.into_bytes(),
                ));
            }
            let ok_json = serialize_collab_json(&CloudStoredResponse { status: "stored" });
            Some(build_bytes_response(
                STATUS_OK,
                Some(HEADER_CONTENT_TYPE_JSON),
                ok_json.into_bytes(),
            ))
        }
        Method::GET => {
            let found = match state.cloud_objects.lock() {
                Ok(guard) => guard.get_cloned(cloud_key),
                Err(err) => {
                    eprintln!("[collab::ws] Cloud object store lock error: {err}");
                    None
                }
            };
            if let Some(bytes) = found {
                Some(build_bytes_response(
                    STATUS_OK,
                    Some(crate::server_hardening::HEADER_CONTENT_TYPE_OCTET_STREAM),
                    bytes,
                ))
            } else {
                let json = serialize_collab_json(&SimpleCollabError { error: "not_found" });
                Some(build_bytes_response(
                    STATUS_NOT_FOUND,
                    Some(HEADER_CONTENT_TYPE_JSON),
                    json.into_bytes(),
                ))
            }
        }
        _ => None,
    }
}
