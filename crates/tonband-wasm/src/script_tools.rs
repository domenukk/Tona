//! `Tona` validation, formatting, editor autocomplete, span scrubbing, and offline
//! WAV16 / lossless FLAC rendering helpers exported via `wasm-bindgen`.

use serde::{Deserialize, Serialize};
pub use tonalang::types::CompletionItem as WasmCompletionItem;
use tonalang::{
    apply_value_scrub_checked, compile, format_script,
    formatter::tona_fmt_fix,
    lens::{get_touch_completions, values::apply_tag_selection},
    runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};
use wasm_bindgen::prelude::*;

use crate::{
    TonbandWasmError,
    constants::{
        DEFAULT_OFFLINE_FLAC_BITS, MAX_FLAC_SAMPLE_RATE_HZ, MAX_OFFLINE_RENDER_SECS,
        MAX_SAMPLE_RATE_HZ, MIN_SAMPLE_RATE_HZ,
    },
    encode_pcm_to_wav16_wasm, try_encode_flac,
};

const MAX_OFFLINE_FLAC_SAMPLE_RATE_HZ: f32 = MAX_FLAC_SAMPLE_RATE_HZ as f32;

/// Structured compiler diagnostic item returned inside [`WasmCompileValidationReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmDiagnosticItem {
    /// 1-indexed source line where the diagnostic starts.
    pub line: usize,
    /// 1-indexed UTF-8 column where the diagnostic starts.
    pub column: usize,
    /// Diagnostic severity (`"error"`, `"warning"`, or `"info"`).
    pub severity: String,
    /// Optional stable diagnostic code (such as `"RemovedSpelling"`).
    pub code: Option<String>,
    /// Human-readable diagnostic description.
    pub message: String,
}

/// Strongly-typed compilation and validation summary serialized by [`validate_tona_script_json`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmCompileValidationReport {
    /// `true` when the script compiled into a playable graph with zero `"error"` diagnostics.
    pub ok: bool,
    /// Resolved tempo in beats per minute (`0.0` when compilation produced no graph).
    pub bpm: f64,
    /// Resolved arrangement or loop length in quarter-note beats.
    pub loop_length_beats: f64,
    /// Number of DSP graph nodes declared in the compiled patch.
    pub node_count: usize,
    /// Number of scheduled note and automation events in the compiled patch.
    pub event_count: usize,
    /// Compiler diagnostics (errors, warnings, and informational hints).
    pub diagnostics: Vec<WasmDiagnosticItem>,
}

/// Formats `Tona` (`.tona`) source into canonical syntax without rewriting legacy tokens.
#[must_use]
#[wasm_bindgen]
pub fn format_tona_script_wasm(source: &str) -> String {
    format_script(source)
}

/// Upgrades deprecated `Tona` spellings and formats `.tona` source into canonical syntax.
#[must_use]
#[wasm_bindgen]
pub fn format_tona_script_fix_wasm(source: &str) -> String {
    tona_fmt_fix(source)
}

/// Compiles `source` via [`tonalang::compile`] and returns a typed [`WasmCompileValidationReport`].
#[must_use]
pub fn validate_tona_script(source: &str) -> WasmCompileValidationReport {
    let compiled = compile(source);
    let has_errors = compiled
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR);
    let diagnostics = compiled
        .diagnostics
        .iter()
        .map(|d| WasmDiagnosticItem {
            line: d.line,
            column: d.column,
            severity: d.severity.to_string(),
            code: d.code.map(|c| String::from(c.as_str())),
            message: d.message.to_string(),
        })
        .collect();
    let (bpm, loop_length_beats, node_count, event_count, has_graph) = match compiled.graph {
        Some(ref g) => (
            g.bpm,
            g.loop_length_beats,
            g.nodes.len(),
            g.events.len(),
            true,
        ),
        None => (0.0, 0.0, 0, 0, false),
    };
    WasmCompileValidationReport {
        ok: !has_errors && has_graph,
        bpm,
        loop_length_beats,
        node_count,
        event_count,
        diagnostics,
    }
}

