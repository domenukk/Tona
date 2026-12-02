//! Production HTTP hardening, CORS/Origin/SSRF guards, plugin sandboxing, and bounded session state.

mod origin_and_ssrf;
mod rate_limiter;

use std::{
    collections::{BTreeMap, HashMap},
    io::Read as _,
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub use origin_and_ssrf::{
    DEFAULT_SERVER_BIND_HOST, DEFAULT_SERVER_RENDER_DURATION_SECS, ENV_TONA_SERVER_CORS_ORIGINS,
    HEADER_HOST, HEADER_ORIGIN, MAX_SERVER_RENDER_DURATION_SECS, OriginPolicyOutcome,
    STATUS_FORBIDDEN, evaluate_request_origin, is_forbidden_client_ssrf_ip, is_local_os_hostname,
    is_loopback_bind_host, is_potentially_trustworthy_coop_origin, normalize_cors_origin_entry,
    sanitize_client_agent_endpoint_with_resolver, sanitize_health_ws_authority,
    sanitize_http_client_agent_endpoint, validate_and_normalize_endpoint_url,
    validate_server_render_duration_secs,
};
pub use rate_limiter::{
    BlobQuotaConfig, BlobQuotaError, DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW,
    DEFAULT_AUTH_FAILURE_WINDOW_SECS, DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP,
    DEFAULT_RENDER_LIMIT_PER_WINDOW, DEFAULT_RENDER_WINDOW_SECS, ENV_TONA_SERVER_AUTH_RATE_LIMIT,
    ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES, ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES,
    ENV_TONA_SERVER_RENDER_CONCURRENCY_PER_IP, ENV_TONA_SERVER_RENDER_RATE_LIMIT,
    HEADER_CONTENT_SECURITY_POLICY, HEADER_CROSS_ORIGIN_RESOURCE_POLICY, HEADER_REFERRER_POLICY,
    HEADER_RETRY_AFTER, HEADER_VALUE_CORP_CROSS_ORIGIN, HEADER_VALUE_CORP_SAME_ORIGIN,
    HEADER_VALUE_CSP_EMBED, HEADER_VALUE_CSP_STUDIO, HEADER_VALUE_REFERRER_NO_REFERRER,
    MAX_GLOBAL_BLOB_QUOTA_BYTES, MAX_SESSION_BLOB_QUOTA_BYTES, MAX_TRACKED_RATE_LIMIT_IPS,
    PerIpConcurrencyLimiter, PerIpConcurrencyPermit, STATUS_INSUFFICIENT_STORAGE,
    STATUS_TOO_MANY_REQUESTS, ServerRateLimiters, SlidingWindowRateLimiter, check_blob_disk_quota,
};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;

pub use crate::audio_engine_bridge::module_resolution::{
    is_server_plugin_sandbox_active, with_server_plugin_sandbox,
};
use crate::{
    agent_tools::{StudioWorkspaceState, WorkspaceToolSessionHandle},
    collab::{CollabSessionManager, CollabSessionView, SessionActor, normalize_session_hash},
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    workspace::discover_tracks_from_main_imports,
};

/// Maximum UTF-8 JSON/script request body size accepted by text API endpoints (`16 MiB`).
pub const MAX_TEXT_REQUEST_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Maximum binary upload body size accepted by sample and CAS blob endpoints (`128 MiB`).
pub const MAX_BINARY_UPLOAD_BODY_BYTES: usize = 128 * 1024 * 1024;

/// Maximum number of resident [`ServerSessionSlot`] instances held in RAM before LRU eviction.
pub const MAX_ACTIVE_SESSION_SLOTS: usize = 64;

/// HTTP 401 Unauthorized status code.
pub const STATUS_UNAUTHORIZED: u16 = 401;

/// HTTP 413 Payload Too Large status code.
pub const STATUS_PAYLOAD_TOO_LARGE: u16 = 413;

/// Cross-Origin-Opener-Policy HTTP response header name.
pub const HEADER_CROSS_ORIGIN_OPENER_POLICY: &str = "Cross-Origin-Opener-Policy";

/// Cross-Origin-Opener-Policy value enabling cross-origin isolation (`SharedArrayBuffer`).
pub const HEADER_VALUE_COOP_SAME_ORIGIN: &str = "same-origin";

/// Cross-Origin-Embedder-Policy HTTP response header name.
pub const HEADER_CROSS_ORIGIN_EMBEDDER_POLICY: &str = "Cross-Origin-Embedder-Policy";

/// Cross-Origin-Embedder-Policy value enabling cross-origin isolation (`SharedArrayBuffer`).
pub const HEADER_VALUE_COEP_REQUIRE_CORP: &str = "require-corp";

/// `X-Content-Type-Options` response header disabling browser MIME-type sniffing.
pub const HEADER_X_CONTENT_TYPE_OPTIONS: &str = "X-Content-Type-Options";

/// Canonical `nosniff` directive for [`HEADER_X_CONTENT_TYPE_OPTIONS`].
pub const HEADER_VALUE_NOSNIFF: &str = "nosniff";

/// `X-Frame-Options` HTTP response header name restricting non-embed clickjacking frames.
pub const HEADER_X_FRAME_OPTIONS: &str = "X-Frame-Options";

/// Canonical `SAMEORIGIN` directive for [`HEADER_X_FRAME_OPTIONS`].
pub const HEADER_VALUE_XFO_SAMEORIGIN: &str = "SAMEORIGIN";

/// Binary opaque payload MIME type (`application/octet-stream`).
pub const HEADER_CONTENT_TYPE_OCTET_STREAM: &str = "application/octet-stream";

/// Reverse-proxy forwarded scheme header name.
pub const HEADER_X_FORWARDED_PROTO: &str = "X-Forwarded-Proto";

/// Standard HTTP `Authorization` request header name.
pub const HEADER_AUTHORIZATION: &str = "Authorization";

/// Explicit token header alternative to `Authorization: Bearer <TOKEN>`.
pub const HEADER_X_TONA_AUTH_TOKEN: &str = "X-Tona-Auth-Token";

/// Standard HTTP `WWW-Authenticate` challenge header name.
pub const HEADER_WWW_AUTHENTICATE: &str = "WWW-Authenticate";

/// `WWW-Authenticate` Bearer challenge value returned on `401 Unauthorized`.
pub const HEADER_VALUE_WWW_AUTHENTICATE_BEARER: &str = "Bearer realm=\"tona-server\"";

/// Environment variable configuring optional constant-time API token authentication.
pub const ENV_TONA_SERVER_AUTH_TOKEN: &str = "TONA_SERVER_AUTH_TOKEN";

/// Environment variable overriding [`MAX_TEXT_REQUEST_BODY_BYTES`].
pub const ENV_TONA_SERVER_MAX_TEXT_BODY_BYTES: &str = "TONA_SERVER_MAX_TEXT_BODY_BYTES";

/// Environment variable overriding [`MAX_BINARY_UPLOAD_BODY_BYTES`].
pub const ENV_TONA_SERVER_MAX_BINARY_BODY_BYTES: &str = "TONA_SERVER_MAX_BINARY_BODY_BYTES";

/// Environment variable overriding [`MAX_ACTIVE_SESSION_SLOTS`].
pub const ENV_TONA_SERVER_MAX_SESSION_SLOTS: &str = "TONA_SERVER_MAX_SESSION_SLOTS";

/// Environment variable explicitly opting in to verified public `endpoint_url` overrides on `/api/agent/chat`.
pub const ENV_TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT: &str =
    "TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT";

/// Canonical fallback session identifier when an HTTP request omits `session_id`.
pub const DEFAULT_SERVER_SESSION_ID: &str = "default00001";

const DEFAULT_STUDIO_SAMPLE_RATE_HZ: f32 = 44_100.0;
const SCHEME_WS: &str = "ws";
const SCHEME_WSS: &str = "wss";
const PROTO_HTTPS: &str = "https";
const BEARER_PREFIX: &str = "Bearer ";
const WS_QUERY_AUTH_TOKEN_PREFIX: &str = "auth_token=";
const WS_QUERY_TOKEN_PREFIX: &str = "token=";

/// Runtime security, CORS allowlist, and resource bounds configuration for `tona-server`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSecurityConfig {
    /// Optional constant-time Bearer / `X-Tona-Auth-Token` secret.
    pub auth_token: Option<String>,
    /// Maximum UTF-8 body size in bytes for text/JSON routes.
    pub max_text_body_bytes: usize,
    /// Maximum binary upload size in bytes for sample/blob routes.
    pub max_binary_body_bytes: usize,
    /// Normalized explicit cross-origin allowlist entries (`--cors-origin`).
    pub cors_origins: Vec<String>,
}

