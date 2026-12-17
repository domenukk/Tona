//! Static web asset resolution, `.gz` sidecar loading, RFC 9110 `Accept-Encoding` negotiation,
//! and bounded zero-copy `Arc<[u8]>` ETag/gzip caching (`M22.1`, `ML.82`).

use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

/// Upper bound on total resident bytes held in `STATIC_ASSET_CACHE` (`192 MiB`).
pub const MAX_STATIC_ASSET_CACHE_BYTES: usize = 192 * 1024 * 1024;

/// Minimum payload size before compressing compressible assets at runtime when no `.gz` sidecar exists.
const MIN_RUNTIME_GZIP_BYTES: usize = 512;

/// File extension appended to pre-compressed gzip sidecars (`<asset>.gz`).
const GZIP_SIDECAR_SUFFIX: &str = ".gz";

/// Known static web and audio asset file extensions (lowercase ASCII, matched case-insensitively).
const KNOWN_STATIC_ASSET_EXTENSIONS: &[&str] = &[
    "wav",
    "mp3",
    "flac",
    "ogg",
    "wasm",
    "js",
    "mjs",
    "css",
    "json",
    "svg",
    "png",
    "ico",
    "jpg",
    "jpeg",
    "woff2",
    "ttf",
    "otf",
    "webmanifest",
    "map",
    "html",
];

/// Cached uncompressed and optional pre-gzipped static asset payload backed by `Arc<[u8]>`.
///
/// Cache hits clone only an atomic reference count instead of copying payload buffers.
#[derive(Debug, Clone)]
pub struct CachedStaticAsset {
    pub mtime_nanos: u128,
    pub len: u64,
    pub etag: String,
    pub raw_bytes: Arc<[u8]>,
    pub gzip_bytes: Option<Arc<[u8]>>,
}

impl CachedStaticAsset {
    /// Returns the resident heap byte footprint accounted against [`MAX_STATIC_ASSET_CACHE_BYTES`].
    #[must_use]
    pub fn cached_byte_weight(&self) -> usize {
        self.raw_bytes
            .len()
            .saturating_add(self.gzip_bytes.as_ref().map_or(0, |gz| gz.len()))
            .saturating_add(self.etag.len())
    }
}

#[derive(Debug, Clone)]
struct CachedAssetSlot {
    asset: CachedStaticAsset,
    sidecar_mtime_nanos: Option<u128>,
    byte_weight: usize,
    last_access_seq: u64,
}

/// Bounded LRU byte cache for static web assets.
#[derive(Debug)]
pub struct StaticAssetCache {
    entries: HashMap<PathBuf, CachedAssetSlot>,
    total_bytes: usize,
    access_counter: u64,
    max_bytes: usize,
}

