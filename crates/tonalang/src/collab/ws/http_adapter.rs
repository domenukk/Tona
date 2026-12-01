//! Hardened `axum` / `hyper` HTTP/1.1 + WebSocket adapter (`256` TCP semaphore, `15 s` read /
//! `30 s` total body & write timeouts, `8 KiB` line & `128` header caps -> `431`, `413` / `408`).

use std::{
    future::Future,
    io,
    net::{SocketAddr, ToSocketAddrs as _},
    pin::Pin,
    sync::{Arc, atomic::AtomicBool},
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, HttpBody as _},
    extract::{FromRequestParts as _, Request, ws::WebSocketUpgrade},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    response::Response,
};
use http_body_util::BodyExt as _;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::{Semaphore, watch},
};

use super::{
    CORS_ALLOWED_HEADERS, CORS_ALLOWED_METHODS, CollabRestAuthContext, HEADER_CONNECTION,
    HEADER_CONTENT_TYPE, HEADER_CONTENT_TYPE_JSON, HEADER_CORS_ALLOW_HEADERS,
    HEADER_CORS_ALLOW_METHODS, HEADER_CORS_ALLOW_ORIGIN, HEADER_VARY, HEADER_X_TONA_CAPABILITY,
    HEADER_X_TONA_ROLE, HttpMethod, ROUTE_API_SESSIONS, ROUTE_API_TONA_CATALOG,
    ROUTE_API_TONA_LENS, ROUTE_API_TONA_TOUCH_COMPLETIONS, ROUTE_PREFIX_API_SESSIONS,
    ROUTE_PREFIX_API_TONA_SESSION, ROUTE_PREFIX_WS_SESSION, STATUS_BAD_REQUEST, STATUS_FORBIDDEN,
    dispatch_collab_rest_call_with_auth, serialize_collab_json,
    ws_loop::{
        WsSessionTaskArgs, WsSubscriptionGuard, parse_ws_query_role_strict,
        run_axum_websocket_session,
    },
};
use crate::{
    collab::{CollabSessionError, CollabSessionManager, normalize_session_hash},
    server_hardening::{
        BodyReadFailure, HEADER_ORIGIN, HEADER_VALUE_NOSNIFF, HEADER_X_CONTENT_TYPE_OPTIONS,
        OriginPolicyOutcome, STATUS_PAYLOAD_TOO_LARGE, evaluate_request_origin,
    },
};

/// Maximum simultaneous accepted TCP connections served across pre-header, HTTP, and WS phases (`256`).
pub const MAX_CONCURRENT_TCP_CONNECTIONS: usize = 256;

/// Maximum byte length of a single HTTP request target or `Name: Value` header line (`8 KiB`).
pub const MAX_HTTP_HEADER_LINE_BYTES: usize = 8_192;

/// Maximum number of HTTP headers accepted on a single request (`128`).
pub const MAX_HTTP_HEADERS_COUNT: usize = 128;

/// Maximum HTTP/1.1 header parse buffer before Hyper rejects with `431` (`64 KiB`).
pub const MAX_HTTP1_PARSE_BUF_BYTES: usize = 64 * 1024;

/// Per-header and per-chunk HTTP read timeout (`15 s`).
pub const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum cumulative wall-clock time allowed to read an entire HTTP request body (`30 s`).
pub const MAX_TOTAL_BODY_READ_DURATION: Duration = Duration::from_secs(30);

/// Per-socket HTTP/WebSocket write stall timeout (`30 s`).
pub const HTTP_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// HTTP `408 Request Timeout` status code.
pub const STATUS_REQUEST_TIMEOUT: u16 = 408;

/// HTTP `431 Request Header Fields Too Large` status code.
pub const STATUS_REQUEST_HEADER_FIELDS_TOO_LARGE: u16 = 431;

/// HTTP `503 Service Unavailable` status code.
pub const STATUS_SERVICE_UNAVAILABLE: u16 = 503;

const HEADER_VALUE_CONNECTION_CLOSE: &str = "close";
const HEADER_SEPARATOR_LEN: usize = 2;
const TCP_ACCEPT_BACKOFF: Duration = Duration::from_millis(10);

/// Accepted remote TCP peer address inserted into HTTP request extensions by [`serve_hardened_http1_router_with_max_connections`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientPeerAddr(pub SocketAddr);

/// Categorized error when reading a bounded `axum` request body with a per-chunk read timeout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxumBodyReadError {
    /// Body stream stalled longer than [`HTTP_READ_TIMEOUT`].
    TimedOut,
    /// Body violated `max_bytes`, I/O, or UTF-8 invariants.
    Failure(BodyReadFailure),
}

/// Outcome of dispatching an [`axum::extract::Request`] against collaborative HTTP/WS routes.
#[derive(Debug)]
pub enum CollabDispatchOutcome {
    /// Route matched and produced an [`axum::response::Response`].
    Handled(Response),
    /// Route was not a collaborative REST or `/ws/session/*` endpoint; returns unconsumed `Request`.
    Unhandled(Request),
}

#[derive(serde::Serialize)]
struct CollabHttpStatusErrorPayload<'a> {
    status: &'static str,
    error: &'a str,
    message: &'a str,
}

