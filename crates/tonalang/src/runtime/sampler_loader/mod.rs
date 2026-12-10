//! Sampler audio loading, slice range partitioning, and disk/upload sample discovery.

mod multisample_zones;
mod pre_resolved;

#[cfg(feature = "std")]
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use audio_engine::{
    commands::AudioCommand,
    graph::{GraphMessage, NodeId},
};
pub use pre_resolved::{PreResolvedSample, SamplerClipZoneSlot, shared_sample_arc_cache_hits};

use super::{AudioRuntime, SAMPLER_SLICE_BASE_NOTE};

#[cfg(feature = "std")]
pub const UPLOADED_SAMPLES_DIR: &str = "target/tona_server_sessions/uploaded_samples";

/// Opens an audio file from disk and returns `(sample_rate_hz, channels, interleaved_pcm)`.
///
/// Uses Symphonia (`AudioFileReader`) when the `symphonia` feature is enabled, or pure-Rust
/// `WavReader` (PCM16/PCM24/Float32 RIFF/WAVE) in minimal builds without `symphonia`.
#[cfg(feature = "std")]
pub(crate) fn open_audio_file_pcm(path: &str) -> std::io::Result<(u32, u16, Vec<f32>)> {
    #[cfg(feature = "symphonia")]
    {
        let reader = audio_engine::io::AudioFileReader::open(path)?;
        let sr = reader.sample_rate;
        let ch = reader.channels;
        Ok((sr, ch, reader.into_samples()))
    }
    #[cfg(not(feature = "symphonia"))]
    {
        let reader = audio_engine::io::WavReader::open(path)?;
        let sr = reader.sample_rate;
        let ch = reader.channels;
        Ok((sr, ch, reader.into_samples()))
    }
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
fn default_uploaded_samples_dir() -> std::path::PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(
        || {
            if std::path::Path::new("../Cargo.toml").is_file() {
                std::path::PathBuf::from("..").join(UPLOADED_SAMPLES_DIR)
            } else {
                std::path::PathBuf::from(UPLOADED_SAMPLES_DIR)
            }
        },
        |dir| {
            std::path::PathBuf::from(dir)
                .join("../..")
                .join(UPLOADED_SAMPLES_DIR)
        },
    )
}

#[cfg(all(feature = "std", target_arch = "wasm32"))]
fn default_uploaded_samples_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(UPLOADED_SAMPLES_DIR)
}

/// Resolves the storage-scoped directory for uploaded audio samples without touching `/tmp`.
#[cfg(feature = "std")]
#[must_use]
pub fn uploaded_samples_dir() -> std::path::PathBuf {
    match std::env::var("TONA_STORAGE_DIR") {
        Ok(dir) if !dir.trim().is_empty() => std::path::PathBuf::from(dir).join("uploaded_samples"),
        Ok(_) | Err(std::env::VarError::NotPresent) => default_uploaded_samples_dir(),
        Err(std::env::VarError::NotUnicode(_)) => {
            tracing::warn!("TONA_STORAGE_DIR contains invalid UTF-8");
            default_uploaded_samples_dir()
        }
    }
}

#[cfg(feature = "std")]
pub const DEFAULT_WAVEFORM_PEAK_BINS: usize = 128;

/// Metadata and 128-bin peak envelope for a sample discovered on disk or uploaded via HTTP.
#[cfg(feature = "std")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DiskSampleMetadata {
    pub id: String,
    pub name: String,
    pub category: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub duration_secs: f32,
    pub waveform_peaks: Vec<f32>,
}

#[cfg(feature = "std")]
#[must_use]
pub fn compute_waveform_peaks(samples: &[f32], channels: usize, bins: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let total_frames = samples.len() / ch;
    let bin_count = bins.max(1);
    if total_frames == 0 {
        return alloc::vec![0.05; bin_count];
    }
    let mut peaks = Vec::with_capacity(bin_count);
    let mut max_global = 0.0_f32;
    for b in 0..bin_count {
        let start_frame = (b * total_frames) / bin_count;
        let end_frame = (((b + 1) * total_frames) / bin_count).max(start_frame + 1);
        let mut local_peak = 0.0_f32;
        for f in start_frame..end_frame.min(total_frames) {
            let idx = f * ch;
            if let Some(&s) = samples.get(idx) {
                let a = s.abs();
                if a > local_peak {
                    local_peak = a;
                }
            }
        }
        if local_peak > max_global {
            max_global = local_peak;
        }
        peaks.push(local_peak);
    }
    let norm = if max_global > 1e-5 { max_global } else { 1.0 };
    for p in &mut peaks {
        *p = (*p / norm).clamp(0.04, 1.0);
    }
    peaks
}

