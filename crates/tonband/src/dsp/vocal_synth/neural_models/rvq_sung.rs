//! Checkpoint discovery, header-only `.safetensors` RVQ probing, cached in-process
//! `flm_audio::audio_resampler::AudioSpeechDecoder` loading, and cross-platform `flm-serve`
//! (`POST /v1/audio/speech`) HTTP client / pluggable transport for `ML.73`.

use alloc::{string::String, sync::Arc, vec, vec::Vec};
#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
use std::path::PathBuf;
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    path::Path,
    time::Duration,
};

#[cfg(feature = "flm")]
use flm_audio::audio_resampler::AudioSpeechDecoder;

use super::{
    super::{SyllableVocalConditioning, VoicePreset, VoiceSynthModel},
    ENV_FLM_MODEL_DIR, flm_speaker_for_preset, has_registered_pocket_tts, is_external_tts_disabled,
    resolve_voice_cache_dir,
};
#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
use super::{
    DOT_CACHE_DIR, GENERIC_SAFETENSORS_FILE, MODEL_CACHE_NAMESPACES, resolve_cache_home_os,
    resolve_user_home_os,
};

/// Environment variable selecting a `ferrisLM` vocal model tag (`flm_rvq`, `edge0`, `pocket_tts`)
/// or explicit multimodal `.safetensors` checkpoint path/directory.
pub const ENV_FLM_VOICE_MODEL: &str = "FLM_VOICE_MODEL";

/// Environment variable pointing to a live `flm-serve` HTTP base URL (e.g. `http://127.0.0.1:8080`).
pub const ENV_FLM_SERVE_URL: &str = "FLM_SERVE_URL";

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
const SPEECH_VOCODER_SAFETENSORS_FILE: &str = "speech_vocoder.safetensors";
const SAFETENSORS_EXT: &str = ".safetensors";
const SAFETENSORS_HEADER_LEN_BYTES: usize = 8;
const MAX_SAFETENSORS_HEADER_BYTES: usize = 16 * 1024 * 1024;
#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
const DEFAULT_RVQ_SAMPLE_RATE_HZ: u32 = 24_000;
#[cfg(not(target_arch = "wasm32"))]
const HTTP_PROBE_TIMEOUT_MS: u64 = 500;
/// Short probe-cache TTL (`750 ms`) preventing redundant 500 ms TCP timeouts within a single render.
#[cfg(not(target_arch = "wasm32"))]
const HTTP_PROBE_CACHE_TTL_MS: u64 = 750;
const HTTP_CONNECT_TIMEOUT_MS: u64 = 2_000;
const HTTP_IO_TIMEOUT_MS: u64 = 10_000;
const MAX_HTTP_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const HEALTH_ENDPOINT_PATH: &str = "/health";
const SPEECH_ENDPOINT_PATH: &str = "/v1/audio/speech";
const DEFAULT_FLM_SERVE_MODEL: &str = "flm-audio";
const WAV_RESPONSE_FORMAT: &str = "wav";

#[derive(serde::Deserialize)]
struct SafetensorTensorDesc {
    shape: Vec<usize>,
}

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
#[derive(serde::Deserialize)]
struct SpeechVocoderSafetensorsHeader {
    #[serde(rename = "speech_vocoder.rvq.0.weight")]
    rvq0_weight: Option<SafetensorTensorDesc>,
    #[serde(rename = "speech_vocoder.upsample_conv.weight")]
    upsample_conv_weight: Option<SafetensorTensorDesc>,
}

#[derive(Debug, serde::Serialize)]
struct FlmServeAudioSpeechRequest<'a> {
    model: &'a str,
    input: &'a str,
    voice: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<f32>,
    response_format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    rvq_tokens: Option<&'a [Vec<u32>]>,
}

#[derive(Debug, Clone)]
pub(super) struct ParsedHttpEndpoint {
    addr: SocketAddr,
    host_header: String,
    base_path: String,
}

/// Returns `true` when `raw` denotes a filesystem path rather than a symbolic model selector tag.
#[must_use]
pub(super) fn looks_like_filesystem_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let clean = trimmed.trim_start_matches('#').to_ascii_lowercase();
    if crate::dsp::vocal_synth::VoiceSynthModel::is_rvq_or_svs_selector_tag(&clean)
        || matches!(
            clean.as_str(),
            "flm" | "pocket_tts" | "pocket-tts" | "pockettts" | "formant"
        )
    {
        return false;
    }
    trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.ends_with(SAFETENSORS_EXT)
        || Path::new(trimmed).exists()
}

#[derive(serde::Deserialize)]
struct PocketTtsSafetensorsHeader {
    #[serde(rename = "flow_lm.bos_emb")]
    flow_lm_bos_emb: Option<SafetensorTensorDesc>,
}