impl StaticAssetCache {
    /// Creates a static asset cache bounded to `max_bytes` total resident payload bytes.
    #[must_use]
    pub fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            access_counter: 0,
            max_bytes,
        }
    }

    /// Returns total resident payload bytes currently stored in this cache.
    #[must_use]
    pub const fn total_cached_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Returns the number of cached file entries currently stored.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    fn get_fresh(
        &mut self,
        path: &Path,
        mtime_nanos: u128,
        len: u64,
        sidecar_mtime_nanos: Option<u128>,
    ) -> Option<CachedStaticAsset> {
        let slot = self.entries.get_mut(path)?;
        if slot.asset.mtime_nanos != mtime_nanos
            || slot.asset.len != len
            || slot.sidecar_mtime_nanos != sidecar_mtime_nanos
        {
            return None;
        }
        self.access_counter = self.access_counter.wrapping_add(1);
        slot.last_access_seq = self.access_counter;
        Some(slot.asset.clone())
    }

    fn insert_bounded(
        &mut self,
        path: PathBuf,
        asset: CachedStaticAsset,
        sidecar_mtime_nanos: Option<u128>,
    ) {
        if let Some(prev) = self.entries.remove(&path) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.byte_weight);
        }
        let weight = asset
            .cached_byte_weight()
            .saturating_add(path.as_os_str().len());
        if weight > self.max_bytes {
            return;
        }
        while !self.entries.is_empty() && self.total_bytes.saturating_add(weight) > self.max_bytes {
            let oldest_key = self
                .entries
                .iter()
                .min_by_key(|(_, slot)| slot.last_access_seq)
                .map(|(k, _)| k.clone());
            let Some(evict_key) = oldest_key else {
                break;
            };
            if let Some(removed) = self.entries.remove(&evict_key) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.byte_weight);
            }
        }
        self.access_counter = self.access_counter.wrapping_add(1);
        let seq = self.access_counter;
        self.total_bytes = self.total_bytes.saturating_add(weight);
        self.entries.insert(
            path,
            CachedAssetSlot {
                asset,
                sidecar_mtime_nanos,
                byte_weight: weight,
                last_access_seq: seq,
            },
        );
    }

    /// Loads `path` from this bounded cache or reads it from disk (preferring a fresh `<path>.gz` sidecar).
    pub fn load_or_cache(&mut self, path: &Path) -> Option<CachedStaticAsset> {
        self.load_or_cache_under_base(None, path)
    }

    /// Loads `path` from this bounded cache while enforcing that any `<path>.gz` sidecar is a
    /// non-symlink regular file strictly contained within `allowed_base` and `path`'s parent directory.
    pub fn load_or_cache_under_base(
        &mut self,
        allowed_base: Option<&Path>,
        path: &Path,
    ) -> Option<CachedStaticAsset> {
        let (len, mtime_nanos, verified_sidecar) = stat_asset_and_sidecar(path, allowed_base)?;
        let sidecar_mtime = verified_sidecar.as_ref().map(|(_, mtime)| *mtime);
        if let Some(hit) = self.get_fresh(path, mtime_nanos, len, sidecar_mtime) {
            return Some(hit);
        }
        let entry = read_asset_from_disk(
            path,
            len,
            mtime_nanos,
            verified_sidecar.as_ref().map(|(p, _)| p.as_path()),
        )?;
        self.insert_bounded(path.to_path_buf(), entry.clone(), sidecar_mtime);
        Some(entry)
    }
}

static STATIC_ASSET_CACHE: OnceLock<Mutex<StaticAssetCache>> = OnceLock::new();

#[must_use]
fn normalized_lowercase_ext(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

#[must_use]
pub fn mime_type_for_path(path: &Path) -> &'static str {
    match normalized_lowercase_ext(path).as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("wav") => "audio/wav",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("ogg") => "audio/ogg",
        _ => "application/octet-stream",
    }
}

#[must_use]
pub fn is_compressible_asset(path: &Path) -> bool {
    matches!(
        normalized_lowercase_ext(path).as_deref(),
        Some(
            "wasm"
                | "js"
                | "mjs"
                | "html"
                | "css"
                | "json"
                | "webmanifest"
                | "map"
                | "svg"
                | "ttf"
                | "otf"
        )
    )
}

