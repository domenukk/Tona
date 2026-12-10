//! Cross-platform neural vocal model catalog, discovery status, verification, and `flm-get`
//! provisioning (Single Source of Truth for Desktop CLI, Mobile FFI, and Web WASM/OPFS).
//!
//! `Voice(model: #formant)` runs everywhere with zero weights. When a script opts into a neural
//! model (`#pocket_tts`, `#flm`, `#flm_rvq`, `#edge0`), this module describes the canonical
//! Hugging Face repository and required files, verifies SHA-256 digests, registers in-memory
//! blobs for browser/OPFS/mobile hosts, and (when built with `--features flm-fetch` on native
//! targets) downloads weights resumably via `flm-get`.

#[cfg(all(feature = "flm-fetch", not(target_arch = "wasm32")))]
mod fetch;
mod lock;
#[cfg(test)]
mod tests;

use core::fmt;
use std::path::PathBuf;

use audio_engine::dsp::vocal_synth::{
    ENV_FLM_VOICE_MODEL, VoiceSynthModel, configured_model_cache_dir, has_registered_pocket_tts,
    has_registered_techsinger_svs, register_techsinger_svs_bytes, resolve_local_pocket_tts_model,
    resolve_local_techsinger_svs_model,
};
#[cfg(all(feature = "flm-fetch", not(target_arch = "wasm32")))]
pub use fetch::{pull_vocal_model_async, pull_vocal_model_blocking};
pub use lock::{
    capture_local_vocal_model_lock, collect_installed_vocal_model_locks, verify_locked_model_dir,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::types::{Diagnostic, DiagnosticCode};

/// Default ungated, zero-token, CORS-enabled Hugging Face repository for `PocketTTS`.
pub const DEFAULT_POCKET_TTS_REPO: &str = "kyutai/pocket-tts-without-voice-cloning";
/// Pinned immutable Hugging Face commit SHA for [`DEFAULT_POCKET_TTS_REPO`] (reproducible audio).
pub const DEFAULT_POCKET_TTS_REVISION: &str = "0fc18535ef60b43603130f82832a2b6dbbe6b04b";
/// Default Hugging Face Hub base URL.
pub const DEFAULT_HF_BASE_URL: &str = "https://huggingface.co";
/// Default Hugging Face Git revision used for user-supplied custom repositories.
pub const DEFAULT_REVISION: &str = "main";

/// Environment variable overriding the `PocketTTS` Hugging Face repository ID.
pub const ENV_POCKET_TTS_REPO: &str = "TONA_POCKET_TTS_REPO";
/// Environment variable overriding the pinned `PocketTTS` Git revision (branch/tag/commit SHA).
pub const ENV_POCKET_TTS_REVISION: &str = "TONA_POCKET_TTS_REVISION";
/// Environment variable pointing to a converted `TechSinger` `.safetensors` Hugging Face repo ID.
pub const ENV_TECHSINGER_REPO: &str = "TONA_TECHSINGER_REPO";
/// Environment variable overriding the `TechSinger` Git revision (branch/tag/commit SHA).
pub const ENV_TECHSINGER_REVISION: &str = "TONA_TECHSINGER_REVISION";
/// Environment variable forcing offline mode (disables all network model fetches).
pub const ENV_TONA_OFFLINE: &str = "TONA_OFFLINE";
/// Shared `ferrisLM` offline environment variable.
pub const ENV_FLM_OFFLINE: &str = "FLM_OFFLINE";
/// Shared Hugging Face Hub offline environment variable.
pub const ENV_HF_HUB_OFFLINE: &str = "HF_HUB_OFFLINE";
/// Shared `ferrisLM` model root directory environment variable.
pub const ENV_FLM_MODEL_DIR: &str = "FLM_MODEL_DIR";

/// Cache subdirectory for `PocketTTS` weights inside the models root.
pub const POCKET_TTS_CACHE_SUBDIR: &str = "pocket-tts";
/// Cache subdirectory for `TechSinger` SVS weights inside the models root.
pub const TECHSINGER_CACHE_SUBDIR: &str = "techsinger";

/// Primary `PocketTTS` checkpoint filename.
pub const POCKET_TTS_WEIGHTS_FILE: &str = "tts_b6369a24.safetensors";
/// Required `PocketTTS` Unigram tokenizer filename.
pub const POCKET_TTS_TOKENIZER_FILE: &str = "tokenizer.json";
/// Repository-relative directory prefix containing v1 `PocketTTS` voice embeddings.
pub const POCKET_TTS_EMBEDDINGS_PREFIX: &str = "embeddings/";
/// Canonical `PocketTTS` voice embedding names shipped in `kyutai/pocket-tts-without-voice-cloning`.
pub const POCKET_TTS_SPEAKERS: [&str; 8] = [
    "alba", "azelma", "cosette", "eponine", "fantine", "javert", "jean", "marius",
];
/// Approximate total download size in bytes for `PocketTTS` weights, tokenizer, and 8 embeddings.
pub const POCKET_TTS_APPROX_BYTES: u64 = 240_315_960;

/// Primary `TechSinger` + `HifiGAN_NSF` converted checkpoint filename.
pub const TECHSINGER_WEIGHTS_FILE: &str = "techsinger_svs.safetensors";
/// Optional `TechSinger` phoneme vocabulary JSON filename (falls back to compiled-in 126 tokens).
pub const TECHSINGER_PHONE_SET_FILE: &str = "phone_set.json";
/// Approximate size in bytes for a converted `TechSinger` + `HifiGAN_NSF` `.safetensors` archive.
pub const TECHSINGER_APPROX_BYTES: u64 = 480_000_000;

const TONA_CACHE_NAMESPACE: &str = "tona";
const MODELS_SUBDIR: &str = "models";
const DOT_CACHE_DIR: &str = ".cache";
const SAFETENSORS_EXT: &str = ".safetensors";
const ENV_XDG_CACHE_HOME: &str = "XDG_CACHE_HOME";
const ENV_LOCALAPPDATA: &str = "LOCALAPPDATA";
const ENV_HOME: &str = "HOME";
const ENV_USERPROFILE: &str = "USERPROFILE";
const FALLBACK_MODELS_DIR: &str = ".cache/tona/models";
pub(super) const SHA256_HEX_LEN: usize = 64;
/// Canonical `snake_case` identifier for `PocketTTS`.
pub const MODEL_ID_POCKET_TTS: &str = "pocket_tts";
/// Canonical `snake_case` identifier for `TechSinger` + `HifiGAN_NSF` SVS.
pub const MODEL_ID_TECHSINGER_SVS: &str = "techsinger_svs";

const POCKET_TTS_LICENSE: &str = "CC-BY-4.0";
const TECHSINGER_LICENSE: &str = "MIT";

/// Supported downloadable neural vocal synthesis model packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VocalModelKind {
    /// Kyutai `PocketTTS` (`24 kHz` neural speech, satisfies `#pocket_tts` and `#flm`).
    PocketTts,
    /// `TechSinger` + `HifiGAN_NSF` (`48 kHz` neural singing, satisfies `#flm_rvq`, `#edge0`, `#flm`).
    TechSingerSvs,
}