#[cfg(feature = "std")]
fn format_sample_display_name(file_name: &str) -> String {
    let stem = std::path::Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    stem.split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut s = first.to_uppercase().to_string();
                    s.push_str(chars.as_str());
                    s
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(feature = "std")]
fn infer_sample_category(file_name: &str, is_uploaded: bool) -> String {
    if is_uploaded {
        return "Uploaded Sample".to_string();
    }
    let lower = file_name.to_ascii_lowercase();
    if lower.contains("break") || lower.contains("drum") || lower.contains("amen") {
        "Breakbeat".to_string()
    } else if lower.contains("vocal") || lower.contains("vox") || lower.contains("choir") {
        "Vocal Chop".to_string()
    } else if lower.contains("bass") || lower.contains("808") || lower.contains("reese") {
        "Bass & Resample".to_string()
    } else {
        "Studio Sample".to_string()
    }
}

/// Maximum number of lightweight [`DiskSampleMetadata`] entries retained in `DISK_METADATA_CACHE`.
///
/// Each entry holds only file strings, header scalars, and 128 `f32` peak bins (~600 bytes),
/// bounding total metadata cache memory to well under 1 MiB. Full PCM buffers are never cached here.
#[cfg(feature = "std")]
pub const MAX_METADATA_CACHE_ENTRIES: usize = 1024;

#[cfg(feature = "std")]
#[derive(Clone)]
struct CachedSampleMetadata {
    modified: Option<std::time::SystemTime>,
    file_len: u64,
    metadata: DiskSampleMetadata,
}

#[cfg(feature = "std")]
#[derive(Clone, PartialEq, Eq)]
struct FileFingerprint {
    path: std::path::PathBuf,
    modified: Option<std::time::SystemTime>,
    file_len: u64,
}

#[cfg(feature = "std")]
#[derive(Default)]
struct CachedCatalogSnapshot {
    fingerprints: Vec<FileFingerprint>,
    samples: Vec<DiskSampleMetadata>,
}

#[cfg(feature = "std")]
static DISK_METADATA_CACHE: std::sync::OnceLock<
    std::sync::Mutex<hashbrown::HashMap<std::path::PathBuf, CachedSampleMetadata>>,
> = std::sync::OnceLock::new();

#[cfg(feature = "std")]
static DISK_CATALOG_CACHE: std::sync::OnceLock<std::sync::Mutex<CachedCatalogSnapshot>> =
    std::sync::OnceLock::new();

#[cfg(feature = "std")]
static SAMPLE_DECODE_COUNT: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);

/// Returns the total number of times an audio file on disk was actually decoded by the sampler
/// metadata inspector since process start (used by tests to verify zero redundant re-decodes).
#[cfg(feature = "std")]
#[must_use]
pub fn sample_decode_count() -> usize {
    SAMPLE_DECODE_COUNT.load(core::sync::atomic::Ordering::Relaxed)
}

#[cfg(feature = "std")]
fn metadata_cache()
-> &'static std::sync::Mutex<hashbrown::HashMap<std::path::PathBuf, CachedSampleMetadata>> {
    DISK_METADATA_CACHE.get_or_init(|| std::sync::Mutex::new(hashbrown::HashMap::new()))
}

#[cfg(feature = "std")]
fn catalog_cache() -> &'static std::sync::Mutex<CachedCatalogSnapshot> {
    DISK_CATALOG_CACHE.get_or_init(|| std::sync::Mutex::new(CachedCatalogSnapshot::default()))
}

#[cfg(feature = "std")]
fn canonical_cache_key(path: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|err| {
        tracing::debug!(path = %path.display(), error = %err, "Using uncanonicalized sample cache key");
        path.to_path_buf()
    })
}

#[cfg(feature = "std")]
fn read_modified_time(fs_meta: &std::fs::Metadata) -> Option<std::time::SystemTime> {
    match fs_meta.modified() {
        Ok(mtime) => Some(mtime),
        Err(err) => {
            tracing::debug!(error = %err, "Filesystem modified timestamp unavailable");
            None
        }
    }
}

/// Inspects an audio file on disk to extract its lightweight [`DiskSampleMetadata`] (header fields +
/// 128-bin peak envelope). The temporary PCM vector is dropped immediately after computing the
/// 128 peak bins so uncompressed audio is never retained in RAM by catalog discovery.
#[cfg(feature = "std")]
fn inspect_sample_path(path: &std::path::Path, is_uploaded: bool) -> Option<DiskSampleMetadata> {
    let fs_meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(err) => {
            tracing::debug!(path = %path.display(), error = %err, "Failed reading sample metadata");
            return None;
        }
    };
    let file_len = fs_meta.len();
    let modified = read_modified_time(&fs_meta);
    let cache_key = canonical_cache_key(path);

    {
        let guard = match metadata_cache().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(existing) = guard.get(&cache_key)
            && existing.file_len == file_len
            && existing.modified == modified
        {
            return Some(existing.metadata.clone());
        }
    }

    let file_name = path.file_name()?.to_str()?.to_string();
    let path_str = path.to_str()?;
    let (channels, sample_rate, frames, waveform_peaks) = {
        let (raw_sr, raw_ch, samples) = match open_audio_file_pcm(path_str) {
            Ok(decoded) => decoded,
            Err(err) => {
                tracing::warn!(path = %path_str, error = %err, "Failed decoding sample for catalog metadata");
                return None;
            }
        };
        let ch = raw_ch.max(1);
        let sr = raw_sr.max(8000);
        SAMPLE_DECODE_COUNT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        let total_frames = samples.len() / (ch as usize);
        let peaks = compute_waveform_peaks(&samples, ch as usize, DEFAULT_WAVEFORM_PEAK_BINS);
        (ch, sr, total_frames, peaks)
        // `samples` (uncompressed PCM Vec<f32>) is dropped immediately here at block exit.
    };

    let duration_secs = (frames as f32) / (sample_rate as f32);
    let metadata = DiskSampleMetadata {
        name: format_sample_display_name(&file_name),
        category: infer_sample_category(&file_name, is_uploaded),
        id: file_name,
        sample_rate,
        channels: u32::from(channels),
        duration_secs,
        waveform_peaks,
    };

    {
        let mut guard = match metadata_cache().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.len() >= MAX_METADATA_CACHE_ENTRIES && !guard.contains_key(&cache_key) {
            guard.clear();
        }
        guard.insert(
            cache_key,
            CachedSampleMetadata {
                modified,
                file_len,
                metadata: metadata.clone(),
            },
        );
    }
    Some(metadata)
}

