//! Static web asset resolution, `.br`/`.gz` sidecar loading, RFC 9110 `Accept-Encoding` negotiation,
//! and bounded zero-copy `Arc<[u8]>` ETag/compression caching (`M22.1`, `ML.82`).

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

/// File extension appended to pre-compressed Brotli sidecars (`<asset>.br`).
const BROTLI_SIDECAR_SUFFIX: &str = ".br";

/// File extension appended to pre-compressed gzip sidecars (`<asset>.gz`).
const GZIP_SIDECAR_SUFFIX: &str = ".gz";

/// Negotiated HTTP `Content-Encoding` representation for a static asset response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentEncoding {
    /// Pre-compressed Brotli (`.br`) representation.
    Brotli,
    /// Pre-compressed or runtime-compressed gzip (`.gz`) representation.
    Gzip,
    /// Uncompressed raw byte representation.
    Identity,
}

impl ContentEncoding {
    /// Returns the HTTP `Content-Encoding` header value, or `None` for identity.
    #[must_use]
    pub const fn header_value(self) -> Option<&'static str> {
        match self {
            Self::Brotli => Some("br"),
            Self::Gzip => Some("gzip"),
            Self::Identity => None,
        }
    }

    /// Returns the representation-aware `ETag` suffix appended to strong WASM hashes.
    #[must_use]
    pub const fn etag_suffix(self) -> &'static str {
        match self {
            Self::Brotli => "-br",
            Self::Gzip => "-gzip",
            Self::Identity => "",
        }
    }
}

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

/// Cached uncompressed and optional pre-compressed static asset payload backed by `Arc<[u8]>`.
///
/// Cache hits clone only an atomic reference count instead of copying payload buffers.
#[derive(Debug, Clone)]
pub struct CachedStaticAsset {
    pub mtime_nanos: u128,
    pub len: u64,
    pub etag: String,
    pub raw_bytes: Arc<[u8]>,
    pub brotli_bytes: Option<Arc<[u8]>>,
    pub gzip_bytes: Option<Arc<[u8]>>,
}

impl CachedStaticAsset {
    /// Returns the resident heap byte footprint accounted against [`MAX_STATIC_ASSET_CACHE_BYTES`].
    #[must_use]
    pub fn cached_byte_weight(&self) -> usize {
        self.raw_bytes
            .len()
            .saturating_add(self.brotli_bytes.as_ref().map_or(0, |br| br.len()))
            .saturating_add(self.gzip_bytes.as_ref().map_or(0, |gz| gz.len()))
            .saturating_add(self.etag.len())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidecarMtimes {
    brotli: Option<u128>,
    gzip: Option<u128>,
}

#[derive(Debug, Clone)]
struct CachedAssetSlot {
    asset: CachedStaticAsset,
    sidecar_mtimes: SidecarMtimes,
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
        sidecar_mtimes: SidecarMtimes,
    ) -> Option<CachedStaticAsset> {
        let slot = self.entries.get_mut(path)?;
        if slot.asset.mtime_nanos != mtime_nanos
            || slot.asset.len != len
            || slot.sidecar_mtimes != sidecar_mtimes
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
        sidecar_mtimes: SidecarMtimes,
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
                sidecar_mtimes,
                byte_weight: weight,
                last_access_seq: seq,
            },
        );
    }

    /// Loads `path` from this bounded cache or reads it from disk (preferring fresh `.br`/`.gz` sidecars).
    pub fn load_or_cache(&mut self, path: &Path) -> Option<CachedStaticAsset> {
        self.load_or_cache_under_base(None, path)
    }

    /// Loads `path` from this bounded cache while enforcing that any `.br` or `.gz` sidecar is a
    /// non-symlink regular file strictly contained within `allowed_base` and `path`'s parent directory.
    pub fn load_or_cache_under_base(
        &mut self,
        allowed_base: Option<&Path>,
        path: &Path,
    ) -> Option<CachedStaticAsset> {
        let stats = stat_asset_and_sidecars(path, allowed_base)?;
        let sidecar_mtimes = stats.mtimes();
        if let Some(hit) = self.get_fresh(path, stats.mtime_nanos, stats.len, sidecar_mtimes) {
            return Some(hit);
        }
        let entry = read_asset_from_disk(path, &stats)?;
        self.insert_bounded(path.to_path_buf(), entry.clone(), sidecar_mtimes);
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

#[derive(Debug, Clone, Copy, Default)]
struct EncodingWeights {
    brotli_q: Option<f32>,
    gzip_q: Option<f32>,
    wildcard_q: Option<f32>,
}

const fn merge_encoding_weight(slot: &mut Option<f32>, weight: f32) {
    *slot = Some(match *slot {
        Some(prev) => prev.max(weight),
        None => weight,
    });
}

impl EncodingWeights {
    fn parse(accept_encoding: Option<&str>) -> Self {
        let mut weights = Self::default();
        let Some(raw) = accept_encoding else {
            return weights;
        };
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
            if coding.eq_ignore_ascii_case("br") {
                merge_encoding_weight(&mut weights.brotli_q, q);
            } else if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
                merge_encoding_weight(&mut weights.gzip_q, q);
            } else if coding == "*" {
                merge_encoding_weight(&mut weights.wildcard_q, q);
            }
        }
        weights
    }

    fn effective_brotli_q(self) -> f32 {
        self.brotli_q.or(self.wildcard_q).unwrap_or(0.0)
    }

    fn effective_gzip_q(self) -> f32 {
        self.gzip_q.or(self.wildcard_q).unwrap_or(0.0)
    }
}