#[must_use]
pub fn has_known_asset_extension(clean_path: &str) -> bool {
    Path::new(clean_path).extension().is_some_and(|ext| {
        KNOWN_STATIC_ASSET_EXTENSIONS
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}

/// Evaluates an HTTP `Accept-Encoding` header value according to RFC 9110 §12.5.3 quality weights.
///
/// Returns `true` iff `gzip` or `x-gzip` (or fallback `*`) is accepted with weight `q > 0.0`.
#[must_use]
pub fn accepts_gzip_encoding(accept_encoding: Option<&str>) -> bool {
    let Some(raw) = accept_encoding else {
        return false;
    };
    let mut gzip_q: Option<f32> = None;
    let mut xgzip_q: Option<f32> = None;
    let mut wildcard_q: Option<f32> = None;

    for item in raw.split(',') {
        let mut parts = item.split(';');
        let coding = parts.next().unwrap_or("").trim();
        if coding.is_empty() {
            continue;
        }
        let mut q = 1.0_f32;
        let mut valid = true;
        for param in parts {
            let trimmed = param.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(q_str) = trimmed
                .strip_prefix("q=")
                .or_else(|| trimmed.strip_prefix("Q="))
            {
                match q_str.trim().parse::<f32>() {
                    Ok(parsed) if (0.0..=1.0).contains(&parsed) => q = parsed,
                    Ok(_) => {
                        valid = false;
                        break;
                    }
                    Err(err) => {
                        tracing::trace!(q = %q_str, error = %err, "Invalid Accept-Encoding q weight");
                        valid = false;
                        break;
                    }
                }
            }
        }
        if !valid {
            continue;
        }
        if coding.eq_ignore_ascii_case("gzip") {
            gzip_q = Some(q);
        } else if coding.eq_ignore_ascii_case("x-gzip") {
            xgzip_q = Some(q);
        } else if coding == "*" {
            wildcard_q = Some(q);
        }
    }

    gzip_q
        .or(xgzip_q)
        .or(wildcard_q)
        .is_some_and(|weight| weight > 0.0)
}

#[must_use]
fn metadata_mtime_nanos(meta: &std::fs::Metadata) -> u128 {
    match meta.modified() {
        Ok(mtime) => match mtime.duration_since(std::time::UNIX_EPOCH) {
            Ok(dur) => dur.as_nanos(),
            Err(_pre_epoch) => 0,
        },
        Err(_unsupported) => 0,
    }
}

#[must_use]
fn gzip_sidecar_path(path: &Path) -> PathBuf {
    let mut raw = OsString::from(path.as_os_str());
    raw.push(GZIP_SIDECAR_SUFFIX);
    PathBuf::from(raw)
}

fn verify_and_stat_gzip_sidecar(
    asset_path: &Path,
    allowed_base: Option<&Path>,
    asset_mtime_nanos: u128,
) -> Option<(PathBuf, u128)> {
    let sidecar_path = gzip_sidecar_path(asset_path);
    let sym_meta = match std::fs::symlink_metadata(&sidecar_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::debug!(path = %sidecar_path.display(), error = %err, "Unable to lstat .gz sidecar");
            return None;
        }
    };
    if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
        tracing::warn!(
            path = %sidecar_path.display(),
            "Rejected symlink or non-regular .gz static asset sidecar"
        );
        return None;
    }
    let parent_dir = asset_path.parent()?;
    let canon_parent = match std::fs::canonicalize(parent_dir) {
        Ok(p) => p,
        Err(err) => {
            tracing::warn!(parent = %parent_dir.display(), error = %err, "Failed canonicalizing static asset parent directory");
            return None;
        }
    };
    let canon_sidecar = match std::fs::canonicalize(&sidecar_path) {
        Ok(p) => p,
        Err(err) => {
            tracing::warn!(path = %sidecar_path.display(), error = %err, "Failed canonicalizing .gz sidecar");
            return None;
        }
    };
    if !canon_sidecar.starts_with(&canon_parent)
        || canon_sidecar.parent() != Some(canon_parent.as_path())
    {
        tracing::warn!(
            sidecar = %canon_sidecar.display(),
            parent = %canon_parent.display(),
            "Rejected .gz sidecar escaping canonical parent directory"
        );
        return None;
    }
    if let Some(base) = allowed_base {
        let canon_base = match std::fs::canonicalize(base) {
            Ok(b) => b,
            Err(err) => {
                tracing::warn!(base = %base.display(), error = %err, "Failed canonicalizing static base directory for sidecar");
                return None;
            }
        };
        if !canon_sidecar.starts_with(&canon_base) {
            tracing::warn!(
                sidecar = %canon_sidecar.display(),
                base = %canon_base.display(),
                "Rejected .gz sidecar escaping canonical static root directory"
            );
            return None;
        }
    }
    let canon_meta = match std::fs::symlink_metadata(&canon_sidecar) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => m,
        Ok(_) => {
            tracing::warn!(path = %canon_sidecar.display(), "Rejected non-regular canonical .gz sidecar");
            return None;
        }
        Err(err) => {
            tracing::debug!(path = %canon_sidecar.display(), error = %err, "Unable to stat canonical .gz sidecar");
            return None;
        }
    };
    let sc_mtime = metadata_mtime_nanos(&canon_meta);
    (sc_mtime >= asset_mtime_nanos).then_some((canon_sidecar, sc_mtime))
}