/// Scans standard sample directories and [`uploaded_samples_dir`] for
/// audio files (`.wav`, `.flac`, `.ogg`, `.mp3`) and returns their metadata and 128-bin peaks.
///
/// Results are memoized in a bounded `(path, mtime, file_len)` metadata-only cache
/// (`DISK_METADATA_CACHE`) so repeated calls to `GET /api/samples` and `POST /api/samples/upload`
/// never re-decode unchanged files on disk while retaining zero uncompressed PCM buffers in RAM.
#[cfg(feature = "std")]
#[must_use]
pub fn discover_disk_samples() -> Vec<DiskSampleMetadata> {
    let search_dirs = {
        #[cfg(not(target_arch = "wasm32"))]
        let mut dirs = alloc::vec![
            (uploaded_samples_dir(), true),
            (std::path::PathBuf::from("assets/audio"), false),
            (std::path::PathBuf::from("assets/samples"), false),
        ];
        #[cfg(target_arch = "wasm32")]
        let dirs = alloc::vec![
            (uploaded_samples_dir(), true),
            (std::path::PathBuf::from("assets/audio"), false),
            (std::path::PathBuf::from("assets/samples"), false),
        ];
        #[cfg(not(target_arch = "wasm32"))]
        {
            if std::path::Path::new("../Cargo.toml").is_file() {
                dirs.push((std::path::PathBuf::from("../assets/audio"), false));
                dirs.push((std::path::PathBuf::from("../assets/samples"), false));
            }
            if let Some(manifest_dir) =
                std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from)
            {
                let manifest_root = manifest_dir.join("../..");
                dirs.push((manifest_root.join("assets/audio"), false));
                dirs.push((manifest_root.join("assets/samples"), false));
                dirs.push((manifest_dir.join("tests/assets"), false));
            }
        }
        dirs
    };

    let mut seen = hashbrown::HashSet::new();
    let mut candidate_files: Vec<(std::path::PathBuf, bool, FileFingerprint)> = Vec::new();

    for (dir, is_uploaded) in &search_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav" | "flac" | "ogg" | "mp3"
            ) {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if fname.starts_with('.') || !seen.insert(fname.to_ascii_lowercase()) {
                continue;
            }
            let Ok(fs_meta) = entry.metadata().or_else(|entry_err| {
                tracing::debug!(path = %path.display(), error = %entry_err, "Retrying sample metadata via std::fs::metadata");
                std::fs::metadata(&path)
            }) else {
                continue;
            };
            if !fs_meta.is_file() {
                continue;
            }
            let fp = FileFingerprint {
                path: canonical_cache_key(&path),
                modified: read_modified_time(&fs_meta),
                file_len: fs_meta.len(),
            };
            candidate_files.push((path, *is_uploaded, fp));
        }
    }

    candidate_files.sort_by(|a, b| a.2.path.cmp(&b.2.path));
    let fingerprints: Vec<FileFingerprint> = candidate_files
        .iter()
        .map(|(_, _, fp)| fp.clone())
        .collect();

    {
        let guard = match catalog_cache().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if !guard.fingerprints.is_empty() && guard.fingerprints == fingerprints {
            return guard.samples.clone();
        }
    }

    let mut results = Vec::with_capacity(candidate_files.len());
    for (path, is_uploaded, _) in candidate_files {
        if let Some(meta) = inspect_sample_path(&path, is_uploaded) {
            results.push(meta);
        }
    }

    results.sort_by(|a, b| a.id.cmp(&b.id));
    {
        let mut guard = match catalog_cache().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.fingerprints = fingerprints;
        guard.samples.clone_from(&results);
    }
    results
}

#[cfg(feature = "std")]
std::thread_local! {
    static SESSION_SAMPLE_SEARCH_DIRS: std::cell::RefCell<Option<Vec<std::path::PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(feature = "std")]