/// Selects the optimal available [`ContentEncoding`] according to RFC 9110 §12.5.3 quality weights.
///
/// Prefers Brotli over gzip on equal positive weights and honors explicit `q=0` exclusions.
#[must_use]
pub fn select_content_encoding(
    accept_encoding: Option<&str>,
    has_brotli: bool,
    has_gzip: bool,
) -> ContentEncoding {
    let weights = EncodingWeights::parse(accept_encoding);
    let br_q = if has_brotli {
        weights.effective_brotli_q()
    } else {
        0.0
    };
    let gz_q = if has_gzip {
        weights.effective_gzip_q()
    } else {
        0.0
    };
    if br_q > 0.0 && br_q >= gz_q {
        ContentEncoding::Brotli
    } else if gz_q > 0.0 {
        ContentEncoding::Gzip
    } else {
        ContentEncoding::Identity
    }
}

/// Evaluates an HTTP `Accept-Encoding` header value according to RFC 9110 §12.5.3 quality weights.
///
/// Returns `true` iff `gzip` or `x-gzip` (or fallback `*`) is accepted with weight `q > 0.0`.
#[must_use]
pub fn accepts_gzip_encoding(accept_encoding: Option<&str>) -> bool {
    EncodingWeights::parse(accept_encoding).effective_gzip_q() > 0.0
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
fn sidecar_path_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut raw = OsString::from(path.as_os_str());
    raw.push(suffix);
    PathBuf::from(raw)
}

struct VerifiedSidecar {
    path: PathBuf,
    mtime_nanos: u128,
}

fn verify_and_stat_sidecar(
    asset_path: &Path,
    allowed_base: Option<&Path>,
    asset_mtime_nanos: u128,
    suffix: &str,
) -> Option<VerifiedSidecar> {
    let sidecar_path = sidecar_path_with_suffix(asset_path, suffix);
    let sym_meta = match std::fs::symlink_metadata(&sidecar_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::debug!(path = %sidecar_path.display(), suffix, error = %err, "Unable to lstat static asset sidecar");
            return None;
        }
    };
    if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
        tracing::warn!(
            path = %sidecar_path.display(),
            suffix,
            "Rejected symlink or non-regular static asset sidecar"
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
            tracing::warn!(path = %sidecar_path.display(), suffix, error = %err, "Failed canonicalizing static asset sidecar");
            return None;
        }
    };
    if !canon_sidecar.starts_with(&canon_parent)
        || canon_sidecar.parent() != Some(canon_parent.as_path())
    {
        tracing::warn!(
            sidecar = %canon_sidecar.display(),
            parent = %canon_parent.display(),
            suffix,
            "Rejected static asset sidecar escaping canonical parent directory"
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
                suffix,
                "Rejected static asset sidecar escaping canonical static root directory"
            );
            return None;
        }
    }
    let canon_meta = match std::fs::symlink_metadata(&canon_sidecar) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => m,
        Ok(_) => {
            tracing::warn!(path = %canon_sidecar.display(), suffix, "Rejected non-regular canonical static asset sidecar");
            return None;
        }
        Err(err) => {
            tracing::debug!(path = %canon_sidecar.display(), suffix, error = %err, "Unable to stat canonical static asset sidecar");
            return None;
        }
    };
    let sc_mtime = metadata_mtime_nanos(&canon_meta);
    (sc_mtime >= asset_mtime_nanos).then_some(VerifiedSidecar {
        path: canon_sidecar,
        mtime_nanos: sc_mtime,
    })
}

