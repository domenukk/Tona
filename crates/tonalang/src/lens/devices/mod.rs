//! Track device chain lenses and in-place method chain mutations (`SPEC.md` §9, `M4.4`).
//!
//! Provides surgical bi-directional AST/text lenses for track device chains:
//! - Tracks declare their device chain via method chaining on declarations:
//!   `lead = Saw(detune: 12.cents).lpf(cutoff: 1.8.khz).reverb(room: 0.8)`
//! - Surgical insertion, removal, reordering, and bypass toggling directly in place.
//! - Leaves zero orphan declarations or trailing debris.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{ByteSpan, SurgicalEditResult, apply_surgical_replacement};
use crate::{
    lexer::Lexer,
    types::{Token, TokenType},
};

const DEFAULT_MULTILINE_INDENT: &str = "\n    ";
const BYPASS_KEYWORD: &str = "bypass";
const BYPASS_TRUE_FRAGMENT: &str = "bypass: true";

/// Target specifier for device operations: base generator, 0-indexed FX position, or name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceTarget<'a> {
    /// Base generator/instrument constructor at slot 0.
    Base,
    /// 0-indexed chained FX position in the chain (`lens.devices`).
    Index(usize),
    /// Method or constructor identifier of the device (e.g. `"delay"`, `".delay"`, `"base"`).
    Name(&'a str),
}

impl From<usize> for DeviceTarget<'_> {
    fn from(idx: usize) -> Self {
        DeviceTarget::Index(idx)
    }
}

impl<'a> From<&'a str> for DeviceTarget<'a> {
    fn from(name: &'a str) -> Self {
        DeviceTarget::Name(name)
    }
}

/// Direct-AST projection of a single chained device call on a track declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainedDeviceLens {
    /// 0-indexed slot position in the track's method chain.
    pub slot_index: usize,
    /// Method name of the device (e.g. `"lpf"`, `"delay"`, `"reverb"`).
    pub method_name: String,
    /// Inner arguments text inside parentheses or braces.
    pub args_text: String,
    /// Exact text of the call including leading dot (e.g. `".delay(time: 3/16)"`).
    pub full_call: String,
    /// Whitespace immediately preceding the leading dot in source.
    pub leading_whitespace: String,
    /// Byte offset where leading whitespace starts in the source text.
    pub leading_ws_start_byte: usize,
    /// Whether the device call currently has `bypass: true` set.
    pub is_bypassed: bool,
    /// Exact byte span of the call (`.method(...)`).
    pub span: ByteSpan,
}

/// Direct-AST projection of a track declaration and its full chained device chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackDeviceChainLens {
    /// Declared track variable name (e.g. `"lead"`).
    pub track_name: String,
    /// Base constructor snippet (e.g. `"Saw(detune: 12.cents)"`).
    pub base_constructor: String,
    /// Exact byte span of the base constructor.
    pub base_span: ByteSpan,
    /// Full declaration statement byte span.
    pub declaration_span: ByteSpan,
    /// Whether the device chain is formatted across multiple lines.
    pub is_multiline: bool,
    /// Ordered chained devices in the track's chain.
    pub devices: Vec<ChainedDeviceLens>,
}

fn find_matching_delimiter(
    tokens: &[Token],
    open_idx: usize,
    open_type: TokenType,
    close_type: TokenType,
) -> Option<usize> {
    let mut depth = 1usize;
    let mut idx = open_idx + 1;
    while idx < tokens.len() {
        if tokens[idx].token_type == open_type {
            depth += 1;
        } else if tokens[idx].token_type == close_type {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        } else if tokens[idx].token_type == TokenType::Eof {
            break;
        }
        idx += 1;
    }
    None
}

/// Extracts the [`TrackDeviceChainLens`] for `track_name` from `.tona` source text.
///
/// # Errors
/// Returns an error string if the source cannot be lexed or `track_name` is not declared.
pub fn extract_track_device_chain(
    source: &str,
    track_name: &str,
) -> Result<TrackDeviceChainLens, String> {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;
    extract_track_device_chain_with_tokens(source, &tokens, track_name)
}