struct SessionSampleSearchGuard {
    prev: Option<Vec<std::path::PathBuf>>,
}

#[cfg(feature = "std")]
impl Drop for SessionSampleSearchGuard {
    fn drop(&mut self) {
        SESSION_SAMPLE_SEARCH_DIRS.with(|cell| {
            *cell.borrow_mut() = self.prev.take();
        });
    }
}

/// Scopes `dirs` as the active session's private sample search roots for the duration of `f`.
///
/// Restores the previous session scope deterministically on return or unwind so another session
/// can never read private takes, while preserving `None` outside sandboxed server/studio sessions.
#[cfg(feature = "std")]
pub fn with_session_sample_search_dirs<R, F: FnOnce() -> R>(
    dirs: &[std::path::PathBuf],
    f: F,
) -> R {
    let filtered: Vec<std::path::PathBuf> = dirs
        .iter()
        .filter(|d| !d.as_os_str().is_empty())
        .cloned()
        .collect();
    let prev = SESSION_SAMPLE_SEARCH_DIRS.with(|cell| cell.borrow_mut().replace(filtered));
    let _guard = SessionSampleSearchGuard { prev };
    f()
}

#[cfg(feature = "std")]
const SFZ_SAMPLE_EXTENSION: &str = "sfz";

#[cfg(feature = "std")]
pub(super) fn is_sfz_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(SFZ_SAMPLE_EXTENSION))
}

#[cfg(feature = "std")]
fn has_allowed_audio_sample_extension(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav" | "flac" | "ogg" | "mp3" | "sfz"
            )
        })
}

#[cfg(feature = "std")]
fn verified_audio_file_under_canon_root(
    canon_root: &std::path::Path,
    candidate: &std::path::Path,
) -> Option<std::path::PathBuf> {
    if !candidate.exists() || !has_allowed_audio_sample_extension(candidate) {
        return None;
    }
    match std::fs::canonicalize(candidate) {
        Ok(p) if p.is_file() && p.starts_with(canon_root) => Some(p),
        Ok(_) => None,
        Err(err) => {
            tracing::debug!(path = %candidate.display(), error = %err, "Failed canonicalizing sample candidate");
            None
        }
    }
}

/// Resolves a sample filename strictly against canonicalized allowed sample roots.
///
/// Searches the active session's scoped sample directories and built-in sample folders while
/// rejecting relative `..` traversal, backslashes, NUL bytes, bare CWD traversal, and non-audio
/// file extensions. Absolute paths are canonicalized on disk before verifying audio extension
/// and containment inside an allowed sample root.
#[cfg(feature = "std")]
#[must_use]
pub fn resolve_sample_file_path(raw_name: &str) -> Option<std::path::PathBuf> {
    let trimmed = raw_name.trim().trim_start_matches('@');
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let raw_path = std::path::Path::new(trimmed);
    // Reject backslashes on non-Windows and in relative paths everywhere (prevents `..\`
    // traversal tricks while allowing Windows native absolute paths like `C:\...` and `\\?\C:\...`).
    if trimmed.contains('\\') && (!cfg!(windows) || !raw_path.is_absolute()) {
        return None;
    }
    // Block Windows UNC network share paths (`\\server\share\...`) to prevent SMB/NTLM leakage.
    #[cfg(windows)]
    if raw_path.is_absolute()
        && matches!(
            raw_path.components().next(),
            Some(std::path::Component::Prefix(prefix))
                if matches!(
                    prefix.kind(),
                    std::path::Prefix::UNC(_, _) | std::path::Prefix::VerbatimUNC(_, _)
                )
        )
    {
        return None;
    }
    if !has_allowed_audio_sample_extension(raw_path) {
        return None;
    }
    if !raw_path.is_absolute()
        && raw_path
            .components()
            .any(|comp| matches!(comp, std::path::Component::ParentDir))
    {
        return None;
    }

    let mut allowed_roots = Vec::with_capacity(12);
    let mut is_sandboxed_session = false;
    SESSION_SAMPLE_SEARCH_DIRS.with(|cell| {
        if let Some(active_dirs) = cell.borrow().as_ref() {
            is_sandboxed_session = true;
            allowed_roots.extend(active_dirs.iter().cloned());
        }
    });
    allowed_roots.push(uploaded_samples_dir());
    allowed_roots.push(std::path::PathBuf::from(UPLOADED_SAMPLES_DIR));
    allowed_roots.push(std::path::PathBuf::from("assets/samples"));
    allowed_roots.push(std::path::PathBuf::from("assets/audio"));
    #[cfg(not(target_arch = "wasm32"))]
    {
        allowed_roots.extend(crate::asset_resolver::discover_ancestor_asset_roots());
        if std::path::Path::new("../Cargo.toml").is_file() {
            allowed_roots.push(std::path::PathBuf::from("../assets/samples"));
            allowed_roots.push(std::path::PathBuf::from("../assets/audio"));
        }
        if let Some(manifest_dir) =
            std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from)
        {
            let manifest_root = manifest_dir.join("../..");
            allowed_roots.push(manifest_root.join("assets/samples"));
            allowed_roots.push(manifest_root.join("assets/audio"));
            allowed_roots.push(manifest_dir.join("tests/assets"));
        }
    }

    let canon_roots: Vec<std::path::PathBuf> = allowed_roots
        .iter()
        .filter_map(|root| match std::fs::canonicalize(root) {
            Ok(canon) if canon.is_dir() => Some(canon),
            Ok(_) => None,
            Err(err) => {
                tracing::trace!(root = %root.display(), error = %err, "Skipping absent sample search root");
                None
            }
        })
        .collect();

    if raw_path.is_absolute() {
        let Ok(canon_abs) = std::fs::canonicalize(raw_path) else {
            return None;
        };
        if !canon_abs.is_file() || !has_allowed_audio_sample_extension(&canon_abs) {
            return None;
        }
        if is_sandboxed_session {
            return canon_roots
                .iter()
                .any(|r| canon_abs.starts_with(r))
                .then_some(canon_abs);
        }
        return Some(canon_abs);
    }

    let clean_rel = trimmed.trim_start_matches("./");
    let stripped_assets = clean_rel
        .strip_prefix("assets/samples/")
        .or_else(|| clean_rel.strip_prefix("assets/audio/"))
        .or_else(|| clean_rel.strip_prefix("samples/"));
    let basename = raw_path.file_name().and_then(|s| s.to_str());

    for canon_root in &canon_roots {
        if let Some(hit) =
            verified_audio_file_under_canon_root(canon_root, &canon_root.join(clean_rel))
        {
            return Some(hit);
        }
        if let Some(sub) = stripped_assets
            && let Some(hit) =
                verified_audio_file_under_canon_root(canon_root, &canon_root.join(sub))
        {
            return Some(hit);
        }
        if let Some(base) = basename
            && base != clean_rel
            && let Some(hit) =
                verified_audio_file_under_canon_root(canon_root, &canon_root.join(base))
        {
            return Some(hit);
        }
    }
    None
}