impl VocalModelKind {
    /// All known downloadable neural vocal models in canonical display order.
    pub const ALL: [Self; 2] = [Self::PocketTts, Self::TechSingerSvs];

    /// Canonical `snake_case` identifier for CLI flags, JSON payloads, and WASM bindings.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PocketTts => MODEL_ID_POCKET_TTS,
            Self::TechSingerSvs => MODEL_ID_TECHSINGER_SVS,
        }
    }

    /// Parses a model identifier (`pocket_tts`, `pocket-tts`, `flm`, `techsinger_svs`, `svs`, etc.).
    ///
    /// # Errors
    /// Returns [`VocalModelError::UnknownModelId`] if `raw` does not match a known model.
    pub fn parse_id(raw: &str) -> Result<Self, VocalModelError> {
        let normalized = raw.trim().trim_start_matches('#').to_ascii_lowercase();
        match normalized.as_str() {
            "pocket_tts" | "pocket-tts" | "pockettts" | "flm" => Ok(Self::PocketTts),
            "techsinger_svs" | "techsinger" | "svs" | "flm_rvq" | "flm-rvq" | "edge0" => {
                Ok(Self::TechSingerSvs)
            }
            _ => Err(VocalModelError::UnknownModelId {
                raw: raw.to_owned(),
            }),
        }
    }

    /// Human-readable model title.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::PocketTts => "PocketTTS (24 kHz neural speech)",
            Self::TechSingerSvs => "TechSinger + HifiGAN_NSF (48 kHz neural singing)",
        }
    }

    /// Tonalang `Voice(model: ...)` tags satisfied by this model package.
    #[must_use]
    pub const fn tona_model_tags(self) -> &'static [&'static str] {
        match self {
            Self::PocketTts => &["#pocket_tts", "#flm"],
            Self::TechSingerSvs => &["#flm_rvq", "#edge0", "#flm"],
        }
    }

    /// Subdirectory name inside the resolved models root directory.
    #[must_use]
    pub const fn cache_subdir(self) -> &'static str {
        match self {
            Self::PocketTts => POCKET_TTS_CACHE_SUBDIR,
            Self::TechSingerSvs => TECHSINGER_CACHE_SUBDIR,
        }
    }

    /// Environment variable allowing the user to override the Hugging Face repository ID.
    #[must_use]
    pub const fn repo_env_var(self) -> &'static str {
        match self {
            Self::PocketTts => ENV_POCKET_TTS_REPO,
            Self::TechSingerSvs => ENV_TECHSINGER_REPO,
        }
    }

    /// Environment variable allowing the user to override the pinned Git revision.
    #[must_use]
    pub const fn revision_env_var(self) -> &'static str {
        match self {
            Self::PocketTts => ENV_POCKET_TTS_REVISION,
            Self::TechSingerSvs => ENV_TECHSINGER_REVISION,
        }
    }

    /// Approximate total download size in bytes.
    #[must_use]
    pub const fn approx_bytes(self) -> u64 {
        match self {
            Self::PocketTts => POCKET_TTS_APPROX_BYTES,
            Self::TechSingerSvs => TECHSINGER_APPROX_BYTES,
        }
    }

    /// Upstream model weights license string.
    #[must_use]
    pub const fn license(self) -> &'static str {
        match self {
            Self::PocketTts => POCKET_TTS_LICENSE,
            Self::TechSingerSvs => TECHSINGER_LICENSE,
        }
    }
}