fn read_safetensors_header_bytes(path: &Path) -> Option<Vec<u8>> {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(err) => {
            crate::logging::debug!("Cannot open safetensors {}: {err}", path.display());
            return None;
        }
    };
    let mut len_bytes = [0u8; SAFETENSORS_HEADER_LEN_BYTES];
    if let Err(err) = file.read_exact(&mut len_bytes) {
        crate::logging::debug!("Cannot read safetensors header length: {err}");
        return None;
    }
    let header_len_u64 = u64::from_le_bytes(len_bytes);
    let header_len = match usize::try_from(header_len_u64) {
        Ok(n) if n > 0 && n <= MAX_SAFETENSORS_HEADER_BYTES => n,
        Ok(_) => return None,
        Err(err) => {
            crate::logging::debug!("Safetensors header length overflow: {err}");
            return None;
        }
    };
    let mut header_buf = vec![0u8; header_len];
    if let Err(err) = file.read_exact(&mut header_buf) {
        crate::logging::debug!("Truncated safetensors JSON header: {err}");
        return None;
    }
    Some(header_buf)
}

/// Returns `true` when `path` is a `.safetensors` archive containing `PocketTTS` `FlowLM` weights.
#[must_use]
pub(super) fn is_pocket_tts_safetensors(path: &Path) -> bool {
    let Some(header_buf) = read_safetensors_header_bytes(path) else {
        return false;
    };
    match serde_json::from_slice::<PocketTtsSafetensorsHeader>(&header_buf) {
        Ok(parsed) => parsed
            .flow_lm_bos_emb
            .is_some_and(|d| !d.shape.is_empty() && d.shape.iter().all(|&s| s > 0)),
        Err(err) => {
            crate::logging::debug!("Invalid PocketTTS safetensors JSON header: {err}");
            false
        }
    }
}

/// Inspects a `.safetensors` file header (without reading tensor payload bytes) and returns
/// `Some((vocab_size, latent_dim, upsample_stride))` when `speech_vocoder` RVQ weights exist.
#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
#[must_use]
fn inspect_rvq_safetensors_dims(path: &Path) -> Option<(usize, usize, usize)> {
    let header_buf = read_safetensors_header_bytes(path)?;
    let parsed: SpeechVocoderSafetensorsHeader = match serde_json::from_slice(&header_buf) {
        Ok(h) => h,
        Err(err) => {
            crate::logging::debug!("Invalid safetensors JSON header: {err}");
            return None;
        }
    };
    let rvq0 = parsed.rvq0_weight?;
    let conv = parsed.upsample_conv_weight?;
    if rvq0.shape.len() != 2 || conv.shape.len() != 2 {
        return None;
    }
    let vocab_size = *rvq0.shape.first()?;
    let latent_dim = *rvq0.shape.get(1)?;
    let upsample_stride = *conv.shape.first()?;
    let conv_latent = *conv.shape.get(1)?;
    (vocab_size > 0 && latent_dim > 0 && upsample_stride > 0 && conv_latent == latent_dim)
        .then_some((vocab_size, latent_dim, upsample_stride))
}

#[must_use]
pub(super) fn read_trimmed_env(var_name: &str) -> Option<String> {
    match std::env::var(var_name) {
        Ok(val) => {
            let trimmed = val.trim();
            (!trimmed.is_empty()).then(|| String::from(trimmed))
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(err) => {
            crate::logging::debug!("{var_name} invalid UTF-8: {err}");
            None
        }
    }
}

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
fn find_rvq_safetensors_in_base(base: &Path) -> Option<PathBuf> {
    if base.is_file() {
        return inspect_rvq_safetensors_dims(base).map(|_| base.to_path_buf());
    }
    for sub in [
        SPEECH_VOCODER_SAFETENSORS_FILE,
        GENERIC_SAFETENSORS_FILE,
        "edge0-8b/model.safetensors",
        "edge0-8b/speech_vocoder.safetensors",
        "flm-audio/model.safetensors",
        "models/edge0-8b/model.safetensors",
        "models/flm-audio/model.safetensors",
    ] {
        let cand = base.join(sub);
        if cand.is_file() && inspect_rvq_safetensors_dims(&cand).is_some() {
            return Some(cand);
        }
    }
    None
}

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
fn resolve_local_rvq_vocoder_safetensors() -> Option<PathBuf> {
    if let Some(voice_model) = read_trimmed_env(ENV_FLM_VOICE_MODEL) {
        let clean = voice_model.trim_start_matches('#').to_ascii_lowercase();
        if matches!(clean.as_str(), "pocket_tts" | "pocket-tts" | "pockettts") {
            return None;
        }
        if looks_like_filesystem_path(&voice_model) {
            return find_rvq_safetensors_in_base(Path::new(&voice_model));
        }
    }
    match std::env::var(ENV_FLM_MODEL_DIR) {
        Ok(model_dir) => {
            let trimmed = model_dir.trim();
            if trimmed.is_empty() {
                return None;
            }
            return find_rvq_safetensors_in_base(Path::new(trimmed));
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(err) => {
            crate::logging::debug!("FLM_MODEL_DIR invalid UTF-8: {err}");
            return None;
        }
    }
    if let Some(cache_root) = resolve_cache_home_os() {
        for ns in MODEL_CACHE_NAMESPACES {
            let cache_models = PathBuf::from(&cache_root).join(ns).join("models");
            if let Some(found) = find_rvq_safetensors_in_base(&cache_models) {
                return Some(found);
            }
        }
    }
    if let Some(home) = resolve_user_home_os() {
        for ns in MODEL_CACHE_NAMESPACES {
            let home_models = PathBuf::from(&home)
                .join(DOT_CACHE_DIR)
                .join(ns)
                .join("models");
            if let Some(found) = find_rvq_safetensors_in_base(&home_models) {
                return Some(found);
            }
        }
    }
    None
}

#[must_use]
pub(super) fn stat_file_stamp_u64(path: &Path) -> Option<(u64, u64)> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(err) => {
            crate::logging::debug!(
                "stat_file_stamp_u64 metadata unavailable for '{}': {err}",
                path.display()
            );
            return None;
        }
    };
    let modified_ns = match meta.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as u64,
            Err(err) => {
                crate::logging::debug!(
                    "stat_file_stamp_u64 pre-epoch mtime for '{}': {err}",
                    path.display()
                );
                0
            }
        },
        Err(err) => {
            crate::logging::debug!(
                "stat_file_stamp_u64 mtime unsupported for '{}': {err}",
                path.display()
            );
            0
        }
    };
    Some((meta.len(), modified_ns))
}