#[derive(serde::Serialize)]
struct CollabSimpleErrorPayload<'a> {
    error: &'a str,
}

/// TCP stream wrapper enforcing a bounded [`HTTP_WRITE_TIMEOUT`] (`30 s`) on stalled writes.
struct WriteTimeoutTcpStream {
    stream: TcpStream,
    write_deadline: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl WriteTimeoutTcpStream {
    const fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            write_deadline: None,
        }
    }

    fn poll_with_write_deadline<T>(
        &mut self,
        cx: &mut Context<'_>,
        inner_poll: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        match inner_poll {
            Poll::Ready(res) => {
                self.write_deadline = None;
                Poll::Ready(res)
            }
            Poll::Pending => {
                let deadline = self
                    .write_deadline
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(HTTP_WRITE_TIMEOUT)));
                if deadline.as_mut().poll(cx).is_ready() {
                    self.write_deadline = None;
                    Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "HTTP socket write timed out",
                    )))
                } else {
                    Poll::Pending
                }
            }
        }
    }
}

impl AsyncRead for WriteTimeoutTcpStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for WriteTimeoutTcpStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let res = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.poll_with_write_deadline(cx, res)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let res = Pin::new(&mut self.stream).poll_flush(cx);
        self.poll_with_write_deadline(cx, res)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let res = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.poll_with_write_deadline(cx, res)
    }
}

/// Synchronously binds a non-blocking [`std::net::TcpListener`] (supporting `:0` ephemeral ports)
/// and resolves its bound [`SocketAddr`] before spawning any async runtime.
///
/// # Errors
/// Returns an error string if binding, reading `local_addr()`, or `set_nonblocking(true)` fails.
pub fn bind_nonblocking_std_listener(
    bind_addr: &str,
) -> Result<(std::net::TcpListener, SocketAddr), String> {
    let std_listener = std::net::TcpListener::bind(bind_addr)
        .map_err(|e| format!("Failed to bind HTTP/WebSocket listener to '{bind_addr}': {e}"))?;
    let local_addr = std_listener
        .local_addr()
        .map_err(|e| format!("Failed to resolve IP listen address for '{bind_addr}': {e}"))?;
    std_listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to enable non-blocking mode on '{bind_addr}': {e}"))?;
    Ok((std_listener, local_addr))
}

/// Binds a non-blocking [`std::net::TcpListener`] strictly restricted to loopback IP addresses
/// (`127.0.0.0/8` or `::1`) for unauthenticated local [`super::CollabServerHandle`] instances.
///
/// # Errors
/// Returns [`io::ErrorKind::PermissionDenied`] if `bind_addr` resolves to any non-loopback address
/// (directing callers to `tona-server --auth-token`), or the underlying socket I/O error.
pub fn bind_loopback_only_std_listener(
    bind_addr: &str,
) -> io::Result<(std::net::TcpListener, SocketAddr)> {
    let resolved: Vec<SocketAddr> = bind_addr.to_socket_addrs()?.collect();
    if resolved.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Bind address '{bind_addr}' resolved to zero socket addresses"),
        ));
    }
    for candidate in &resolved {
        if !candidate.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "Refusing to bind unauthenticated CollabWsServer to non-loopback address '{bind_addr}' ({candidate}); bind to loopback (127.0.0.1 or [::1]) or use `tona-server --auth-token <TOKEN>`"
                ),
            ));
        }
    }
    let std_listener = std::net::TcpListener::bind(resolved.as_slice())?;
    let local_addr = std_listener.local_addr()?;
    if !local_addr.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "Refusing non-loopback bound address '{local_addr}' on CollabWsServer; use `tona-server --auth-token <TOKEN>`"
            ),
        ));
    }
    std_listener.set_nonblocking(true)?;
    Ok((std_listener, local_addr))
}

/// Serves an [`axum::Router`] over `std_listener` using a hardened Hyper HTTP/1.1 connection loop
/// capped at [`MAX_CONCURRENT_TCP_CONNECTIONS`] simultaneous TCP sockets.
///
/// # Errors
/// Returns an error string if converting `std_listener` to a Tokio listener fails.
pub async fn serve_hardened_http1_router(
    std_listener: std::net::TcpListener,
    router: Router,
    shutdown_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    serve_hardened_http1_router_with_max_connections(
        std_listener,
        router,
        shutdown_rx,
        MAX_CONCURRENT_TCP_CONNECTIONS,
    )
    .await
}

