//! Custom `.wav` sample bank, take recording, comping, and binary CAS persistence (`M25.3`, `M39.4`).
//!
//! Handles recorded microphone take PCM registration, multi-take equal-power crossfade comping,
//! per-asset binary OPFS / `IndexedDB` CAS persistence, and `AudioWorklet` forwarding.

mod comping;
mod manifest_io;
mod wasm_cas_bridge;

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::fmt;
use std::sync::{Mutex, OnceLock};

use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
use serde::{Deserialize, Serialize};
use tona_studio_protocol::intent::StudioIntent;
use tonalang::{
    ffi_offline_render::decode_wav_bytes_to_sample_buffer,
    lens::{
        extract_document_lens,
        workspace::song_track_overlap::{audio_file_track_row, place_track_row_last_wins},
    },
    runtime::SampleBuffer,
    workspace::compute_sha256_bytes_hex,
};
pub use wasm_cas_bridge::{
    tona_studio_wasm_load_custom_sample_wav_bytes,
    tona_studio_wasm_register_recorded_take_pcm_json, tona_studio_wasm_register_sample_cas_bytes,
};

use crate::{
    opfs_store::{SampleCasIndexEntry, normalize_sha256_hex},
    worker::WasmStudioWorker,
};

const SAMPLES_MANIFEST_BLOB_NAME: &str = "samples_manifest.json";
const SAMPLES_MANIFEST_VERSION_V2: u32 = 2;
const SECONDS_PER_MINUTE: f64 = 60.0;
const MS_PER_SECOND: f32 = 1_000.0;
const DEFAULT_SAMPLE_RATE_HZ: f32 = 48_000.0;
const DEFAULT_BPM: f64 = 128.0;
const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MAX_SAMPLE_RATE_HZ: f32 = 192_000.0;
const MAX_NORMALIZED_RAW_F32_PEAK: f32 = 1.5;

/// 1-byte marker stored in `IdbStore::blobs` so presence/count queries succeed with zero duplicate WAV allocation (`M40.1`).
pub(crate) const IDB_CAS_INDEX_SENTINEL: [u8; 1] = [0xCA];

static PENDING_TAKE_PUNCH_BEATS: OnceLock<Mutex<BTreeMap<String, f64>>> = OnceLock::new();

fn with_pending_punch_beats<R>(f: impl FnOnce(&mut BTreeMap<String, f64>) -> R) -> R {
    let lock = PENDING_TAKE_PUNCH_BEATS.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut guard = match lock.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

/// Typed sample decoding & binary CAS integrity error (`M39.4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SampleDecodeError {
    /// Input audio payload had zero bytes.
    EmptyPayload,
    /// Input failed strict RIFF/WAV parsing (never silently reinterpreted as raw `i16le` static).
    MalformedWav(String),
    /// Non-WAV payload failed validation as `.tona`-v3 uncompressed `f32le` PCM.
    InvalidRawPcm(String),
    /// Binary CAS blob digest did not match the expected SHA-256 hex digest.
    IntegrityMismatch { expected: String, actual: String },
}

impl fmt::Display for SampleDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPayload => f.write_str("Sample byte buffer is empty"),
            Self::MalformedWav(msg) => write!(f, "Malformed WAV audio payload: {msg}"),
            Self::InvalidRawPcm(msg) => write!(f, "Invalid raw PCM sample payload: {msg}"),
            Self::IntegrityMismatch { expected, actual } => {
                write!(
                    f,
                    "CAS binary SHA-256 mismatch: expected {expected}, got {actual}"
                )
            }
        }
    }
}

/// Lightweight per-sample manifest entry persisted in [`SamplesManifestDto`] (`M39.4`).
///
/// Version 2 manifests serialize ONLY lightweight `{ name, sha256, byte_len, sample_rate, channels }`
/// metadata while audio bytes live as standalone binary blobs in OPFS / `IndexedDB` `blobs` CAS.
/// Legacy v1 `wav_hex` / `wav_bytes` fields are accepted on read for seamless project migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedSampleBlobEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    #[serde(default)]
    pub byte_len: usize,
    #[serde(default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub channels: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wav_hex: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wav_bytes: Vec<u8>,
}

/// Project-scoped manifest listing all custom audio sample CAS references (`M25.3`, `M39.4`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamplesManifestDto {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub samples: Vec<PersistedSampleBlobEntry>,
}

/// Request parameters for finalizing a recorded take into binary CAS and `song {}` (`M39.4`).
#[derive(Debug, Clone, Copy)]
pub struct FinalizeRecordedTakeRequest<'a> {
    pub track_id: &'a str,
    pub requested_take_name: &'a str,
    pub pcm_left: &'a [f32],
    pub pcm_right: &'a [f32],
    pub sample_rate: f32,
    pub start_beat: f64,
    pub latency_comp_frames: usize,
}

/// Result returned when finalizing a recorded Web take into CAS + `song {}` (`M39.4`).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedTakeCommitResult {
    pub take_path: String,
    pub track_ident: String,
    pub sha256: String,
    pub wav_bytes: Vec<u8>,
    pub updated_source: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: usize,
}

/// Time-range slice selecting audio from one recorded take during multi-take comping (`M39.4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompTakeSegmentSpec {
    pub take_path: String,
    pub start_beat: f64,
    pub end_beat: f64,
    #[serde(default)]
    pub source_offset_beats: f64,
}