/// Single-pass `O(|tokens|)` index mapping each top-level track identifier to
/// `(decl_start_idx, constructor_idx)` so full-document lens extraction never re-scans `tokens` per track.
#[must_use]
pub fn index_top_level_track_decls(tokens: &[Token]) -> hashbrown::HashMap<&str, (usize, usize)> {
    let mut map = hashbrown::HashMap::new();
    let mut brace_depth = 0usize;
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        match tok.token_type {
            TokenType::LBrace => {
                brace_depth += 1;
            }
            TokenType::RBrace => {
                brace_depth = brace_depth.saturating_sub(1);
            }
            TokenType::Ident
            | TokenType::Synth
            | TokenType::Filter
            | TokenType::Effect
            | TokenType::Sample
            | TokenType::Mod
            | TokenType::Plugin
                if brace_depth == 0 =>
            {
                if let Some(assign_tok) = tokens.get(i + 1)
                    && matches!(assign_tok.token_type, TokenType::Assign | TokenType::Colon)
                {
                    let decl_start_tok = if i > 0
                        && matches!(
                            tokens[i - 1].token_type,
                            TokenType::Synth
                                | TokenType::Effect
                                | TokenType::Filter
                                | TokenType::Sample
                                | TokenType::Mod
                                | TokenType::Plugin
                                | TokenType::Let
                        ) {
                        i - 1
                    } else {
                        i
                    };
                    map.entry(tok.value.as_str())
                        .or_insert((decl_start_tok, i + 2));
                }
            }
            TokenType::Eof => break,
            _ => {}
        }
        i += 1;
    }
    map
}

/// Extracts the [`TrackDeviceChainLens`] for `track_name` in `O(chain_len)` using a prebuilt
/// [`index_top_level_track_decls`] map.
///
/// # Errors
/// Returns an error string if `track_name` is not present in `decl_index` or lacks a constructor.
pub fn extract_track_device_chain_indexed(
    source: &str,
    tokens: &[Token],
    decl_index: &hashbrown::HashMap<&str, (usize, usize)>,
    track_name: &str,
) -> Result<TrackDeviceChainLens, String> {
    let &(decl_start_idx, constructor_idx) = decl_index
        .get(track_name)
        .ok_or_else(|| format!("Track '{track_name}' declaration not found in source"))?;
    build_track_device_chain_from_indices(
        source,
        tokens,
        track_name,
        decl_start_idx,
        constructor_idx,
    )
}

/// Extracts the [`TrackDeviceChainLens`] for `track_name` using pre-tokenized `tokens`.
///
/// # Errors
/// Returns an error string if `track_name` is not declared.
pub fn extract_track_device_chain_with_tokens(
    source: &str,
    tokens: &[Token],
    track_name: &str,
) -> Result<TrackDeviceChainLens, String> {
    let mut brace_depth = 0usize;
    let mut i = 0usize;
    let mut found_decl: Option<(usize, usize)> = None;

    while i < tokens.len() {
        let tok = &tokens[i];
        match tok.token_type {
            TokenType::LBrace => {
                brace_depth += 1;
            }
            TokenType::RBrace => {
                brace_depth = brace_depth.saturating_sub(1);
            }
            TokenType::Ident
            | TokenType::Synth
            | TokenType::Filter
            | TokenType::Effect
            | TokenType::Sample
            | TokenType::Mod
            | TokenType::Plugin
                if brace_depth == 0
                    && tok.value == track_name
                    && !(i > 0
                        && tokens[i - 1].token_type == TokenType::Ident
                        && tokens[i - 1].value.as_str()
                            == super::arrangement_and_fx::KEYWORD_PRESET) =>
            {
                if let Some(assign_tok) = tokens.get(i + 1)
                    && matches!(assign_tok.token_type, TokenType::Assign | TokenType::Colon)
                {
                    let decl_start_tok = if i > 0
                        && matches!(
                            tokens[i - 1].token_type,
                            TokenType::Synth
                                | TokenType::Effect
                                | TokenType::Filter
                                | TokenType::Sample
                                | TokenType::Mod
                                | TokenType::Plugin
                                | TokenType::Let
                        ) {
                        i - 1
                    } else {
                        i
                    };
                    found_decl = Some((decl_start_tok, i + 2));
                    break;
                }
            }
            TokenType::Eof => break,
            _ => {}
        }
        i += 1;
    }

    let (decl_start_idx, constructor_idx) = found_decl
        .ok_or_else(|| format!("Track '{track_name}' declaration not found in source"))?;
    build_track_device_chain_from_indices(
        source,
        tokens,
        track_name,
        decl_start_idx,
        constructor_idx,
    )
}

