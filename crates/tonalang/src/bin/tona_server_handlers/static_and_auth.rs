//! HTTP response builders, strict same-origin/allowlist CORS headers, constant-time API/WS
//! authentication, bounded body readers, and isolated static file serving without build-path leaks.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use axum::{
    body::Body,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::Response,
};
use bytes::Bytes;
use tonalang::{
    collab::{
        CORS_ALLOWED_HEADERS, CORS_ALLOWED_METHODS, HEADER_CONTENT_TYPE, HEADER_CONTENT_TYPE_JSON,
        HEADER_CORS_ALLOW_HEADERS, HEADER_CORS_ALLOW_METHODS, HEADER_CORS_ALLOW_ORIGIN, STATUS_OK,
        normalize_session_hash,
        ws::{
            AxumBodyReadError, axum_body_read_error_response, check_content_length_cap,
            read_axum_body_bytes_bounded, read_axum_body_utf8_bounded,
        },
    },
    runtime::{
        has_known_asset_extension, mime_type_for_path, resolve_verified_file_under_base,
        sanitize_static_rel_path,
        static_assets::{
            ContentEncoding, load_or_cache_static_asset_under_base, select_content_encoding,
        },
    },
    server_hardening::{
        HEADER_AUTHORIZATION, HEADER_CONTENT_SECURITY_POLICY, HEADER_CROSS_ORIGIN_EMBEDDER_POLICY,
        HEADER_CROSS_ORIGIN_OPENER_POLICY, HEADER_CROSS_ORIGIN_RESOURCE_POLICY, HEADER_HOST,
        HEADER_ORIGIN, HEADER_REFERRER_POLICY, HEADER_RETRY_AFTER, HEADER_VALUE_COEP_REQUIRE_CORP,
        HEADER_VALUE_COOP_SAME_ORIGIN, HEADER_VALUE_CORP_CROSS_ORIGIN,
        HEADER_VALUE_CORP_SAME_ORIGIN, HEADER_VALUE_CSP_EMBED, HEADER_VALUE_CSP_STUDIO,
        HEADER_VALUE_NOSNIFF, HEADER_VALUE_REFERRER_NO_REFERRER,
        HEADER_VALUE_WWW_AUTHENTICATE_BEARER, HEADER_VALUE_XFO_SAMEORIGIN, HEADER_WWW_AUTHENTICATE,
        HEADER_X_CONTENT_TYPE_OPTIONS, HEADER_X_FORWARDED_PROTO, HEADER_X_FRAME_OPTIONS,
        HEADER_X_TONA_AUTH_TOKEN, STATUS_FORBIDDEN, STATUS_TOO_MANY_REQUESTS, STATUS_UNAUTHORIZED,
        csp_with_inline_script_hashes, extract_auth_token_from_headers,
        extract_ws_query_auth_token, is_potentially_trustworthy_coop_origin,
        verify_auth_token_constant_time,
    },
};

use super::{
    requests::StaticDirOrigin,
    responses::{StaticForbiddenResponse, StaticNotFoundResponse},
};

const HEADER_ETAG: &str = "ETag";
const HEADER_CACHE_CONTROL: &str = "Cache-Control";
const HEADER_VALUE_NO_CACHE: &str = "no-cache";
const HEADER_VARY: &str = "Vary";
const HEADER_VALUE_VARY_STATIC: &str = "Accept-Encoding, Origin";
const HEADER_CONTENT_ENCODING: &str = "Content-Encoding";
const HEADER_CONTENT_LENGTH: &str = "Content-Length";
const STATUS_NOT_MODIFIED: u16 = 304;
const MAX_WASM_ETAG_CACHE_ENTRIES: usize = 64;
const MAX_EXE_ANCESTOR_SEARCH: usize = 4;
const ALLOWED_BUILTIN_AUDIO_EXTENSIONS: &[&str] =
    tona_studio_protocol::params::ALLOWED_BUILTIN_REPO_AUDIO_EXTENSIONS;

type WasmEtagCacheKey = (PathBuf, u128, u64);

static WASM_STRONG_ETAG_CACHE: OnceLock<Mutex<HashMap<WasmEtagCacheKey, String>>> = OnceLock::new();

fn compute_or_cache_wasm_sha256(
    path: &Path,
    mtime_nanos: u128,
    len: u64,
    raw_bytes: &[u8],
) -> String {
    let key = (path.to_path_buf(), mtime_nanos, len);
    let cache = WASM_STRONG_ETAG_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let guard = match cache.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(existing) = guard.get(&key) {
            return existing.clone();
        }
    }
    let sha = tonalang::collab::compute_sha256_bytes_hex(raw_bytes);
    let mut guard = match cache.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if guard.len() >= MAX_WASM_ETAG_CACHE_ENTRIES {
        guard.retain(|(p, _, _), _| p != path);
        if guard.len() >= MAX_WASM_ETAG_CACHE_ENTRIES {
            guard.clear();
        }
    }
    guard.insert(key, sha.clone());
    sha
}

const WEAK_ETAG_PREFIX: &str = "W/";

fn strip_weak_etag_prefix(tag: &str) -> &str {
    tag.strip_prefix(WEAK_ETAG_PREFIX).unwrap_or(tag)
}