/// Pluggable HTTP transport callback for `POST /v1/audio/speech`.
///
/// Supports browser `fetch()` on `wasm32` or TLS-capable clients on mobile and desktop. Receives
/// `(endpoint_url, json_request_bytes)` and returns raw WAV response bytes.
pub type AudioSpeechHttpTransport =
    Arc<dyn Fn(&str, &[u8]) -> Result<Vec<u8>, String> + Send + Sync>;

static CUSTOM_SPEECH_HTTP_TRANSPORT: std::sync::OnceLock<
    std::sync::Mutex<Option<AudioSpeechHttpTransport>>,
> = std::sync::OnceLock::new();

fn speech_http_transport_slot() -> &'static std::sync::Mutex<Option<AudioSpeechHttpTransport>> {
    CUSTOM_SPEECH_HTTP_TRANSPORT.get_or_init(|| std::sync::Mutex::new(None))
}

/// Installs a custom cross-platform HTTP transport for `POST /v1/audio/speech`.
pub fn install_audio_speech_http_transport(transport: AudioSpeechHttpTransport) {
    match speech_http_transport_slot().lock() {
        Ok(mut guard) => *guard = Some(transport),
        Err(err) => {
            crate::logging::debug!("AudioSpeechHttpTransport mutex poisoned on write: {err}");
        }
    }
}

/// Clears any installed custom [`AudioSpeechHttpTransport`].
pub fn clear_audio_speech_http_transport() {
    match speech_http_transport_slot().lock() {
        Ok(mut guard) => *guard = None,
        Err(err) => {
            crate::logging::debug!("AudioSpeechHttpTransport mutex poisoned on clear: {err}");
        }
    }
}

fn active_audio_speech_http_transport() -> Option<AudioSpeechHttpTransport> {
    match speech_http_transport_slot().lock() {
        Ok(guard) => guard.clone(),
        Err(err) => {
            crate::logging::debug!("AudioSpeechHttpTransport mutex poisoned on read: {err}");
            None
        }
    }
}

/// Returns `true` when a custom [`AudioSpeechHttpTransport`] has been installed.
#[must_use]
pub fn has_audio_speech_http_transport() -> bool {
    active_audio_speech_http_transport().is_some()
}

#[cfg(feature = "flm")]
static REGISTERED_RVQ_VOCODER: std::sync::OnceLock<
    std::sync::Mutex<Option<Arc<AudioSpeechDecoder>>>,
> = std::sync::OnceLock::new();

#[cfg(feature = "flm")]
fn registered_rvq_vocoder_slot() -> &'static std::sync::Mutex<Option<Arc<AudioSpeechDecoder>>> {
    REGISTERED_RVQ_VOCODER.get_or_init(|| std::sync::Mutex::new(None))
}

/// Registers an in-memory `speech_vocoder.safetensors` RVQ vocoder for desktop, mobile, and
/// WebAssembly (`wasm32`) without requiring filesystem access.
///
/// # Errors
/// Returns an error string if the safetensors bytes or tensor shapes are invalid.
#[cfg(feature = "flm")]
pub fn register_rvq_vocoder_bytes(
    bytes: &[u8],
    sample_rate_hz: u32,
    vocab_size: usize,
    latent_dim: usize,
    upsample_stride: usize,
) -> Result<(), String> {
    let dec = AudioSpeechDecoder::from_safetensors(
        bytes,
        sample_rate_hz,
        vocab_size,
        latent_dim,
        upsample_stride,
    )
    .map_err(|err| alloc::format!("Invalid RVQ vocoder safetensors: {err}"))?;
    let arc = Arc::new(dec);
    match registered_rvq_vocoder_slot().lock() {
        Ok(mut guard) => *guard = Some(arc),
        Err(err) => {
            return Err(alloc::format!("RVQ vocoder registry lock poisoned: {err}"));
        }
    }
    Ok(())
}