fn build_track_device_chain_from_indices(
    source: &str,
    tokens: &[Token],
    track_name: &str,
    decl_start_idx: usize,
    constructor_idx: usize,
) -> Result<TrackDeviceChainLens, String> {
    if constructor_idx >= tokens.len() {
        return Err(format!(
            "Track '{track_name}' declaration has missing constructor expression"
        ));
    }

    let constructor_tok = &tokens[constructor_idx];
    let constructor_end_idx = match tokens.get(constructor_idx + 1).map(|t| &t.token_type) {
        Some(&TokenType::LParen) => find_matching_delimiter(
            tokens,
            constructor_idx + 1,
            TokenType::LParen,
            TokenType::RParen,
        )
        .unwrap_or(constructor_idx + 1),
        Some(&TokenType::LBrace) => find_matching_delimiter(
            tokens,
            constructor_idx + 1,
            TokenType::LBrace,
            TokenType::RBrace,
        )
        .unwrap_or(constructor_idx + 1),
        _ => constructor_idx,
    };

    let base_start_byte = constructor_tok.start.offset;
    let base_end_byte = tokens[constructor_end_idx].end.offset;
    let base_constructor = source[base_start_byte..base_end_byte].to_string();

    let base_span = ByteSpan {
        start_byte: base_start_byte,
        end_byte: base_end_byte,
        line: constructor_tok.start.line,
        column: constructor_tok.start.column,
    };

    let mut devices = Vec::new();
    let mut cursor = constructor_end_idx + 1;
    let mut prev_call_end_byte = base_end_byte;
    let mut statement_end_byte = base_end_byte;

    while cursor < tokens.len() {
        if !matches!(tokens[cursor].token_type, TokenType::Dot | TokenType::Pipe) {
            break;
        }

        let dot_tok = &tokens[cursor];
        let method_tok = match tokens.get(cursor + 1) {
            Some(t)
                if matches!(
                    t.token_type,
                    TokenType::Ident
                        | TokenType::Sample
                        | TokenType::Filter
                        | TokenType::Effect
                        | TokenType::Synth
                ) =>
            {
                t
            }
            _ => break,
        };

        let (call_end_idx, inside_args) = match tokens.get(cursor + 2).map(|t| &t.token_type) {
            Some(&TokenType::LParen) => {
                find_matching_delimiter(tokens, cursor + 2, TokenType::LParen, TokenType::RParen)
                    .map(|r| {
                        (
                            r,
                            source[tokens[cursor + 2].end.offset..tokens[r].start.offset]
                                .to_string(),
                        )
                    })
                    .unwrap_or((cursor + 1, String::new()))
            }
            Some(&TokenType::LBrace) => {
                find_matching_delimiter(tokens, cursor + 2, TokenType::LBrace, TokenType::RBrace)
                    .map(|r| {
                        (
                            r,
                            source[tokens[cursor + 2].end.offset..tokens[r].start.offset]
                                .to_string(),
                        )
                    })
                    .unwrap_or((cursor + 1, String::new()))
            }
            _ => (cursor + 1, String::new()),
        };

        let call_start_byte = dot_tok.start.offset;
        let call_end_byte = tokens[call_end_idx].end.offset;
        let full_call = source[call_start_byte..call_end_byte].to_string();
        let leading_whitespace = source[prev_call_end_byte..call_start_byte].to_string();

        let is_bypassed = is_device_bypassed_in_args(&inside_args);
        let slot_index = devices.len();

        devices.push(ChainedDeviceLens {
            slot_index,
            method_name: method_tok.value.to_string(),
            args_text: inside_args,
            full_call,
            leading_whitespace,
            leading_ws_start_byte: prev_call_end_byte,
            is_bypassed,
            span: ByteSpan {
                start_byte: call_start_byte,
                end_byte: call_end_byte,
                line: dot_tok.start.line,
                column: dot_tok.start.column,
            },
        });

        prev_call_end_byte = call_end_byte;
        statement_end_byte = call_end_byte;
        cursor = call_end_idx + 1;
    }

    if cursor < tokens.len() && tokens[cursor].token_type == TokenType::Semicolon {
        statement_end_byte = tokens[cursor].end.offset;
    }

    let decl_tok = &tokens[decl_start_idx];
    let is_multiline = devices.iter().any(|d| d.leading_whitespace.contains('\n'));

    Ok(TrackDeviceChainLens {
        track_name: track_name.to_string(),
        base_constructor,
        base_span,
        declaration_span: ByteSpan {
            start_byte: decl_tok.start.offset,
            end_byte: statement_end_byte,
            line: decl_tok.start.line,
            column: decl_tok.start.column,
        },
        is_multiline,
        devices,
    })
}