/// Serves an [`axum::Router`] over `std_listener` with a bounded pre-header TCP connection cap.
///
/// Enforces `max_connections` concurrent sockets, `15 s` header read timeout, `30 s` write
/// timeout, `128` header count cap, and `64 KiB` header buffer limit.
///
/// # Errors
/// Returns an error string if converting `std_listener` to a Tokio listener fails.
pub async fn serve_hardened_http1_router_with_max_connections(
    std_listener: std::net::TcpListener,
    router: Router,
    mut shutdown_rx: watch::Receiver<bool>,
    max_connections: usize,
) -> Result<(), String> {
    let listener = TcpListener::from_std(std_listener)
        .map_err(|e| format!("Failed to register TcpListener with Tokio reactor: {e}"))?;
    let conn_cap = max_connections.max(1);
    let conn_semaphore = Arc::new(Semaphore::new(conn_cap));

    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let (sock, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(err) => {
                        tracing::debug!(error = %err, "Transient TCP accept error");
                        tokio::time::sleep(TCP_ACCEPT_BACKOFF).await;
                        continue;
                    }
                };
                let Ok(conn_permit) = Arc::clone(&conn_semaphore).try_acquire_owned() else {
                    tracing::warn!(
                        peer = %peer_addr,
                        max_connections = conn_cap,
                        "Dropping TCP connection before header read: semaphore limit reached"
                    );
                    {
                        let _closed_sock = sock;
                    }
                    continue;
                };
                if let Err(err) = sock.set_nodelay(true) {
                    tracing::debug!(error = %err, "Failed setting TCP_NODELAY on accepted socket");
                }
                let io = TokioIo::new(WriteTimeoutTcpStream::new(sock));
                let conn_router = router.clone();
                let svc = hyper::service::service_fn(
                    move |mut req: hyper::Request<hyper::body::Incoming>| {
                        let mut app = conn_router.clone();
                        req.extensions_mut().insert(ClientPeerAddr(peer_addr));
                        async move {
                            use tower::Service as _;
                            app.call(req.map(Body::new)).await
                        }
                    },
                );
                let mut conn_shutdown_rx = shutdown_rx.clone();
                tokio::spawn(async move {
                    let _held_conn_permit = conn_permit;
                    let mut http = http1::Builder::new();
                    http.timer(TokioTimer::new())
                        .header_read_timeout(Some(HTTP_READ_TIMEOUT))
                        .max_headers(MAX_HTTP_HEADERS_COUNT)
                        .max_header_size(MAX_HTTP1_PARSE_BUF_BYTES)
                        .max_buf_size(MAX_HTTP1_PARSE_BUF_BYTES)
                        .title_case_headers(true);
                    let conn = http.serve_connection(io, svc).with_upgrades();
                    tokio::pin!(conn);
                    loop {
                        tokio::select! {
                            res = conn.as_mut() => {
                                if let Err(err) = res {
                                    tracing::debug!(error = %err, "HTTP/1.1 connection closed with protocol/IO notice");
                                }
                                break;
                            }
                            changed = conn_shutdown_rx.changed() => {
                                if changed.is_err() || *conn_shutdown_rx.borrow() {
                                    conn.as_mut().graceful_shutdown();
                                }
                            }
                        }
                    }
                });
            }
        }
    }
    Ok(())
}

pub(super) fn insert_header_checked(headers: &mut HeaderMap, name: &'static str, value: &str) {
    let Ok(hdr_name) = HeaderName::from_bytes(name.as_bytes()) else {
        tracing::warn!(name, "Invalid HTTP header name skipped");
        return;
    };
    let Ok(hdr_val) = HeaderValue::from_str(value) else {
        tracing::warn!(name, "Invalid HTTP header value skipped");
        return;
    };
    headers.insert(hdr_name, hdr_val);
}

pub(super) fn attach_collab_cors_headers(
    headers: &mut HeaderMap,
    allowed_origin: Option<&str>,
    include_methods_and_headers: bool,
) {
    insert_header_checked(headers, HEADER_VARY, HEADER_ORIGIN);
    if let Some(origin) = allowed_origin {
        insert_header_checked(headers, HEADER_CORS_ALLOW_ORIGIN, origin);
    }
    if include_methods_and_headers {
        insert_header_checked(headers, HEADER_CORS_ALLOW_METHODS, CORS_ALLOWED_METHODS);
        insert_header_checked(headers, HEADER_CORS_ALLOW_HEADERS, CORS_ALLOWED_HEADERS);
    }
}

pub(super) fn build_bytes_response(
    status: u16,
    content_type: Option<&str>,
    body_bytes: Vec<u8>,
) -> Response {
    let status_code = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut resp = Response::new(Body::from(body_bytes));
    *resp.status_mut() = status_code;
    if let Some(ct) = content_type {
        insert_header_checked(resp.headers_mut(), HEADER_CONTENT_TYPE, ct);
    }
    insert_header_checked(
        resp.headers_mut(),
        HEADER_X_CONTENT_TYPE_OPTIONS,
        HEADER_VALUE_NOSNIFF,
    );
    resp
}

/// Strictly inspects all `Host` headers in `headers`, rejecting duplicate entries (`count > 1`),
/// non-ASCII bytes (`to_str()` error), and blank values.
///
/// # Errors
/// Returns a static diagnostic string when the `Host` header set violates HTTP/1.1 policy.
pub fn extract_strict_host_header(headers: &HeaderMap) -> Result<Option<&str>, &'static str> {
    let mut iter = headers.get_all(header::HOST).iter();
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err("Duplicate Host headers are forbidden");
    }
    let decoded = first.to_str().map_err(|err| {
        tracing::debug!(error = %err, "Rejected non-ASCII Host header");
        "Non-ASCII Host header is forbidden"
    })?;
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return Err("Empty Host header is forbidden");
    }
    Ok(Some(trimmed))
}