/// Where a neural vocal model is currently loaded from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VocalModelInstallSource {
    /// Registered directly in process memory (e.g., WebAssembly/OPFS or mobile embedder).
    InMemory,
    /// Discovered as a verified `.safetensors` checkpoint on local disk.
    LocalCache,
    /// Not installed or registered.
    Missing,
}

/// Relative file entry required or optionally consumed by a vocal model package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VocalModelFileSpec {
    /// Repository-relative POSIX path (e.g. `tts_b6369a24.safetensors`).
    pub rel_path: String,
    /// `true` when model loading fails without this file.
    pub required: bool,
}

/// Complete declarative specification for a downloadable vocal model package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VocalModelSpec {
    /// Canonical model kind.
    pub kind: VocalModelKind,
    /// Stable `snake_case` identifier.
    pub id: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Tonalang `Voice(model: ...)` tags satisfied by this package.
    pub tona_tags: Vec<String>,
    /// Active Hugging Face `<owner>/<repo>` ID, or `None` when the user must configure one.
    pub repo_id: Option<String>,
    /// Environment variable controlling `repo_id`.
    pub repo_env_var: String,
    /// Git revision on Hugging Face Hub (`main`).
    pub revision: String,
    /// Hub base URL (`https://huggingface.co`).
    pub base_url: String,
    /// Cache subdirectory under the models root (or OPFS namespace).
    pub cache_subdir: String,
    /// Upstream license identifier.
    pub license: String,
    /// Approximate download footprint in bytes.
    pub approx_bytes: u64,
    /// `true` when upstream requires an authenticated Hugging Face token.
    pub requires_auth_token: bool,
    /// Exact repository-relative files fetched for this model.
    pub files: Vec<VocalModelFileSpec>,
}

/// Live installation status of a single vocal model package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VocalModelStatus {
    /// Canonical model kind.
    pub kind: VocalModelKind,
    /// Stable `snake_case` identifier.
    pub id: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Tonalang `Voice(model: ...)` tags satisfied by this package.
    pub tona_tags: Vec<String>,
    /// `true` when ready for compilation and offline rendering without downloading.
    pub installed: bool,
    /// Where the installed model resides.
    pub source: VocalModelInstallSource,
    /// Resolved local checkpoint path when `source == LocalCache`.
    pub local_path: Option<String>,
    /// Active Hugging Face `<owner>/<repo>` ID, if configured.
    pub repo_id: Option<String>,
    /// Target cache directory where `flm-get` stores this model on native platforms.
    pub cache_dir: String,
    /// Approximate download footprint in bytes.
    pub approx_bytes: u64,
}

/// Lifecycle phase of a vocal model download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VocalModelDownloadStage {
    /// Querying the Hub repository tree manifest.
    FetchingManifest,
    /// Resuming an interrupted `.part` file via HTTP `Range`.
    Resuming,
    /// Actively transferring file bytes.
    Downloading,
    /// Backing off after a transient HTTP/network error before retrying.
    Retrying,
    /// Hashing downloaded or cached bytes for cryptographic integrity.
    Verifying,
    /// All required files are downloaded, verified, and ready.
    Ready,
    /// Download or verification failed.
    Failed,
}