/// Returns `true` when `base_constructor` uses brace-body config syntax (`ElectricPiano { ... }`).
#[must_use]
pub fn base_constructor_uses_braces(base_constructor: &str) -> bool {
    let trimmed = base_constructor.trim();
    match (trimmed.find('('), trimmed.find('{')) {
        (Some(p), Some(b)) => b < p,
        (None, Some(_)) => true,
        _ => false,
    }
}

pub(crate) fn extract_constructor_name_and_inner(base_constructor: &str) -> (&str, &str, bool) {
    let trimmed = base_constructor.trim();
    let uses_braces = base_constructor_uses_braces(trimmed);
    if uses_braces {
        if let (Some(open), Some(close)) = (trimmed.find('{'), trimmed.rfind('}'))
            && open < close
        {
            return (
                trimmed[..open].trim(),
                trimmed[open + 1..close].trim(),
                true,
            );
        }
    } else if let (Some(open), Some(close)) = (trimmed.find('('), trimmed.rfind(')'))
        && open < close
    {
        return (
            trimmed[..open].trim(),
            trimmed[open + 1..close].trim(),
            false,
        );
    }
    let name = trimmed
        .find(|c: char| c == '(' || c == '{' || c.is_whitespace())
        .map_or(trimmed, |idx| trimmed[..idx].trim());
    (name, "", uses_braces)
}

pub(crate) fn format_constructor_with_style(name: &str, args: &str, prefer_braces: bool) -> String {
    let trimmed_args = args.trim();
    if prefer_braces && all_top_level_args_are_named(trimmed_args) {
        if trimmed_args.is_empty() {
            format!("{name} {{}}")
        } else {
            format!("{name} {{ {trimmed_args} }}")
        }
    } else {
        format!("{name}({trimmed_args})")
    }
}

pub(crate) fn all_top_level_args_are_named(args: &str) -> bool {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return true;
    }
    split_top_level_arguments(trimmed)
        .into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .all(|part| {
            crate::lens::track_stems::params_sample_surgical::split_named_call_arg(part).is_some()
        })
}

/// Returns `true` when `base_constructor` (`PolySynth(..., bypass: true)` or `ElectricPiano { ..., bypass: true }`) has `bypass: true`.
#[must_use]
pub fn is_base_constructor_bypassed(base_constructor: &str) -> bool {
    let (_, inner, _) = extract_constructor_name_and_inner(base_constructor);
    is_device_bypassed_in_args(inner)
}

fn is_device_bypassed_in_args(args: &str) -> bool {
    for part in split_top_level_arguments(args) {
        let trimmed = part.trim();
        if let Some((k, v)) =
            crate::lens::track_stems::params_sample_surgical::split_named_call_arg(trimmed)
            && k.trim().eq_ignore_ascii_case(BYPASS_KEYWORD)
        {
            return v.trim().eq_ignore_ascii_case("true") || v.trim() == "1" || v.trim() == "1.0";
        }
        if trimmed.starts_with(BYPASS_KEYWORD) {
            let lower = trimmed.to_ascii_lowercase();
            if lower.contains("true") {
                return true;
            }
        }
    }
    false
}