impl Default for ServerSecurityConfig {
    fn default() -> Self {
        Self {
            auth_token: None,
            max_text_body_bytes: MAX_TEXT_REQUEST_BODY_BYTES,
            max_binary_body_bytes: MAX_BINARY_UPLOAD_BODY_BYTES,
            cors_origins: Vec::new(),
        }
    }
}

/// Categorized failure when reading an HTTP request body with a hard byte ceiling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyReadFailure {
    /// Stream exceeded the configured `max_bytes` ceiling.
    PayloadTooLarge {
        /// Configured byte cap exceeded by the request.
        max_bytes: usize,
    },
    /// Underlying socket/stream read error.
    Io(String),
    /// Payload exceeded UTF-8 well-formedness rules.
    InvalidUtf8(String),
}

/// Reads at most `max_bytes + 1` bytes from `reader`, returning [`BodyReadFailure::PayloadTooLarge`]
/// as soon as the stream exceeds `max_bytes`.
///
/// # Errors
/// Returns [`BodyReadFailure::PayloadTooLarge`] when more than `max_bytes` bytes are present, or
/// [`BodyReadFailure::Io`] if the underlying stream fails.
pub fn read_bounded_bytes<R: std::io::Read>(
    reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, BodyReadFailure> {
    let limit = (max_bytes as u64).saturating_add(1);
    let mut raw_body = Vec::new();
    reader
        .take(limit)
        .read_to_end(&mut raw_body)
        .map_err(|err| BodyReadFailure::Io(err.to_string()))?;
    if raw_body.len() > max_bytes {
        return Err(BodyReadFailure::PayloadTooLarge { max_bytes });
    }
    Ok(raw_body)
}

/// Reads a UTF-8 request body bounded to `max_bytes` bytes, checking size before UTF-8 validation.
///
/// # Errors
/// Returns [`BodyReadFailure::PayloadTooLarge`], [`BodyReadFailure::Io`], or
/// [`BodyReadFailure::InvalidUtf8`].
pub fn read_bounded_utf8_string<R: std::io::Read>(
    reader: R,
    max_bytes: usize,
) -> Result<String, BodyReadFailure> {
    let raw_bytes = read_bounded_bytes(reader, max_bytes)?;
    String::from_utf8(raw_bytes).map_err(|err| BodyReadFailure::InvalidUtf8(err.to_string()))
}

/// Resolves `"wss"` when `X-Forwarded-Proto` starts with `"https"` (case-insensitive), else `"ws"`.
#[must_use]
pub fn ws_scheme_for_forwarded_proto(forwarded_proto: Option<&str>) -> &'static str {
    let is_https = forwarded_proto
        .and_then(|raw| raw.split(',').next())
        .map(str::trim)
        .is_some_and(|proto| proto.eq_ignore_ascii_case(PROTO_HTTPS));
    if is_https { SCHEME_WSS } else { SCHEME_WS }
}