/// Decodes a mono impulse-response buffer (capped to [`audio_engine::modules::convolution::MAX_IR_LEN`])
/// for `Convolution(ir: "...")` / `.convolution(ir: "...")`.
#[cfg(all(feature = "std", feature = "convolution-ir"))]
#[must_use]
pub fn load_impulse_response_samples(raw_path: &str) -> Option<Vec<f32>> {
    if raw_path.trim().is_empty() {
        return None;
    }
    let resolved_buf = resolve_sample_file_path(raw_path)?;
    let resolved = resolved_buf.to_str()?;
    let (_sr, raw_ch, interleaved) = match open_audio_file_pcm(resolved) {
        Ok(decoded) => decoded,
        Err(err) => {
            tracing::warn!(
                path = %resolved,
                error = %err,
                "Failed to decode impulse response audio file"
            );
            return None;
        }
    };
    let channels = (raw_ch as usize).max(1);
    if interleaved.is_empty() {
        return None;
    }
    let max_ir = audio_engine::modules::convolution::MAX_IR_LEN;
    let frames = (interleaved.len() / channels).min(max_ir);
    let mut mono = Vec::with_capacity(frames);
    let inv_ch = 1.0_f32 / (channels as f32);
    for frame in interleaved.chunks_exact(channels).take(frames) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum * inv_ch);
    }
    if mono.is_empty() { None } else { Some(mono) }
}

/// Returns `None` in builds without `std` or `convolution-ir`.
#[cfg(not(all(feature = "std", feature = "convolution-ir")))]
#[must_use]
pub const fn load_impulse_response_samples(_raw_path: &str) -> Option<Vec<f32>> {
    None
}

/// Persists an uploaded audio file to [`uploaded_samples_dir`] and extracts its metadata & peaks.
///
/// # Errors
///
/// Returns an error if `bytes` is empty, the upload directory cannot be created, the file
/// cannot be written, or the uploaded audio payload cannot be decoded.
#[cfg(feature = "std")]
pub fn save_uploaded_sample(file_name: &str, bytes: &[u8]) -> Result<DiskSampleMetadata, String> {
    if bytes.is_empty() {
        return Err("Uploaded sample payload is empty".to_string());
    }
    let raw_base = std::path::Path::new(file_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("uploaded_sample.wav");
    let mut sanitized: String = raw_base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized.starts_with('.') {
        sanitized = format!("sample_{sanitized}");
    }
    let has_valid_ext = std::path::Path::new(&sanitized)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav" | "flac" | "ogg" | "mp3"
            )
        });
    if !has_valid_ext {
        sanitized.push_str(".wav");
    }

    let upload_dir = uploaded_samples_dir();
    std::fs::create_dir_all(&upload_dir)
        .map_err(|e| format!("Failed to create upload directory: {e}"))?;
    let dest_path = upload_dir.join(&sanitized);
    std::fs::write(&dest_path, bytes).map_err(|e| {
        format!(
            "Failed to write uploaded sample '{}': {e}",
            dest_path.display()
        )
    })?;

    if let Some(meta) = inspect_sample_path(&dest_path, true) {
        Ok(meta)
    } else {
        if let Err(err) = std::fs::remove_file(&dest_path) {
            tracing::warn!(
                error = %err,
                path = %dest_path.display(),
                "Failed to remove invalid uploaded sample file"
            );
        }
        Err(format!(
            "Uploaded file '{sanitized}' could not be decoded as valid audio"
        ))
    }
}