/// Evaluates `If-None-Match` against `effective_etag` using the RFC 9110 §13.1.2 / §8.8.3.2
/// weak comparison function (stripping optional `W/` prefixes and matching comma-separated lists).
fn if_none_match_satisfied(inm_header: &str, effective_etag: &str) -> bool {
    let target = strip_weak_etag_prefix(effective_etag.trim());
    inm_header.split(',').any(|tok| {
        let candidate = tok.trim();
        if candidate == "*" {
            return true;
        }
        let opaque = strip_weak_etag_prefix(candidate);
        opaque.len() >= 2 && opaque.starts_with('"') && opaque.ends_with('"') && opaque == target
    })
}

fn joined_header_values(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut joined = String::new();
    for value in headers.get_all(name) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push_str(", ");
        }
        joined.push_str(trimmed);
    }
    (!joined.is_empty()).then_some(joined)
}

thread_local! {
    static ACTIVE_RESPONSE_CORS_ORIGIN: RefCell<Option<String>> = const { RefCell::new(None) };
}

struct ResponseCorsOriginGuard(Option<String>);

impl Drop for ResponseCorsOriginGuard {
    fn drop(&mut self) {
        let prev = self.0.take();
        ACTIVE_RESPONSE_CORS_ORIGIN.with(|slot| {
            *slot.borrow_mut() = prev;
        });
    }
}

/// Scopes the validated `Access-Control-Allow-Origin` value for responses created within `f`.
pub fn with_response_cors_origin<R, F: FnOnce() -> R>(allowed_origin: Option<&str>, f: F) -> R {
    let prev = ACTIVE_RESPONSE_CORS_ORIGIN.with(|slot| {
        slot.borrow_mut()
            .replace_with_opt(allowed_origin.map(str::to_string))
    });
    let _guard = ResponseCorsOriginGuard(prev);
    f()
}

trait OptionReplaceExt<T> {
    fn replace_with_opt(&mut self, next: Option<T>) -> Option<T>;
}

impl<T> OptionReplaceExt<T> for Option<T> {
    fn replace_with_opt(&mut self, next: Self) -> Self {
        std::mem::replace(self, next)
    }
}

#[derive(serde::Serialize)]
pub struct ServerStatusErrorResponse<'a> {
    pub status: &'static str,
    pub message: &'a str,
}

#[derive(serde::Serialize)]
pub struct ServerSimpleErrorResponse<'a> {
    pub error: &'a str,
}

pub fn add_hdr(resp: &mut Response, key: &[u8], val: &[u8]) {
    let Ok(hdr_name) = HeaderName::from_bytes(key) else {
        eprintln!(
            "[tona_server] Invalid HTTP header name skipped: {:?}",
            String::from_utf8_lossy(key)
        );
        return;
    };
    let Ok(hdr_val) = HeaderValue::from_bytes(val) else {
        eprintln!(
            "[tona_server] Invalid HTTP header value skipped for {:?}",
            String::from_utf8_lossy(key)
        );
        return;
    };
    resp.headers_mut().insert(hdr_name, hdr_val);
}

/// Attaches CORS headers for `allowed_origin` explicitly; NEVER emits wildcard `*`.
pub fn attach_cors_for_origin(resp: &mut Response, allowed_origin: Option<&str>) {
    if let Some(origin) = allowed_origin {
        add_hdr(resp, HEADER_CORS_ALLOW_ORIGIN.as_bytes(), origin.as_bytes());
    }
    add_hdr(resp, HEADER_VARY.as_bytes(), HEADER_ORIGIN.as_bytes());
    add_hdr(
        resp,
        HEADER_CORS_ALLOW_METHODS.as_bytes(),
        CORS_ALLOWED_METHODS.as_bytes(),
    );
    add_hdr(
        resp,
        HEADER_CORS_ALLOW_HEADERS.as_bytes(),
        CORS_ALLOWED_HEADERS.as_bytes(),
    );
}

/// Attaches CORS headers for the currently scoped validated origin; NEVER emits wildcard `*`.
pub fn attach_cors(resp: &mut Response) {
    let scoped = ACTIVE_RESPONSE_CORS_ORIGIN.with(|slot| slot.borrow().clone());
    attach_cors_for_origin(resp, scoped.as_deref());
}

fn attach_static_cors(resp: &mut Response) {
    ACTIVE_RESPONSE_CORS_ORIGIN.with(|slot| {
        if let Some(ref origin) = *slot.borrow() {
            add_hdr(resp, HEADER_CORS_ALLOW_ORIGIN.as_bytes(), origin.as_bytes());
        }
    });
}

pub fn attach_nosniff(resp: &mut Response) {
    add_hdr(
        resp,
        HEADER_X_CONTENT_TYPE_OPTIONS.as_bytes(),
        HEADER_VALUE_NOSNIFF.as_bytes(),
    );
    add_hdr(
        resp,
        HEADER_REFERRER_POLICY.as_bytes(),
        HEADER_VALUE_REFERRER_NO_REFERRER.as_bytes(),
    );
}

/// Returns `true` when `query` requests embed mode (`embed=1` or `embed=true`).
#[must_use]
pub fn is_embed_query(query: &str) -> bool {
    let clean = query.strip_prefix('?').unwrap_or(query);
    clean.split('&').any(|part| {
        part.strip_prefix("embed=")
            .map(str::trim)
            .is_some_and(|val| val == "1" || val.eq_ignore_ascii_case("true"))
    })
}