/// Extracts a candidate authentication token from `Authorization: Bearer <TOKEN>` or `X-Tona-Auth-Token`.
#[must_use]
pub fn extract_auth_token_from_headers<'a>(
    authorization: Option<&'a str>,
    x_tona_auth_token: Option<&'a str>,
) -> Option<&'a str> {
    if let Some(auth_val) = authorization
        && let Some(prefix) = auth_val.get(..BEARER_PREFIX.len())
        && prefix.eq_ignore_ascii_case(BEARER_PREFIX)
    {
        let token = auth_val[BEARER_PREFIX.len()..].trim();
        if !token.is_empty() {
            return Some(token);
        }
    }
    x_tona_auth_token
        .map(str::trim)
        .filter(|tok| !tok.is_empty())
}

/// Compares `candidate` and `expected` in constant time via fixed-width SHA-256 digests.
#[must_use]
pub fn verify_auth_token_constant_time(candidate: &str, expected: &str) -> bool {
    let candidate_digest = Sha256::digest(candidate.as_bytes());
    let expected_digest = Sha256::digest(expected.as_bytes());
    bool::from(
        candidate_digest
            .as_slice()
            .ct_eq(expected_digest.as_slice()),
    )
}

fn percent_decode_rfc3986_utf8(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[idx + 1] as char).to_digit(16)?;
            let lo = (bytes[idx + 2] as char).to_digit(16)?;
            let byte = ((hi << 4) | lo) as u8;
            if byte == 0 {
                return None;
            }
            decoded.push(byte);
            idx += 3;
        } else {
            if bytes[idx] == 0 {
                return None;
            }
            decoded.push(bytes[idx]);
            idx += 1;
        }
    }
    match String::from_utf8(decoded) {
        Ok(valid) => Some(valid),
        Err(err) => {
            tracing::debug!(error = %err, "Rejected non-UTF-8 percent-encoded WS query auth token");
            None
        }
    }
}