/// Builds a `400 Bad Request` JSON response for invalid or duplicate `Host` headers.
#[must_use]
pub fn bad_host_header_response(reason: &str) -> Response {
    let json = serialize_collab_json(&CollabHttpStatusErrorPayload {
        status: "error",
        error: "Bad Request",
        message: reason,
    });
    let mut resp = build_bytes_response(
        STATUS_BAD_REQUEST,
        Some(HEADER_CONTENT_TYPE_JSON),
        json.into_bytes(),
    );
    insert_header_checked(
        resp.headers_mut(),
        HEADER_CONNECTION,
        HEADER_VALUE_CONNECTION_CLOSE,
    );
    resp
}

/// Evaluates all `Origin` headers in `headers` against server CORS/CSWSH policy.
///
/// Returns `(outcome, malformed_or_duplicate)`. If ANY `Origin` header is present and count `> 1`,
/// `to_str()` fails (e.g. non-ASCII `\x80`), or `trim().is_empty()`, immediately fails closed to
/// `(OriginPolicyOutcome::Denied, true)` — NEVER `OriginPolicyOutcome::NoOrigin`.
#[must_use]
pub fn evaluate_origin_headers_strict(
    headers: &HeaderMap,
    host_header: Option<&str>,
    bound_addr: Option<SocketAddr>,
    allowed_origins: &[String],
) -> (OriginPolicyOutcome, bool) {
    let mut iter = headers.get_all(header::ORIGIN).iter();
    let Some(first) = iter.next() else {
        return (OriginPolicyOutcome::NoOrigin, false);
    };
    if iter.next().is_some() {
        tracing::debug!("Rejected duplicate Origin request headers");
        return (OriginPolicyOutcome::Denied, true);
    }
    let Ok(decoded) = first.to_str() else {
        tracing::debug!("Rejected non-ASCII Origin request header");
        return (OriginPolicyOutcome::Denied, true);
    };
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        tracing::debug!("Rejected empty Origin request header");
        return (OriginPolicyOutcome::Denied, true);
    }
    (
        evaluate_request_origin(Some(trimmed), host_header, bound_addr, allowed_origins),
        false,
    )
}

/// Returns `true` when any `Upgrade` header token requests `websocket` (or carries malformed bytes).
#[must_use]
pub fn has_websocket_upgrade_header(headers: &HeaderMap) -> bool {
    headers.get_all(header::UPGRADE).iter().any(|val| {
        val.to_str().is_ok_and(|s| {
            s.split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("websocket"))
        })
    })
}

/// Extracts [`CollabRestAuthContext`] (`X-Tona-Role`, `X-Tona-Capability`, and `origin_denied`)
/// from all matching header instances in `headers`.
#[must_use]
pub fn extract_collab_rest_auth_context(
    headers: &HeaderMap,
    origin_denied: bool,
) -> CollabRestAuthContext {
    let mut role_headers = Vec::new();
    let mut has_invalid_role_header = false;
    for val in headers.get_all(HEADER_X_TONA_ROLE) {
        match val.to_str() {
            Ok(s) => role_headers.push(s.trim().to_string()),
            Err(err) => {
                tracing::debug!(error = %err, "Non-ASCII X-Tona-Role header failing closed");
                has_invalid_role_header = true;
            }
        }
    }
    let mut capability_headers = Vec::new();
    let mut has_invalid_capability_header = false;
    for val in headers.get_all(HEADER_X_TONA_CAPABILITY) {
        match val.to_str() {
            Ok(s) => capability_headers.push(s.trim().to_string()),
            Err(err) => {
                tracing::debug!(error = %err, "Non-ASCII X-Tona-Capability header rejected");
                has_invalid_capability_header = true;
            }
        }
    }
    CollabRestAuthContext {
        role_headers,
        has_invalid_role_header,
        capability_headers,
        has_invalid_capability_header,
        origin_denied,
    }
}

pub(super) fn forbidden_collab_origin_response() -> Response {
    let json = serialize_collab_json(&CollabSimpleErrorPayload {
        error: "Origin not allowed",
    });
    let mut resp = build_bytes_response(
        STATUS_FORBIDDEN,
        Some(HEADER_CONTENT_TYPE_JSON),
        json.into_bytes(),
    );
    insert_header_checked(resp.headers_mut(), HEADER_VARY, HEADER_ORIGIN);
    resp
}