fn read_verified_sidecar_bytes(sc_path: &Path) -> Option<Arc<[u8]>> {
    use std::io::Read as _;
    let sym_meta = match std::fs::symlink_metadata(sc_path) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => m,
        Ok(_) => {
            tracing::warn!(path = %sc_path.display(), "Rejected symlinked .gz sidecar during read");
            return None;
        }
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), error = %err, "Failed lstat on .gz sidecar before read");
            return None;
        }
    };
    let mut file = match std::fs::File::open(sc_path) {
        Ok(f) => f,
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), error = %err, "Failed opening pre-compressed .gz sidecar");
            return None;
        }
    };
    let file_meta = match file.metadata() {
        Ok(m) if m.is_file() => m,
        Ok(_) => {
            tracing::warn!(path = %sc_path.display(), "Rejected non-regular opened .gz sidecar descriptor");
            return None;
        }
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), error = %err, "Failed fstat on opened .gz sidecar");
            return None;
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if sym_meta.dev() != file_meta.dev() || sym_meta.ino() != file_meta.ino() {
            tracing::warn!(path = %sc_path.display(), "Rejected .gz sidecar due to concurrent inode replacement");
            return None;
        }
    }
    #[cfg(not(unix))]
    if sym_meta.len() != file_meta.len() {
        tracing::warn!(path = %sc_path.display(), "Rejected .gz sidecar due to concurrent size change");
        return None;
    }
    let mut gz = Vec::with_capacity(file_meta.len() as usize);
    match file.read_to_end(&mut gz) {
        Ok(_) if !gz.is_empty() => Some(Arc::from(gz)),
        Ok(_) => None,
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), error = %err, "Failed reading pre-compressed .gz sidecar");
            None
        }
    }
}

type VerifiedSidecarStat = (PathBuf, u128);

fn stat_asset_and_sidecar(
    path: &Path,
    allowed_base: Option<&Path>,
) -> Option<(u64, u128, Option<VerifiedSidecarStat>)> {
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return None,
        Err(err) => {
            tracing::debug!(path = %path.display(), error = %err, "Static asset metadata unavailable");
            return None;
        }
    };
    let len = meta.len();
    let mtime_nanos = metadata_mtime_nanos(&meta);
    let verified_sidecar = verify_and_stat_gzip_sidecar(path, allowed_base, mtime_nanos);
    Some((len, mtime_nanos, verified_sidecar))
}

fn compress_runtime_gzip(path: &Path, raw_bytes: &[u8]) -> Option<Arc<[u8]>> {
    use std::io::Write;
    // Results are cached once per `(path, mtime, len)` in `STATIC_ASSET_CACHE`, so default
    // compression (level 6) saves ~18-22% wire bytes over `Compression::fast()` for assets
    // lacking a pre-compressed `.gz` sidecar without repeating compression work per request.
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    match encoder.write_all(raw_bytes) {
        Ok(()) => match encoder.finish() {
            Ok(compressed) => Some(Arc::from(compressed)),
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "Failed finalizing static asset gzip");
                None
            }
        },
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed gzipping static asset");
            None
        }
    }
}

fn read_asset_from_disk(
    path: &Path,
    len: u64,
    mtime_nanos: u128,
    fresh_sidecar: Option<&Path>,
) -> Option<CachedStaticAsset> {
    let raw_vec = match std::fs::read(path) {
        Ok(b) => b,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed reading static asset bytes");
            return None;
        }
    };
    let sidecar_gzip: Option<Arc<[u8]>> = fresh_sidecar.and_then(read_verified_sidecar_bytes);
    let gzip_bytes = sidecar_gzip.or_else(|| {
        if is_compressible_asset(path) && raw_vec.len() >= MIN_RUNTIME_GZIP_BYTES {
            compress_runtime_gzip(path, &raw_vec)
        } else {
            None
        }
    });
    Some(CachedStaticAsset {
        mtime_nanos,
        len,
        etag: format!("W/\"{mtime_nanos:x}-{len:x}\""),
        raw_bytes: Arc::from(raw_vec),
        gzip_bytes,
    })
}