/// Clears any in-memory registered [`AudioSpeechDecoder`].
#[cfg(feature = "flm")]
pub fn clear_registered_rvq_vocoder() {
    match registered_rvq_vocoder_slot().lock() {
        Ok(mut guard) => *guard = None,
        Err(err) => {
            crate::logging::debug!("RVQ vocoder registry lock poisoned on clear: {err}");
        }
    }
}

#[cfg(feature = "flm")]
#[must_use]
pub(super) fn has_registered_rvq_vocoder() -> bool {
    match registered_rvq_vocoder_slot().lock() {
        Ok(guard) => guard.is_some(),
        Err(err) => {
            crate::logging::debug!("RVQ vocoder registry lock poisoned on read: {err}");
            false
        }
    }
}

#[cfg(not(feature = "flm"))]
#[must_use]
pub(super) const fn has_registered_rvq_vocoder() -> bool {
    false
}

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
type CachedRvqVocoderEntry = (PathBuf, Option<(u64, u64)>, Arc<AudioSpeechDecoder>);

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
static CACHED_RVQ_VOCODER: std::sync::OnceLock<std::sync::Mutex<Option<CachedRvqVocoderEntry>>> =
    std::sync::OnceLock::new();

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
fn load_or_get_cached_rvq_vocoder(st_path: &Path) -> Option<Arc<AudioSpeechDecoder>> {
    let cur_stamp = stat_file_stamp_u64(st_path);
    let cache_mutex = CACHED_RVQ_VOCODER.get_or_init(|| std::sync::Mutex::new(None));
    match cache_mutex.lock() {
        Ok(guard) => {
            if let Some((ref cached_path, cached_stamp, ref decoder)) = *guard
                && cached_path == st_path
                && cached_stamp == cur_stamp
            {
                return Some(Arc::clone(decoder));
            }
        }
        Err(err) => {
            crate::logging::debug!("RVQ vocoder cache mutex poisoned on read: {err}");
        }
    }
    let (vocab_size, latent_dim, upsample_stride) = inspect_rvq_safetensors_dims(st_path)?;
    let dec = match AudioSpeechDecoder::from_safetensors_file(
        st_path,
        DEFAULT_RVQ_SAMPLE_RATE_HZ,
        vocab_size,
        latent_dim,
        upsample_stride,
    ) {
        Ok(dec) => dec,
        Err(err) => {
            crate::logging::debug!(
                "AudioSpeechDecoder::from_safetensors_file failed on {}: {err}",
                st_path.display()
            );
            return None;
        }
    };
    let loaded = Arc::new(dec);
    match cache_mutex.lock() {
        Ok(mut guard) => {
            *guard = Some((st_path.to_path_buf(), cur_stamp, Arc::clone(&loaded)));
        }
        Err(err) => {
            crate::logging::debug!("RVQ vocoder cache mutex poisoned on write: {err}");
        }
    }
    Some(loaded)
}