/// Validates request-target length (`<= 8 KiB`), header count (`<= 128`), and per-header line
/// length (`<= 8 KiB`), returning a `431 Request Header Fields Too Large` response when exceeded.
#[must_use]
pub fn check_request_header_caps(uri: &Uri, headers: &HeaderMap) -> Option<Response> {
    let target_too_long = uri
        .path_and_query()
        .is_some_and(|pq| pq.as_str().len() > MAX_HTTP_HEADER_LINE_BYTES);
    let too_many_headers = headers.len() > MAX_HTTP_HEADERS_COUNT;
    let line_too_long = headers.iter().any(|(name, val)| {
        name.as_str()
            .len()
            .saturating_add(HEADER_SEPARATOR_LEN)
            .saturating_add(val.as_bytes().len())
            > MAX_HTTP_HEADER_LINE_BYTES
    });
    if !target_too_long && !too_many_headers && !line_too_long {
        return None;
    }
    let json = serialize_collab_json(&CollabHttpStatusErrorPayload {
        status: "error",
        error: "Request Header Fields Too Large",
        message: "HTTP request header exceeds maximum line size (8192 bytes) or count (128)",
    });
    let mut resp = build_bytes_response(
        STATUS_REQUEST_HEADER_FIELDS_TOO_LARGE,
        Some(HEADER_CONTENT_TYPE_JSON),
        json.into_bytes(),
    );
    insert_header_checked(
        resp.headers_mut(),
        HEADER_CONNECTION,
        HEADER_VALUE_CONNECTION_CLOSE,
    );
    Some(resp)
}

/// Validates declared `Content-Length` headers upfront before reading request body frames,
/// returning `413 Payload Too Large` immediately when `Content-Length > max_bytes`.
///
/// # Errors
/// Returns [`AxumBodyReadError::Failure`] when `Content-Length` exceeds `max_bytes` or is malformed.
pub fn check_content_length_cap(
    headers: &HeaderMap,
    max_bytes: usize,
) -> Result<(), AxumBodyReadError> {
    let mut seen_len: Option<u64> = None;
    for raw in headers.get_all(header::CONTENT_LENGTH) {
        let s = raw.to_str().map_err(|err| {
            AxumBodyReadError::Failure(BodyReadFailure::Io(format!(
                "Non-ASCII Content-Length header: {err}"
            )))
        })?;
        let trimmed = s.trim();
        if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AxumBodyReadError::Failure(BodyReadFailure::Io(
                String::from("Invalid Content-Length header"),
            )));
        }
        let parsed = trimmed.parse::<u64>().map_err(|err| {
            tracing::debug!(value = %trimmed, error = %err, "Overflowing Content-Length header");
            AxumBodyReadError::Failure(BodyReadFailure::PayloadTooLarge { max_bytes })
        })?;
        if let Some(prev) = seen_len
            && prev != parsed
        {
            return Err(AxumBodyReadError::Failure(BodyReadFailure::Io(
                String::from("Conflicting duplicate Content-Length headers"),
            )));
        }
        if parsed > max_bytes as u64 {
            return Err(AxumBodyReadError::Failure(
                BodyReadFailure::PayloadTooLarge { max_bytes },
            ));
        }
        seen_len = Some(parsed);
    }
    Ok(())
}

/// Reads an `axum` request [`Body`] up to `max_bytes` bytes while enforcing both `chunk_timeout`
/// per incoming frame AND an overall `total_timeout` wall-clock deadline across the entire body.
///
/// # Errors
/// Returns [`AxumBodyReadError::TimedOut`] on per-chunk or cumulative body timeout, or
/// [`AxumBodyReadError::Failure`] on upfront `Content-Length`/stream oversize or I/O failure.
pub async fn read_axum_body_bytes_bounded_with_timeouts(
    mut body: Body,
    max_bytes: usize,
    chunk_timeout: Duration,
    total_timeout: Duration,
) -> Result<Vec<u8>, AxumBodyReadError> {
    if body.size_hint().lower() > max_bytes as u64 {
        return Err(AxumBodyReadError::Failure(
            BodyReadFailure::PayloadTooLarge { max_bytes },
        ));
    }
    let total_deadline = tokio::time::Instant::now() + total_timeout;
    let mut out = Vec::new();
    loop {
        let remaining = total_deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(AxumBodyReadError::TimedOut);
        }
        let frame_wait = remaining.min(chunk_timeout);
        let next_frame = match tokio::time::timeout(frame_wait, body.frame()).await {
            Ok(frame_opt) => frame_opt,
            Err(_elapsed) => return Err(AxumBodyReadError::TimedOut),
        };
        let Some(frame_res) = next_frame else {
            break;
        };
        let frame = frame_res
            .map_err(|err| AxumBodyReadError::Failure(BodyReadFailure::Io(err.to_string())))?;
        if let Some(chunk) = frame.data_ref() {
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err(AxumBodyReadError::Failure(
                    BodyReadFailure::PayloadTooLarge { max_bytes },
                ));
            }
            out.extend_from_slice(chunk);
        }
    }
    Ok(out)
}

/// Reads an `axum` request [`Body`] up to `max_bytes` bytes with per-frame and total timeouts.
///
/// Rejects oversized size hints upfront (`413`) and enforces [`HTTP_READ_TIMEOUT`] (`15 s`) per
/// frame alongside [`MAX_TOTAL_BODY_READ_DURATION`] (`30 s`) cumulative read deadline.
///
/// # Errors
/// Returns [`AxumBodyReadError::TimedOut`] on read stall/slow-drip or [`AxumBodyReadError::Failure`]
/// when exceeding `max_bytes` or hitting an underlying stream error.
pub async fn read_axum_body_bytes_bounded(
    body: Body,
    max_bytes: usize,
) -> Result<Vec<u8>, AxumBodyReadError> {
    read_axum_body_bytes_bounded_with_timeouts(
        body,
        max_bytes,
        HTTP_READ_TIMEOUT,
        MAX_TOTAL_BODY_READ_DURATION,
    )
    .await
}