fn attach_static_security_headers(resp: &mut Response, is_embed: bool, csp_override: Option<&str>) {
    let base_csp = if is_embed {
        HEADER_VALUE_CSP_EMBED
    } else {
        HEADER_VALUE_CSP_STUDIO
    };
    let csp = csp_override.unwrap_or(base_csp);
    let corp = if is_embed {
        HEADER_VALUE_CORP_CROSS_ORIGIN
    } else {
        HEADER_VALUE_CORP_SAME_ORIGIN
    };
    add_hdr(
        resp,
        HEADER_CONTENT_SECURITY_POLICY.as_bytes(),
        csp.as_bytes(),
    );
    add_hdr(
        resp,
        HEADER_REFERRER_POLICY.as_bytes(),
        HEADER_VALUE_REFERRER_NO_REFERRER.as_bytes(),
    );
    add_hdr(
        resp,
        HEADER_CROSS_ORIGIN_RESOURCE_POLICY.as_bytes(),
        corp.as_bytes(),
    );
    if !is_embed {
        add_hdr(
            resp,
            HEADER_X_FRAME_OPTIONS.as_bytes(),
            HEADER_VALUE_XFO_SAMEORIGIN.as_bytes(),
        );
    }
}

#[must_use]
pub fn too_many_requests_response(
    allowed_origin: Option<&str>,
    retry_after_secs: u64,
    message: &str,
) -> Response {
    let retry_str = retry_after_secs.max(1).to_string();
    with_response_cors_origin(allowed_origin, || {
        let mut resp = json_response(
            &ServerStatusErrorResponse {
                status: "rate_limited",
                message,
            },
            STATUS_TOO_MANY_REQUESTS,
        );
        add_hdr(
            &mut resp,
            HEADER_RETRY_AFTER.as_bytes(),
            retry_str.as_bytes(),
        );
        resp
    })
}

#[must_use]
pub fn empty_status_response(status: u16) -> Response {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    attach_nosniff(&mut resp);
    resp
}

fn json_bytes_response(json_bytes: Vec<u8>, status: u16) -> Response {
    let mut resp = Response::new(Body::from(json_bytes));
    *resp.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    add_hdr(
        &mut resp,
        HEADER_CONTENT_TYPE.as_bytes(),
        HEADER_CONTENT_TYPE_JSON.as_bytes(),
    );
    attach_nosniff(&mut resp);
    attach_cors(&mut resp);
    resp
}

#[must_use]
pub fn raw_json_response(body: String, status: u16) -> Response {
    json_bytes_response(body.into_bytes(), status)
}

#[must_use]
pub fn json_response<T: serde::Serialize>(data: &T, status: u16) -> Response {
    let json_bytes = serde_json::to_vec_pretty(data).unwrap_or_else(|err| {
        eprintln!("[tona_server] Failed to serialize JSON response: {err}");
        b"{\"status\":\"error\",\"message\":\"Response serialization error\"}".to_vec()
    });
    json_bytes_response(json_bytes, status)
}

#[must_use]
pub fn forbidden_origin_response() -> Response {
    let mut resp = Response::new(Body::from(
        b"{\"status\":\"forbidden\",\"message\":\"Cross-origin request rejected by server CORS/Origin policy\"}"
            .to_vec(),
    ));
    *resp.status_mut() = StatusCode::from_u16(STATUS_FORBIDDEN).unwrap_or(StatusCode::FORBIDDEN);
    add_hdr(
        &mut resp,
        HEADER_CONTENT_TYPE.as_bytes(),
        HEADER_CONTENT_TYPE_JSON.as_bytes(),
    );
    add_hdr(&mut resp, HEADER_VARY.as_bytes(), HEADER_ORIGIN.as_bytes());
    attach_nosniff(&mut resp);
    resp
}

#[must_use]
pub fn header_str<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| match v.to_str() {
            Ok(s) => Some(s.trim()),
            Err(err) => {
                tracing::debug!(name, error = %err, "Ignoring non-ASCII request header");
                None
            }
        })
        .filter(|s| !s.is_empty())
}

fn attach_cross_origin_isolation(resp: &mut Response) {
    add_hdr(
        resp,
        HEADER_CROSS_ORIGIN_OPENER_POLICY.as_bytes(),
        HEADER_VALUE_COOP_SAME_ORIGIN.as_bytes(),
    );
    add_hdr(
        resp,
        HEADER_CROSS_ORIGIN_EMBEDDER_POLICY.as_bytes(),
        HEADER_VALUE_COEP_REQUIRE_CORP.as_bytes(),
    );
}

#[must_use]
pub fn verify_request_api_auth(headers: &HeaderMap, expected_token: &str) -> bool {
    let auth_hdr = header_str(headers, HEADER_AUTHORIZATION);
    let alt_hdr = header_str(headers, HEADER_X_TONA_AUTH_TOKEN);
    let Some(candidate) = extract_auth_token_from_headers(auth_hdr, alt_hdr) else {
        return false;
    };
    verify_auth_token_constant_time(candidate, expected_token)
}