/// Compiles `source` and serializes a [`WasmCompileValidationReport`] as JSON.
///
/// # Errors
///
/// Returns [`TonbandWasmError::Serialization`] if JSON serialization fails.
pub fn try_validate_tona_script_json(source: &str) -> Result<String, TonbandWasmError> {
    let report = validate_tona_script(source);
    serde_json::to_string(&report).map_err(|err| TonbandWasmError::Serialization(err.to_string()))
}

/// Compiles and validates `Tona` source, returning a JSON object with
/// `{ ok, bpm, loop_length_beats, node_count, event_count, diagnostics }`.
///
/// # Errors
///
/// Returns an error string if JSON serialization fails.
#[wasm_bindgen]
pub fn validate_tona_script_json(source: &str) -> Result<String, String> {
    try_validate_tona_script_json(source).map_err(|err| err.to_string())
}

/// Returns context-aware autocomplete suggestions at 0-based UTF-8 byte offset `cursor_offset`.
#[must_use]
pub fn get_tona_script_completions(code: &str, cursor_offset: usize) -> Vec<WasmCompletionItem> {
    get_touch_completions(code, cursor_offset)
}

/// Computes context-aware autocomplete items at UTF-8 byte `cursor_offset` and serializes them as JSON.
///
/// # Errors
///
/// Returns [`TonbandWasmError::Serialization`] if JSON serialization fails.
pub fn try_get_tona_script_completions_json(
    code: &str,
    cursor_offset: usize,
) -> Result<String, TonbandWasmError> {
    let items = get_tona_script_completions(code, cursor_offset);
    serde_json::to_string(&items).map_err(|err| TonbandWasmError::Serialization(err.to_string()))
}

/// Returns context-aware `Tona` editor autocomplete items at 0-based UTF-8 byte offset
/// `cursor_offset` as a JSON array of `{ label, kind, detail }` objects.
///
/// Offsets past `code.len()` clamp to the end of `code`, and mid-character byte offsets snap
/// cleanly to the preceding UTF-8 character boundary.
///
/// # Errors
///
/// Returns an error string if JSON serialization fails.
#[wasm_bindgen]
pub fn get_tona_script_completions_json(
    code: &str,
    cursor_offset: usize,
) -> Result<String, String> {
    try_get_tona_script_completions_json(code, cursor_offset).map_err(|err| err.to_string())
}

const fn is_clean_tag_boundary(source: &str, start_byte: usize, end_byte: usize) -> bool {
    let bytes = source.as_bytes();
    if start_byte > 0 {
        let prev = bytes[start_byte - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return false;
        }
    }
    if end_byte < bytes.len() {
        let next = bytes[end_byte];
        if next.is_ascii_alphanumeric() || next == b'_' {
            return false;
        }
    }
    true
}

/// Surgically updates an in-code numeric/unit literal or `#tag` at `[start_byte..end_byte]`.
///
/// # Errors
///
/// Returns [`TonbandWasmError::InvalidSourceSpan`] if the span or replacement value is invalid.
pub fn try_scrub_tona_value_in_source(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    new_value_text: &str,
) -> Result<String, TonbandWasmError> {
    if start_byte <= end_byte
        && end_byte <= source.len()
        && source.is_char_boundary(start_byte)
        && source.is_char_boundary(end_byte)
    {
        let current_slice = &source[start_byte..end_byte];
        if current_slice.starts_with('#')
            && current_slice.len() > 1
            && is_clean_tag_boundary(source, start_byte, end_byte)
        {
            return apply_tag_selection(source, start_byte, end_byte, new_value_text)
                .map(|edit| edit.new_source)
                .map_err(TonbandWasmError::InvalidSourceSpan);
        }
        return apply_value_scrub_checked(
            source,
            start_byte,
            end_byte,
            current_slice,
            new_value_text,
        )
        .map_err(|err| TonbandWasmError::InvalidSourceSpan(err.to_string()));
    }
    apply_value_scrub_checked(source, start_byte, end_byte, "", new_value_text)
        .map_err(|err| TonbandWasmError::InvalidSourceSpan(err.to_string()))
}