/// Reads a UTF-8 `axum` request [`Body`] bounded to `max_bytes` bytes with [`HTTP_READ_TIMEOUT`].
///
/// # Errors
/// Returns [`AxumBodyReadError`] on read timeout, payload limit violation, I/O error, or non-UTF-8 bytes.
pub async fn read_axum_body_utf8_bounded(
    body: Body,
    max_bytes: usize,
) -> Result<String, AxumBodyReadError> {
    let raw = read_axum_body_bytes_bounded(body, max_bytes).await?;
    String::from_utf8(raw)
        .map_err(|err| AxumBodyReadError::Failure(BodyReadFailure::InvalidUtf8(err.to_string())))
}

/// Converts an [`AxumBodyReadError`] into a JSON HTTP `413`, `408`, or `400` [`Response`].
#[must_use]
pub fn axum_body_read_error_response(
    err: AxumBodyReadError,
    allowed_origin: Option<&str>,
    include_cors_methods: bool,
) -> Response {
    let (status, payload, close_conn) = match err {
        AxumBodyReadError::TimedOut => {
            let json = serialize_collab_json(&CollabHttpStatusErrorPayload {
                status: "error",
                error: "Request Timeout",
                message: "Timed out reading HTTP request body",
            });
            (STATUS_REQUEST_TIMEOUT, json, true)
        }
        AxumBodyReadError::Failure(BodyReadFailure::PayloadTooLarge { max_bytes }) => {
            let msg = format!("Request body exceeds maximum allowed size of {max_bytes} bytes");
            let json = serialize_collab_json(&CollabHttpStatusErrorPayload {
                status: "error",
                error: "Payload Too Large",
                message: &msg,
            });
            (STATUS_PAYLOAD_TOO_LARGE, json, true)
        }
        AxumBodyReadError::Failure(BodyReadFailure::Io(io_err)) => {
            let msg = format!("Failed to read request body: {io_err}");
            let json = serialize_collab_json(&CollabHttpStatusErrorPayload {
                status: "error",
                error: &msg,
                message: &msg,
            });
            (STATUS_BAD_REQUEST, json, false)
        }
        AxumBodyReadError::Failure(BodyReadFailure::InvalidUtf8(utf8_err)) => {
            let msg = format!("Failed to read UTF-8 request body: {utf8_err}");
            let json = serialize_collab_json(&CollabHttpStatusErrorPayload {
                status: "error",
                error: &msg,
                message: &msg,
            });
            (STATUS_BAD_REQUEST, json, false)
        }
    };
    let mut resp =
        build_bytes_response(status, Some(HEADER_CONTENT_TYPE_JSON), payload.into_bytes());
    attach_collab_cors_headers(resp.headers_mut(), allowed_origin, include_cors_methods);
    if close_conn {
        insert_header_checked(
            resp.headers_mut(),
            HEADER_CONNECTION,
            HEADER_VALUE_CONNECTION_CLOSE,
        );
    }
    resp
}

/// Returns `true` when `path` targets a collaborative REST or `/ws/session/*` route.
#[must_use]
pub fn is_collab_http_or_ws_path(path: &str) -> bool {
    path.starts_with(ROUTE_PREFIX_WS_SESSION)
        || path == ROUTE_API_SESSIONS
        || path.starts_with(ROUTE_PREFIX_API_SESSIONS)
        || path.starts_with(ROUTE_PREFIX_API_TONA_SESSION)
        || path == ROUTE_API_TONA_LENS
        || path == ROUTE_API_TONA_TOUCH_COMPLETIONS
        || path == ROUTE_API_TONA_CATALOG
}

/// Parameter bundle for upgrading an authenticated `/ws/session/<hash>` request.
pub struct WsUpgradeContext<'a> {
    /// Underlying collaborative session manager.
    pub manager: &'a CollabSessionManager,
    /// Maximum UTF-8 WebSocket frame/message size in bytes.
    pub max_text_body_bytes: usize,
    /// Pre-validated `Access-Control-Allow-Origin` header value, if any.
    pub allowed_cors_origin: Option<&'a str>,
    /// Shared shutdown flag observed by the WebSocket session loop.
    pub shutdown_flag: Arc<AtomicBool>,
    /// Optional shutdown watch channel waking idle WebSocket tasks immediately on server stop.
    pub shutdown_rx: Option<watch::Receiver<bool>>,
    /// Optional concurrency slot guard held for the lifetime of the upgraded WebSocket session.
    pub slot_guard: Option<Arc<dyn Send + Sync>>,
}

impl core::fmt::Debug for WsUpgradeContext<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WsUpgradeContext")
            .field("manager", &self.manager)
            .field("max_text_body_bytes", &self.max_text_body_bytes)
            .field("allowed_cors_origin", &self.allowed_cors_origin)
            .field("shutdown_flag", &self.shutdown_flag)
            .field("shutdown_rx", &self.shutdown_rx)
            .field("has_slot_guard", &self.slot_guard.is_some())
            .finish()
    }
}