impl AudioRuntime {
    /// Sends `LoadSample` for a sampler node — across the full MIDI range (`note_range = (0,127)`)
    /// rooted at [`SAMPLER_SLICE_BASE_NOTE`] so slice triggers (notes `36 + i`) always match the
    /// zone — followed by `SetSlices` when `slice_count >= 1` (or when a non-trivial trim window
    /// `trim_range != (0.0, 1.0)` is configured). `data` is interleaved PCM with `channels`
    /// channels; slice boundaries are equal-length in absolute sample frames within `trim_range`.
    pub(super) fn emit_sampler_load(
        node_id: NodeId,
        data: Vec<f32>,
        (sample_rate, channels): (f32, usize),
        slice_count: Option<u64>,
        explicit_slices: Option<&[(f32, f32)]>,
        trim_range: (f64, f64),
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
    ) {
        Self::emit_sampler_load_arc(
            node_id,
            alloc::sync::Arc::new(data),
            (sample_rate, channels),
            slice_count,
            explicit_slices,
            trim_range,
            sender,
        );
    }

    pub(super) fn emit_sampler_load_arc(
        node_id: NodeId,
        data: alloc::sync::Arc<Vec<f32>>,
        (sample_rate, channels): (f32, usize),
        slice_count: Option<u64>,
        explicit_slices: Option<&[(f32, f32)]>,
        trim_range: (f64, f64),
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
    ) {
        let strategy = multisample_zones::SamplerSliceStrategy::EqualCount(slice_count);
        Self::emit_sampler_load_arc_with_strategy(
            node_id,
            data,
            (sample_rate, channels),
            &strategy,
            explicit_slices,
            trim_range,
            sender,
        );
    }