/// Strongly-typed progress update emitted by `pull_vocal_model_async` and
/// `pull_vocal_model_blocking` (when the `flm-fetch` feature is enabled).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VocalModelDownloadProgress {
    /// Model package being acquired.
    pub kind: VocalModelKind,
    /// Current transfer stage.
    pub stage: VocalModelDownloadStage,
    /// Repository-relative path currently being handled, if applicable.
    pub current_file: Option<String>,
    /// 1-based file index in the selected file list (`0` when not file-scoped).
    pub file_index: usize,
    /// Total number of selected files (`0` before manifest resolution).
    pub total_files: usize,
    /// Cumulative completed bytes across all selected files.
    pub done_bytes: u64,
    /// Total expected bytes across all selected files.
    pub total_bytes: u64,
    /// Measured throughput in bytes per second (`0.0` outside active transfer).
    pub bytes_per_s: f64,
    /// Estimated remaining seconds, if known.
    pub eta_secs: Option<u64>,
    /// Human-readable status line formatted in Rust.
    pub message: String,
    /// `true` for milestone transitions that callers should never throttle away.
    pub unthrottled_milestone: bool,
}

/// Explicit configuration for pulling a vocal model package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VocalModelPullOptions {
    /// Optional explicit `<owner>/<repo>` override (takes precedence over env var and default).
    pub repo_override: Option<String>,
    /// Optional explicit Git revision (commit SHA/tag/branch) override.
    pub revision_override: Option<String>,
    /// Optional explicit models root directory (defaults to [`resolve_models_root_dir`]).
    pub models_root_override: Option<PathBuf>,
    /// When `true`, fail loudly with [`VocalModelError::Offline`] without touching the network.
    pub offline: bool,
}

/// Strongly-typed error returned by vocal model discovery, verification, registration, and fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VocalModelError {
    /// Network acquisition was requested while offline mode is active.
    Offline {
        /// Model whose download was blocked.
        kind: VocalModelKind,
    },
    /// No default Hugging Face repository is configured for this model.
    RepoNotConfigured {
        /// Model lacking a repository ID.
        kind: VocalModelKind,
        /// Environment variable name to set.
        env_var: &'static str,
        /// Required file names inside the repository.
        expected_files: &'static str,
    },
    /// Required Cargo feature was not compiled into this binary.
    FeatureDisabled {
        /// Cargo feature name (e.g. `"flm"` or `"flm-fetch"`).
        feature: &'static str,
    },
    /// Unrecognized model identifier string.
    UnknownModelId {
        /// Original caller-supplied string.
        raw: String,
    },
    /// Invalid Hugging Face repository source syntax.
    InvalidRepoSource {
        /// Repository identifier that failed parsing.
        repo: String,
        /// Underlying parser error detail.
        detail: String,
    },
    /// The remote repository does not contain the required checkpoint/tokenizer files.
    MissingRequiredRepoFiles {
        /// Model being fetched.
        kind: VocalModelKind,
        /// Repository ID inspected.
        repo: String,
        /// Missing repository-relative paths.
        missing: Vec<String>,
    },
    /// SHA-256 verification failed for a downloaded or staged file.
    DigestMismatch {
        /// File label or relative path.
        file: String,
        /// Expected lowercase 64-char hex digest.
        expected: String,
        /// Actual lowercase 64-char hex digest.
        actual: String,
    },
    /// Underlying `flm-get` download or I/O error.
    DownloadFailed {
        /// Model being fetched.
        kind: VocalModelKind,
        /// Concrete error message.
        detail: String,
    },
    /// Download was cancelled cooperatively.
    Cancelled {
        /// Model whose download was cancelled.
        kind: VocalModelKind,
    },
    /// Failed initializing the blocking Tokio runtime.
    RuntimeInit {
        /// OS / runtime error detail.
        detail: String,
    },
    /// In-memory byte registration failed validation or tensor loading.
    RegistrationFailed {
        /// Model whose registration failed.
        kind: VocalModelKind,
        /// Underlying loader error detail.
        detail: String,
    },
}