/// Surgically replaces a numeric/unit literal or `#tag` at UTF-8 byte span
/// `[start_byte..end_byte]` in `source` while preserving surrounding formatting and comments.
///
/// # Errors
///
/// Returns an error string if `[start_byte..end_byte]` is out of bounds, splits a token, or
/// `new_value_text` is empty or invalid.
#[wasm_bindgen]
pub fn scrub_tona_value_in_source_wasm(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    new_value_text: &str,
) -> Result<String, String> {
    try_scrub_tona_value_in_source(source, start_byte, end_byte, new_value_text)
        .map_err(|err| err.to_string())
}

fn render_script_offline_stereo(
    source: &str,
    duration_secs: f32,
    sample_rate: f32,
) -> Result<(Vec<f32>, Vec<f32>, u32), TonbandWasmError> {
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return Err(TonbandWasmError::InvalidRenderConfig(format!(
            "duration_secs must be a positive finite number, got {duration_secs}"
        )));
    }
    if !sample_rate.is_finite() || sample_rate <= 0.0 {
        return Err(TonbandWasmError::InvalidRenderConfig(format!(
            "sample_rate must be a positive finite number, got {sample_rate}"
        )));
    }
    let clamped_duration = duration_secs.min(MAX_OFFLINE_RENDER_SECS);
    let clamped_sr = sample_rate.clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ);

    let compiled = compile(source);
    let error_messages: Vec<String> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| format!("{}:{}: {}", d.line, d.column, d.message))
        .collect();
    if !error_messages.is_empty() {
        return Err(TonbandWasmError::ScriptCompile(error_messages.join("; ")));
    }
    let graph = compiled.graph.ok_or_else(|| {
        TonbandWasmError::ScriptCompile(String::from("compilation produced no audio graph"))
    })?;

    let mut runtime = AudioRuntime::new(clamped_sr);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(clamped_duration);
    Ok((left, right, clamped_sr.round() as u32))
}

/// Compiles `source`, renders `duration_secs` (`<= 600.0`) of stereo audio offline at
/// `sample_rate` (`8000.0..=192000.0` Hz), and encodes a 16-bit stereo RIFF/WAVE byte vector.
///
/// # Errors
///
/// Returns [`TonbandWasmError::InvalidRenderConfig`] or [`TonbandWasmError::ScriptCompile`] on failure.
pub fn try_render_tona_script_offline_wav16(
    source: &str,
    duration_secs: f32,
    sample_rate: f32,
) -> Result<Vec<u8>, TonbandWasmError> {
    let (left, right, sr_u32) = render_script_offline_stereo(source, duration_secs, sample_rate)?;
    Ok(encode_pcm_to_wav16_wasm(&left, &right, sr_u32))
}

/// Compiles `source`, renders `duration_secs` (`<= 600.0`) of stereo audio offline at
/// `sample_rate` Hz (`8000.0..=192000.0`), and returns a 16-bit PCM RIFF/WAVE `Uint8Array`.
///
/// # Errors
///
/// Returns an error string if `duration_secs` or `sample_rate` is non-positive/non-finite or if
/// `source` fails to compile without errors.
#[wasm_bindgen]
pub fn render_tona_script_offline_wav16_wasm(
    source: &str,
    duration_secs: f32,
    sample_rate: f32,
) -> Result<Vec<u8>, String> {
    try_render_tona_script_offline_wav16(source, duration_secs, sample_rate)
        .map_err(|err| err.to_string())
}

