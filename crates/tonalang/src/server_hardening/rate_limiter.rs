//! Per-IP sliding-window and concurrency rate limiters, CAS blob disk quotas, and security headers.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    fs,
    net::IpAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// HTTP `429 Too Many Requests` status code.
pub const STATUS_TOO_MANY_REQUESTS: u16 = 429;
/// HTTP `507 Insufficient Storage` status code for exceeded CAS disk quotas.
pub const STATUS_INSUFFICIENT_STORAGE: u16 = 507;
/// Standard HTTP `Retry-After` response header name.
pub const HEADER_RETRY_AFTER: &str = "Retry-After";
/// Standard HTTP `Content-Security-Policy` response header name.
pub const HEADER_CONTENT_SECURITY_POLICY: &str = "Content-Security-Policy";
/// Standard HTTP `Referrer-Policy` response header name.
pub const HEADER_REFERRER_POLICY: &str = "Referrer-Policy";
/// Standard HTTP `Cross-Origin-Resource-Policy` response header name.
pub const HEADER_CROSS_ORIGIN_RESOURCE_POLICY: &str = "Cross-Origin-Resource-Policy";
/// Strict default studio CSP permitting self-hosted Skwasm/AudioWorklet WASM and `WebSockets`.
pub const HEADER_VALUE_CSP_STUDIO: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob: data:; connect-src 'self' ws: wss: http: https:; worker-src 'self' blob:; font-src 'self' data:; object-src 'none'; base-uri 'self'; frame-ancestors 'self'";
/// Embed-mode (`?embed=1`) CSP allowing cross-origin iframe embedding while preserving script/object restrictions.
pub const HEADER_VALUE_CSP_EMBED: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob: data:; connect-src 'self' ws: wss: http: https:; worker-src 'self' blob:; font-src 'self' data:; object-src 'none'; base-uri 'self'";
/// Strict `Referrer-Policy` suppressing cross-origin referrer leakage.
pub const HEADER_VALUE_REFERRER_NO_REFERRER: &str = "no-referrer";
/// Default `Cross-Origin-Resource-Policy` value for non-embed assets.
pub const HEADER_VALUE_CORP_SAME_ORIGIN: &str = "same-origin";
/// Embed `Cross-Origin-Resource-Policy` value for `?embed=1` cross-origin embeddable assets.
pub const HEADER_VALUE_CORP_CROSS_ORIGIN: &str = "cross-origin";

/// Default per-IP auth failure cap per sliding window (`10` failures / `60 s`).
pub const DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW: usize = 10;
/// Default sliding window duration for per-IP auth failure limiting (`60 s`).
pub const DEFAULT_AUTH_FAILURE_WINDOW_SECS: u64 = 60;
/// Default per-IP `/api/tona/render` cap per sliding window (`20` renders / `60 s`).
pub const DEFAULT_RENDER_LIMIT_PER_WINDOW: usize = 20;
/// Default sliding window duration for per-IP `/api/tona/render` limiting (`60 s`).
pub const DEFAULT_RENDER_WINDOW_SECS: u64 = 60;
/// Default maximum concurrent in-flight `/api/tona/render` requests per client IP (`4`).
pub const DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP: usize = 4;
/// Upper bound on distinct tracked IP keys to prevent memory exhaustion under spoofed floods.
pub const MAX_TRACKED_RATE_LIMIT_IPS: usize = 4_096;

/// Default per-session CAS blob disk quota (`512 MiB`).
pub const MAX_SESSION_BLOB_QUOTA_BYTES: u64 = 512 * 1024 * 1024;
/// Default global server CAS blob disk quota (`2 GiB`).
pub const MAX_GLOBAL_BLOB_QUOTA_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Environment variable overriding [`DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW`].
pub const ENV_TONA_SERVER_AUTH_RATE_LIMIT: &str = "TONA_SERVER_AUTH_RATE_LIMIT";
/// Environment variable overriding [`DEFAULT_RENDER_LIMIT_PER_WINDOW`].
pub const ENV_TONA_SERVER_RENDER_RATE_LIMIT: &str = "TONA_SERVER_RENDER_RATE_LIMIT";
/// Environment variable overriding [`DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP`].
pub const ENV_TONA_SERVER_RENDER_CONCURRENCY_PER_IP: &str = "TONA_SERVER_RENDER_CONCURRENCY_PER_IP";
/// Environment variable overriding [`MAX_SESSION_BLOB_QUOTA_BYTES`].
pub const ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES: &str =
    "TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES";