impl fmt::Display for VocalModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline { kind } => write!(
                f,
                "Cannot download {} ({}) while offline mode is active (unset {ENV_TONA_OFFLINE}/{ENV_FLM_OFFLINE}/{ENV_HF_HUB_OFFLINE} or drop --offline)",
                kind.display_name(),
                kind.as_str(),
            ),
            Self::RepoNotConfigured {
                kind,
                env_var,
                expected_files,
            } => write!(
                f,
                "No converted safetensors Hugging Face repository is configured for {} ({}). \
Set {env_var}=<owner/repo> pointing to a repo containing {expected_files} (upstream verstar/TechSinger ships raw PyTorch .ckpt checkpoints, not .safetensors).",
                kind.display_name(),
                kind.as_str(),
            ),
            Self::FeatureDisabled { feature } => write!(
                f,
                "Binary was built without Cargo feature `{feature}`; rebuild with `--features {feature}`",
            ),
            Self::UnknownModelId { raw } => write!(
                f,
                "Unknown vocal model id '{raw}' (expected `pocket_tts` or `techsinger_svs`)",
            ),
            Self::InvalidRepoSource { repo, detail } => {
                write!(f, "Invalid repository source '{repo}': {detail}")
            }
            Self::MissingRequiredRepoFiles {
                kind,
                repo,
                missing,
            } => write!(
                f,
                "Repository '{repo}' is missing required files for {}: {}",
                kind.as_str(),
                missing.join(", "),
            ),
            Self::DigestMismatch {
                file,
                expected,
                actual,
            } => write!(
                f,
                "SHA-256 digest mismatch for '{file}': expected {expected}, got {actual}",
            ),
            Self::DownloadFailed { kind, detail } => {
                write!(f, "Failed downloading {}: {detail}", kind.as_str())
            }
            Self::Cancelled { kind } => write!(f, "Download cancelled for {}", kind.as_str()),
            Self::RuntimeInit { detail } => {
                write!(f, "Failed initializing async download runtime: {detail}")
            }
            Self::RegistrationFailed { kind, detail } => {
                write!(
                    f,
                    "Failed registering {} in memory: {detail}",
                    kind.as_str()
                )
            }
        }
    }
}

impl std::error::Error for VocalModelError {}

fn read_nonempty_env(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(val) => {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(err) => {
            tracing::debug!(env = name, error = %err, "Ignoring non-UTF-8 environment variable");
            None
        }
    }
}

fn read_bool_env(name: &str) -> bool {
    match read_nonempty_env(name) {
        Some(v) => v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes"),
        None => false,
    }
}

/// Returns `true` when any offline environment variable (`TONA_OFFLINE`, `FLM_OFFLINE`,
/// `HF_HUB_OFFLINE`) is set to a truthy value.
#[must_use]
pub fn is_offline_mode() -> bool {
    read_bool_env(ENV_TONA_OFFLINE)
        || read_bool_env(ENV_FLM_OFFLINE)
        || read_bool_env(ENV_HF_HUB_OFFLINE)
}