/// Upgrades an [`axum::extract::Request`] on `/ws/session/<raw_hash>` using `ctx`.
///
/// # Errors
/// Returns an error string if subscribing to the collaborative session fails.
pub async fn upgrade_collab_ws_with_context(
    req: Request,
    raw_hash: &str,
    query: &str,
    ctx: WsUpgradeContext<'_>,
) -> Result<Response, String> {
    let session_hash = normalize_session_hash(raw_hash);
    let (mut parts, _body) = req.into_parts();
    let ws_upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
        Ok(up) => up,
        Err(rejection) => {
            let msg = format!("Invalid WebSocket upgrade request: {rejection}");
            let json = serialize_collab_json(&CollabSimpleErrorPayload { error: &msg });
            let mut resp = build_bytes_response(
                STATUS_BAD_REQUEST,
                Some(HEADER_CONTENT_TYPE_JSON),
                json.into_bytes(),
            );
            attach_collab_cors_headers(resp.headers_mut(), ctx.allowed_cors_origin, false);
            return Ok(resp);
        }
    };

    let query_role = match parse_ws_query_role_strict(query) {
        Ok(role) => role,
        Err(reason) => {
            let json = serialize_collab_json(&CollabSimpleErrorPayload { error: reason });
            let mut resp = build_bytes_response(
                STATUS_BAD_REQUEST,
                Some(HEADER_CONTENT_TYPE_JSON),
                json.into_bytes(),
            );
            attach_collab_cors_headers(resp.headers_mut(), ctx.allowed_cors_origin, false);
            return Ok(resp);
        }
    };

    let mut upgrade_role = query_role;
    for raw_hdr in parts.headers.get_all(HEADER_X_TONA_ROLE) {
        let parsed = raw_hdr.to_str().map_or(
            crate::collab::SessionRole::ReadOnlyViewer,
            super::ws_loop::parse_session_role_fail_closed,
        );
        upgrade_role = Some(upgrade_role.map_or(parsed, |prev| prev.min(parsed)));
    }
    if upgrade_role.is_some_and(|r| !r.can_write_ast()) {
        match ctx.manager.session_exists(&session_hash) {
            Ok(true) => {}
            Ok(false) => {
                let msg = format!("Session '{session_hash}' not found");
                let json = serialize_collab_json(&CollabSimpleErrorPayload { error: &msg });
                let mut resp =
                    build_bytes_response(404, Some(HEADER_CONTENT_TYPE_JSON), json.into_bytes());
                attach_collab_cors_headers(resp.headers_mut(), ctx.allowed_cors_origin, false);
                return Ok(resp);
            }
            Err(err) => return Err(err),
        }
    }

    let (sub_id, initial_view, rx) = match ctx.manager.try_subscribe_session_with_id(&session_hash)
    {
        Ok(triple) => triple,
        Err(err @ CollabSessionError::SessionLimitExceeded { .. }) => {
            let msg = err.to_string();
            let json = serialize_collab_json(&CollabSimpleErrorPayload { error: &msg });
            let mut resp = build_bytes_response(
                STATUS_SERVICE_UNAVAILABLE,
                Some(HEADER_CONTENT_TYPE_JSON),
                json.into_bytes(),
            );
            attach_collab_cors_headers(resp.headers_mut(), ctx.allowed_cors_origin, false);
            return Ok(resp);
        }
        Err(CollabSessionError::Storage(err)) => return Err(err),
    };
    let sub_guard = WsSubscriptionGuard::new(
        ctx.manager.clone(),
        session_hash.clone(),
        sub_id,
        ctx.slot_guard,
    );
    let mgr_clone = ctx.manager.clone();
    let max_text_body_bytes = ctx.max_text_body_bytes;
    let shutdown_flag = ctx.shutdown_flag;
    let shutdown_rx = ctx.shutdown_rx;

    let mut resp = ws_upgrade
        .max_message_size(max_text_body_bytes)
        .max_frame_size(max_text_body_bytes)
        .on_upgrade(move |socket| {
            run_axum_websocket_session(
                socket,
                WsSessionTaskArgs {
                    session_hash,
                    initial_view,
                    manager: mgr_clone,
                    rx,
                    initial_query_role: upgrade_role,
                    shutdown_flag,
                    shutdown_rx,
                    subscription_guard: sub_guard,
                },
            )
        });
    attach_collab_cors_headers(resp.headers_mut(), ctx.allowed_cors_origin, false);
    Ok(resp)
}

/// Handles a collaborative REST or single-port WebSocket [`axum::extract::Request`].
///
/// Enforces [`crate::server_hardening::MAX_TEXT_REQUEST_BODY_BYTES`] on `POST`/`PUT` bodies.
///
/// # Errors
/// Returns an error string if initializing a WebSocket session subscription fails.
pub fn handle_collab_http_or_ws_request(
    req: Request,
    manager: &CollabSessionManager,
) -> impl Future<Output = Result<CollabDispatchOutcome, String>> + Send + '_ {
    handle_collab_http_or_ws_request_bounded(
        req,
        manager,
        crate::server_hardening::MAX_TEXT_REQUEST_BODY_BYTES,
    )
}