/// Rendered composite take persisted to binary CAS and inserted into `song {}` (`M39.4`).
#[derive(Debug, Clone, PartialEq)]
pub struct CompTakesCommitResult {
    pub comp_path: String,
    pub track_ident: String,
    pub sha256: String,
    pub wav_bytes: Vec<u8>,
    pub updated_source: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub sample_rate: u32,
    pub channels: u16,
    pub total_frames: usize,
}

fn decode_hex_bytes(hex: &str) -> Result<Vec<u8>, String> {
    let trimmed = hex.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err(String::from("Hex string length must be even"));
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("Invalid hex character byte: {b}")),
    };
    trimmed
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

const ISO_BMFF_FTYP_OFFSET: usize = 4;
const ISO_BMFF_MIN_HEADER_BYTES: usize = 8;
const AIFF_HEADER_MIN_BYTES: usize = 12;
const MP3_SYNC_BYTE_0: u8 = 0xFF;
const MP3_SYNC_BYTE_1_MASK: u8 = 0xE0;

fn detect_non_wav_audio_container_hint(raw_bytes: &[u8]) -> Option<&'static str> {
    if raw_bytes.starts_with(b"fLaC") {
        return Some("flac");
    }
    if raw_bytes.starts_with(b"OggS") {
        return Some("ogg");
    }
    if raw_bytes.starts_with(b"ID3") {
        return Some("mp3");
    }
    if raw_bytes.len() >= AIFF_HEADER_MIN_BYTES
        && &raw_bytes[0..4] == b"FORM"
        && (&raw_bytes[8..12] == b"AIFF" || &raw_bytes[8..12] == b"AIFC")
    {
        return Some("aiff");
    }
    if raw_bytes.len() >= ISO_BMFF_MIN_HEADER_BYTES
        && &raw_bytes[ISO_BMFF_FTYP_OFFSET..ISO_BMFF_MIN_HEADER_BYTES] == b"ftyp"
    {
        return Some("m4a");
    }
    if raw_bytes.len() >= 4
        && raw_bytes[0] == MP3_SYNC_BYTE_0
        && (raw_bytes[1] & MP3_SYNC_BYTE_1_MASK) == MP3_SYNC_BYTE_1_MASK
        && (raw_bytes[1] & 0x06) != 0
    {
        return Some("mp3");
    }
    None
}

fn looks_like_container_or_text_header(raw_bytes: &[u8]) -> bool {
    let known_prefixes: [&[u8]; 7] = [b"RIFF", b"RIFX", b"RF64", b"fLaC", b"OggS", b"ID3", b"FORM"];
    if known_prefixes
        .iter()
        .any(|magic| raw_bytes.starts_with(magic))
    {
        return true;
    }
    if raw_bytes.len() >= ISO_BMFF_MIN_HEADER_BYTES
        && &raw_bytes[ISO_BMFF_FTYP_OFFSET..ISO_BMFF_MIN_HEADER_BYTES] == b"ftyp"
    {
        return true;
    }
    if let Some(&first) = raw_bytes.first()
        && matches!(first, b'<' | b'{' | b'[' | b'#')
    {
        return true;
    }
    let printable_count = raw_bytes
        .iter()
        .take(64)
        .filter(|&&b| b.is_ascii_graphic() || b.is_ascii_whitespace())
        .count();
    raw_bytes.len() >= 8 && printable_count == raw_bytes.len().min(64)
}

/// Strictly decodes a RIFF `.wav` byte slice into a [`SampleBuffer`] without unsafe raw-`i16le` fallback.
///
/// # Errors
/// Returns [`SampleDecodeError::EmptyPayload`] or [`SampleDecodeError::MalformedWav`] on invalid WAV input.
pub fn decode_wav_strict(raw_bytes: &[u8]) -> Result<SampleBuffer, SampleDecodeError> {
    if raw_bytes.is_empty() {
        return Err(SampleDecodeError::EmptyPayload);
    }
    if !(raw_bytes.starts_with(b"RIFF")
        || raw_bytes.starts_with(b"RIFX")
        || raw_bytes.starts_with(b"RF64"))
    {
        return Err(SampleDecodeError::MalformedWav(String::from(
            "Missing RIFF/RIFX/RF64 WAV header",
        )));
    }
    decode_wav_bytes_to_sample_buffer(raw_bytes).map_err(SampleDecodeError::MalformedWav)
}