    fn emit_sampler_load_arc_with_strategy(
        node_id: NodeId,
        data: alloc::sync::Arc<Vec<f32>>,
        (sample_rate, channels): (f32, usize),
        strategy: &multisample_zones::SamplerSliceStrategy,
        explicit_slices: Option<&[(f32, f32)]>,
        trim_range: (f64, f64),
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
    ) {
        let channels = channels.max(1);
        let frame_count = data.len() / channels;
        let strategy_slices = strategy.resolve_frame_slices(&data, sample_rate, channels);
        let has_explicit_slices =
            strategy_slices.is_some() || explicit_slices.is_some_and(|s| !s.is_empty());
        let start_ratio = trim_range.0.clamp(0.0, 0.99);
        let end_ratio = trim_range.1.clamp(start_ratio + 0.01, 1.0);
        let has_custom_trim = start_ratio > 1e-6 || (1.0 - end_ratio) > 1e-6;
        let slice_count = match strategy {
            multisample_zones::SamplerSliceStrategy::EqualCount(c) => *c,
            _ => None,
        };
        let effective_slices = slice_count
            .filter(|n| *n >= 1)
            .map(|n| n as usize)
            .or(if has_custom_trim { Some(1) } else { None });
        let root_note =
            if has_explicit_slices || strategy.uses_slice_root_note() || effective_slices.is_some()
            {
                SAMPLER_SLICE_BASE_NOTE
            } else {
                60
            };
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                GraphMessage::LoadSample {
                    note: root_note,
                    data,
                    sample_rate: Some(sample_rate),
                    channels: Some(channels),
                    note_range: Some((0, 127)),
                    velocity_range: None,
                    base_bpm: None,
                    layer: 0,
                },
            ),
            "load_graph:LoadSample"
        );
        if let Some(slices) = strategy_slices.filter(|s| !s.is_empty()) {
            send_audio_command!(
                sender,
                AudioCommand::SendNodeMessage(node_id, GraphMessage::SetSlices { slices }),
                "load_graph:SetSlices"
            );
            return;
        }
        if frame_count > 0
            && let Some(custom_slices) = explicit_slices.filter(|s| !s.is_empty())
        {
            let all_normalized = custom_slices.iter().all(|&(_, e)| e <= 1.0) && frame_count > 1;
            let slices: Vec<(f32, f32)> = custom_slices
                .iter()
                .map(|&(s, e)| {
                    if all_normalized {
                        (
                            (s * frame_count as f32).round(),
                            (e * frame_count as f32).round(),
                        )
                    } else {
                        (s, e)
                    }
                })
                .collect();
            send_audio_command!(
                sender,
                AudioCommand::SendNodeMessage(node_id, GraphMessage::SetSlices { slices }),
                "load_graph:SetSlices"
            );
            return;
        }
        if frame_count > 0
            && let Some(n) = effective_slices
        {
            let mut slices = Vec::with_capacity(n);
            if has_custom_trim {
                let trim_start = (start_ratio * frame_count as f64)
                    .round()
                    .clamp(0.0, frame_count.saturating_sub(1) as f64);
                let trim_end = (end_ratio * frame_count as f64)
                    .round()
                    .clamp(trim_start + 1.0, frame_count as f64);
                let trim_span = (trim_end - trim_start).max(1.0);
                for i in 0..n {
                    let start = (trim_start + (i as f64) * trim_span / (n as f64)) as f32;
                    let end = (trim_start + ((i + 1) as f64) * trim_span / (n as f64)) as f32;
                    slices.push((start, end));
                }
            } else {
                for i in 0..n {
                    let start = (i * frame_count / n) as f32;
                    let end = ((i + 1) * frame_count / n) as f32;
                    slices.push((start, end));
                }
            }
            send_audio_command!(
                sender,
                AudioCommand::SendNodeMessage(node_id, GraphMessage::SetSlices { slices }),
                "load_graph:SetSlices"
            );
        }
    }

    /// Decodes a sampler node's `sample` file `path` off the RT thread for the active [`AudioRuntime`]
    /// graph, loads it via [`Self::emit_sampler_load_arc_with_strategy`], and returns its duration in seconds.
    #[cfg(feature = "std")]
    fn load_sampler_from_file_with_strategy(
        node_id: NodeId,
        path: &str,
        strategy: &multisample_zones::SamplerSliceStrategy,
        trim_range: (f64, f64),
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
    ) -> Option<f64> {
        let Some(resolved_buf) = resolve_sample_file_path(path) else {
            std::eprintln!(
                "[AudioRuntime] ERROR: sampler file '{path}' not found in allowed sample directories"
            );
            return None;
        };
        let resolved = resolved_buf.to_str()?;
        if is_sfz_path(&resolved_buf) {
            #[cfg(all(feature = "symphonia", feature = "super-nodes"))]
            {
                return Self::load_sampler_from_sfz_file(node_id, &resolved_buf, sender);
            }
            #[cfg(not(all(feature = "symphonia", feature = "super-nodes")))]
            {
                std::eprintln!(
                    "[AudioRuntime] ERROR: SFZ file '{}' requires `symphonia` and `super-nodes` features",
                    resolved_buf.display()
                );
                return None;
            }
        }
        let (raw_sr, raw_ch, samples) = match open_audio_file_pcm(resolved) {
            Ok(decoded) => decoded,
            Err(err) => {
                std::eprintln!(
                    "[AudioRuntime] ERROR: sampler file '{resolved}' failed to load: {err:?}"
                );
                return None;
            }
        };
        let channels = (raw_ch as usize).max(1);
        let sample_rate = (raw_sr as f32).max(1.0);
        let data = alloc::sync::Arc::new(samples);
        let frames = data.len() / channels;
        let duration_secs = (frames as f64) / f64::from(sample_rate);
        Self::emit_sampler_load_arc_with_strategy(
            node_id,
            data,
            (sample_rate, channels),
            strategy,
            None,
            trim_range,
            sender,
        );
        Some(duration_secs)
    }

    #[cfg(all(feature = "std", feature = "symphonia", feature = "super-nodes"))]
    fn load_sampler_from_sfz_file(
        node_id: NodeId,
        resolved_path: &std::path::Path,
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
    ) -> Option<f64> {
        let pairs =
            match audio_engine::sfz_loader::SfzLoader::load_with_articulations(resolved_path) {
                Ok(pairs) => pairs,
                Err(err) => {
                    std::eprintln!(
                        "[AudioRuntime] ERROR: SFZ file '{}' failed to load: {err:?}",
                        resolved_path.display()
                    );
                    return None;
                }
            };
        if pairs.is_empty() {
            std::eprintln!(
                "[AudioRuntime] ERROR: SFZ file '{}' contains zero playable regions",
                resolved_path.display()
            );
            return None;
        }
        let mut zones = Vec::with_capacity(pairs.len());
        let mut articulations = Vec::with_capacity(pairs.len());
        let mut max_duration_secs = 0.0_f64;
        for (zone, art) in pairs {
            let channels = zone.channels.max(1) as usize;
            let sr = f64::from(zone.sample_rate.max(1.0));
            let frames = zone.data.len() / channels;
            max_duration_secs = max_duration_secs.max((frames as f64) / sr);
            zones.push(zone);
            articulations.push(art);
        }
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                GraphMessage::LoadSampleZonesWithArticulations {
                    zones,
                    articulations,
                },
            ),
            "load_graph:LoadSampleZonesWithArticulations"
        );
        Some(max_duration_secs)
    }

    /// Synthesizes a deterministic multi-transient breakbeat/harmonic PCM buffer
    /// when a referenced sample pack/file is not on disk or running in `wasm32`.
    #[must_use]
    pub(super) fn synthesize_builtin_sample_pcm(
        sample_ref: Option<&str>,
        sample_rate: f32,
        slice_count: Option<u64>,
    ) -> Vec<f32> {
        use fast_rands::Rand as _;
        let sr = sample_rate.clamp(8_000.0, 192_000.0);
        let slice_frames = ((sr * 0.16).round() as usize).max(512);
        let num_slices = slice_count.unwrap_or(16).clamp(1, 64) as usize;
        let total_frames = slice_frames * num_slices;
        let mut pcm = Vec::with_capacity(total_frames);
        let seed_hash = sample_ref
            .unwrap_or("amen_break")
            .bytes()
            .fold(0x811c_9dc5_u32, |acc, b| {
                (acc ^ u32::from(b)).wrapping_mul(0x0100_0193)
            });
        let base_freqs: [f32; 16] = [
            62.0, 320.0, 185.0, 440.0, 65.0, 58.0, 195.0, 520.0, 240.0, 190.0, 60.0, 660.0, 180.0,
            390.0, 880.0, 140.0,
        ];
        let attack_frames = ((sr * 0.0035).round() as usize).max(16);
        let release_frames = ((sr * 0.0080).round() as usize).max(32);
        let mut rng = fast_rands::RomuDuoJrRand::with_seed(u64::from(seed_hash | 1));
        for slice_idx in 0..num_slices {
            let base_freq = base_freqs[slice_idx % base_freqs.len()];
            let f0 = base_freq * (1.0 + ((seed_hash & 0xff) as f32 / 255.0) * 0.12);
            let is_kick = matches!(slice_idx % 16, 0 | 4 | 5 | 10);
            let is_snare = matches!(slice_idx % 16, 2 | 6 | 9 | 12);
            let mut phase = 0.0_f32;
            let mut noise_lp1 = 0.0_f32;
            let mut noise_lp2 = 0.0_f32;
            for i in 0..slice_frames {
                let t = i as f32 / sr;
                let progress = i as f32 / slice_frames as f32;
                let decay_rate = if is_kick {
                    5.2
                } else if is_snare {
                    4.5
                } else {
                    6.5
                };
                let decay_env = (-progress * decay_rate).exp() * (1.0 - progress);
                let att_env = if i < attack_frames {
                    0.5 * (1.0 - (core::f32::consts::PI * (i as f32 / attack_frames as f32)).cos())
                } else {
                    1.0
                };
                let rem = slice_frames.saturating_sub(1 + i);
                let rel_env = if rem < release_frames {
                    0.5 * (1.0
                        - (core::f32::consts::PI * (rem as f32 / release_frames as f32)).cos())
                } else {
                    1.0
                };
                let env = decay_env * att_env * rel_env;
                let raw_noise = ((rng.next() as u32 as f32) / (u32::MAX as f32)) * 2.0 - 1.0;
                noise_lp1 += 0.18 * (raw_noise - noise_lp1);
                noise_lp2 += 0.18 * (noise_lp1 - noise_lp2);
                let inst_freq = if is_kick {
                    f0 * (1.0 + 2.0 * (-t * 36.0).exp())
                } else {
                    f0 * (1.0 + 0.25 * (-t * 18.0).exp())
                };
                phase = (phase + inst_freq / sr).fract();
                let tone = (phase * core::f32::consts::TAU).sin()
                    + 0.28 * (phase * 2.0 * core::f32::consts::TAU).sin();
                let mix = if is_kick {
                    tone * 0.90 + noise_lp2 * 0.10 * (-t * 60.0).exp()
                } else if is_snare {
                    tone * 0.60 + noise_lp2 * 0.35
                } else {
                    tone * 0.68 + noise_lp2 * 0.28 * (-t * 24.0).exp()
                };
                pcm.push((mix * env * 0.72).clamp(-0.95, 0.95));
            }
        }
        pcm
    }

    /// Resolves a `SampleBuffer` from `self.sample_bank` matching `sample_ref` by exact key,
    /// normalized path basename (`@breaks/amen.wav` -> `amen.wav`), or file stem (`amen`).
    #[must_use]
    pub(super) fn lookup_sample_in_bank(&self, sample_ref: &str) -> Option<&super::SampleBuffer> {
        let lower = sample_ref.trim().to_lowercase();
        if let Some(buf) = self.sample_bank.get(&lower) {
            return Some(buf);
        }
        let basename = lower
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(lower.as_str())
            .trim_start_matches('@');
        if let Some(buf) = self.sample_bank.get(basename) {
            return Some(buf);
        }
        let stem = basename.rsplit_once('.').map_or(basename, |(s, _)| s);
        if let Some(buf) = self.sample_bank.get(stem) {
            return Some(buf);
        }
        self.sample_bank.iter().find_map(|(k, v)| {
            let k_base = k.rsplit(['/', '\\']).next().unwrap_or(k.as_str());
            let k_stem = k_base.rsplit_once('.').map_or(k_base, |(s, _)| s);
            (k_base == basename || (!stem.is_empty() && k_stem == stem)).then_some(v)
        })
    }
}