/// Extracts and RFC 3986 percent-decodes an authentication token from WebSocket query segments.
#[must_use]
pub fn extract_ws_query_auth_token(query: &str) -> Option<String> {
    let clean_query = query.strip_prefix('?').unwrap_or(query);
    for segment in clean_query.split('&') {
        if let Some(raw_val) = segment
            .strip_prefix(WS_QUERY_AUTH_TOKEN_PREFIX)
            .or_else(|| segment.strip_prefix(WS_QUERY_TOKEN_PREFIX))
        {
            let decoded = percent_decode_rfc3986_utf8(raw_val)?;
            let trimmed = decoded.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Returns `true` when `path` / method targets a protected `/api` or `/ws` endpoint.
#[must_use]
pub fn route_requires_api_auth(is_mutating_method: bool, path: &str) -> bool {
    if path == "/api/health" && !is_mutating_method {
        return false;
    }
    is_mutating_method
        || path == "/api"
        || path.starts_with("/api/")
        || path == "/ws"
        || path.starts_with("/ws/")
}

fn sync_studio_script_logged(studio: &TonaNativeStudioInstance, code: String, label: &str) {
    with_server_plugin_sandbox(|| {
        if let StudioBridgeResponse::Error { message } =
            studio.execute_command(StudioBridgeRequest::LoadScript {
                code,
                quantized: true,
            })
        {
            eprintln!("[tona_server] {label}: {message}");
        }
    });
}

fn build_workspace_state_from_collab_view(view: &CollabSessionView) -> StudioWorkspaceState {
    let mut ws = StudioWorkspaceState::new(view.source.clone(), view.revision.max(1));
    for (k, v) in &view.files {
        if k != "main.tona" {
            ws = ws.with_file(k.clone(), v.clone());
        }
    }
    ws
}

/// Isolated per-session server state binding a [`SessionActor`], a dedicated
/// [`TonaNativeStudioInstance`], and an isolated [`WorkspaceToolSessionHandle`] (`M7.2`, `M8.2`).
pub struct ServerSessionSlot {
    /// Normalized session hash identifier.
    pub session_id: String,
    /// Per-session isolated studio directory on disk.
    pub session_studio_dir: PathBuf,
    /// Dedicated headless `TonaNativeStudioInstance` for this session.
    pub studio_instance: Arc<TonaNativeStudioInstance>,
    /// Serialized collaborative document actor.
    pub actor: Arc<Mutex<SessionActor>>,
    /// Isolated Co-Producer workspace tool state handle.
    pub tool_session: WorkspaceToolSessionHandle,
    synced_collab_state: Mutex<(u64, String)>,
}

impl std::fmt::Debug for ServerSessionSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerSessionSlot")
            .field("session_id", &self.session_id)
            .field("tool_session", &self.tool_session)
            .finish_non_exhaustive()
    }
}

impl ServerSessionSlot {
    /// Hydrates this slot's studio instance and tool session from `view` inside the server sandbox.
    pub fn sync_from_collab_view(&self, view: &CollabSessionView) {
        let mut guard = match self.synced_collab_state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.0 == view.revision && guard.1 == view.sha256_hex {
            return;
        }
        let track_sources: BTreeMap<String, String> = view
            .files
            .iter()
            .filter(|(k, _)| k.as_str() != "main.tona")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        with_server_plugin_sandbox(|| {
            if !track_sources.is_empty()
                && !discover_tracks_from_main_imports(&view.source).is_empty()
            {
                if let StudioBridgeResponse::Error { message } = self
                    .studio_instance
                    .execute_command(StudioBridgeRequest::LoadWorkspaceFiles {
                        master_source: view.source.clone(),
                        track_sources,
                    })
                {
                    eprintln!("[tona_server] hydrate LoadWorkspaceFiles warning: {message}");
                }
            } else {
                sync_studio_script_logged(
                    &self.studio_instance,
                    view.source.clone(),
                    "hydrate studio_instance from collab session",
                );
            }
        });
        self.tool_session
            .set_workspace(build_workspace_state_from_collab_view(view));
        let mut actor_guard = match self.actor.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if actor_guard.server_rev() != view.revision || *actor_guard.files() != view.files {
            actor_guard.sync_from_external_commit(
                view.files.clone(),
                view.source.clone(),
                view.revision,
                None,
            );
        }
        drop(actor_guard);
        *guard = (view.revision, view.sha256_hex.clone());
    }

    /// Synchronizes this slot if the underlying collaborative session advanced since last sync.
    pub fn sync_from_collab_if_present(&self, collab_manager: &CollabSessionManager) {
        let Ok((rev, sha)) =
            collab_manager.with_session(&self.session_id, |s| (s.revision, s.sha256_hex.clone()))
        else {
            return;
        };
        let already_synced = match self.synced_collab_state.lock() {
            Ok(g) => g.0 == rev && g.1 == sha,
            Err(poisoned) => {
                let g = poisoned.into_inner();
                g.0 == rev && g.1 == sha
            }
        };
        if !already_synced {
            match collab_manager.create_or_get_session(Some(&self.session_id), None, None) {
                Ok(view) => self.sync_from_collab_view(&view),
                Err(err) => {
                    tracing::debug!(
                        session_id = %self.session_id,
                        error = %err,
                        "Failed loading collab session view for studio sync"
                    );
                }
            }
        }
    }

    /// Records the latest synced collaborative revision and content digest for this slot.
    pub fn record_synced_collab(&self, collab_manager: &CollabSessionManager) {
        match collab_manager.with_session(&self.session_id, |s| (s.revision, s.sha256_hex.clone()))
        {
            Ok((rev, sha)) => {
                let mut guard = match self.synced_collab_state.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                *guard = (rev, sha);
            }
            Err(err) => {
                tracing::debug!(
                    session_id = %self.session_id,
                    error = %err,
                    "Skipped recording synced collab revision"
                );
            }
        }
    }
}

#[derive(Debug)]
struct SessionSlotEntry {
    slot: Arc<ServerSessionSlot>,
    last_used_seq: u64,
}

#[derive(Debug)]
struct SessionSlotStore {
    entries: HashMap<String, SessionSlotEntry>,
    access_counter: u64,
}

/// LRU-bounded session-keyed registry of [`ServerSessionSlot`] instances (`M8.2`).
#[derive(Debug, Clone)]
pub struct SessionInstanceRegistry {
    base_storage_dir: PathBuf,
    collab_manager: CollabSessionManager,
    slots: Arc<Mutex<SessionSlotStore>>,
    max_slots: usize,
}

impl SessionInstanceRegistry {
    /// Creates a registry bounded to [`MAX_ACTIVE_SESSION_SLOTS`].
    #[must_use]
    pub fn new(base_storage_dir: PathBuf, collab_manager: CollabSessionManager) -> Self {
        Self::with_max_slots(base_storage_dir, collab_manager, MAX_ACTIVE_SESSION_SLOTS)
    }

    /// Creates a registry bounded to `max_slots` (clamped to `>= 1`).
    #[must_use]
    pub fn with_max_slots(
        base_storage_dir: PathBuf,
        collab_manager: CollabSessionManager,
        max_slots: usize,
    ) -> Self {
        Self {
            base_storage_dir,
            collab_manager,
            slots: Arc::new(Mutex::new(SessionSlotStore {
                entries: HashMap::new(),
                access_counter: 0,
            })),
            max_slots: max_slots.max(1),
        }
    }

    /// Returns the configured upper bound on resident session slots.
    #[must_use]
    pub const fn max_slots(&self) -> usize {
        self.max_slots
    }

    /// Returns the current number of resident [`ServerSessionSlot`] entries.
    #[must_use]
    pub fn active_slot_count(&self) -> usize {
        match self.slots.lock() {
            Ok(guard) => guard.entries.len(),
            Err(poisoned) => poisoned.into_inner().entries.len(),
        }
    }

    /// Returns `true` if `raw_session_id` is currently resident in the bounded slot map.
    #[must_use]
    pub fn contains_session(&self, raw_session_id: &str) -> bool {
        let norm = normalize_session_hash(raw_session_id);
        match self.slots.lock() {
            Ok(guard) => guard.entries.contains_key(&norm),
            Err(poisoned) => poisoned.into_inner().entries.contains_key(&norm),
        }
    }

    /// Looks up an already-active [`ServerSessionSlot`] without creating memory or disk state.
    ///
    /// # Errors
    /// Returns an error string if the registry mutex is poisoned.
    pub fn get_existing_slot(
        &self,
        raw_session_id: &str,
    ) -> Result<Option<Arc<ServerSessionSlot>>, String> {
        let session_id = normalize_session_hash(raw_session_id);
        let store = self
            .slots
            .lock()
            .map_err(|e| format!("SessionInstanceRegistry lock poisoned: {e}"))?;
        Ok(store.entries.get(&session_id).map(|e| Arc::clone(&e.slot)))
    }

    /// Resolves or initializes an isolated [`ServerSessionSlot`] for `raw_session_id`.
    ///
    /// # Errors
    /// Returns an error string if the session storage directory, [`SessionActor`], or
    /// [`TonaNativeStudioInstance`] cannot be initialized.
    pub fn get_or_create_slot(
        &self,
        raw_session_id: Option<&str>,
    ) -> Result<Arc<ServerSessionSlot>, String> {
        let session_id = raw_session_id.map_or_else(
            || DEFAULT_SERVER_SESSION_ID.to_string(),
            normalize_session_hash,
        );

        let cached = {
            let mut store = self
                .slots
                .lock()
                .map_err(|e| format!("SessionInstanceRegistry lock poisoned: {e}"))?;
            store.access_counter = store.access_counter.wrapping_add(1);
            let seq = store.access_counter;
            if let Some(entry) = store.entries.get_mut(&session_id) {
                entry.last_used_seq = seq;
                Some(Arc::clone(&entry.slot))
            } else {
                None
            }
        };
        if let Some(existing) = cached {
            existing.sync_from_collab_if_present(&self.collab_manager);
            return Ok(existing);
        }

        let view = self
            .collab_manager
            .create_or_get_session(Some(&session_id), None, None)?;
        let actor = self.collab_manager.session_actor(&session_id)?;
        let session_studio_dir = self
            .base_storage_dir
            .join("sessions_studio")
            .join(&session_id);
        let studio_instance = with_server_plugin_sandbox(|| {
            TonaNativeStudioInstance::new(DEFAULT_STUDIO_SAMPLE_RATE_HZ, session_studio_dir.clone())
        })?;
        let studio_arc = Arc::new(studio_instance);
        let tool_session =
            WorkspaceToolSessionHandle::new(build_workspace_state_from_collab_view(&view));
        let slot = Arc::new(ServerSessionSlot {
            session_id: session_id.clone(),
            session_studio_dir,
            studio_instance: studio_arc,
            actor,
            tool_session,
            synced_collab_state: Mutex::new((0, String::new())),
        });
        slot.sync_from_collab_view(&view);

        let winner = {
            let mut store = self
                .slots
                .lock()
                .map_err(|e| format!("SessionInstanceRegistry lock poisoned: {e}"))?;
            store.access_counter = store.access_counter.wrapping_add(1);
            let seq = store.access_counter;
            if let Some(existing_entry) = store.entries.get_mut(&session_id) {
                existing_entry.last_used_seq = seq;
                Arc::clone(&existing_entry.slot)
            } else {
                while store.entries.len() >= self.max_slots {
                    let oldest_key = store
                        .entries
                        .iter()
                        .min_by_key(|(_, entry)| {
                            (
                                usize::from(Arc::strong_count(&entry.slot) > 1),
                                entry.last_used_seq,
                            )
                        })
                        .map(|(k, _)| k.clone());
                    let Some(evict_key) = oldest_key else {
                        break;
                    };
                    store.entries.remove(&evict_key);
                }
                store.entries.insert(
                    session_id,
                    SessionSlotEntry {
                        slot: Arc::clone(&slot),
                        last_used_seq: seq,
                    },
                );
                slot
            }
        };
        winner.sync_from_collab_if_present(&self.collab_manager);
        Ok(winner)
    }
}

const CSP_SCRIPT_SRC_DIRECTIVE: &str = "script-src ";
const CSP_BLOB_SCHEME_TOKEN: &str = " blob:";
const HTML_SCRIPT_OPEN_PREFIX: &str = "<script";
const HTML_SCRIPT_CLOSE_TAG: &str = "</script>";
const HTML_SCRIPT_SRC_ATTR: &str = "src=";

/// Appends CSP3 `'sha256-<base64>'` hashes for inline `<script>` tags to `script-src`.
///
/// Omits external `<script src=...>` tags and avoids `'unsafe-inline'` while allowing static HTML
/// entrypoints such as `modular_synth.html` to execute their bootstrap module script.
#[must_use]
pub fn csp_with_inline_script_hashes(base_csp: &str, html_bytes: &[u8]) -> String {
    use base64::Engine as _;

    let html = match std::str::from_utf8(html_bytes) {
        Ok(text) => text,
        Err(err) => {
            tracing::debug!(error = %err, "Skipped inline script CSP hashing for non-UTF-8 asset");
            return base_csp.to_owned();
        }
    };
    let lower = html.to_ascii_lowercase();
    let mut hashes = String::new();
    let mut cursor = 0usize;
    while let Some(rel_open) = lower[cursor..].find(HTML_SCRIPT_OPEN_PREFIX) {
        let open_start = cursor + rel_open;
        let Some(rel_tag_end) = lower[open_start..].find('>') else {
            break;
        };
        let open_tag_end = open_start + rel_tag_end;
        let open_tag = &lower[open_start..=open_tag_end];
        let body_start = open_tag_end + 1;
        let Some(rel_close) = lower[body_start..].find(HTML_SCRIPT_CLOSE_TAG) else {
            break;
        };
        let body_end = body_start + rel_close;
        cursor = body_end + HTML_SCRIPT_CLOSE_TAG.len();
        if open_tag.contains(HTML_SCRIPT_SRC_ATTR) {
            continue;
        }
        let body = &html.as_bytes()[body_start..body_end];
        if body.is_empty() {
            continue;
        }
        let digest = Sha256::digest(body);
        let encoded = base64::engine::general_purpose::STANDARD.encode(digest);
        hashes.push_str(" 'sha256-");
        hashes.push_str(&encoded);
        hashes.push('\'');
    }
    if hashes.is_empty() {
        return base_csp.to_owned();
    }
    let Some(dir_start) = base_csp.find(CSP_SCRIPT_SRC_DIRECTIVE) else {
        return base_csp.to_owned();
    };
    let insert_at = base_csp[dir_start..]
        .find(';')
        .map_or(base_csp.len(), |semi| dir_start + semi);
    let needs_blob = !base_csp[dir_start..insert_at].contains(CSP_BLOB_SCHEME_TOKEN);
    let extra_len = hashes.len()
        + if needs_blob {
            CSP_BLOB_SCHEME_TOKEN.len()
        } else {
            0
        };
    let mut out = String::with_capacity(base_csp.len() + extra_len);
    out.push_str(&base_csp[..insert_at]);
    if needs_blob {
        out.push_str(CSP_BLOB_SCHEME_TOKEN);
    }
    out.push_str(&hashes);
    out.push_str(&base_csp[insert_at..]);
    out
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::{
        extract_ws_query_auth_token, route_requires_api_auth,
        sanitize_client_agent_endpoint_with_resolver, verify_auth_token_constant_time,
    };

    #[test]
    fn route_requires_api_auth_covers_sessions_and_ws_session_upgrades() {
        assert!(route_requires_api_auth(false, "/api/sessions"));
        assert!(route_requires_api_auth(true, "/api/sessions"));
        assert!(route_requires_api_auth(false, "/api/sessions/abc"));
        assert!(route_requires_api_auth(true, "/api/sessions/abc/edit"));
        assert!(route_requires_api_auth(false, "/ws/session/abc"));
        assert!(route_requires_api_auth(false, "/api/tona/session/abc"));

        assert!(!route_requires_api_auth(false, "/api/health"));
        assert!(route_requires_api_auth(true, "/api/health"));
        assert!(!route_requires_api_auth(false, "/index.html"));
        assert!(route_requires_api_auth(false, "/api"));
        assert!(route_requires_api_auth(false, "/api/samples"));
        assert!(route_requires_api_auth(false, "/ws"));
        assert!(route_requires_api_auth(false, "/ws/other"));
        assert!(route_requires_api_auth(true, "/api/custom_mutation"));
    }

    #[test]
    fn extract_ws_query_auth_token_parses_and_percent_decodes_tokens() {
        assert_eq!(
            extract_ws_query_auth_token("auth_token=secret-123").as_deref(),
            Some("secret-123")
        );
        assert_eq!(
            extract_ws_query_auth_token("?peer=alice&token=secret-456&mode=live").as_deref(),
            Some("secret-456")
        );
        assert_eq!(
            extract_ws_query_auth_token("auth_token=  trimmed-tok  ").as_deref(),
            Some("trimmed-tok")
        );
        assert_eq!(
            extract_ws_query_auth_token("auth_token=a%2Bb%2Fc%3Dd%3Ae%26f%25g").as_deref(),
            Some("a+b/c=d:e&f%g")
        );
        let decoded = extract_ws_query_auth_token("auth_token=tok%2B1%2F2%3D3").expect("token");
        assert!(verify_auth_token_constant_time(&decoded, "tok+1/2=3"));
    }

    #[test]
    fn ssrf_dns_rebinding_and_configured_proxy_policy() {
        // Explicit server proxy matches cleanly in LoopbackOnly mode; different port is rejected.
        let ok_cfg = sanitize_client_agent_endpoint_with_resolver(
            Some("http://127.0.0.1:11434/"),
            false,
            Some("http://127.0.0.1:11434"),
            |_, _| Ok(Vec::new()),
        )
        .expect("matching configured server proxy");
        assert_eq!(ok_cfg.as_deref(), Some("http://127.0.0.1:11434"));

        let wrong_port = sanitize_client_agent_endpoint_with_resolver(
            Some("http://127.0.0.1:6379"),
            false,
            Some("http://127.0.0.1:11434"),
            |_, _| Ok(Vec::new()),
        );
        assert!(wrong_port.is_err());

        // Remote mode rejects dual-record DNS rebinding to RFC1918, loopback, metadata, CGNAT, ULA.
        let public_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
        for rebind_ip in [
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)),
            IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 10)),
            IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
            IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1)),
            IpAddr::V6(Ipv6Addr::new(0x0064, 0xff9b, 0, 0, 0, 0, 0x0a00, 0x0001)),
        ] {
            let res = sanitize_client_agent_endpoint_with_resolver(
                Some("https://rebind.attacker.example/v1"),
                true,
                None,
                |_, _| Ok(vec![public_ip, rebind_ip]),
            );
            assert!(res.is_err(), "DNS rebind to {rebind_ip} must be rejected");
        }

        // Verified strictly public DNS record succeeds when AllowRemote is enabled.
        let ok_remote = sanitize_client_agent_endpoint_with_resolver(
            Some("https://llm.public.example/v1"),
            true,
            None,
            |_, _| Ok(vec![public_ip]),
        )
        .expect("verified public host");
        assert_eq!(ok_remote.as_deref(), Some("https://llm.public.example/v1"));
    }

    #[test]
    fn csp_with_inline_script_hashes_allows_exact_inline_module_without_unsafe_inline() {
        let html = br#"<html><body><script src="/a.js"></script><script type="module">console.log(1);</script></body></html>"#;
        let updated = super::csp_with_inline_script_hashes(super::HEADER_VALUE_CSP_EMBED, html);
        assert!(updated.contains("'sha256-"), "got: {updated}");
        let script_dir = updated
            .split(';')
            .find(|d| d.trim_start().starts_with(super::CSP_SCRIPT_SRC_DIRECTIVE))
            .expect("script-src directive");
        assert!(
            !script_dir.contains("unsafe-inline"),
            "unexpected unsafe-inline in script-src: {script_dir}"
        );
        assert!(
            updated.contains("script-src 'self' 'wasm-unsafe-eval' blob: 'sha256-"),
            "blob: (for AudioWorklet addModule) and sha256 hash must be injected inside script-src: {updated}"
        );
    }
}