/// Decodes WAV, encoded audio containers, or raw `.tona`-v3 `f32le` PCM into a [`SampleBuffer`].
///
/// Supports RIFF `.wav`, pure-Rust Symphonia containers (`.flac`, `.ogg`, `.mp3`, `.aiff`,
/// `.m4a`/`.aac`), and validated uncompressed `f32le` PCM, returning canonical RIFF `.wav` bytes
/// alongside the decoded buffer (`M39.4`).
///
/// Malformed RIFF/WAV headers, corrupt containers, text/HTML error responses, and arbitrary binary
/// garbage NEVER fall back to raw `i16le` static — they fail loudly with a typed diagnostic error.
///
/// # Errors
/// Returns an error string if `raw_bytes` is empty, malformed WAV/container audio, or invalid raw
/// `f32le` PCM.
pub fn decode_pcm_or_wav_bytes(
    raw_bytes: &[u8],
    default_sample_rate: f32,
) -> Result<(SampleBuffer, Vec<u8>), String> {
    if raw_bytes.is_empty() {
        return Err(SampleDecodeError::EmptyPayload.to_string());
    }
    if let Some(ext_hint) = detect_non_wav_audio_container_hint(raw_bytes) {
        let reader = audio_engine::io::AudioFileReader::from_bytes(raw_bytes, Some(ext_hint))
            .map_err(|err| format!("Malformed {ext_hint} audio payload: {err}"))?;
        let sr = (reader.sample_rate as f32).clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ);
        let sr_u32 = (sr.round() as u32).max(MIN_SAMPLE_RATE_HZ as u32);
        let ch_u16 = reader.channels.max(1);
        let channels = usize::from(ch_u16);
        let samples = reader.into_samples();
        if samples.is_empty() {
            return Err(format!(
                "Decoded {ext_hint} audio payload contains 0 samples"
            ));
        }
        let (wav_bytes, _) = encode_wav_bytes(&samples, ch_u16, sr_u32, WavEncodingFormat::Pcm16);
        let buf = SampleBuffer {
            data: samples,
            sample_rate: sr,
            channels,
            slices: Vec::new(),
        };
        return Ok((buf, wav_bytes));
    }
    let wav_err = match decode_wav_strict(raw_bytes) {
        Ok(wav_buf) => return Ok((wav_buf, raw_bytes.to_vec())),
        Err(err) => err,
    };
    if looks_like_container_or_text_header(raw_bytes) {
        return Err(wav_err.to_string());
    }
    let sr = default_sample_rate.clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ);
    let sr_u32 = (sr.round() as u32).max(8_000);
    if raw_bytes.len() >= 16 && raw_bytes.len().is_multiple_of(4) {
        let mut f32_samples = Vec::with_capacity(raw_bytes.len() / 4);
        let mut idx = 0;
        let mut valid_f32 = true;
        let mut has_signal = false;
        while idx + 4 <= raw_bytes.len() {
            let val = f32::from_le_bytes([
                raw_bytes[idx],
                raw_bytes[idx + 1],
                raw_bytes[idx + 2],
                raw_bytes[idx + 3],
            ]);
            if !val.is_finite() || val.abs() > MAX_NORMALIZED_RAW_F32_PEAK {
                valid_f32 = false;
                break;
            }
            if val.abs() > 1e-6 {
                has_signal = true;
            }
            f32_samples.push(val);
            idx += 4;
        }
        if valid_f32 && has_signal && !f32_samples.is_empty() {
            let (wav_bytes, _) =
                encode_wav_bytes(&f32_samples, 1, sr_u32, WavEncodingFormat::Pcm16);
            let buf = SampleBuffer {
                data: f32_samples,
                sample_rate: sr,
                channels: 1,
                slices: Vec::new(),
            };
            return Ok((buf, wav_bytes));
        }
    }
    Err(wav_err.to_string())
}

fn sanitize_track_ident(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' || ch == ' ' {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        String::from("rec")
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("rec_{trimmed}")
    } else {
        String::from(trimmed)
    }
}

fn parse_positive_usize_suffix(digits: &str) -> Option<usize> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match digits.parse::<usize>() {
        Ok(num) => Some(num),
        Err(err) => {
            tracing::trace!("Ignoring non-usize numbered suffix '{digits}': {err}");
            None
        }
    }
}

fn extract_max_numbered_suffix(text: &str, prefix: &str, suffix: &str) -> usize {
    let mut best = 0usize;
    let mut rest = text;
    while let Some(pos) = rest.find(prefix) {
        let after = &rest[pos + prefix.len()..];
        if let Some(end) = after.find(suffix)
            && let Some(num) = parse_positive_usize_suffix(&after[..end])
        {
            best = best.max(num);
        }
        rest = after;
    }
    best
}

fn is_audio_clip_capable_module(module_type: &str) -> bool {
    let canonical = tonalang::audio_engine_bridge::resolve_canonical_module(module_type);
    matches!(
        canonical.as_str(),
        "AudioIn" | "Audio" | "Sampler" | "Sample" | "Looper" | "Granular" | "FrozenSampler"
    )
}

const HEADER_PREFIXES: &[&str] = &[
    "use ",
    "harmony ",
    "harmony[",
    "bpm:",
    "tempo:",
    "meter:",
    "time_signature:",
    "time_sig:",
    "root:",
    "scale:",
    "mastering:",
    "swing:",
    "groove:",
    "automix:",
];

fn is_header_setting_or_import_line(trimmed: &str) -> bool {
    trimmed.is_empty()
        || trimmed.starts_with("//")
        || HEADER_PREFIXES.iter().any(|p| trimmed.starts_with(p))
}

fn insert_audio_track_declaration_after_headers(source: &str, track_ident: &str) -> String {
    let decl = format!("{track_ident} = Audio(in: 1)\n");
    let mut byte_offset = 0usize;
    for line in source.split_inclusive('\n') {
        if !is_header_setting_or_import_line(line.trim()) {
            let mut out = String::with_capacity(source.len() + decl.len());
            out.push_str(&source[..byte_offset]);
            out.push_str(&decl);
            out.push_str(&source[byte_offset..]);
            return out;
        }
        byte_offset += line.len();
    }
    if source.is_empty() || source.ends_with('\n') {
        format!("{source}{decl}")
    } else {
        format!("{source}\n{decl}")
    }
}