/// Resolves the active Hugging Face `<owner>/<repo>` identifier for `kind`.
#[must_use]
pub fn resolve_repo_id(kind: VocalModelKind, override_repo: Option<&str>) -> Option<String> {
    if let Some(explicit) = override_repo {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    if let Some(env_val) = read_nonempty_env(kind.repo_env_var()) {
        return Some(env_val);
    }
    match kind {
        VocalModelKind::PocketTts => Some(DEFAULT_POCKET_TTS_REPO.to_owned()),
        VocalModelKind::TechSingerSvs => None,
    }
}

/// Resolves the active Hugging Face Git revision for `kind`.
///
/// Built-in [`DEFAULT_POCKET_TTS_REPO`] defaults to the immutable commit SHA
/// [`DEFAULT_POCKET_TTS_REVISION`] so audio renders stay reproducible across machines and over
/// time; custom override repositories default to [`DEFAULT_REVISION`] unless pinned explicitly.
#[must_use]
pub fn resolve_revision(
    kind: VocalModelKind,
    repo_override: Option<&str>,
    rev_override: Option<&str>,
) -> String {
    if let Some(explicit) = rev_override {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Some(env_val) = read_nonempty_env(kind.revision_env_var()) {
        return env_val;
    }
    if kind == VocalModelKind::PocketTts
        && resolve_repo_id(kind, repo_override).as_deref() == Some(DEFAULT_POCKET_TTS_REPO)
    {
        return DEFAULT_POCKET_TTS_REVISION.to_owned();
    }
    DEFAULT_REVISION.to_owned()
}

/// Resolves the canonical local directory where downloaded vocal model folders live.
///
/// Precedence matches `tonband` discovery:
/// 1. `FLM_MODEL_DIR`
/// 2. `tonband::dsp::vocal_synth::configured_model_cache_dir()` (Android/iOS/embedder override)
/// 3. `$XDG_CACHE_HOME/tona/models` or `$LOCALAPPDATA/tona/models`
/// 4. `$HOME/.cache/tona/models` or `$USERPROFILE/.cache/tona/models`
#[must_use]
pub fn resolve_models_root_dir() -> PathBuf {
    if let Some(env_dir) = read_nonempty_env(ENV_FLM_MODEL_DIR) {
        return PathBuf::from(env_dir);
    }
    if let Some(override_dir) = configured_model_cache_dir() {
        return override_dir;
    }
    for var in [ENV_XDG_CACHE_HOME, ENV_LOCALAPPDATA] {
        if let Some(base) = std::env::var_os(var)
            && !base.is_empty()
        {
            return PathBuf::from(base)
                .join(TONA_CACHE_NAMESPACE)
                .join(MODELS_SUBDIR);
        }
    }
    for var in [ENV_HOME, ENV_USERPROFILE] {
        if let Some(home) = std::env::var_os(var)
            && !home.is_empty()
        {
            return PathBuf::from(home)
                .join(DOT_CACHE_DIR)
                .join(TONA_CACHE_NAMESPACE)
                .join(MODELS_SUBDIR);
        }
    }
    PathBuf::from(FALLBACK_MODELS_DIR)
}

/// Returns the declarative specification for `kind`.
#[must_use]
pub fn vocal_model_spec(kind: VocalModelKind) -> VocalModelSpec {
    let files = match kind {
        VocalModelKind::PocketTts => {
            let mut list = Vec::with_capacity(2 + POCKET_TTS_SPEAKERS.len());
            list.push(VocalModelFileSpec {
                rel_path: POCKET_TTS_WEIGHTS_FILE.to_owned(),
                required: true,
            });
            list.push(VocalModelFileSpec {
                rel_path: POCKET_TTS_TOKENIZER_FILE.to_owned(),
                required: true,
            });
            for speaker in POCKET_TTS_SPEAKERS {
                list.push(VocalModelFileSpec {
                    rel_path: format!("{POCKET_TTS_EMBEDDINGS_PREFIX}{speaker}{SAFETENSORS_EXT}"),
                    required: true,
                });
            }
            list
        }
        VocalModelKind::TechSingerSvs => vec![
            VocalModelFileSpec {
                rel_path: TECHSINGER_WEIGHTS_FILE.to_owned(),
                required: true,
            },
            VocalModelFileSpec {
                rel_path: TECHSINGER_PHONE_SET_FILE.to_owned(),
                required: false,
            },
        ],
    };

    VocalModelSpec {
        kind,
        id: kind.as_str().to_owned(),
        display_name: kind.display_name().to_owned(),
        tona_tags: kind
            .tona_model_tags()
            .iter()
            .map(|&s| s.to_owned())
            .collect(),
        repo_id: resolve_repo_id(kind, None),
        repo_env_var: kind.repo_env_var().to_owned(),
        revision: resolve_revision(kind, None, None),
        base_url: DEFAULT_HF_BASE_URL.to_owned(),
        cache_subdir: kind.cache_subdir().to_owned(),
        license: kind.license().to_owned(),
        approx_bytes: kind.approx_bytes(),
        requires_auth_token: false,
        files,
    }
}

/// Returns declarative specifications for every known downloadable vocal model package.
#[must_use]
pub fn all_vocal_model_specs() -> Vec<VocalModelSpec> {
    VocalModelKind::ALL
        .into_iter()
        .map(vocal_model_spec)
        .collect()
}

/// Returns the live installation status for `kind`.
#[must_use]
pub fn vocal_model_status(kind: VocalModelKind) -> VocalModelStatus {
    let cache_dir = resolve_models_root_dir()
        .join(kind.cache_subdir())
        .display()
        .to_string();
    let (installed, source, local_path) = match kind {
        VocalModelKind::PocketTts => {
            if has_registered_pocket_tts() {
                (true, VocalModelInstallSource::InMemory, None)
            } else if let Some(path) = resolve_local_pocket_tts_model() {
                (
                    true,
                    VocalModelInstallSource::LocalCache,
                    Some(path.display().to_string()),
                )
            } else {
                (false, VocalModelInstallSource::Missing, None)
            }
        }
        VocalModelKind::TechSingerSvs => {
            if has_registered_techsinger_svs() {
                (true, VocalModelInstallSource::InMemory, None)
            } else if let Some(path) = resolve_local_techsinger_svs_model() {
                (
                    true,
                    VocalModelInstallSource::LocalCache,
                    Some(path.display().to_string()),
                )
            } else {
                (false, VocalModelInstallSource::Missing, None)
            }
        }
    };

    VocalModelStatus {
        kind,
        id: kind.as_str().to_owned(),
        display_name: kind.display_name().to_owned(),
        tona_tags: kind
            .tona_model_tags()
            .iter()
            .map(|&s| s.to_owned())
            .collect(),
        installed,
        source,
        local_path,
        repo_id: resolve_repo_id(kind, None),
        cache_dir,
        approx_bytes: kind.approx_bytes(),
    }
}

/// Returns live installation statuses for every known vocal model package.
#[must_use]
pub fn vocal_model_statuses() -> Vec<VocalModelStatus> {
    VocalModelKind::ALL
        .into_iter()
        .map(vocal_model_status)
        .collect()
}

#[must_use]
fn is_safe_pocket_tts_embedding_leaf(rest: &str) -> bool {
    !rest.contains('/')
        && !rest.contains('\\')
        && !rest.contains('\0')
        && !rest.starts_with('.')
        && rest
            .strip_suffix(SAFETENSORS_EXT)
            .is_some_and(|stem| !stem.is_empty() && stem != "." && stem != "..")
}

/// Returns `true` when `rel_path` in a Hugging Face repository should be downloaded for `kind`.
///
/// Filters out unrelated multi-gigabyte subdirectories (such as `embeddings_v2/`, `embeddings_v3/`,
/// `languages/`, `.flac` samples, and helper `.py` scripts in `kyutai/pocket-tts-without-voice-cloning`).
#[must_use]
pub fn should_download_repo_entry(kind: VocalModelKind, rel_path: &str) -> bool {
    if rel_path.contains('\\') || rel_path.contains('\0') {
        return false;
    }
    match kind {
        VocalModelKind::PocketTts => {
            if rel_path == POCKET_TTS_WEIGHTS_FILE || rel_path == POCKET_TTS_TOKENIZER_FILE {
                return true;
            }
            if let Some(rest) = rel_path.strip_prefix(POCKET_TTS_EMBEDDINGS_PREFIX) {
                return is_safe_pocket_tts_embedding_leaf(rest);
            }
            false
        }
        VocalModelKind::TechSingerSvs => {
            rel_path == TECHSINGER_WEIGHTS_FILE || rel_path == TECHSINGER_PHONE_SET_FILE
        }
    }
}

/// Returns repository-relative required entries absent from `available`.
#[must_use]
pub fn missing_required_paths<'a>(
    kind: VocalModelKind,
    available: impl Iterator<Item = &'a str>,
) -> Vec<String> {
    let present: Vec<&'a str> = available.collect();
    let has = |needle: &str| present.contains(&needle);

    let mut missing = Vec::new();
    match kind {
        VocalModelKind::PocketTts => {
            if !has(POCKET_TTS_WEIGHTS_FILE) {
                missing.push(POCKET_TTS_WEIGHTS_FILE.to_owned());
            }
            if !has(POCKET_TTS_TOKENIZER_FILE) {
                missing.push(POCKET_TTS_TOKENIZER_FILE.to_owned());
            }
            let has_any_embedding = present.iter().any(|p| {
                p.strip_prefix(POCKET_TTS_EMBEDDINGS_PREFIX)
                    .is_some_and(is_safe_pocket_tts_embedding_leaf)
            });
            if !has_any_embedding {
                missing.push(format!("{POCKET_TTS_EMBEDDINGS_PREFIX}*{SAFETENSORS_EXT}"));
            }
        }
        VocalModelKind::TechSingerSvs => {
            if !has(TECHSINGER_WEIGHTS_FILE) {
                missing.push(TECHSINGER_WEIGHTS_FILE.to_owned());
            }
        }
    }
    missing
}

/// Inspects compiler diagnostics and returns the deduplicated list of downloadable vocal models
/// required to resolve all [`DiagnosticCode::ModelNotInstalled`] errors.
#[must_use]
pub fn missing_vocal_models_from_diagnostics(diags: &[Diagnostic]) -> Vec<VocalModelKind> {
    let prefer_svs_for_flm = read_nonempty_env(ENV_FLM_VOICE_MODEL)
        .is_some_and(|vm| VoiceSynthModel::from_name(&vm) == VoiceSynthModel::FerrisLmRvq);

    let mut needed = Vec::new();
    for diag in diags {
        if diag.code != Some(DiagnosticCode::ModelNotInstalled) {
            continue;
        }
        let kind = if diag.message.contains("#flm_rvq") || diag.message.contains("#edge0") {
            VocalModelKind::TechSingerSvs
        } else if diag.message.contains("#pocket_tts") {
            VocalModelKind::PocketTts
        } else if prefer_svs_for_flm {
            VocalModelKind::TechSingerSvs
        } else {
            VocalModelKind::PocketTts
        };
        if !needed.contains(&kind) {
            needed.push(kind);
        }
    }
    needed
}

/// Computes the lowercase 64-character hex SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(SHA256_HEX_LEN);
    for byte in digest {
        use core::fmt::Write as _;
        if let Err(err) = write!(out, "{byte:02x}") {
            tracing::error!(error = %err, "In-memory hex formatting unexpectedly failed");
        }
    }
    out
}