#[must_use]
pub fn verify_ws_upgrade_auth(headers: &HeaderMap, query: &str, expected_token: &str) -> bool {
    if verify_request_api_auth(headers, expected_token) {
        return true;
    }
    let Some(candidate) = extract_ws_query_auth_token(query) else {
        return false;
    };
    verify_auth_token_constant_time(&candidate, expected_token)
}

#[must_use]
pub fn unauthorized_response(allowed_origin: Option<&str>) -> Response {
    with_response_cors_origin(allowed_origin, || {
        let mut resp = json_response(
            &ServerStatusErrorResponse {
                status: "unauthorized",
                message: "Missing or invalid API authentication token",
            },
            STATUS_UNAUTHORIZED,
        );
        add_hdr(
            &mut resp,
            HEADER_WWW_AUTHENTICATE.as_bytes(),
            HEADER_VALUE_WWW_AUTHENTICATE_BEARER.as_bytes(),
        );
        resp
    })
}

pub async fn read_request_body_string(
    headers: &HeaderMap,
    body: Body,
    max_bytes: usize,
    allowed_origin: Option<&str>,
) -> Result<String, Box<Response>> {
    check_content_length_cap(headers, max_bytes)
        .map_err(|err| Box::new(axum_body_read_error_response(err, allowed_origin, true)))?;
    read_axum_body_utf8_bounded(body, max_bytes)
        .await
        .map_err(|err: AxumBodyReadError| {
            Box::new(axum_body_read_error_response(err, allowed_origin, true))
        })
}

pub async fn read_request_body_bytes(
    headers: &HeaderMap,
    body: Body,
    max_bytes: usize,
    allowed_origin: Option<&str>,
) -> Result<Vec<u8>, Box<Response>> {
    check_content_length_cap(headers, max_bytes)
        .map_err(|err| Box::new(axum_body_read_error_response(err, allowed_origin, true)))?;
    read_axum_body_bytes_bounded(body, max_bytes)
        .await
        .map_err(|err: AxumBodyReadError| {
            Box::new(axum_body_read_error_response(err, allowed_origin, true))
        })
}

#[must_use]
pub fn extract_request_session_id(
    headers: &HeaderMap,
    query: &str,
    body_session_id: Option<&str>,
) -> Option<String> {
    for part in query.split('&') {
        if let Some(val) = part
            .strip_prefix("session_id=")
            .or_else(|| part.strip_prefix("session_hash="))
            .or_else(|| part.strip_prefix("s="))
            && !val.trim().is_empty()
        {
            return Some(normalize_session_hash(val));
        }
    }
    for header_name in ["X-Tona-Session-Id", "X-Session-Id"] {
        if let Some(trimmed) = header_str(headers, header_name) {
            return Some(normalize_session_hash(trimmed));
        }
    }
    body_session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_session_hash)
}