fn insert_audio_clip_into_song_source(
    source: &str,
    track_ident: &str,
    clip_rel_path: &str,
    start_beat: f64,
    duration_beats: f64,
    bpm: f64,
) -> Result<(String, String), String> {
    let mut working = String::from(source);
    let current_lens = extract_document_lens(&working);
    let existing_inst = current_lens
        .instruments
        .iter()
        .find(|i| i.instrument_id.eq_ignore_ascii_case(track_ident));
    let target_track = match existing_inst {
        None => {
            working = insert_audio_track_declaration_after_headers(&working, track_ident);
            String::from(track_ident)
        }
        Some(inst) if is_audio_clip_capable_module(&inst.module_type) => inst.instrument_id.clone(),
        Some(inst) => {
            let rec_ident = format!("{}_rec", inst.instrument_id);
            if !current_lens
                .instruments
                .iter()
                .any(|i| i.instrument_id.eq_ignore_ascii_case(&rec_ident))
            {
                working = insert_audio_track_declaration_after_headers(&working, &rec_ident);
            }
            rec_ident
        }
    };
    let row = audio_file_track_row(&target_track, clip_rel_path, bpm);
    let updated = place_track_row_last_wins(
        &working,
        &extract_document_lens(&working),
        row,
        (start_beat.max(0.0), duration_beats.max(0.25)),
    )?;
    Ok((updated, target_track))
}

#[must_use]
pub(crate) fn is_internal_freeze_sample_path(path: &str) -> bool {
    let trimmed = path.trim();
    let lower = trimmed.replace('\\', "/").to_ascii_lowercase();
    lower.starts_with("audio/freeze/")
}

pub(crate) fn insert_all_sample_aliases(
    sample_bank: &mut BTreeMap<String, SampleBuffer>,
    logical_name: &str,
    decoded: &SampleBuffer,
) {
    let trimmed = logical_name.trim();
    if trimmed.is_empty() {
        return;
    }
    let norm = trimmed.replace('\\', "/");
    sample_bank.insert(String::from(trimmed), decoded.clone());
    let lower = norm.to_ascii_lowercase();
    sample_bank.insert(lower.clone(), decoded.clone());
    if let Some(stem) = lower.strip_suffix(".wav")
        && !stem.is_empty()
    {
        sample_bank.insert(String::from(stem), decoded.clone());
    }
    // Internal freeze stems (`audio/freeze/<track>.wav`) must never clobber same-basename user
    // samples such as `vox.wav` or `samples/vox.wav`.
    if is_internal_freeze_sample_path(&lower) {
        return;
    }
    if let Some(base_name) = lower.rsplit('/').next()
        && !base_name.is_empty()
    {
        sample_bank.insert(String::from(base_name), decoded.clone());
        sample_bank.insert(format!("samples/{base_name}"), decoded.clone());
        sample_bank.insert(format!("audio/rec/{base_name}"), decoded.clone());
        sample_bank.insert(format!("audio/bounce/{base_name}"), decoded.clone());
        if let Some(stem) = base_name.strip_suffix(".wav")
            && !stem.is_empty()
        {
            sample_bank.insert(String::from(stem), decoded.clone());
        }
    }
}

fn deinterleave_stereo_channels(buf: &SampleBuffer) -> (Vec<f32>, Vec<f32>) {
    let ch = buf.channels.max(1);
    let frames = buf.data.len() / ch;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for frame_idx in 0..frames {
        let base = frame_idx * ch;
        let l = buf.data.get(base).copied().unwrap_or(0.0);
        let r = if ch >= 2 {
            buf.data.get(base + 1).copied().unwrap_or(l)
        } else {
            l
        };
        left.push(if l.is_finite() { l } else { 0.0 });
        right.push(if r.is_finite() { r } else { 0.0 });
    }
    (left, right)
}

impl WasmStudioWorker {
    /// Remembers the punch-in beat for a project/track take recording session (`M39.4`).
    pub fn record_take_punch_in(&self, track_id: &str, start_beat: f64) {
        let key = format!("{}:{}", self.project_id, sanitize_track_ident(track_id));
        with_pending_punch_beats(|m| {
            m.insert(key, start_beat.max(0.0));
        });
    }

    fn take_recorded_punch_in(&self, track_id: &str) -> Option<f64> {
        let key = format!("{}:{}", self.project_id, sanitize_track_ident(track_id));
        with_pending_punch_beats(|m| m.remove(&key))
    }

    fn next_numbered_rec_asset(&self, track_id: &str, kind_suffix: &str) -> (String, usize) {
        let ident = sanitize_track_ident(track_id);
        let full_prefix = format!("audio/rec/{ident}_{kind_suffix}");
        let base_prefix = format!("{ident}_{kind_suffix}");
        let mut best =
            extract_max_numbered_suffix(&self.core.state().code_text, &full_prefix, ".wav");
        let index_keys: Vec<String> = self
            .opfs
            .active_sample_cas_index()
            .map_or_else(Vec::new, |idx| idx.keys().cloned().collect());
        for key in index_keys
            .iter()
            .chain(self.sample_wav_blobs.keys())
            .chain(self.sample_bank.keys())
        {
            let lower = key.to_ascii_lowercase();
            let candidate = lower
                .strip_prefix(&full_prefix)
                .or_else(|| lower.strip_prefix(&base_prefix));
            if let Some(after) = candidate
                && let Some(digits) = after.strip_suffix(".wav")
                && let Some(num) = parse_positive_usize_suffix(digits)
            {
                best = best.max(num);
            }
        }
        (ident, best.saturating_add(1))
    }