fn read_verified_sidecar_bytes(sc_path: &Path, suffix: &str) -> Option<Arc<[u8]>> {
    use std::io::Read as _;
    let sym_meta = match std::fs::symlink_metadata(sc_path) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => m,
        Ok(_) => {
            tracing::warn!(path = %sc_path.display(), suffix, "Rejected symlinked static asset sidecar during read");
            return None;
        }
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), suffix, error = %err, "Failed lstat on static asset sidecar before read");
            return None;
        }
    };
    let mut file = match std::fs::File::open(sc_path) {
        Ok(f) => f,
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), suffix, error = %err, "Failed opening pre-compressed static asset sidecar");
            return None;
        }
    };
    let file_meta = match file.metadata() {
        Ok(m) if m.is_file() => m,
        Ok(_) => {
            tracing::warn!(path = %sc_path.display(), suffix, "Rejected non-regular opened static asset sidecar descriptor");
            return None;
        }
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), suffix, error = %err, "Failed fstat on opened static asset sidecar");
            return None;
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if sym_meta.dev() != file_meta.dev() || sym_meta.ino() != file_meta.ino() {
            tracing::warn!(path = %sc_path.display(), suffix, "Rejected static asset sidecar due to concurrent inode replacement");
            return None;
        }
    }
    #[cfg(not(unix))]
    if sym_meta.len() != file_meta.len() {
        tracing::warn!(path = %sc_path.display(), suffix, "Rejected static asset sidecar due to concurrent size change");
        return None;
    }
    let mut sidecar_bytes = Vec::with_capacity(file_meta.len() as usize);
    match file.read_to_end(&mut sidecar_bytes) {
        Ok(_) if !sidecar_bytes.is_empty() => Some(Arc::from(sidecar_bytes)),
        Ok(_) => None,
        Err(err) => {
            tracing::warn!(path = %sc_path.display(), suffix, error = %err, "Failed reading pre-compressed static asset sidecar");
            None
        }
    }
}

struct AssetSidecarStats {
    len: u64,
    mtime_nanos: u128,
    brotli: Option<VerifiedSidecar>,
    gzip: Option<VerifiedSidecar>,
}

impl AssetSidecarStats {
    fn mtimes(&self) -> SidecarMtimes {
        SidecarMtimes {
            brotli: self.brotli.as_ref().map(|sc| sc.mtime_nanos),
            gzip: self.gzip.as_ref().map(|sc| sc.mtime_nanos),
        }
    }
}

fn stat_asset_and_sidecars(path: &Path, allowed_base: Option<&Path>) -> Option<AssetSidecarStats> {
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
    let brotli = verify_and_stat_sidecar(path, allowed_base, mtime_nanos, BROTLI_SIDECAR_SUFFIX);
    let gzip = verify_and_stat_sidecar(path, allowed_base, mtime_nanos, GZIP_SIDECAR_SUFFIX);
    Some(AssetSidecarStats {
        len,
        mtime_nanos,
        brotli,
        gzip,
    })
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

fn read_asset_from_disk(path: &Path, stats: &AssetSidecarStats) -> Option<CachedStaticAsset> {
    let raw_vec = match std::fs::read(path) {
        Ok(b) => b,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed reading static asset bytes");
            return None;
        }
    };
    let brotli_bytes: Option<Arc<[u8]>> = stats
        .brotli
        .as_ref()
        .and_then(|sc| read_verified_sidecar_bytes(&sc.path, BROTLI_SIDECAR_SUFFIX));
    let sidecar_gzip: Option<Arc<[u8]>> = stats
        .gzip
        .as_ref()
        .and_then(|sc| read_verified_sidecar_bytes(&sc.path, GZIP_SIDECAR_SUFFIX));
    let gzip_bytes = sidecar_gzip.or_else(|| {
        if is_compressible_asset(path) && raw_vec.len() >= MIN_RUNTIME_GZIP_BYTES {
            compress_runtime_gzip(path, &raw_vec)
        } else {
            None
        }
    });
    let mtime_nanos = stats.mtime_nanos;
    let len = stats.len;
    Some(CachedStaticAsset {
        mtime_nanos,
        len,
        etag: format!("W/\"{mtime_nanos:x}-{len:x}\""),
        raw_bytes: Arc::from(raw_vec),
        brotli_bytes,
        gzip_bytes,
    })
}