pub enum StaticAssetOutcome {
    Served(Response),
    Forbidden(&'static str),
    NotFound,
}

fn has_strict_audio_extension(clean_path: &str) -> bool {
    Path::new(clean_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ALLOWED_BUILTIN_AUDIO_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

/// Collects runtime-relative built-in audio roots (cwd + ancestors of `current_exe()`) without
/// baking compile-time `CARGO_MANIFEST_DIR` developer `$HOME` paths into server binaries.
fn collect_runtime_builtin_audio_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("assets/samples"),
        PathBuf::from("assets/audio"),
    ];
    match std::env::current_exe() {
        Ok(exe_path) => {
            let mut ancestor = exe_path.parent();
            for _ in 0..MAX_EXE_ANCESTOR_SEARCH {
                let Some(dir) = ancestor else {
                    break;
                };
                roots.push(dir.join("assets/samples"));
                roots.push(dir.join("assets/audio"));
                ancestor = dir.parent();
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Failed to resolve current_exe for audio asset fallback");
        }
    }
    roots
}

fn resolve_builtin_repo_audio_asset(clean_path: &str) -> Option<(PathBuf, PathBuf)> {
    if !has_strict_audio_extension(clean_path) {
        return None;
    }
    let builtin_roots = collect_runtime_builtin_audio_roots();
    let stripped = clean_path
        .strip_prefix("assets/samples/")
        .or_else(|| clean_path.strip_prefix("assets/audio/"))
        .or_else(|| clean_path.strip_prefix("samples/"))
        .unwrap_or(clean_path);
    for root in &builtin_roots {
        if !root.exists() {
            continue;
        }
        for rel in [clean_path, stripped] {
            match resolve_verified_file_under_base(root, rel) {
                Ok(Some(verified)) => return Some((root.clone(), verified)),
                Ok(None) => {}
                Err(reason) => {
                    tracing::debug!(rel, reason, "Rejected built-in audio fallback path");
                }
            }
        }
    }
    None
}

fn collect_runtime_repo_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from(".")];
    match std::env::current_exe() {
        Ok(exe_path) => {
            let mut ancestor = exe_path.parent();
            for _ in 0..MAX_EXE_ANCESTOR_SEARCH {
                let Some(dir) = ancestor else {
                    break;
                };
                roots.push(dir.to_path_buf());
                ancestor = dir.parent();
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Failed to resolve current_exe for TonaRack web asset fallback");
        }
    }
    roots
}

fn resolve_builtin_tonarack_web_asset(clean_path: &str) -> Option<(PathBuf, PathBuf)> {
    if !tona_studio_protocol::params::is_allowed_tonarack_web_asset(clean_path) {
        return None;
    }
    for root in collect_runtime_repo_roots() {
        if !root.exists() {
            continue;
        }
        match resolve_verified_file_under_base(&root, clean_path) {
            Ok(Some(verified)) => return Some((root, verified)),
            Ok(None) => {}
            Err(reason) => {
                tracing::debug!(
                    clean_path,
                    reason,
                    "Rejected built-in TonaRack web asset path"
                );
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StaticRequestHeaders<'a> {
    pub if_none_match: Option<&'a str>,
    pub accept_encoding: Option<&'a str>,
    pub host: Option<&'a str>,
    pub forwarded_proto: Option<&'a str>,
}

pub fn serve_static_file_with_headers(
    static_dir: &Path,
    static_dir_origin: StaticDirOrigin,
    raw_path: &str,
    query: &str,
    is_head: bool,
    req_headers: StaticRequestHeaders<'_>,
) -> StaticAssetOutcome {
    let is_embed = is_embed_query(query);
    let emit_coop_coep =
        is_potentially_trustworthy_coop_origin(req_headers.host, req_headers.forwarded_proto);
    let clean_path = match sanitize_static_rel_path(raw_path) {
        Ok(p) => p,
        Err(reason) => return StaticAssetOutcome::Forbidden(reason),
    };
    let candidates: Vec<PathBuf> = match static_dir_origin {
        StaticDirOrigin::ExplicitCli => vec![static_dir.to_path_buf()],
        StaticDirOrigin::Default => vec![
            static_dir.to_path_buf(),
            PathBuf::from("tona/build/web"),
            PathBuf::from("tona/web"),
        ],
    };

    let mut found_entry: Option<(PathBuf, PathBuf)> = None;
    for base in &candidates {
        if !base.exists() {
            continue;
        }
        let target_rel = if clean_path.is_empty() {
            "index.html"
        } else {
            &clean_path
        };
        match resolve_verified_file_under_base(base, target_rel) {
            Ok(Some(p)) => {
                found_entry = Some((base.clone(), p));
                break;
            }
            Ok(None) => {}
            Err(reason) => return StaticAssetOutcome::Forbidden(reason),
        }
        if clean_path.eq_ignore_ascii_case("favicon.ico") {
            for alt in ["favicon.png", "favicon.svg"] {
                match resolve_verified_file_under_base(base, alt) {
                    Ok(Some(p)) => {
                        found_entry = Some((base.clone(), p));
                        break;
                    }
                    Ok(None) => {}
                    Err(reason) => {
                        tracing::debug!(alt, reason, "Skipped rejected favicon fallback path");
                    }
                }
            }
            if found_entry.is_some() {
                break;
            }
        }
    }

    if found_entry.is_none()
        && static_dir_origin == StaticDirOrigin::Default
        && !clean_path.is_empty()
    {
        found_entry = resolve_builtin_repo_audio_asset(&clean_path)
            .or_else(|| resolve_builtin_tonarack_web_asset(&clean_path));
    }

    let is_api_or_ws_namespace = clean_path.eq_ignore_ascii_case("api")
        || clean_path
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("api/"))
        || clean_path.eq_ignore_ascii_case("ws")
        || clean_path
            .get(..3)
            .is_some_and(|p| p.eq_ignore_ascii_case("ws/"));
    if found_entry.is_none()
        && !clean_path.is_empty()
        && !is_api_or_ws_namespace
        && !has_known_asset_extension(&clean_path)
    {
        for base in &candidates {
            if !base.exists() {
                continue;
            }
            match resolve_verified_file_under_base(base, "index.html") {
                Ok(Some(p)) => {
                    found_entry = Some((base.clone(), p));
                    break;
                }
                Ok(None) => {}
                Err(reason) => {
                    tracing::debug!(reason, "Skipped rejected SPA index.html fallback");
                }
            }
        }
    }

    let Some((found_base, final_path)) = found_entry else {
        return StaticAssetOutcome::NotFound;
    };
    let Some(asset) = load_or_cache_static_asset_under_base(Some(&found_base), &final_path) else {
        return StaticAssetOutcome::NotFound;
    };
    let is_wasm = final_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wasm"));
    let encoding = select_content_encoding(
        req_headers.accept_encoding,
        asset.brotli_bytes.is_some(),
        asset.gzip_bytes.is_some(),
    );
    let effective_etag = if is_wasm {
        let sha = compute_or_cache_wasm_sha256(
            &final_path,
            asset.mtime_nanos,
            asset.len,
            &asset.raw_bytes,
        );
        let suffix = encoding.etag_suffix();
        format!("\"{sha}{suffix}\"")
    } else {
        asset.etag
    };
    let is_tonarack_html =
        clean_path == tona_studio_protocol::params::TONARACK_EMBED_ENTRY_REL_PATH;
    let tonarack_csp = is_tonarack_html.then(|| {
        let base_csp = if is_embed {
            HEADER_VALUE_CSP_EMBED
        } else {
            HEADER_VALUE_CSP_STUDIO
        };
        csp_with_inline_script_hashes(base_csp, &asset.raw_bytes)
    });
    if let Some(inm) = req_headers.if_none_match
        && if_none_match_satisfied(inm, &effective_etag)
    {
        let mut not_modified = empty_status_response(STATUS_NOT_MODIFIED);
        add_hdr(
            &mut not_modified,
            HEADER_ETAG.as_bytes(),
            effective_etag.as_bytes(),
        );
        if is_wasm {
            add_hdr(
                &mut not_modified,
                HEADER_CACHE_CONTROL.as_bytes(),
                HEADER_VALUE_NO_CACHE.as_bytes(),
            );
        }
        add_hdr(
            &mut not_modified,
            HEADER_VARY.as_bytes(),
            HEADER_VALUE_VARY_STATIC.as_bytes(),
        );
        if emit_coop_coep {
            attach_cross_origin_isolation(&mut not_modified);
        }
        attach_static_security_headers(&mut not_modified, is_embed, tonarack_csp.as_deref());
        attach_static_cors(&mut not_modified);
        return StaticAssetOutcome::Served(not_modified);
    }

    let content_type = mime_type_for_path(&final_path);
    let (body_arc, applied_encoding): (Arc<[u8]>, ContentEncoding) =
        match (encoding, asset.brotli_bytes, asset.gzip_bytes) {
            (ContentEncoding::Brotli, Some(br), _) => (br, ContentEncoding::Brotli),
            (ContentEncoding::Gzip, _, Some(gz)) => (gz, ContentEncoding::Gzip),
            _ => (asset.raw_bytes, ContentEncoding::Identity),
        };
    let body_len = body_arc.len();
    let response_body = if is_head {
        Body::empty()
    } else {
        Body::from(Bytes::from_owner(body_arc))
    };
    let mut resp = Response::new(response_body);
    *resp.status_mut() = StatusCode::from_u16(STATUS_OK).unwrap_or(StatusCode::OK);
    let len_str = body_len.to_string();
    add_hdr(
        &mut resp,
        HEADER_CONTENT_LENGTH.as_bytes(),
        len_str.as_bytes(),
    );
    add_hdr(
        &mut resp,
        HEADER_CONTENT_TYPE.as_bytes(),
        content_type.as_bytes(),
    );
    if is_wasm {
        add_hdr(
            &mut resp,
            HEADER_CACHE_CONTROL.as_bytes(),
            HEADER_VALUE_NO_CACHE.as_bytes(),
        );
    }
    add_hdr(&mut resp, HEADER_ETAG.as_bytes(), effective_etag.as_bytes());
    add_hdr(
        &mut resp,
        HEADER_VARY.as_bytes(),
        HEADER_VALUE_VARY_STATIC.as_bytes(),
    );
    if let Some(encoding_header) = applied_encoding.header_value() {
        add_hdr(
            &mut resp,
            HEADER_CONTENT_ENCODING.as_bytes(),
            encoding_header.as_bytes(),
        );
    }
    attach_nosniff(&mut resp);
    if emit_coop_coep {
        attach_cross_origin_isolation(&mut resp);
    }
    attach_static_security_headers(&mut resp, is_embed, tonarack_csp.as_deref());
    attach_static_cors(&mut resp);
    StaticAssetOutcome::Served(resp)
}

#[cfg(test)]
#[must_use]
pub fn handle_static_or_not_found(
    headers: &HeaderMap,
    path: &str,
    is_head: bool,
    static_dir: &Path,
    static_dir_origin: StaticDirOrigin,
) -> Response {
    handle_static_or_not_found_with_query(headers, path, "", is_head, static_dir, static_dir_origin)
}

#[must_use]
pub fn handle_static_or_not_found_with_query(
    headers: &HeaderMap,
    path: &str,
    query: &str,
    is_head: bool,
    static_dir: &Path,
    static_dir_origin: StaticDirOrigin,
) -> Response {
    let if_none_match = joined_header_values(headers, "If-None-Match");
    let accept_encoding = joined_header_values(headers, "Accept-Encoding");
    let req_headers = StaticRequestHeaders {
        if_none_match: if_none_match.as_deref(),
        accept_encoding: accept_encoding.as_deref(),
        host: header_str(headers, HEADER_HOST),
        forwarded_proto: header_str(headers, HEADER_X_FORWARDED_PROTO),
    };
    match serve_static_file_with_headers(
        static_dir,
        static_dir_origin,
        path,
        query,
        is_head,
        req_headers,
    ) {
        StaticAssetOutcome::Served(resp) => resp,
        StaticAssetOutcome::Forbidden(reason) => json_response(
            &StaticForbiddenResponse {
                error: "Forbidden",
                path,
                message: reason,
            },
            403,
        ),
        StaticAssetOutcome::NotFound => json_response(
            &StaticNotFoundResponse {
                error: "Not Found",
                path,
                tip: "Build the Flutter web studio with `cd tona && flutter build web` (serving from `tona/build/web`)",
            },
            404,
        ),
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderMap;

    use super::{StaticDirOrigin, handle_static_or_not_found, header_str, read_request_body_bytes};

    #[tokio::test]
    async fn m40_1_wasm_static_serving_emits_strong_etag_no_cache_and_304_not_modified() {
        let dir = tempfile::tempdir().expect("create static tempdir");
        let wasm_v1: Vec<u8> = b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0".to_vec();
        let sha_v1 = tonalang::collab::compute_sha256_bytes_hex(&wasm_v1);
        let expected_etag_v1 = format!("\"{sha_v1}\"");
        let wasm_path = dir.path().join("tona_studio_wasm_bg.wasm");
        std::fs::write(&wasm_path, &wasm_v1).expect("write wasm v1");

        // 1. Cold loopback request returns 200 OK with Cache-Control: no-cache + strong SHA-256 ETag + COOP/COEP.
        let mut loopback_hdrs = HeaderMap::new();
        loopback_hdrs.insert("Host", "localhost:3000".parse().expect("valid Host"));
        let cold_resp = handle_static_or_not_found(
            &loopback_hdrs,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(cold_resp.status().as_u16(), 200);
        assert_eq!(
            header_str(cold_resp.headers(), "Cache-Control"),
            Some("no-cache"),
            "WASM must use Cache-Control: no-cache (never no-store)"
        );
        let etag_hdr = header_str(cold_resp.headers(), "ETag")
            .expect("WASM response must carry strong ETag")
            .to_string();
        assert_eq!(etag_hdr, expected_etag_v1);
        assert!(!etag_hdr.starts_with("W/"), "WASM ETag must be strong");
        assert_eq!(
            header_str(cold_resp.headers(), "Cross-Origin-Opener-Policy"),
            Some("same-origin")
        );
        assert_eq!(
            header_str(cold_resp.headers(), "Cross-Origin-Embedder-Policy"),
            Some("require-corp")
        );
        let empty_hdrs = HeaderMap::new();
        let cold_body = read_request_body_bytes(&empty_hdrs, cold_resp.into_body(), 1024, None)
            .await
            .expect("read cold wasm body");
        assert_eq!(cold_body, wasm_v1);

        // 2. Warm reload with matching If-None-Match returns 304 Not Modified with 0-byte body.
        let mut warm_headers = HeaderMap::new();
        warm_headers.insert("Host", "127.0.0.1:3000".parse().expect("valid Host"));
        warm_headers.insert(
            "If-None-Match",
            etag_hdr.parse().expect("valid etag header"),
        );
        let warm_resp = handle_static_or_not_found(
            &warm_headers,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(warm_resp.status().as_u16(), 304);
        assert_eq!(
            header_str(warm_resp.headers(), "ETag"),
            Some(expected_etag_v1.as_str())
        );
        assert_eq!(
            header_str(warm_resp.headers(), "Cache-Control"),
            Some("no-cache")
        );
        assert_eq!(
            header_str(warm_resp.headers(), "Cross-Origin-Opener-Policy"),
            Some("same-origin")
        );
        let warm_body = read_request_body_bytes(&empty_hdrs, warm_resp.into_body(), 1024, None)
            .await
            .expect("read 304 body");
        assert!(
            warm_body.is_empty(),
            "304 Not Modified must have 0-byte body"
        );

        // 3. Rebuilding the .wasm binary invalidates the prior ETag immediately (200 + new strong hash).
        let wasm_v2: Vec<u8> = b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f".to_vec();
        let sha_v2 = tonalang::collab::compute_sha256_bytes_hex(&wasm_v2);
        let expected_etag_v2 = format!("\"{sha_v2}\"");
        std::fs::write(&wasm_path, &wasm_v2).expect("write wasm v2");
        let rebuilt_resp = handle_static_or_not_found(
            &warm_headers,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(rebuilt_resp.status().as_u16(), 200);
        assert_eq!(
            header_str(rebuilt_resp.headers(), "ETag"),
            Some(expected_etag_v2.as_str())
        );
        let rebuilt_body =
            read_request_body_bytes(&empty_hdrs, rebuilt_resp.into_body(), 1024, None)
                .await
                .expect("read rebuilt wasm body");
        assert_eq!(rebuilt_body, wasm_v2);

        // 4. Representation-aware `.wasm.gz` ETag (`"{sha}-gzip"`), RFC 9110 §13.1.2 `W/` weak tag,
        //    multi-ETag list, and multi-header `If-None-Match` + `Accept-Encoding` handling.
        let fake_gz: Vec<u8> = b"\x1f\x8b\x08\0\0\0\0\0\x02\xff\x03\0\0\0\0\0\0\0\0\0".to_vec();
        let wasm_gz_path = dir.path().join("tona_studio_wasm_bg.wasm.gz");
        std::fs::write(&wasm_gz_path, &fake_gz).expect("write sidecar wasm.gz");
        let expected_gz_etag = format!("\"{sha_v2}-gzip\"");

        let mut gz_cold_hdrs = HeaderMap::new();
        gz_cold_hdrs.append("Accept-Encoding", "br".parse().expect("br"));
        gz_cold_hdrs.append("Accept-Encoding", "gzip".parse().expect("gzip"));
        let gz_cold_resp = handle_static_or_not_found(
            &gz_cold_hdrs,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(gz_cold_resp.status().as_u16(), 200);
        assert_eq!(
            header_str(gz_cold_resp.headers(), "ETag"),
            Some(expected_gz_etag.as_str())
        );
        assert_eq!(
            header_str(gz_cold_resp.headers(), "Content-Encoding"),
            Some("gzip")
        );
        let gz_body = read_request_body_bytes(&empty_hdrs, gz_cold_resp.into_body(), 1024, None)
            .await
            .expect("read gz wasm body");
        assert_eq!(gz_body, fake_gz);

        // 4b. When a fresh `.wasm.br` sidecar is present, `Accept-Encoding: br, gzip` prefers `br`
        //     with its distinct `"{sha}-br"` ETag.
        let fake_br: Vec<u8> = b"\x0b\x02\x80br".to_vec();
        std::fs::write(dir.path().join("tona_studio_wasm_bg.wasm.br"), &fake_br)
            .expect("write sidecar wasm.br");
        let expected_br_etag = format!("\"{sha_v2}-br\"");
        let br_resp = handle_static_or_not_found(
            &gz_cold_hdrs,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(br_resp.status().as_u16(), 200);
        assert_eq!(
            header_str(br_resp.headers(), "ETag"),
            Some(expected_br_etag.as_str())
        );
        assert_eq!(
            header_str(br_resp.headers(), "Content-Encoding"),
            Some("br")
        );
        let br_body = read_request_body_bytes(&empty_hdrs, br_resp.into_body(), 1024, None)
            .await
            .expect("read br wasm body");
        assert_eq!(br_body, fake_br);

        // Multi-header + multi-ETag + `W/` weak prefix with `Accept-Encoding: gzip` -> 304 (0 bytes).
        let mut gz_warm_hdrs = HeaderMap::new();
        gz_warm_hdrs.append("Accept-Encoding", "deflate".parse().expect("deflate"));
        gz_warm_hdrs.append("Accept-Encoding", "gzip".parse().expect("gzip"));
        gz_warm_hdrs.append(
            "If-None-Match",
            "\"stale-a\", W/\"stale-b\"".parse().expect("inm 1"),
        );
        gz_warm_hdrs.append(
            "If-None-Match",
            format!("W/{expected_gz_etag}").parse().expect("inm 2 weak"),
        );
        let gz_warm_resp = handle_static_or_not_found(
            &gz_warm_hdrs,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(gz_warm_resp.status().as_u16(), 304);
        assert_eq!(
            header_str(gz_warm_resp.headers(), "ETag"),
            Some(expected_gz_etag.as_str())
        );
        let gz_304_body =
            read_request_body_bytes(&empty_hdrs, gz_warm_resp.into_body(), 1024, None)
                .await
                .expect("read gz 304 body");
        assert!(gz_304_body.is_empty(), "gzip 304 must have 0 body bytes");

        // Same `"{sha}-gzip"` ETag sent WITHOUT `Accept-Encoding: gzip` (identity) -> 200 raw bytes.
        let mut id_with_gz_etag = HeaderMap::new();
        id_with_gz_etag.insert(
            "If-None-Match",
            expected_gz_etag.parse().expect("gz etag on identity req"),
        );
        let id_resp = handle_static_or_not_found(
            &id_with_gz_etag,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(id_resp.status().as_u16(), 200);
        assert_eq!(
            header_str(id_resp.headers(), "ETag"),
            Some(expected_etag_v2.as_str())
        );
        assert_eq!(header_str(id_resp.headers(), "Content-Encoding"), None);
        let id_body = read_request_body_bytes(&empty_hdrs, id_resp.into_body(), 1024, None)
            .await
            .expect("read identity body");
        assert_eq!(id_body, wasm_v2);

        // Non-matching weak/strong ETags -> 200 OK with gzipped body.
        let mut mismatch_hdrs = HeaderMap::new();
        mismatch_hdrs.insert("Accept-Encoding", "gzip".parse().expect("gzip"));
        mismatch_hdrs.insert(
            "If-None-Match",
            format!("W/{expected_etag_v2}, \"other\"")
                .parse()
                .expect("mismatch"),
        );
        let mismatch_resp = handle_static_or_not_found(
            &mismatch_hdrs,
            "/tona_studio_wasm_bg.wasm",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(mismatch_resp.status().as_u16(), 200);
    }

    #[tokio::test]
    async fn unmatched_api_and_ws_paths_return_404_json_while_spa_routes_serve_index_html() {
        let dir = tempfile::tempdir().expect("create static tempdir");
        std::fs::write(
            dir.path().join("index.html"),
            b"<!doctype html><title>Tona</title>",
        )
        .expect("write index.html");
        let hdrs = HeaderMap::new();

        for missing_route in [
            "/api",
            "/api/catalog",
            "/api/v99/unknown",
            "/ws",
            "/ws/missing",
        ] {
            let resp = handle_static_or_not_found(
                &hdrs,
                missing_route,
                false,
                dir.path(),
                StaticDirOrigin::ExplicitCli,
            );
            assert_eq!(
                resp.status().as_u16(),
                404,
                "unmatched API/WS route {missing_route} must return 404 (not SPA 200)"
            );
            let ct = header_str(resp.headers(), "Content-Type").unwrap_or("");
            assert!(
                ct.starts_with("application/json"),
                "404 on {missing_route} must return application/json, got {ct}"
            );
        }

        let spa_resp = handle_static_or_not_found(
            &hdrs,
            "/session/demo_room",
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(spa_resp.status().as_u16(), 200);
        let spa_ct = header_str(spa_resp.headers(), "Content-Type").unwrap_or("");
        assert!(spa_ct.starts_with("text/html"));
    }
}