/// Handles a collaborative REST or WebSocket [`axum::extract::Request`] with a bounded body cap.
///
/// Rejects `POST`/`PUT` UTF-8 bodies exceeding `max_text_body_bytes` with HTTP `413`.
///
/// # Errors
/// Returns an error string if initializing a WebSocket session subscription fails.
pub fn handle_collab_http_or_ws_request_bounded(
    req: Request,
    manager: &CollabSessionManager,
    max_text_body_bytes: usize,
) -> impl Future<Output = Result<CollabDispatchOutcome, String>> + Send + '_ {
    handle_collab_http_or_ws_request_with_origin(req, manager, max_text_body_bytes, None)
}

/// Handles a collaborative REST or WebSocket [`axum::extract::Request`] with a bounded body cap and
/// an optional pre-validated `Access-Control-Allow-Origin` response value (never `*`).
///
/// # Errors
/// Returns an error string if initializing a WebSocket session subscription fails.
pub async fn handle_collab_http_or_ws_request_with_origin(
    req: Request,
    manager: &CollabSessionManager,
    max_text_body_bytes: usize,
    allowed_cors_origin: Option<&str>,
) -> Result<CollabDispatchOutcome, String> {
    handle_collab_request_internal(
        req,
        WsUpgradeContext {
            manager,
            max_text_body_bytes,
            allowed_cors_origin,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            shutdown_rx: None,
            slot_guard: None,
        },
    )
    .await
}

pub(super) async fn handle_collab_request_internal(
    req: Request,
    ctx: WsUpgradeContext<'_>,
) -> Result<CollabDispatchOutcome, String> {
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();

    if !is_collab_http_or_ws_path(&path) {
        return Ok(CollabDispatchOutcome::Unhandled(req));
    }

    let host_opt = match extract_strict_host_header(req.headers()) {
        Ok(h) => h,
        Err(reason) => {
            return Ok(CollabDispatchOutcome::Handled(bad_host_header_response(
                reason,
            )));
        }
    };

    let origin_denied = if ctx.allowed_cors_origin.is_some() {
        false
    } else {
        let (outcome, malformed) =
            evaluate_origin_headers_strict(req.headers(), host_opt, None, &[]);
        let is_mutating_or_ws = matches!(
            *req.method(),
            Method::POST | Method::PUT | Method::DELETE | Method::PATCH | Method::OPTIONS
        ) || path.starts_with(ROUTE_PREFIX_WS_SESSION)
            || has_websocket_upgrade_header(req.headers());
        if malformed || (is_mutating_or_ws && matches!(outcome, OriginPolicyOutcome::Denied)) {
            return Ok(CollabDispatchOutcome::Handled(
                forbidden_collab_origin_response(),
            ));
        }
        matches!(outcome, OriginPolicyOutcome::Denied)
    };

    if let Some(hash_part) = path.strip_prefix(ROUTE_PREFIX_WS_SESSION) {
        let resp = upgrade_collab_ws_with_context(req, hash_part, &query, ctx).await?;
        return Ok(CollabDispatchOutcome::Handled(resp));
    }

    let manager = ctx.manager;
    let max_text_body_bytes = ctx.max_text_body_bytes;
    let allowed_cors_origin = ctx.allowed_cors_origin;

    let (parts, body) = req.into_parts();
    let method = HttpMethod::from_axum(&parts.method);
    let rest_auth = extract_collab_rest_auth_context(&parts.headers, origin_denied);

    let mut body_str = String::new();
    if matches!(parts.method, Method::POST | Method::PUT) {
        if let Err(err) = check_content_length_cap(&parts.headers, max_text_body_bytes) {
            return Ok(CollabDispatchOutcome::Handled(
                axum_body_read_error_response(err, allowed_cors_origin, false),
            ));
        }
        match read_axum_body_utf8_bounded(body, max_text_body_bytes).await {
            Ok(s) => body_str = s,
            Err(err) => {
                return Ok(CollabDispatchOutcome::Handled(
                    axum_body_read_error_response(err, allowed_cors_origin, false),
                ));
            }
        }
    }

    let mgr_clone = manager.clone();
    let path_owned = path;
    let query_owned = query;
    let dispatched = tokio::task::spawn_blocking(move || {
        crate::server_hardening::with_server_plugin_sandbox(|| {
            dispatch_collab_rest_call_with_auth(
                &mgr_clone,
                method,
                &path_owned,
                &query_owned,
                &body_str,
                &rest_auth,
            )
        })
    })
    .await
    .map_err(|e| format!("Collaborative REST task panicked: {e}"))?;

    if let Some((status, json_body)) = dispatched {
        let mut resp = build_bytes_response(
            status,
            Some(HEADER_CONTENT_TYPE_JSON),
            json_body.into_bytes(),
        );
        attach_collab_cors_headers(resp.headers_mut(), allowed_cors_origin, false);
        return Ok(CollabDispatchOutcome::Handled(resp));
    }

    let rebuilt = Request::from_parts(parts, Body::empty());
    Ok(CollabDispatchOutcome::Unhandled(rebuilt))
}