#[must_use]
pub fn load_or_cache_static_asset(path: &Path) -> Option<CachedStaticAsset> {
    load_or_cache_static_asset_under_base(None, path)
}

/// Loads `path` from the bounded global static asset cache while enforcing that any `<path>.gz`
/// sidecar is a non-symlink regular file strictly inside `allowed_base` and `path`'s parent dir.
#[must_use]
pub fn load_or_cache_static_asset_under_base(
    allowed_base: Option<&Path>,
    path: &Path,
) -> Option<CachedStaticAsset> {
    let (len, mtime_nanos, verified_sidecar) = stat_asset_and_sidecar(path, allowed_base)?;
    let sidecar_mtime = verified_sidecar.as_ref().map(|(_, mtime)| *mtime);
    let cache_mutex = STATIC_ASSET_CACHE.get_or_init(|| {
        Mutex::new(StaticAssetCache::with_max_bytes(
            MAX_STATIC_ASSET_CACHE_BYTES,
        ))
    });
    {
        let mut guard = match cache_mutex.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(hit) = guard.get_fresh(path, mtime_nanos, len, sidecar_mtime) {
            return Some(hit);
        }
    }

    let entry = read_asset_from_disk(
        path,
        len,
        mtime_nanos,
        verified_sidecar.as_ref().map(|(p, _)| p.as_path()),
    )?;
    {
        let mut guard = match cache_mutex.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.insert_bounded(path.to_path_buf(), entry.clone(), sidecar_mtime);
    }
    Some(entry)
}

fn percent_decode_path(raw: &str) -> Result<String, &'static str> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err("Malformed percent-encoding in request path");
            }
            let hi = (bytes[idx + 1] as char)
                .to_digit(16)
                .ok_or("Invalid hex digit")?;
            let lo = (bytes[idx + 2] as char)
                .to_digit(16)
                .ok_or("Invalid hex digit")?;
            let byte = ((hi << 4) | lo) as u8;
            if byte == 0 || byte == b'\\' {
                return Err("Disallowed control or backslash byte in request path");
            }
            decoded.push(byte);
            idx += 3;
        } else {
            if bytes[idx] == 0 || bytes[idx] == b'\\' {
                return Err("Disallowed control or backslash byte in request path");
            }
            decoded.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(decoded).map_err(|utf8_err| {
        tracing::debug!(error = %utf8_err, "Rejected non-UTF-8 static asset request path");
        "Request path is not valid UTF-8"
    })
}

/// Validates that `raw_path` contains zero traversal or dot-prefixed hidden components.
///
/// # Errors
/// Returns a static error reason if percent-decoding fails or any traversal/hidden component is present.
pub fn sanitize_static_rel_path(raw_path: &str) -> Result<String, &'static str> {
    let decoded = percent_decode_path(raw_path)?;
    let clean = decoded.trim_start_matches('/');
    for comp in Path::new(clean).components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Path traversal components are forbidden");
            }
            Component::Normal(seg) if seg.to_str().is_some_and(|s| s.starts_with('.')) => {
                return Err("Hidden dot-prefixed path components are forbidden");
            }
            Component::Normal(_) | Component::CurDir => {}
        }
    }
    Ok(clean.to_string())
}

/// Resolves `rel_path` under `base` and verifies its canonical path stays strictly inside canonical `base`.
///
/// # Errors
/// Returns an error if canonicalization escapes `base`.
pub fn resolve_verified_file_under_base(
    base: &Path,
    rel_path: &str,
) -> Result<Option<PathBuf>, &'static str> {
    let Ok(canon_base) = std::fs::canonicalize(base) else {
        return Ok(None);
    };
    let target_path = base.join(rel_path);
    if !target_path.exists() {
        return Ok(None);
    }
    let canon_target = std::fs::canonicalize(&target_path).map_err(|io_err| {
        tracing::warn!(path = %target_path.display(), error = %io_err, "Failed to canonicalize static asset path");
        "Failed to canonicalize static asset path"
    })?;
    if !canon_target.starts_with(&canon_base) {
        return Err("Resolved path escapes static root directory");
    }
    Ok(canon_target.is_file().then_some(canon_target))
}