fn split_top_level_arguments(args: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut in_string = false;
    let mut prev_backslash = false;

    for (idx, ch) in args.char_indices() {
        if in_string {
            if ch == '"' && !prev_backslash {
                in_string = false;
            }
            prev_backslash = ch == '\\' && !prev_backslash;
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            ',' | ';' | '\n' if paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 => {
                parts.push(&args[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    if start <= args.len() {
        parts.push(&args[start..]);
    }
    parts
}

fn resolve_target_slot(
    devices: &[ChainedDeviceLens],
    target: DeviceTarget<'_>,
) -> Result<usize, String> {
    match target {
        DeviceTarget::Base => Err(String::from(
            "Base generator constructor is not a removable chained FX slot",
        )),
        DeviceTarget::Index(idx) => {
            if idx < devices.len() {
                Ok(idx)
            } else {
                Err(format!(
                    "Device slot index {idx} out of bounds (chain length {})",
                    devices.len()
                ))
            }
        }
        DeviceTarget::Name(name) => {
            let clean_name = name.trim().trim_start_matches('.');
            let target_canon = canonical_fx_chain_method(clean_name);
            devices
                .iter()
                .position(|d| {
                    d.method_name.eq_ignore_ascii_case(clean_name)
                        || (!target_canon.is_empty()
                            && canonical_fx_chain_method(&d.method_name) == target_canon)
                })
                .ok_or_else(|| format!("Device '{clean_name}' not found in track device chain"))
        }
    }
}

/// Inserts a new `.device(...)` call into `track_name`'s device chain at `slot_index`.
///
/// # Errors
/// Returns an error if the track declaration cannot be located in `source`.
pub fn insert_device_in_chain(
    source: &str,
    track_name: &str,
    device_call: &str,
    slot_index: usize,
) -> Result<SurgicalEditResult, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    let trimmed = device_call.trim();
    let formatted_call = if trimmed.starts_with('.') {
        trimmed.to_string()
    } else {
        format!(".{trimmed}")
    };

    if lens.devices.is_empty() {
        let insert_offset = lens.base_span.end_byte;
        let direct = apply_surgical_replacement(
            source,
            insert_offset,
            insert_offset,
            formatted_call.clone(),
        )?;
        if direct.diagnostics.is_empty() {
            return Ok(direct);
        }
        if let Some(open_b) = lens.base_constructor.find('{')
            && let Some(close_b) = lens.base_constructor.rfind('}')
            && open_b < close_b
        {
            let ctor_name = lens.base_constructor[..open_b].trim();
            let ctor_args = lens.base_constructor[open_b + 1..close_b].trim();
            let normalized = format!("{track_name} = {ctor_name}({ctor_args}){formatted_call}");
            return apply_surgical_replacement(
                source,
                lens.declaration_span.start_byte,
                lens.base_span.end_byte,
                normalized,
            );
        }
        return Ok(direct);
    }

    if lens.is_multiline {
        let indent = lens
            .devices
            .first()
            .and_then(|d| {
                if d.leading_whitespace.contains('\n') {
                    Some(d.leading_whitespace.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| DEFAULT_MULTILINE_INDENT.to_string());

        if slot_index >= lens.devices.len() {
            let Some(last_dev) = lens.devices.last() else {
                return Err(format!("Track '{track_name}' has no devices"));
            };
            let insert_offset = last_dev.span.end_byte;
            let replacement = format!("{indent}{formatted_call}");
            apply_surgical_replacement(source, insert_offset, insert_offset, replacement)
        } else {
            let target_dev = &lens.devices[slot_index];
            let insert_offset = target_dev.span.start_byte;
            let replacement = format!("{formatted_call}{indent}");
            apply_surgical_replacement(source, insert_offset, insert_offset, replacement)
        }
    } else if slot_index >= lens.devices.len() {
        let Some(last_dev) = lens.devices.last() else {
            return Err(format!("Track '{track_name}' has no devices"));
        };
        let insert_offset = last_dev.span.end_byte;
        apply_surgical_replacement(source, insert_offset, insert_offset, formatted_call)
    } else {
        let target_dev = &lens.devices[slot_index];
        let insert_offset = target_dev.span.start_byte;
        apply_surgical_replacement(source, insert_offset, insert_offset, formatted_call)
    }
}

/// Removes a device call from `track_name`'s chain cleanly with zero orphan declarations.
///
/// # Errors
/// Returns an error if the track or target device is not found.
pub fn remove_device_from_chain<'a, T: Into<DeviceTarget<'a>>>(
    source: &str,
    track_name: &str,
    target: T,
) -> Result<SurgicalEditResult, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    let slot = resolve_target_slot(&lens.devices, target.into())?;
    let target_dev = &lens.devices[slot];

    let (start_byte, end_byte) =
        if lens.is_multiline && target_dev.leading_whitespace.contains('\n') {
            (target_dev.leading_ws_start_byte, target_dev.span.end_byte)
        } else {
            (target_dev.span.start_byte, target_dev.span.end_byte)
        };

    apply_surgical_replacement(source, start_byte, end_byte, String::new())
}

/// Moves a device from `old_index` to `new_index` in `track_name`'s device chain
/// (supporting both `.device(...)` method chains and `>` pipe routing chains).
///
/// # Errors
/// Returns an error if `old_index` is out of bounds or track is not found.
pub fn reorder_device_in_chain(
    source: &str,
    track_name: &str,
    old_index: usize,
    new_index: usize,
) -> Result<SurgicalEditResult, String> {
    match extract_track_device_chain(source, track_name) {
        Ok(lens) if !lens.devices.is_empty() => {
            if old_index >= lens.devices.len() {
                return Err(format!(
                    "Device old_index {old_index} out of bounds (chain length {})",
                    lens.devices.len()
                ));
            }

            let clamped_new = new_index.min(lens.devices.len().saturating_sub(1));
            if old_index == clamped_new {
                return apply_surgical_replacement(source, 0, 0, String::new());
            }

            let mut reordered = lens.devices.clone();
            let dev = reordered.remove(old_index);
            reordered.insert(clamped_new, dev);

            let first_dev = lens
                .devices
                .first()
                .ok_or_else(|| String::from("Device chain is empty"))?;
            let last_dev = lens
                .devices
                .last()
                .ok_or_else(|| String::from("Device chain is empty"))?;
            let chain_start = first_dev.span.start_byte;
            let chain_end = last_dev.span.end_byte;

            let mut new_chain_text = String::new();
            for (i, d) in reordered.iter().enumerate() {
                if lens.is_multiline && i > 0 {
                    let indent = if d.leading_whitespace.contains('\n') {
                        &d.leading_whitespace
                    } else {
                        DEFAULT_MULTILINE_INDENT
                    };
                    new_chain_text.push_str(indent);
                }
                new_chain_text.push_str(&d.full_call);
            }

            return apply_surgical_replacement(source, chain_start, chain_end, new_chain_text);
        }
        Ok(_) => {}
        Err(err) => {
            tracing::debug!(track = %track_name, error = %err, "Method-chain reorder skipped; attempting pipe-chain reorder");
        }
    }

    reorder_device_in_pipe_chain_by_index(source, track_name, old_index, new_index)
}

fn reorder_device_in_pipe_chain_by_index(
    source: &str,
    track_name: &str,
    old_index: usize,
    new_index: usize,
) -> Result<SurgicalEditResult, String> {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;
    let (_, instruments) = super::arrangement_and_fx::extract_sections_and_routing(source, &tokens);
    let inst = instruments
        .iter()
        .find(|i| i.instrument_id == track_name)
        .or_else(|| match track_name.parse::<usize>() {
            Ok(idx1) => idx1.checked_sub(1).and_then(|idx0| instruments.get(idx0)),
            Err(err) => {
                tracing::trace!(track_name, error = %err, "Track name is symbolic, not 1-based index");
                None
            }
        })
        .ok_or_else(|| format!("Track '{track_name}' declaration not found in source"))?;

    if old_index >= inst.effects.len() {
        return Err(format!(
            "Device old_index {old_index} out of bounds (chain length {})",
            inst.effects.len()
        ));
    }

    let clamped_new = new_index.min(inst.effects.len().saturating_sub(1));
    if old_index == clamped_new {
        return apply_surgical_replacement(source, 0, 0, String::new());
    }

    let mut reordered = inst.effects.clone();
    let moved = reordered.remove(old_index);
    reordered.insert(clamped_new, moved);

    let first_span = &inst
        .effects
        .first()
        .ok_or_else(|| String::from("Device chain is empty"))?
        .hop_span;
    let last_span = &inst
        .effects
        .last()
        .ok_or_else(|| String::from("Device chain is empty"))?
        .hop_span;

    let mut new_chain_text = String::new();
    for (i, fx) in reordered.iter().enumerate() {
        if i > 0 {
            let prev_end = inst.effects[i - 1].hop_span.end_byte;
            let next_start = inst.effects[i].hop_span.start_byte;
            if prev_end <= next_start
                && let Some(sep) = source.get(prev_end..next_start)
            {
                new_chain_text.push_str(sep);
            }
        }
        if let Some(hop_text) = source.get(fx.hop_span.start_byte..fx.hop_span.end_byte) {
            new_chain_text.push_str(hop_text);
        }
    }

    apply_surgical_replacement(
        source,
        first_span.start_byte,
        last_span.end_byte,
        new_chain_text,
    )
}

/// Toggles the `bypass: true` parameter on the slot-0 generator or a chained FX device in `track_name`.
///
/// # Errors
/// Returns an error if the track or target device is not found.
pub fn toggle_device_bypass<'a, T: Into<DeviceTarget<'a>>>(
    source: &str,
    track_name: &str,
    target: T,
    bypass: bool,
) -> Result<SurgicalEditResult, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    let target_spec = target.into();
    let (base_name, base_inner, uses_braces) =
        extract_constructor_name_and_inner(&lens.base_constructor);

    let targets_base = match target_spec {
        DeviceTarget::Base => true,
        DeviceTarget::Index(_) => false,
        DeviceTarget::Name(raw_name) => {
            let trimmed = raw_name.trim();
            let explicit_dot = trimmed.starts_with('.');
            let clean = trimmed.trim_start_matches('.');
            !explicit_dot
                && (clean.eq_ignore_ascii_case("base")
                    || clean.eq_ignore_ascii_case("instrument")
                    || clean.eq_ignore_ascii_case("constructor")
                    || (base_name.eq_ignore_ascii_case(clean)
                        && resolve_target_slot(&lens.devices, DeviceTarget::Name(clean)).is_err()))
        }
    };

    if targets_base {
        let new_args = if bypass {
            build_bypassed_args(base_inner)
        } else {
            remove_bypass_param(base_inner)
        };
        let replacement = format_constructor_with_style(base_name, &new_args, uses_braces);
        return apply_surgical_replacement(
            source,
            lens.base_span.start_byte,
            lens.base_span.end_byte,
            replacement,
        );
    }

    let slot = resolve_target_slot(&lens.devices, target_spec)?;
    let target_dev = &lens.devices[slot];

    let new_args = if bypass {
        build_bypassed_args(&target_dev.args_text)
    } else {
        remove_bypass_param(&target_dev.args_text)
    };

    let dev_uses_braces = base_constructor_uses_braces(&target_dev.full_call);
    let new_device_call = format!(
        ".{}",
        format_constructor_with_style(&target_dev.method_name, &new_args, dev_uses_braces)
    );
    apply_surgical_replacement(
        source,
        target_dev.span.start_byte,
        target_dev.span.end_byte,
        new_device_call,
    )
}

/// Toggles `bypass: true` using UI studio `slot_index` conventions (`slot 0` = generator on
/// instrument/drum/sampler tracks; `slot > 0` = chained FX `slot - 1`, or `slot` on `Bus` tracks).
///
/// # Errors
/// Returns an error if the track or target device slot is not found.
pub fn toggle_device_bypass_at_studio_slot(
    source: &str,
    track_name: &str,
    slot_index: usize,
    device_type: Option<&str>,
    bypass: bool,
) -> Result<SurgicalEditResult, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    let (base_name, _, _) = extract_constructor_name_and_inner(&lens.base_constructor);
    let has_leading_gen = !base_name.eq_ignore_ascii_case("bus");

    if slot_index == 0 && (has_leading_gen || lens.devices.is_empty()) {
        return toggle_device_bypass(source, track_name, DeviceTarget::Base, bypass);
    }

    let fx_slot = if has_leading_gen {
        slot_index.saturating_sub(1)
    } else {
        slot_index
    };
    if fx_slot < lens.devices.len() {
        return toggle_device_bypass(source, track_name, DeviceTarget::Index(fx_slot), bypass);
    }
    if let Some(dt) = device_type.map(str::trim).filter(|s| !s.is_empty()) {
        return toggle_device_bypass(source, track_name, DeviceTarget::Name(dt), bypass);
    }
    Err(format!(
        "Device slot {slot_index} out of bounds on track '{track_name}' (FX count {})",
        lens.devices.len()
    ))
}

fn build_bypassed_args(args: &str) -> String {
    let parts = split_top_level_arguments(args);
    let mut non_bypass_parts = Vec::new();

    for p in parts {
        let trimmed = p.trim();
        if trimmed.is_empty() || trimmed.starts_with(BYPASS_KEYWORD) {
            continue;
        }
        non_bypass_parts.push(trimmed);
    }

    non_bypass_parts.push(BYPASS_TRUE_FRAGMENT);
    non_bypass_parts.join(", ")
}

fn remove_bypass_param(args: &str) -> String {
    let parts = split_top_level_arguments(args);
    let mut remaining = Vec::new();

    for p in parts {
        let trimmed = p.trim();
        if trimmed.is_empty() || trimmed.starts_with(BYPASS_KEYWORD) {
            continue;
        }
        remaining.push(trimmed);
    }

    remaining.join(", ")
}

/// Metadata for a single input parameter on an `audio_engine` DSP module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleParameterSpec {
    /// Canonical or musical alias parameter name.
    pub name: String,
    /// Default numeric value.
    pub default_value: f32,
    /// Minimum numeric value.
    pub min_value: f32,
    /// Maximum numeric value.
    pub max_value: f32,
    /// Inferred unit label (`"hz"`, `"ms"`, `"db"`, `""`).
    pub unit: String,
    /// Registered musical parameter aliases from `ModuleRegistry` (`e.g. ["drive", "saturation"]` for `timbre`, `["room", "size"]` for `decay`).
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Accepted tag labels for enum parameters (without leading `#`), in engine index order.
    #[serde(default)]
    pub enum_tags: Vec<String>,
    /// Whether this parameter is a boolean switch (`0.0`/`1.0` integer or bypass flag).
    #[serde(default)]
    pub is_bool: bool,
    /// Whether this parameter is a file/asset path input port (`DataType::Asset`).
    #[serde(default)]
    pub is_path: bool,
}

/// Catalog entry for one of the 157 registered `audio_engine` DSP modules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleCatalogEntry {
    /// Canonical module name (`"PolySynth"`, `"LadderFilter"`, `"StudioReverb"`).
    pub canonical_name: String,
    /// High-level studio category (`"Synth"`, `"Drum"`, `"Filter"`, `"Effect"`, `"Dynamics"`, `"Modulator"`, `"Mastering"`, `"Utility"`).
    pub category: String,
    /// Human-readable description from `ModuleRegistry`.
    pub description: String,
    /// Accepted shorthand aliases in `Tona`.
    pub aliases: Vec<String>,
    /// Input parameter specifications.
    pub parameters: Vec<ModuleParameterSpec>,
    /// Primary macro controls exposed to touch/hardware device strips in order of priority.
    #[serde(default)]
    pub macro_parameters: Vec<String>,
}

mod catalog;
pub(crate) use catalog::classify_module_category;
#[cfg(test)]
use catalog::clean_catalog_description;
pub use catalog::{
    canonical_fx_chain_method, canonical_fx_constructor_name, get_module_library_catalog,
};

/// Canonical user performance `macro` descriptor (`SPEC.md` §11):
/// `macro <name> = <value> { <target>: <min>..<max>, ... }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserMacroSpec {
    /// Macro identifier (e.g. `"energy"`).
    pub name: String,
    /// Normalized knob value in `[0.0, 1.0]`.
    pub value: f64,
    /// Target parameter mappings `(target_path, min_expr, max_expr)`.
    pub mappings: Vec<(String, String, String)>,
}

/// Extracts all single-line and multi-line `macro <name> = <val> { ... }` definitions from `source` via the AST.
#[must_use]
pub fn extract_user_macros_from_source(source: &str) -> Vec<UserMacroSpec> {
    super::modulators::extract_user_macros_ast(source)
}

/// Inserts or updates a single-line or multi-line `macro <name> = <val> { ... }` declaration in `source`.
///
/// # Errors
/// Returns an error if the macro name is invalid.
pub fn upsert_user_macro_in_source(source: &str, spec: &UserMacroSpec) -> Result<String, String> {
    super::modulators::upsert_user_macro_ast(source, spec)
}

/// Renames an existing user `macro <old_name>` declaration in `source`, preserving single/multi-line formatting.
///
/// # Errors
/// Returns an error if `new_name` is invalid or `old_name` is not declared.
pub fn rename_user_macro_in_source(
    source: &str,
    old_name: &str,
    new_name: &str,
) -> Result<String, String> {
    super::modulators::rename_user_macro_ast(source, old_name, new_name)
}

/// Surgically removes a single-line or multi-line `macro <name> = ... { ... }` declaration from `source`.
///
/// # Errors
/// Returns an error if `name` is empty.
pub fn remove_user_macro_from_source(source: &str, name: &str) -> Result<String, String> {
    super::modulators::remove_user_macro_ast(source, name)
}

#[cfg(test)]
mod tests;