#[cfg(feature = "flm")]
#[must_use]
pub(super) fn resolve_active_in_process_rvq_vocoder() -> Option<Arc<AudioSpeechDecoder>> {
    if let Some(vm) = read_trimmed_env(ENV_FLM_VOICE_MODEL) {
        let clean = vm.trim_start_matches('#').to_ascii_lowercase();
        if matches!(clean.as_str(), "pocket_tts" | "pocket-tts" | "pockettts") {
            return None;
        }
    }
    match registered_rvq_vocoder_slot().lock() {
        Ok(guard) => {
            if let Some(ref dec) = *guard {
                return Some(Arc::clone(dec));
            }
        }
        Err(err) => {
            crate::logging::debug!("RVQ vocoder registry lock poisoned on read: {err}");
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let st_path = resolve_local_rvq_vocoder_safetensors()?;
        load_or_get_cached_rvq_vocoder(&st_path)
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

#[must_use]
pub(super) fn parse_http_endpoint(raw_url: &str) -> Option<ParsedHttpEndpoint> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return None;
    }
    if trimmed.starts_with("https://") {
        crate::logging::debug!("FLM_SERVE_URL TLS https:// unsupported in no-TLS DSP core");
        return None;
    }
    let without_scheme = trimmed.strip_prefix("http://").unwrap_or(trimmed);
    let (authority, base_path) = match without_scheme.find('/') {
        Some(slash_idx) => (
            &without_scheme[..slash_idx],
            String::from(&without_scheme[slash_idx..]),
        ),
        None => (without_scheme, String::new()),
    };
    if authority.is_empty() {
        return None;
    }
    let has_explicit_port = if let Some(after_bracket) = authority.rsplit_once(']') {
        after_bracket.1.starts_with(':')
    } else {
        authority.contains(':')
    };
    let host_port = if has_explicit_port {
        String::from(authority)
    } else {
        alloc::format!("{authority}:80")
    };
    let mut addrs = match host_port.to_socket_addrs() {
        Ok(iter) => iter,
        Err(err) => {
            crate::logging::debug!("Failed to resolve FLM_SERVE_URL '{host_port}': {err}");
            return None;
        }
    };
    let addr = addrs.next()?;
    Some(ParsedHttpEndpoint {
        addr,
        host_header: String::from(authority),
        base_path,
    })
}

#[cfg(not(target_arch = "wasm32"))]
struct CachedServeProbe {
    url: String,
    reachable: bool,
    checked_at: std::time::Instant,
}

#[cfg(not(target_arch = "wasm32"))]
static CACHED_FLM_SERVE_PROBE: std::sync::OnceLock<std::sync::Mutex<Option<CachedServeProbe>>> =
    std::sync::OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn probe_flm_serve_once(raw_url: &str) -> bool {
    let Some(endpoint) = parse_http_endpoint(raw_url) else {
        return false;
    };
    let mut stream = match TcpStream::connect_timeout(
        &endpoint.addr,
        Duration::from_millis(HTTP_PROBE_TIMEOUT_MS),
    ) {
        Ok(s) => s,
        Err(err) => {
            crate::logging::debug!("FLM_SERVE_URL connect probe failed: {err}");
            return false;
        }
    };
    let timeout = Some(Duration::from_millis(HTTP_PROBE_TIMEOUT_MS));
    if let Err(err) = stream.set_write_timeout(timeout) {
        crate::logging::debug!("FLM_SERVE_URL set_write_timeout failed: {err}");
    }
    if let Err(err) = stream.set_read_timeout(timeout) {
        crate::logging::debug!("FLM_SERVE_URL set_read_timeout failed: {err}");
    }
    let req = alloc::format!(
        "GET {}{} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        endpoint.base_path,
        HEALTH_ENDPOINT_PATH,
        endpoint.host_header
    );
    if let Err(err) = stream.write_all(req.as_bytes()) {
        crate::logging::debug!("FLM_SERVE_URL probe write failed: {err}");
        return false;
    }
    let mut status_buf = [0u8; 32];
    match stream.read(&mut status_buf) {
        Ok(n) if n >= 12 => {
            status_buf.starts_with(b"HTTP/1.0 200") || status_buf.starts_with(b"HTTP/1.1 200")
        }
        Ok(_) => false,
        Err(err) => {
            crate::logging::debug!("FLM_SERVE_URL probe read failed: {err}");
            false
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn is_flm_serve_reachable() -> bool {
    has_audio_speech_http_transport()
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn is_flm_serve_reachable() -> bool {
    if has_audio_speech_http_transport() {
        return true;
    }
    let Some(raw_url) = read_trimmed_env(ENV_FLM_SERVE_URL) else {
        return false;
    };
    let cache_mtx = CACHED_FLM_SERVE_PROBE.get_or_init(|| std::sync::Mutex::new(None));
    let ttl = Duration::from_millis(HTTP_PROBE_CACHE_TTL_MS);
    match cache_mtx.lock() {
        Ok(guard) => {
            if let Some(ref entry) = *guard
                && entry.url == raw_url
                && entry.checked_at.elapsed() < ttl
            {
                return entry.reachable;
            }
        }
        Err(err) => {
            crate::logging::debug!("FLM_SERVE_URL probe cache mutex poisoned on read: {err}");
        }
    }
    let reachable = probe_flm_serve_once(&raw_url);
    match cache_mtx.lock() {
        Ok(mut guard) => {
            *guard = Some(CachedServeProbe {
                url: raw_url,
                reachable,
                checked_at: std::time::Instant::now(),
            });
        }
        Err(err) => {
            crate::logging::debug!("FLM_SERVE_URL probe cache mutex poisoned on write: {err}");
        }
    }
    reachable
}

fn decode_chunked_body(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < raw.len() {
        let rel_crlf = raw[pos..].windows(2).position(|w| w == b"\r\n")?;
        let line_end = pos.checked_add(rel_crlf)?;
        let line_str = match core::str::from_utf8(&raw[pos..line_end]) {
            Ok(s) => s.split(';').next().unwrap_or("").trim(),
            Err(err) => {
                crate::logging::debug!("Invalid chunk size UTF-8: {err}");
                return None;
            }
        };
        let chunk_len = match usize::from_str_radix(line_str, 16) {
            Ok(n) => n,
            Err(err) => {
                crate::logging::debug!("Invalid chunk size hex '{line_str}': {err}");
                return None;
            }
        };
        pos = line_end.checked_add(2)?;
        if chunk_len == 0 {
            return Some(out);
        }
        let end = pos.checked_add(chunk_len)?;
        let next_pos = end.checked_add(2)?;
        if next_pos > raw.len() || &raw[end..next_pos] != b"\r\n" {
            return None;
        }
        out.extend_from_slice(&raw[pos..end]);
        pos = next_pos;
    }
    None
}

fn parse_wav_bytes_to_mono(body_slice: &[u8]) -> Option<(Vec<f32>, f32)> {
    let reader = match crate::io::WavReader::from_bytes(body_slice) {
        Ok(r) => r,
        Err(err) => {
            crate::logging::debug!("flm-serve returned invalid WAV payload: {err}");
            return None;
        }
    };
    let ch = reader.channels.max(1) as usize;
    let sr = reader.sample_rate.max(8_000) as f32;
    let interleaved = reader.into_samples();
    if interleaved.is_empty() {
        return None;
    }
    let mono = if ch > 1 {
        interleaved
            .chunks(ch)
            .map(|f| f.iter().copied().sum::<f32>() / ch as f32)
            .collect()
    } else {
        interleaved
    };
    Some((mono, sr))
}

fn parse_wav_from_http_response(resp_bytes: &[u8]) -> Option<(Vec<f32>, f32)> {
    let hdr_end = resp_bytes.windows(4).position(|w| w == b"\r\n\r\n")?;
    let hdr_str = match core::str::from_utf8(&resp_bytes[..hdr_end]) {
        Ok(s) => s,
        Err(err) => {
            crate::logging::debug!("flm-serve HTTP header invalid UTF-8: {err}");
            return None;
        }
    };
    let status_line = hdr_str.lines().next().unwrap_or("");
    if !status_line.contains(" 200") {
        crate::logging::debug!("flm-serve /v1/audio/speech returned non-200: {status_line}");
        return None;
    }
    let is_chunked = hdr_str.lines().any(|l| {
        l.to_ascii_lowercase().starts_with("transfer-encoding:")
            && l.to_ascii_lowercase().contains("chunked")
    });
    let raw_body = &resp_bytes[hdr_end + 4..];
    let wav_bytes: Vec<u8>;
    let body_slice: &[u8] = if is_chunked {
        wav_bytes = decode_chunked_body(raw_body)?;
        &wav_bytes
    } else {
        raw_body
    };
    parse_wav_bytes_to_mono(body_slice)
}

fn build_flm_serve_speech_json(
    cond: &SyllableVocalConditioning<'_>,
    voice: VoicePreset,
    rvq_frames: &[Vec<u32>],
) -> Option<Vec<u8>> {
    let model_id = read_trimmed_env(ENV_FLM_VOICE_MODEL)
        .filter(|m| !looks_like_filesystem_path(m))
        .unwrap_or_else(|| String::from(DEFAULT_FLM_SERVE_MODEL));
    let vowel_label = cond.vowel_hint.unwrap_or("auto");
    let conditioned_input = alloc::format!(
        "[sing f0_hz={:.2} dur_s={:.3} vowel={vowel_label}] {}",
        cond.target_end_f0_hz,
        cond.duration_sec,
        if cond.syllable_text.trim().is_empty() {
            vowel_label
        } else {
            cond.syllable_text.trim()
        }
    );
    let payload = FlmServeAudioSpeechRequest {
        model: &model_id,
        input: &conditioned_input,
        voice: flm_speaker_for_preset(voice),
        speed: None,
        response_format: WAV_RESPONSE_FORMAT,
        rvq_tokens: Some(rvq_frames),
    };
    match serde_json::to_vec(&payload) {
        Ok(b) => Some(b),
        Err(err) => {
            crate::logging::debug!("Failed to serialize FlmServeAudioSpeechRequest: {err}");
            None
        }
    }
}

#[must_use]
pub(super) fn synthesize_conditioned_via_transport_or_url(
    raw_url: Option<&str>,
    cond: &SyllableVocalConditioning<'_>,
    voice: VoicePreset,
    rvq_frames: &[Vec<u32>],
) -> Option<(Vec<f32>, f32)> {
    if let Some(transport) = active_audio_speech_http_transport() {
        let base = raw_url.map_or("", |u| u.trim().trim_end_matches('/'));
        let target_url = if base.ends_with(SPEECH_ENDPOINT_PATH) {
            String::from(base)
        } else {
            alloc::format!("{base}{SPEECH_ENDPOINT_PATH}")
        };
        let json_body = build_flm_serve_speech_json(cond, voice, rvq_frames)?;
        return match transport(&target_url, &json_body) {
            Ok(wav_bytes) => parse_wav_bytes_to_mono(&wav_bytes),
            Err(err) => {
                crate::logging::debug!("Custom AudioSpeechHttpTransport failed: {err}");
                None
            }
        };
    }
    let endpoint = parse_http_endpoint(raw_url?)?;
    synthesize_conditioned_via_flm_serve(&endpoint, cond, voice, rvq_frames)
}

#[must_use]
pub(super) fn synthesize_conditioned_via_flm_serve(
    endpoint: &ParsedHttpEndpoint,
    cond: &SyllableVocalConditioning<'_>,
    voice: VoicePreset,
    rvq_frames: &[Vec<u32>],
) -> Option<(Vec<f32>, f32)> {
    let json_body = build_flm_serve_speech_json(cond, voice, rvq_frames)?;
    let mut stream = match TcpStream::connect_timeout(
        &endpoint.addr,
        Duration::from_millis(HTTP_CONNECT_TIMEOUT_MS),
    ) {
        Ok(s) => s,
        Err(err) => {
            crate::logging::debug!("flm-serve speech connect failed: {err}");
            return None;
        }
    };
    let io_timeout = Some(Duration::from_millis(HTTP_IO_TIMEOUT_MS));
    if let Err(err) = stream.set_write_timeout(io_timeout) {
        crate::logging::debug!("flm-serve set_write_timeout failed: {err}");
    }
    if let Err(err) = stream.set_read_timeout(io_timeout) {
        crate::logging::debug!("flm-serve set_read_timeout failed: {err}");
    }
    let header = alloc::format!(
        "POST {}{} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        endpoint.base_path,
        SPEECH_ENDPOINT_PATH,
        endpoint.host_header,
        json_body.len()
    );
    if let Err(err) = stream
        .write_all(header.as_bytes())
        .and_then(|()| stream.write_all(&json_body))
    {
        crate::logging::debug!("flm-serve speech write failed: {err}");
        return None;
    }

    let mut resp_bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if resp_bytes.len() + n > MAX_HTTP_RESPONSE_BYTES {
                    crate::logging::debug!("flm-serve response exceeded 32 MiB cap");
                    return None;
                }
                resp_bytes.extend_from_slice(&chunk[..n]);
            }
            Err(err) => {
                crate::logging::debug!("flm-serve speech read failed: {err}");
                return None;
            }
        }
    }
    parse_wav_from_http_response(&resp_bytes)
}

/// Returns `true` when a `ferrisLM` multimodal RVQ vocal backend is installed and reachable.
///
/// Checks live `FLM_SERVE_URL` `/v1/audio/speech` and in-process `AudioSpeechDecoder` checkpoints
/// resolved via `FLM_VOICE_MODEL`, `FLM_MODEL_DIR`, or the process vocoder registry.
#[must_use]
pub fn is_ferrislm_rvq_available() -> bool {
    if is_external_tts_disabled() {
        return false;
    }
    if is_flm_serve_reachable() {
        return true;
    }
    if super::svs::is_techsinger_svs_available() {
        return true;
    }
    #[cfg(feature = "flm")]
    if resolve_active_in_process_rvq_vocoder().is_some() {
        return true;
    }
    false
}

/// Returns `true` when `Voice(model: #flm)` should prefer the native multimodal RVQ singing backend.
#[must_use]
pub fn should_prefer_rvq_for_flm() -> bool {
    if let Some(vm) = read_trimmed_env(ENV_FLM_VOICE_MODEL) {
        let clean = vm.trim_start_matches('#').to_ascii_lowercase();
        if matches!(clean.as_str(), "pocket_tts" | "pocket-tts" | "pockettts") {
            return false;
        }
    }
    is_ferrislm_rvq_available()
}

/// Returns `true` when `Voice(model: #flm)` has a valid neural backend installed (`RVQ` or `PocketTTS`).
#[must_use]
pub fn is_ferrislm_available() -> bool {
    if is_external_tts_disabled() {
        return false;
    }
    if let Some(vm) = read_trimmed_env(ENV_FLM_VOICE_MODEL) {
        let clean = vm.trim_start_matches('#').to_ascii_lowercase();
        if crate::dsp::vocal_synth::VoiceSynthModel::is_rvq_or_svs_selector_tag(&clean) {
            return is_ferrislm_rvq_available();
        }
        if matches!(clean.as_str(), "pocket_tts" | "pocket-tts" | "pockettts") {
            return super::is_ferrislm_pocket_tts_available();
        }
    }
    is_ferrislm_rvq_available() || super::is_ferrislm_pocket_tts_available()
}

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;
const FINGERPRINT_FIELD_SEP: u8 = 0xff;
const FINGERPRINT_NONE_TAG: u8 = 0x00;
const FINGERPRINT_SOME_TAG: u8 = 0x01;
const FORMANT_DSP_CACHE_VERSION: &[u8] = b"formant_v6_klglott88_velar3_antibox_simd";

fn fnv1a_mix_raw(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(FNV1A_PRIME);
    }
}

fn fnv1a_mix_framed_bytes(hash: &mut u64, bytes: &[u8]) {
    fnv1a_mix_raw(hash, &[FINGERPRINT_FIELD_SEP]);
    fnv1a_mix_raw(hash, &(bytes.len() as u64).to_le_bytes());
    fnv1a_mix_raw(hash, bytes);
}

fn fnv1a_mix_optional_str(hash: &mut u64, value: Option<&str>) {
    fnv1a_mix_raw(hash, &[FINGERPRINT_FIELD_SEP]);
    match value {
        Some(s) => {
            fnv1a_mix_raw(hash, &[FINGERPRINT_SOME_TAG]);
            fnv1a_mix_raw(hash, &(s.len() as u64).to_le_bytes());
            fnv1a_mix_raw(hash, s.as_bytes());
        }
        None => fnv1a_mix_raw(hash, &[FINGERPRINT_NONE_TAG]),
    }
}

/// Computes a 64-bit FNV-1a cache fingerprint capturing the resolved voice cache directory,
/// external-TTS enablement, length-framed neural env vars, and active RVQ codebook weights.
#[must_use]
pub fn active_neural_backend_cache_fingerprint(model: VoiceSynthModel) -> u64 {
    let mut hash = FNV1A_OFFSET_BASIS;
    fnv1a_mix_framed_bytes(&mut hash, model.as_str().as_bytes());
    if model == VoiceSynthModel::Formant {
        fnv1a_mix_framed_bytes(&mut hash, FORMANT_DSP_CACHE_VERSION);
        return hash;
    }
    let resolved_cache_dir = resolve_voice_cache_dir();
    fnv1a_mix_framed_bytes(&mut hash, resolved_cache_dir.as_os_str().as_encoded_bytes());
    fnv1a_mix_raw(
        &mut hash,
        &[FINGERPRINT_FIELD_SEP, u8::from(is_external_tts_disabled())],
    );
    fnv1a_mix_optional_str(&mut hash, read_trimmed_env(ENV_FLM_VOICE_MODEL).as_deref());
    fnv1a_mix_optional_str(&mut hash, read_trimmed_env(ENV_FLM_MODEL_DIR).as_deref());
    let serve_url = read_trimmed_env(ENV_FLM_SERVE_URL);
    fnv1a_mix_optional_str(&mut hash, serve_url.as_deref());
    if serve_url.is_some() {
        let serve_live = !is_external_tts_disabled() && is_flm_serve_reachable();
        fnv1a_mix_raw(&mut hash, &[FINGERPRINT_FIELD_SEP, u8::from(serve_live)]);
    }
    fnv1a_mix_raw(
        &mut hash,
        &[
            FINGERPRINT_FIELD_SEP,
            u8::from(has_registered_rvq_vocoder()),
            u8::from(has_registered_pocket_tts()),
            u8::from(has_audio_speech_http_transport()),
        ],
    );
    if matches!(
        model,
        VoiceSynthModel::FerrisLmRvq | VoiceSynthModel::FerrisLm
    ) {
        fnv1a_mix_framed_bytes(&mut hash, super::svs::SVS_CACHE_FILE_PREFIX.as_bytes());
        fnv1a_mix_raw(&mut hash, &[FINGERPRINT_FIELD_SEP]);
        if let Some(svs_fp) = super::svs::active_svs_checkpoint_fingerprint() {
            fnv1a_mix_raw(&mut hash, &[FINGERPRINT_SOME_TAG]);
            fnv1a_mix_raw(&mut hash, &svs_fp.to_le_bytes());
        } else {
            fnv1a_mix_raw(&mut hash, &[FINGERPRINT_NONE_TAG]);
        }
    }
    #[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
    if matches!(
        model,
        VoiceSynthModel::FerrisLmRvq | VoiceSynthModel::FerrisLm
    ) {
        fnv1a_mix_raw(&mut hash, &[FINGERPRINT_FIELD_SEP]);
        if let Some(rvq_path) = resolve_local_rvq_vocoder_safetensors() {
            fnv1a_mix_raw(&mut hash, &[FINGERPRINT_SOME_TAG]);
            fnv1a_mix_framed_bytes(&mut hash, rvq_path.as_os_str().as_encoded_bytes());
            if let Some((len, mtime)) = stat_file_stamp_u64(&rvq_path) {
                fnv1a_mix_raw(&mut hash, &len.to_le_bytes());
                fnv1a_mix_raw(&mut hash, &mtime.to_le_bytes());
            }
        } else {
            fnv1a_mix_raw(&mut hash, &[FINGERPRINT_NONE_TAG]);
        }
    }
    if matches!(
        model,
        VoiceSynthModel::PocketTts | VoiceSynthModel::FerrisLm | VoiceSynthModel::NeuralTts
    ) {
        fnv1a_mix_raw(&mut hash, &[FINGERPRINT_FIELD_SEP]);
        if let Some(pt_path) = super::resolve_local_pocket_tts_model() {
            fnv1a_mix_raw(&mut hash, &[FINGERPRINT_SOME_TAG]);
            fnv1a_mix_framed_bytes(&mut hash, pt_path.as_os_str().as_encoded_bytes());
            if let Some((len, mtime)) = stat_file_stamp_u64(&pt_path) {
                fnv1a_mix_raw(&mut hash, &len.to_le_bytes());
                fnv1a_mix_raw(&mut hash, &mtime.to_le_bytes());
            }
        } else {
            fnv1a_mix_raw(&mut hash, &[FINGERPRINT_NONE_TAG]);
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_chunked_body_rejects_usize_max_overflow_and_truncated_streams() {
        assert_eq!(decode_chunked_body(b"ffffffffffffffff\r\nabcd"), None);
        assert_eq!(decode_chunked_body(b"ffffffff\r\nabcd"), None);
        assert_eq!(decode_chunked_body(b"4\r\nabcd\r\n"), None);
        assert_eq!(
            decode_chunked_body(b"4\r\nabcd\r\n0\r\n\r\n").as_deref(),
            Some(b"abcd".as_slice())
        );
        assert!(parse_http_endpoint("http://[::1]:8080/api").is_some());
        assert!(parse_http_endpoint("http://[::1]/api").is_some());
        assert!(parse_http_endpoint("http://127.0.0.1:8080/bad\r\nHeader:1").is_none());
    }
}