    fn apply_updated_song_source(&mut self, updated_source: &str, context: &str) {
        if let Err(err) = self.core.apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(updated_source),
        }) {
            tracing::warn!("{context} EditCodeText notice: {err}");
            self.core.state_mut().code_text = String::from(updated_source);
            self.core.state_mut().bump_revision();
        }
        self.sync_script_to_audio_worklet();
    }

    /// Computes the next monotonically increasing take number `N` for `audio/rec/<track>_take<N>.wav` (`M39.4`).
    #[must_use]
    pub fn next_take_number_for_track(&self, track_id: &str) -> usize {
        self.next_numbered_rec_asset(track_id, "take").1
    }

    /// Returns the next canonical auto-numbered take path `audio/rec/<track>_take<N>.wav` (`M39.4`).
    #[must_use]
    pub fn next_take_path(&self, track_id: &str) -> String {
        let (ident, num) = self.next_numbered_rec_asset(track_id, "take");
        format!("audio/rec/{ident}_take{num}.wav")
    }

    /// Returns the next canonical comp path `audio/rec/<track>_comp<N>.wav` (`M39.4`).
    #[must_use]
    pub fn next_comp_path(&self, track_id: &str) -> String {
        let (ident, num) = self.next_numbered_rec_asset(track_id, "comp");
        format!("audio/rec/{ident}_comp{num}.wav")
    }

    /// Forwards a decoded [`SampleBuffer`] as a binary `Float32Array` over `AUDIO_WORKLET_PORT` (`M40.1`).
    pub(crate) fn forward_sample_buffer_to_audio_worklet(
        &mut self,
        sample_name: &str,
        decoded: &SampleBuffer,
    ) {
        self.post_worklet_sample_pcm_binary(sample_name, decoded);
    }

    /// Re-synchronizes all currently loaded custom samples and recorded takes to the `AudioWorklet`,
    /// grouping all logical sample paths sharing the same `sha256` into a SINGLE binary `Float32Array`
    /// transfer carrying the full `aliases` list (`M40.1`).
    pub fn sync_all_samples_to_audio_worklet(&mut self) {
        let mut grouped_by_sha: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut unhashed_names: Vec<String> = Vec::new();
        let mut seen_names = alloc::collections::BTreeSet::new();
        if let Some(idx) = self.opfs.active_sample_cas_index() {
            for (name, meta) in idx {
                seen_names.insert(name.clone());
                if meta.sha256.is_empty() {
                    unhashed_names.push(name.clone());
                } else {
                    grouped_by_sha
                        .entry(meta.sha256.clone())
                        .or_default()
                        .push(name.clone());
                }
            }
        }
        for (name, bytes) in &self.sample_wav_blobs {
            if seen_names.contains(name) || bytes.is_empty() {
                continue;
            }
            let sha = compute_sha256_bytes_hex(bytes);
            grouped_by_sha.entry(sha).or_default().push(name.clone());
        }

        for (sha, aliases) in grouped_by_sha {
            let Some(primary) = aliases.first() else {
                continue;
            };
            let maybe_buf = aliases
                .iter()
                .find_map(|alias| {
                    let lower = alias.to_ascii_lowercase();
                    self.sample_bank
                        .get(alias)
                        .or_else(|| self.sample_bank.get(&lower))
                        .cloned()
                })
                .or_else(|| {
                    self.opfs.read_cas_blob_arc(&sha).and_then(|arc| {
                        match decode_pcm_or_wav_bytes(&arc, DEFAULT_SAMPLE_RATE_HZ) {
                            Ok((buf, _)) => Some(buf),
                            Err(err) => {
                                tracing::warn!(
                                    "sync_all_samples_to_audio_worklet: failed to decode '{primary}': {err}"
                                );
                                None
                            }
                        }
                    })
                });
            if let Some(buf) = maybe_buf {
                let alias_slice: &[String] = if aliases.len() > 1 { &aliases } else { &[] };
                self.post_worklet_sample_pcm_binary_with_aliases(primary, alias_slice, &buf);
            }
        }
        for name in unhashed_names {
            let lower = name.to_ascii_lowercase();
            if let Some(buf) = self
                .sample_bank
                .get(&name)
                .or_else(|| self.sample_bank.get(&lower))
                .cloned()
            {
                self.forward_sample_buffer_to_audio_worklet(&name, &buf);
            }
        }
    }

    /// Registers a `.wav` or validated raw `f32le` PCM sample buffer using a single canonical
    /// `sha256` binary CAS entry plus a lightweight `logical_path -> sha256` index (`M39.4`, `M40.1`).
    ///
    /// # Errors
    /// Returns an error string if `sample_name` is empty or `raw_bytes` cannot be decoded strictly.
    pub fn register_sample_wav_bytes(
        &mut self,
        sample_name: &str,
        raw_bytes: &[u8],
        forward_to_worklet: bool,
    ) -> Result<(SampleBuffer, Vec<u8>), String> {
        self.register_sample_wav_bytes_with_pending(
            sample_name,
            raw_bytes,
            forward_to_worklet,
            true,
        )
    }

    pub(crate) fn register_sample_wav_bytes_with_pending(
        &mut self,
        sample_name: &str,
        raw_bytes: &[u8],
        forward_to_worklet: bool,
        mark_cas_pending: bool,
    ) -> Result<(SampleBuffer, Vec<u8>), String> {
        let clean_name = sample_name.trim();
        if clean_name.is_empty() {
            return Err(String::from("Sample name cannot be empty"));
        }
        let (decoded, canonical_wav) = decode_pcm_or_wav_bytes(raw_bytes, DEFAULT_SAMPLE_RATE_HZ)?;
        let sha256 = compute_sha256_bytes_hex(&canonical_wav);
        let sample_rate = decoded.sample_rate.round().max(1.0) as u32;
        let channels = decoded.channels.max(1).min(usize::from(u16::MAX)) as u16;
        let sha_already_indexed = self.opfs.active_sample_cas_index().is_some_and(|idx| {
            idx.iter()
                .any(|(p, e)| p != clean_name && e.sha256 == sha256)
        });

        insert_all_sample_aliases(&mut self.sample_bank, clean_name, &decoded);
        self.bump_sample_bank_generation();
        if let Err(err) =
            self.opfs
                .save_cas_blob_with_pending(&sha256, &canonical_wav, mark_cas_pending)
        {
            tracing::warn!("register_sample_wav_bytes OPFS binary CAS save warning: {err}");
        }
        self.opfs.record_sample_cas_index(
            clean_name,
            SampleCasIndexEntry {
                sha256: sha256.clone(),
                byte_len: canonical_wav.len(),
                sample_rate,
                channels,
            },
        );
        let opfs_blob_name = format!("samples/{clean_name}");
        if let Err(err) = self.opfs.save_named_cas_alias(&opfs_blob_name, &sha256) {
            tracing::warn!("register_sample_wav_bytes OPFS CAS alias warning: {err}");
        }
        if !self.idb.has_binary_blob(&sha256)
            && let Err(err) = self.idb.put_binary_blob(
                &sha256,
                IDB_CAS_INDEX_SENTINEL.to_vec(),
                crate::worker::now_epoch_ms() as f64,
            )
        {
            tracing::warn!("register_sample_wav_bytes IDB CAS index warning: {err}");
        }
        // Keep at most one byte entry per unique sha256 in `sample_wav_blobs` for `.tona` v3 packaging;
        // zero duplicate copies in `idb.blobs`, `opfs.fallback_blobs`, or alias paths.
        if !sha_already_indexed {
            self.sample_wav_blobs
                .insert(String::from(clean_name), canonical_wav.clone());
        }
        self.samples_manifest_dirty = true;
        self.persist_samples_manifest_to_stores();
        if forward_to_worklet {
            self.forward_sample_buffer_to_audio_worklet(clean_name, &decoded);
        }
        Ok((decoded, canonical_wav))
    }

    /// Registers a content-addressed binary blob after verifying its SHA-256 digest (`M39.4`).
    ///
    /// # Errors
    /// Returns an error if `expected_sha256` is invalid, mismatches `raw_bytes`, or WAV decode fails.
    pub fn register_binary_cas_blob(
        &mut self,
        logical_path: &str,
        expected_sha256: &str,
        raw_bytes: &[u8],
    ) -> Result<PersistedSampleBlobEntry, String> {
        let expected = normalize_sha256_hex(expected_sha256)?;
        let actual = compute_sha256_bytes_hex(raw_bytes);
        if actual != expected {
            return Err(SampleDecodeError::IntegrityMismatch { expected, actual }.to_string());
        }
        let (decoded, canonical_wav) =
            self.register_sample_wav_bytes(logical_path, raw_bytes, true)?;
        Ok(PersistedSampleBlobEntry {
            name: String::from(logical_path.trim()),
            sha256: compute_sha256_bytes_hex(&canonical_wav),
            byte_len: canonical_wav.len(),
            sample_rate: decoded.sample_rate.round().max(1.0) as u32,
            channels: decoded.channels.max(1).min(usize::from(u16::MAX)) as u16,
            wav_hex: String::new(),
            wav_bytes: Vec::new(),
        })
    }

    /// Finalizes a Web microphone/line take into an auto-numbered binary CAS WAV (`audio/rec/<track>_take<N>.wav`)
    /// and inserts an `Audio()` track (if missing) + canonical `song {}` row (`M39.4`).
    ///
    /// # Errors
    /// Returns an error if input PCM is empty, sample rate is invalid, WAV registration fails, or
    /// `song {}` placement fails.
    pub fn finalize_recorded_take_into_song(
        &mut self,
        req: &FinalizeRecordedTakeRequest<'_>,
    ) -> Result<RecordedTakeCommitResult, String> {
        if req.pcm_left.is_empty() || !req.sample_rate.is_finite() || req.sample_rate <= 0.0 {
            return Err(String::from(
                "Recorded take PCM buffer or sample rate is invalid",
            ));
        }
        let ident = sanitize_track_ident(req.track_id);
        let trim = if req.pcm_left.len() > 1 {
            req.latency_comp_frames.min(req.pcm_left.len() - 1)
        } else {
            0
        };
        let slice_l = &req.pcm_left[trim..];
        let has_stereo = req.pcm_right.len() == req.pcm_left.len() && !req.pcm_right.is_empty();
        let slice_r = if has_stereo {
            &req.pcm_right[trim..]
        } else {
            &[]
        };
        let channels: u16 = if has_stereo { 2 } else { 1 };
        let interleaved: Vec<f32> = if has_stereo {
            let mut out = Vec::with_capacity(slice_l.len() * 2);
            for (&l, &r) in slice_l.iter().zip(slice_r.iter()) {
                out.push(if l.is_finite() { l } else { 0.0 });
                out.push(if r.is_finite() { r } else { 0.0 });
            }
            out
        } else {
            slice_l
                .iter()
                .map(|&l| if l.is_finite() { l } else { 0.0 })
                .collect()
        };
        let sr_u32 = (req.sample_rate.round() as u32).clamp(8_000, 192_000);
        let (wav_bytes, sha256) =
            encode_wav_bytes(&interleaved, channels, sr_u32, WavEncodingFormat::Pcm16);

        let requested = req.requested_take_name.trim();
        let is_legacy_overwrite_name = requested.is_empty()
            || requested.eq_ignore_ascii_case("recorded_take")
            || requested.eq_ignore_ascii_case("recorded_take.wav")
            || requested.eq_ignore_ascii_case(&format!("{ident}_take"))
            || requested.eq_ignore_ascii_case(&format!("{ident}_take.wav"));
        let candidate_custom = if requested.to_ascii_lowercase().ends_with(".wav") {
            String::from(requested)
        } else {
            format!("{requested}.wav")
        };
        let already_exists = self.sample_wav_blobs.contains_key(&candidate_custom)
            || self
                .opfs
                .active_sample_cas_index()
                .is_some_and(|idx| idx.contains_key(&candidate_custom));
        let wav_name = if is_legacy_overwrite_name || already_exists {
            self.next_take_path(&ident)
        } else {
            candidate_custom
        };

        let (decoded, _) = self.register_sample_wav_bytes(&wav_name, &wav_bytes, true)?;
        let clean_track = req.track_id.trim();
        if !clean_track.is_empty() && !clean_track.eq_ignore_ascii_case(&wav_name) {
            insert_all_sample_aliases(&mut self.sample_bank, clean_track, &decoded);
            self.bump_sample_bank_generation();
            self.forward_sample_buffer_to_audio_worklet(clean_track, &decoded);
        }
        if !requested.is_empty() && !requested.eq_ignore_ascii_case(&wav_name) {
            self.forward_sample_buffer_to_audio_worklet(requested, &decoded);
        }

        let bpm = if self.core.state().transport.bpm > 20.0 {
            self.core.state().transport.bpm
        } else {
            DEFAULT_BPM
        };
        let duration_secs = (slice_l.len() as f64) / f64::from(sr_u32);
        let duration_beats = (duration_secs * bpm / SECONDS_PER_MINUTE).max(0.25);
        let start_beat = req.start_beat.max(0.0);

        let current_code = self.core.state().code_text.clone();
        let (updated_source, target_track) = insert_audio_clip_into_song_source(
            &current_code,
            &ident,
            &wav_name,
            start_beat,
            duration_beats,
            bpm,
        )?;
        self.apply_updated_song_source(&updated_source, "finalize_recorded_take_into_song");

        Ok(RecordedTakeCommitResult {
            take_path: wav_name,
            track_ident: target_track,
            sha256,
            wav_bytes,
            updated_source,
            start_beat,
            duration_beats,
            sample_rate: sr_u32,
            channels,
            frames: slice_l.len(),
        })
    }

    /// Registers stereo or mono recorded microphone take PCM from the `AudioWorklet`,
    /// auto-numbers takes cleanly, persists them in binary CAS, inserts the canonical `song {}`
    /// row, and synchronizes back to `WasmAudioRuntime` over `AUDIO_WORKLET_PORT` (`M25.3`, `M39.4`).
    pub fn register_recorded_take_pcm(
        &mut self,
        track_id: &str,
        take_name: &str,
        pcm_left: &[f32],
        pcm_right: &[f32],
        sample_rate: f32,
    ) -> bool {
        let start_beat = self
            .take_recorded_punch_in(track_id)
            .unwrap_or_else(|| self.core.state().transport.playhead.0.max(0.0));
        let req = FinalizeRecordedTakeRequest {
            track_id,
            requested_take_name: take_name,
            pcm_left,
            pcm_right,
            sample_rate,
            start_beat,
            latency_comp_frames: 0,
        };
        match self.finalize_recorded_take_into_song(&req) {
            Ok(_) => true,
            Err(err) => {
                tracing::warn!("register_recorded_take_pcm failed: {err}");
                false
            }
        }
    }

    /// Renders a multi-take equal-power crossfaded composite (`audio/rec/<track>_comp<N>.wav`)
    /// from selected slices of recorded takes via `comp_takes_with_equal_power_crossfade`,
    /// stores it in binary CAS, and places the resulting clip row into `song {}` (`M39.4`).
    ///
    /// # Errors
    /// Returns an error if `segments` is empty, any referenced take is missing, beat ranges are
    /// invalid, or `song {}` insertion fails.
    pub fn comp_takes_into_song(
        &mut self,
        track_id: &str,
        segments: &[CompTakeSegmentSpec],
        crossfade_ms: f32,
    ) -> Result<CompTakesCommitResult, String> {
        if segments.is_empty() {
            return Err(String::from("Comping requires at least one take segment"));
        }
        let bpm = if self.core.state().transport.bpm > 20.0 {
            self.core.state().transport.bpm
        } else {
            DEFAULT_BPM
        };
        let mut take_index_by_path: BTreeMap<String, usize> = BTreeMap::new();
        let mut left_takes: Vec<Vec<f32>> = Vec::new();
        let mut right_takes: Vec<Vec<f32>> = Vec::new();
        let mut resolved_sr: Option<f32> = None;

        for seg in segments {
            if !seg.start_beat.is_finite()
                || !seg.end_beat.is_finite()
                || seg.end_beat <= seg.start_beat
            {
                return Err(format!(
                    "Invalid comp segment beat range: [{}..{}]",
                    seg.start_beat, seg.end_beat
                ));
            }
            let key = seg.take_path.trim();
            if key.is_empty() {
                return Err(String::from("Comp segment take_path cannot be empty"));
            }
            if !take_index_by_path.contains_key(key) {
                let lower = key.to_ascii_lowercase();
                let buf = self
                    .sample_bank
                    .get(key)
                    .or_else(|| self.sample_bank.get(&lower))
                    .cloned()
                    .ok_or_else(|| {
                        format!("Referenced take '{key}' is not loaded in sample_bank")
                    })?;
                if resolved_sr.is_none() && buf.sample_rate > 0.0 {
                    resolved_sr = Some(buf.sample_rate);
                }
                let (l, r) = deinterleave_stereo_channels(&buf);
                let idx = left_takes.len();
                left_takes.push(l);
                right_takes.push(r);
                take_index_by_path.insert(String::from(key), idx);
            }
        }

        let sample_rate = resolved_sr
            .unwrap_or(DEFAULT_SAMPLE_RATE_HZ)
            .clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ);
        let frames_per_beat = f64::from(sample_rate) * SECONDS_PER_MINUTE / bpm;
        let xfade_frames = ((crossfade_ms.max(0.0) / MS_PER_SECOND) * sample_rate).round() as usize;
        let rendered = comping::render_timeline_comp_channels(
            &left_takes,
            &right_takes,
            segments,
            &take_index_by_path,
            frames_per_beat,
            xfade_frames,
        )?;
        let comp_start_beat = rendered.start_beat;
        let total_beats = rendered.duration_beats;
        let comp_l = rendered.left;
        let comp_r = rendered.right;

        let total_frames = comp_l.len().min(comp_r.len());
        if total_frames == 0 {
            return Err(String::from("Comping produced zero audio frames"));
        }
        let mut interleaved = Vec::with_capacity(total_frames * 2);
        for i in 0..total_frames {
            interleaved.push(comp_l[i]);
            interleaved.push(comp_r[i]);
        }
        let sr_u32 = (sample_rate.round() as u32).clamp(8_000, 192_000);
        let (wav_bytes, sha256) =
            encode_wav_bytes(&interleaved, 2, sr_u32, WavEncodingFormat::Pcm16);

        let ident = sanitize_track_ident(track_id);
        let comp_path = self.next_comp_path(&ident);
        self.register_sample_wav_bytes(&comp_path, &wav_bytes, true)?;

        let current_code = self.core.state().code_text.clone();
        let (updated_source, target_track) = insert_audio_clip_into_song_source(
            &current_code,
            &ident,
            &comp_path,
            comp_start_beat,
            total_beats.max(0.25),
            bpm,
        )?;
        self.apply_updated_song_source(&updated_source, "comp_takes_into_song");
        self.opfs.set_last_comp_path(Some(comp_path.clone()));

        Ok(CompTakesCommitResult {
            comp_path,
            track_ident: target_track,
            sha256,
            wav_bytes,
            updated_source,
            start_beat: comp_start_beat,
            duration_beats: total_beats.max(0.25),
            sample_rate: sr_u32,
            channels: 2,
            total_frames,
        })
    }
}