#[must_use]
pub fn load_or_cache_static_asset(path: &Path) -> Option<CachedStaticAsset> {
    load_or_cache_static_asset_under_base(None, path)
}

/// Loads `path` from the bounded global static asset cache while enforcing that any `.br` or `.gz`
/// sidecar is a non-symlink regular file strictly inside `allowed_base` and `path`'s parent dir.
#[must_use]
pub fn load_or_cache_static_asset_under_base(
    allowed_base: Option<&Path>,
    path: &Path,
) -> Option<CachedStaticAsset> {
    let stats = stat_asset_and_sidecars(path, allowed_base)?;
    let sidecar_mtimes = stats.mtimes();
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
        if let Some(hit) = guard.get_fresh(path, stats.mtime_nanos, stats.len, sidecar_mtimes) {
            return Some(hit);
        }
    }

    let entry = read_asset_from_disk(path, &stats)?;
    {
        let mut guard = match cache_mutex.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.insert_bounded(path.to_path_buf(), entry.clone(), sidecar_mtimes);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_content_encoding_honors_rfc9110_weights_and_prefers_brotli() {
        assert_eq!(
            select_content_encoding(Some("gzip, deflate, br"), true, true),
            ContentEncoding::Brotli
        );
        assert_eq!(
            select_content_encoding(Some("gzip;q=1.0, br;q=0.5"), true, true),
            ContentEncoding::Gzip
        );
        assert_eq!(
            select_content_encoding(Some("br;q=0, gzip;q=0.8"), true, true),
            ContentEncoding::Gzip
        );
        assert_eq!(
            select_content_encoding(Some("br;q=0, *;q=0.5"), true, true),
            ContentEncoding::Gzip
        );
        assert_eq!(
            select_content_encoding(Some("*"), true, true),
            ContentEncoding::Brotli
        );
        assert_eq!(
            select_content_encoding(Some("gzip, br"), false, true),
            ContentEncoding::Gzip
        );
        assert_eq!(
            select_content_encoding(Some("br;q=0, gzip;q=0"), true, true),
            ContentEncoding::Identity
        );
        assert_eq!(
            select_content_encoding(None, true, true),
            ContentEncoding::Identity
        );
        assert!(accepts_gzip_encoding(Some("br, gzip;q=0.4")));
        assert!(!accepts_gzip_encoding(Some("br, gzip;q=0")));
        assert_eq!(
            select_content_encoding(Some("br;q=0.9, br;q=0.2, gzip;q=0.5"), true, true),
            ContentEncoding::Brotli
        );
        assert_eq!(
            select_content_encoding(Some("gzip;q=0.2, x-gzip;q=0.9, br;q=0.5"), true, true),
            ContentEncoding::Gzip
        );
        assert_eq!(
            select_content_encoding(Some("br;q=NaN, br;q=0.5"), true, false),
            ContentEncoding::Brotli
        );
        assert_eq!(
            select_content_encoding(Some("br;q=inf, gzip;q=0.4"), true, true),
            ContentEncoding::Gzip
        );
    }

    #[test]
    fn cache_loads_fresh_brotli_sidecar_and_rejects_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let wasm = dir.path().join("engine.wasm");
        let br = dir.path().join("engine.wasm.br");
        std::fs::write(&wasm, b"\0asm\x01\0\0\0payload").expect("write wasm");
        std::fs::write(&br, b"br-bytes").expect("write br");

        let mut cache = StaticAssetCache::with_max_bytes(1024 * 1024);
        let loaded = cache
            .load_or_cache_under_base(Some(dir.path()), &wasm)
            .expect("load cached asset");
        assert_eq!(loaded.brotli_bytes.as_deref(), Some(b"br-bytes".as_slice()));
        assert!(loaded.cached_byte_weight() >= loaded.raw_bytes.len() + b"br-bytes".len());

        #[cfg(unix)]
        {
            let secret = dir.path().join("secret.bin");
            let sym_wasm = dir.path().join("sym.wasm");
            std::fs::write(&secret, b"do-not-serve").expect("write secret");
            std::fs::write(&sym_wasm, b"\0asm\x01\0\0\0sym").expect("write sym wasm");
            std::os::unix::fs::symlink(&secret, dir.path().join("sym.wasm.br"))
                .expect("create br symlink");
            let sym_loaded = cache
                .load_or_cache_under_base(Some(dir.path()), &sym_wasm)
                .expect("load sym asset");
            assert!(
                sym_loaded.brotli_bytes.is_none(),
                "symlinked .br sidecar must be rejected"
            );
        }
    }
}