/// Compiles `source`, renders a phrase-aligned equal-power crossfaded seamless stereo loop at
/// `sample_rate` Hz (`phrase_beats <= 0.0` disables phrase snapping), and encodes 16-bit WAV bytes.
///
/// # Errors
///
/// Returns an error string if `source` fails compilation or loop parameters are invalid.
#[wasm_bindgen]
pub fn render_tona_seamless_loop_wav16_wasm(
    source: &str,
    target_secs: f32,
    sample_rate: f32,
    phrase_beats: f64,
    crossfade_secs: f32,
    linear_trim: f32,
) -> Result<Vec<u8>, String> {
    let cfg = tonalang::SeamlessLoopConfig {
        target_secs,
        phrase_beats: (phrase_beats.is_finite() && phrase_beats >= 1.0).then_some(phrase_beats),
        crossfade_secs,
        linear_trim,
        ..tonalang::SeamlessLoopConfig::default()
    };
    tonalang::render_seamless_loop_wav16(source, sample_rate, &cfg).map_err(|err| err.to_string())
}

/// Compiles `source`, renders `duration_secs` (`<= 600.0`) of stereo audio offline at
/// `sample_rate` (`8000.0..=96000.0` Hz), and encodes a lossless 16-bit stereo FLAC byte vector.
///
/// # Errors
///
/// Returns [`TonbandWasmError::InvalidRenderConfig`] if `duration_secs` is non-positive/non-finite
/// or `sample_rate` is outside `8000.0..=96000.0` Hz, [`TonbandWasmError::ScriptCompile`] on
/// compiler errors, or [`TonbandWasmError::FlacEncoding`] if FLAC encoding fails.
pub fn try_render_tona_script_offline_flac(
    source: &str,
    duration_secs: f32,
    sample_rate: f32,
) -> Result<Vec<u8>, TonbandWasmError> {
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return Err(TonbandWasmError::InvalidRenderConfig(format!(
            "duration_secs must be a positive finite number, got {duration_secs}"
        )));
    }
    if !sample_rate.is_finite()
        || !(MIN_SAMPLE_RATE_HZ..=MAX_OFFLINE_FLAC_SAMPLE_RATE_HZ).contains(&sample_rate)
    {
        return Err(TonbandWasmError::InvalidRenderConfig(format!(
            "FLAC sample_rate must be within {MIN_SAMPLE_RATE_HZ}..={MAX_FLAC_SAMPLE_RATE_HZ} Hz, got {sample_rate}"
        )));
    }
    let rounded_sr = sample_rate.round();
    if !(MIN_SAMPLE_RATE_HZ..=MAX_OFFLINE_FLAC_SAMPLE_RATE_HZ).contains(&rounded_sr) {
        return Err(TonbandWasmError::InvalidRenderConfig(format!(
            "FLAC sample_rate must be within {MIN_SAMPLE_RATE_HZ}..={MAX_FLAC_SAMPLE_RATE_HZ} Hz, got {sample_rate}"
        )));
    }
    let (left, right, sr_u32) = render_script_offline_stereo(source, duration_secs, rounded_sr)?;
    try_encode_flac(&left, &right, sr_u32, DEFAULT_OFFLINE_FLAC_BITS)
}

/// Compiles `source`, renders `duration_secs` (`<= 600.0`) of stereo audio offline at
/// `sample_rate` Hz (`8000.0..=96000.0`), and returns a lossless 16-bit stereo FLAC `Uint8Array`.
///
/// Uses the same `(source, duration_secs, sample_rate)` parameter order as
/// `render_tona_script_offline_wav16_wasm`, with a maximum sample rate of `96000` Hz.
///
/// # Errors
///
/// Returns an error string if `duration_secs` is non-positive/non-finite, `sample_rate` is
/// non-finite or outside `8000.0..=96000.0` Hz, `source` fails to compile without errors, or
/// FLAC encoding fails.
#[wasm_bindgen]
pub fn render_tona_script_offline_flac_wasm(
    source: &str,
    duration_secs: f32,
    sample_rate: f32,
) -> Result<Vec<u8>, String> {
    try_render_tona_script_offline_flac(source, duration_secs, sample_rate)
        .map_err(|err| err.to_string())
}