/// Environment variable overriding [`MAX_GLOBAL_BLOB_QUOTA_BYTES`].
pub const ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES: &str =
    "TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES";

/// Thread-safe per-IP sliding-window rate limiter with bounded memory footprint.
#[derive(Debug, Clone)]
pub struct SlidingWindowRateLimiter {
    max_events: usize,
    window: Duration,
    buckets: Arc<Mutex<HashMap<IpAddr, VecDeque<Instant>>>>,
}

impl SlidingWindowRateLimiter {
    /// Creates a limiter permitting at most `max_events` per `window` for each IP address.
    #[must_use]
    pub fn new(max_events: usize, window: Duration) -> Self {
        Self {
            max_events: max_events.max(1),
            window: window.max(Duration::from_secs(1)),
            buckets: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn prune_locked(&self, map: &mut HashMap<IpAddr, VecDeque<Instant>>, now: Instant) {
        let window = self.window;
        map.retain(|_, q| {
            while let Some(&front) = q.front() {
                if now.saturating_duration_since(front) >= window {
                    q.pop_front();
                } else {
                    break;
                }
            }
            !q.is_empty()
        });
        while map.len() >= MAX_TRACKED_RATE_LIMIT_IPS {
            let oldest_ip = map
                .iter()
                .min_by_key(|(_, q)| q.back().copied())
                .map(|(&ip, _)| ip);
            let Some(evict) = oldest_ip else { break };
            map.remove(&evict);
        }
    }

    fn retry_after_for_queue(&self, q: &VecDeque<Instant>, now: Instant) -> u64 {
        let Some(&oldest) = q.front() else {
            return 1;
        };
        let elapsed = now.saturating_duration_since(oldest);
        self.window.saturating_sub(elapsed).as_secs().max(1)
    }

    /// Returns `Some(retry_after_secs)` when `ip` has already reached or exceeded `max_events` in the active window.
    #[must_use]
    pub fn is_limited(&self, ip: IpAddr, now: Instant) -> Option<u64> {
        let mut map = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let q = map.get_mut(&ip)?;
        while let Some(&front) = q.front() {
            if now.saturating_duration_since(front) >= self.window {
                q.pop_front();
            } else {
                break;
            }
        }
        let limited = (q.len() >= self.max_events).then(|| self.retry_after_for_queue(q, now));
        drop(map);
        limited
    }

    /// Records a single event for `ip` at `now` and returns `Err(retry_after_secs)` if the new count exceeds `max_events`.
    ///
    /// # Errors
    /// Returns `Err(retry_after_secs)` once `ip` exceeds `max_events` inside the active window.
    pub fn record_event(&self, ip: IpAddr, now: Instant) -> Result<usize, u64> {
        let mut map = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !map.contains_key(&ip) && map.len() >= MAX_TRACKED_RATE_LIMIT_IPS {
            self.prune_locked(&mut map, now);
        }
        let q = map.entry(ip).or_default();
        while let Some(&front) = q.front() {
            if now.saturating_duration_since(front) >= self.window {
                q.pop_front();
            } else {
                break;
            }
        }
        q.push_back(now);
        let outcome = if q.len() > self.max_events {
            Err(self.retry_after_for_queue(q, now))
        } else {
            Ok(q.len())
        };
        drop(map);
        outcome
    }

    /// Checks whether `ip` has remaining budget in the window and atomically consumes 1 slot.
    ///
    /// # Errors
    /// Returns `Err(retry_after_secs)` when `ip` is rate-limited (`429 Too Many Requests`).
    pub fn check_and_record(&self, ip: IpAddr, now: Instant) -> Result<(), u64> {
        let mut map = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !map.contains_key(&ip) && map.len() >= MAX_TRACKED_RATE_LIMIT_IPS {
            self.prune_locked(&mut map, now);
        }
        let q = map.entry(ip).or_default();
        while let Some(&front) = q.front() {
            if now.saturating_duration_since(front) >= self.window {
                q.pop_front();
            } else {
                break;
            }
        }
        let outcome = if q.len() >= self.max_events {
            Err(self.retry_after_for_queue(q, now))
        } else {
            q.push_back(now);
            Ok(())
        };
        drop(map);
        outcome
    }
}

/// RAII permit tracking an active per-IP `/api/tona/render` execution slot.
#[derive(Debug)]
pub struct PerIpConcurrencyPermit {
    ip: IpAddr,
    active: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl Drop for PerIpConcurrencyPermit {
    fn drop(&mut self) {
        let mut map = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = map.get_mut(&self.ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// Per-IP in-flight concurrency limiter for heavy CPU routes like `/api/tona/render`.
#[derive(Debug, Clone)]
pub struct PerIpConcurrencyLimiter {
    max_concurrent: usize,
    active: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl PerIpConcurrencyLimiter {
    /// Creates a concurrency limiter allowing up to `max_concurrent` active operations per IP.
    #[must_use]
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            max_concurrent: max_concurrent.max(1),
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Attempts to reserve an active execution slot for `ip`.
    ///
    /// # Errors
    /// Returns `Err(retry_after_secs)` when `ip` already holds `max_concurrent` active permits.
    pub fn try_acquire(&self, ip: IpAddr) -> Result<PerIpConcurrencyPermit, u64> {
        let mut map = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = map.entry(ip).or_insert(0);
        if *count >= self.max_concurrent {
            drop(map);
            return Err(1);
        }
        *count += 1;
        drop(map);
        Ok(PerIpConcurrencyPermit {
            ip,
            active: Arc::clone(&self.active),
        })
    }
}

/// Combined server rate-limiting state for auth brute-force and `/api/tona/render` abuse protection.
#[derive(Debug, Clone)]
pub struct ServerRateLimiters {
    pub auth_failures: SlidingWindowRateLimiter,
    pub render_window: SlidingWindowRateLimiter,
    pub render_concurrency: PerIpConcurrencyLimiter,
}

impl Default for ServerRateLimiters {
    fn default() -> Self {
        Self::new(
            DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW,
            Duration::from_secs(DEFAULT_AUTH_FAILURE_WINDOW_SECS),
            DEFAULT_RENDER_LIMIT_PER_WINDOW,
            Duration::from_secs(DEFAULT_RENDER_WINDOW_SECS),
            DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP,
        )
    }
}

impl ServerRateLimiters {
    /// Constructs a [`ServerRateLimiters`] instance with explicit window and concurrency bounds.
    #[must_use]
    pub fn new(
        auth_limit: usize,
        auth_window: Duration,
        render_limit: usize,
        render_window: Duration,
        render_concurrency: usize,
    ) -> Self {
        Self {
            auth_failures: SlidingWindowRateLimiter::new(auth_limit, auth_window),
            render_window: SlidingWindowRateLimiter::new(render_limit, render_window),
            render_concurrency: PerIpConcurrencyLimiter::new(render_concurrency),
        }
    }
}

/// Configured per-session and global on-disk CAS blob storage byte ceilings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobQuotaConfig {
    pub max_session_bytes: u64,
    pub max_global_bytes: u64,
}

impl Default for BlobQuotaConfig {
    fn default() -> Self {
        Self {
            max_session_bytes: MAX_SESSION_BLOB_QUOTA_BYTES,
            max_global_bytes: MAX_GLOBAL_BLOB_QUOTA_BYTES,
        }
    }
}

/// Typed storage quota violation returned before persisting a CAS blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobQuotaError {
    SessionQuotaExceeded {
        used_bytes: u64,
        incoming_bytes: u64,
        limit_bytes: u64,
    },
    GlobalQuotaExceeded {
        used_bytes: u64,
        incoming_bytes: u64,
        limit_bytes: u64,
    },
}

impl core::fmt::Display for BlobQuotaError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::SessionQuotaExceeded {
                used_bytes,
                incoming_bytes,
                limit_bytes,
            } => write!(
                f,
                "Session CAS blob disk quota exceeded ({used_bytes} + {incoming_bytes} > {limit_bytes} bytes)"
            ),
            Self::GlobalQuotaExceeded {
                used_bytes,
                incoming_bytes,
                limit_bytes,
            } => write!(
                f,
                "Global CAS blob disk quota exceeded ({used_bytes} + {incoming_bytes} > {limit_bytes} bytes)"
            ),
        }
    }
}

/// Verifies per-session and global CAS blob disk quotas before writing `incoming_sha`.
///
/// Accounts for content-addressed deduplication: re-uploading a blob that is already stored
/// globally contributes `0` incremental global bytes, and a blob already referenced by the
/// session contributes `0` incremental session bytes.
///
/// # Errors
/// Returns [`BlobQuotaError`] when the upload would exceed either configured byte ceiling.
pub fn check_blob_disk_quota(
    global_blobs_dir: &Path,
    session_referenced_shas: Option<&BTreeSet<String>>,
    incoming_sha: &str,
    incoming_bytes: u64,
    quota: BlobQuotaConfig,
) -> Result<(), BlobQuotaError> {
    let incoming_lower = incoming_sha.trim().to_ascii_lowercase();
    let incoming_path = global_blobs_dir.join(&incoming_lower);
    let already_exists_globally = incoming_path.is_file();

    let mut global_used: u64 = 0;
    if global_blobs_dir.exists() {
        match fs::read_dir(global_blobs_dir) {
            Ok(entries) => {
                for entry_res in entries {
                    let entry = match entry_res {
                        Ok(e) => e,
                        Err(err) => {
                            tracing::debug!(error = %err, "Skipped unreadable blob dir entry during quota scan");
                            continue;
                        }
                    };
                    let path = entry.path();
                    if path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.contains(".tmp."))
                    {
                        continue;
                    }
                    match fs::metadata(&path) {
                        Ok(meta) if meta.is_file() => {
                            global_used = global_used.saturating_add(meta.len());
                        }
                        Ok(_) => {}
                        Err(err) => {
                            tracing::debug!(path = %path.display(), error = %err, "Skipped blob metadata during quota scan");
                        }
                    }
                }
            }
            Err(err) => {
                tracing::warn!(
                    dir = %global_blobs_dir.display(),
                    error = %err,
                    "Failed reading global CAS blob directory during quota check"
                );
            }
        }
    }

    if !already_exists_globally
        && global_used.saturating_add(incoming_bytes) > quota.max_global_bytes
    {
        return Err(BlobQuotaError::GlobalQuotaExceeded {
            used_bytes: global_used,
            incoming_bytes,
            limit_bytes: quota.max_global_bytes,
        });
    }

    if let Some(shas) = session_referenced_shas {
        let mut session_used: u64 = 0;
        let mut already_in_session = false;
        for sha in shas {
            let norm = sha.trim().to_ascii_lowercase();
            if norm == incoming_lower {
                already_in_session = true;
            }
            let blob_file = global_blobs_dir.join(&norm);
            match fs::metadata(&blob_file) {
                Ok(meta) if meta.is_file() => {
                    session_used = session_used.saturating_add(meta.len());
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::debug!(
                        path = %blob_file.display(),
                        error = %err,
                        "Skipped missing or unreadable session CAS blob metadata during quota scan"
                    );
                }
            }
        }
        if !already_in_session
            && session_used.saturating_add(incoming_bytes) > quota.max_session_bytes
        {
            return Err(BlobQuotaError::SessionQuotaExceeded {
                used_bytes: session_used,
                incoming_bytes,
                limit_bytes: quota.max_session_bytes,
            });
        }
    }

    Ok(())
}