/// Verifies `bytes` against an expected 64-character hex SHA-256 digest (case-insensitive).
///
/// # Errors
/// Returns [`VocalModelError::DigestMismatch`] when `expected_hex` is malformed or does not match.
pub fn verify_sha256_hex(
    file_label: &str,
    bytes: &[u8],
    expected_hex: &str,
) -> Result<(), VocalModelError> {
    let normalized_expected = expected_hex.trim().to_ascii_lowercase();
    let actual = sha256_hex(bytes);
    let valid_hex = normalized_expected.len() == SHA256_HEX_LEN
        && normalized_expected
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    if !valid_hex || actual != normalized_expected {
        return Err(VocalModelError::DigestMismatch {
            file: file_label.to_owned(),
            expected: normalized_expected,
            actual,
        });
    }
    Ok(())
}

/// Registers an in-memory vocal model directly from `(rel_path, bytes)` slices.
///
/// Shared by WebAssembly/OPFS (`tona-studio-wasm`), mobile embedders, and deterministic tests.
///
/// # Errors
/// Returns [`VocalModelError::MissingRequiredRepoFiles`], [`VocalModelError::FeatureDisabled`],
/// or [`VocalModelError::RegistrationFailed`] on missing or corrupt inputs.
pub fn register_vocal_model_from_files(
    kind: VocalModelKind,
    files: &[(&str, &[u8])],
) -> Result<(), VocalModelError> {
    let missing = missing_required_paths(kind, files.iter().map(|&(p, _)| p));
    if !missing.is_empty() {
        return Err(VocalModelError::MissingRequiredRepoFiles {
            kind,
            repo: "<in-memory>".to_owned(),
            missing,
        });
    }

    match kind {
        VocalModelKind::PocketTts => {
            #[cfg(not(feature = "flm"))]
            {
                Err(VocalModelError::FeatureDisabled { feature: "flm" })
            }
            #[cfg(feature = "flm")]
            {
                let mut weights: Option<&[u8]> = None;
                let mut tokenizer: Option<&[u8]> = None;
                let mut embeddings: Vec<(&str, &[u8])> = Vec::new();
                for &(rel_path, bytes) in files {
                    if rel_path == POCKET_TTS_WEIGHTS_FILE {
                        weights = Some(bytes);
                    } else if rel_path == POCKET_TTS_TOKENIZER_FILE {
                        tokenizer = Some(bytes);
                    } else if let Some(rest) = rel_path.strip_prefix(POCKET_TTS_EMBEDDINGS_PREFIX)
                        && is_safe_pocket_tts_embedding_leaf(rest)
                        && let Some(speaker) = rest.strip_suffix(SAFETENSORS_EXT)
                    {
                        embeddings.push((speaker, bytes));
                    }
                }
                let Some(weights_bytes) = weights else {
                    return Err(VocalModelError::MissingRequiredRepoFiles {
                        kind,
                        repo: "<in-memory>".to_owned(),
                        missing: vec![POCKET_TTS_WEIGHTS_FILE.to_owned()],
                    });
                };
                let Some(tokenizer_bytes) = tokenizer else {
                    return Err(VocalModelError::MissingRequiredRepoFiles {
                        kind,
                        repo: "<in-memory>".to_owned(),
                        missing: vec![POCKET_TTS_TOKENIZER_FILE.to_owned()],
                    });
                };
                audio_engine::dsp::vocal_synth::register_pocket_tts_model_bytes(
                    weights_bytes,
                    tokenizer_bytes,
                    &embeddings,
                )
                .map_err(|detail| VocalModelError::RegistrationFailed { kind, detail })
            }
        }
        VocalModelKind::TechSingerSvs => {
            let mut weights: Option<&[u8]> = None;
            let mut phone_set: Option<&[u8]> = None;
            for &(rel_path, bytes) in files {
                if rel_path == TECHSINGER_WEIGHTS_FILE {
                    weights = Some(bytes);
                } else if rel_path == TECHSINGER_PHONE_SET_FILE {
                    phone_set = Some(bytes);
                }
            }
            let Some(weights_bytes) = weights else {
                return Err(VocalModelError::MissingRequiredRepoFiles {
                    kind,
                    repo: "<in-memory>".to_owned(),
                    missing: vec![TECHSINGER_WEIGHTS_FILE.to_owned()],
                });
            };
            register_techsinger_svs_bytes(weights_bytes, phone_set)
                .map_err(|detail| VocalModelError::RegistrationFailed { kind, detail })
        }
    }
}

/// Formats a byte count cleanly using binary MiB/GiB units with fixed decimal precision.
#[must_use]
pub fn format_bytes_human(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}