#[cfg(test)]
mod multi_format_decode_tests {
    use super::*;

    #[test]
    fn decode_pcm_or_wav_bytes_decodes_valid_flac_and_rejects_corrupt_flac() {
        let mut flac_writer = audio_engine::io::FlacWriter::new(
            audio_engine::io::Cursor::new(Vec::new()),
            48_000,
            2,
            audio_engine::io::DitherType::None,
        )
        .expect("create FLAC writer");
        let frames = 1_024usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = ((i as f32) * core::f32::consts::TAU * 440.0 / 48_000.0).sin() * 0.5;
            pcm.push(s);
            pcm.push(-s);
        }
        flac_writer.write_samples(&pcm).expect("write FLAC samples");
        flac_writer.finalize().expect("finalize FLAC");
        let flac_bytes = flac_writer.into_inner().expect("inner cursor").into_inner();
        assert!(flac_bytes.starts_with(b"fLaC"));

        let (decoded, canonical_wav) =
            decode_pcm_or_wav_bytes(&flac_bytes, 44_100.0).expect("decode valid FLAC in WASM");
        assert_eq!(decoded.sample_rate, 48_000.0);
        assert_eq!(decoded.channels, 2);
        assert_eq!(decoded.data.len(), pcm.len());
        assert!(canonical_wav.starts_with(b"RIFF"));
        assert!(
            (decoded.data[16] - pcm[16]).abs() < 1.0e-3,
            "FLAC roundtrip sample mismatch"
        );

        // Corrupt fLaC header must still fail loudly (never silently treated as raw f32le).
        let corrupt = b"fLaCnot_a_real_flac_stream_0123456789abcdef";
        assert!(decode_pcm_or_wav_bytes(corrupt, 48_000.0).is_err());
        assert!(decode_wav_strict(&flac_bytes).is_err());
    }
}
