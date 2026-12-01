//! AST lenses and surgical mutator for sidechain routing (`kick > bass.compress.sidechain`).
//!
//! Provides bidirectional lenses to extract and surgically mutate cross-track sidechain
//! routing configurations for keyed devices such as `compress` and `gate`.
//! Supports both pipe-style routing (`kick > bass.compress.sidechain`) and
//! argument-style parameters (`.compress(..., sidechain: kick)`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{SurgicalEditResult, apply_surgical_replacement};
use crate::{
    ast::{Expression, Statement},
    parse_script,
};

/// Normalizes and checks whether device name `found` matches `expected` (including UI display
/// module names like `"Compressor"` -> `"compress"` and `"NoiseGate"` -> `"gate"`).
fn matches_device(found: &str, expected: &str) -> bool {
    let f = found.trim().trim_start_matches('.').to_ascii_lowercase();
    let e = expected.trim().trim_start_matches('.').to_ascii_lowercase();
    if f == e {
        return true;
    }
    let f_canon = super::devices::canonical_fx_chain_method(&f);
    let e_canon = super::devices::canonical_fx_chain_method(&e);
    if !f_canon.is_empty() && f_canon == e_canon {
        return true;
    }
    match e.as_str() {
        "compress" | "compressor" | "comp" => {
            matches!(f.as_str(), "compress" | "compressor" | "comp")
        }
        "gate" | "noise_gate" | "noisegate" => {
            matches!(f.as_str(), "gate" | "noise_gate" | "noisegate")
        }
        _ => false,
    }
}

/// Resolves a UI display module name or alias (e.g. `"Compressor"`, `"compressor"`, `"NoiseGate"`)
/// to `target_track`'s actual [`super::devices::ChainedDeviceLens::method_name`] in `source`,
/// falling back to [`super::devices::canonical_fx_chain_method`].
fn resolve_target_device_method_name(
    source: &str,
    target_track: &str,
    target_device: &str,
) -> String {
    let clean = target_device.trim().trim_start_matches('.');
    if let Some(chain) = match super::devices::extract_track_device_chain(source, target_track) {
        Ok(c) => Some(c),
        Err(err) => {
            tracing::trace!(track = %target_track, error = %err, "Device chain unavailable for sidechain resolution");
            None
        }
    } && let Some(dev) = chain.devices.iter().find(|d| {
        d.method_name.eq_ignore_ascii_case(clean) || matches_device(&d.method_name, clean)
    }) {
        return dev.method_name.clone();
    }
    let canon = super::devices::canonical_fx_chain_method(clean);
    if canon.is_empty() {
        clean.to_ascii_lowercase()
    } else {
        canon
    }
}

/// Returns `true` if `prop` designates a sidechain detector port.
fn is_sidechain_port(prop: &str) -> bool {
    let lower = prop.to_ascii_lowercase();
    lower == "sidechain" || lower == "sc"
}

/// Extracts a `sidechain: <source>` or `sc: <source>` argument directly from a device's inner `args_text` in $O(1)$.
#[must_use]
pub fn extract_sidechain_from_args_text(args_text: &str) -> Option<String> {
    if !args_text.contains(':') {
        return None;
    }
    for arg_part in args_text.split(',') {
        let arg_trimmed = arg_part.trim();
        if let Some((key, val)) = arg_trimmed.split_once(':')
            && is_sidechain_port(key.trim())
        {
            let clean_val = val.trim().trim_matches('"').trim_matches('\'');
            if !clean_val.is_empty() {
                return Some(clean_val.to_string());
            }
        }
    }
    None
}

/// Scans `source` in a single pass to collect all pipe-style sidechain routes `(target_track, target_device, source_track)`.
#[must_use]
pub fn extract_all_pipe_sidechain_routes(source: &str) -> Vec<(String, String, String)> {
    if !source.contains('>')
        || (!source.contains("sidechain")
            && !source.contains("sc")
            && !source.contains("SIDECHAIN")
            && !source.contains("SC"))
    {
        return Vec::new();
    }
    let mut routes = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") || !trimmed.contains('>') {
            continue;
        }
        let mut prev_hop: Option<&str> = None;
        for raw_hop in trimmed.split('>') {
            let hop = raw_hop.trim();
            if let Some(src_raw) = prev_hop {
                let src_part = src_raw
                    .trim()
                    .trim_end_matches('-')
                    .trim()
                    .trim_start_matches("let ")
                    .trim();
                let dst_part = hop.trim_end_matches(';').trim();
                let mut parts = dst_part.split('.');
                if let (Some(track), Some(dev), Some(port)) =
                    (parts.next(), parts.next(), parts.next())
                    && is_sidechain_port(port)
                {
                    routes.push((track.to_string(), dev.to_string(), src_part.to_string()));
                }
            }
            prev_hop = Some(hop);
        }
    }
    routes
}

/// Looks up a pre-extracted pipe sidechain route matching `(target_track, target_device)`.
#[must_use]
pub fn match_pipe_sidechain_route(
    pipe_routes: &[(String, String, String)],
    target_track: &str,
    target_device: &str,
) -> Option<String> {
    pipe_routes
        .iter()
        .find(|(track, dev, _)| {
            track.eq_ignore_ascii_case(target_track) && matches_device(dev, target_device)
        })
        .map(|(_, _, src)| src.clone())
}

/// Extracts the sidechain trigger source identifier targeting `target_track`'s `target_device`.
///
/// Inspects `source` for either:
/// 1. Pipe-style routing: `kick > bass.compress.sidechain`
/// 2. Argument-style routing: `.compress(..., sidechain: kick)`
#[must_use]
pub fn extract_sidechain_source(
    source: &str,
    target_track: &str,
    target_device: &str,
) -> Option<String> {
    if !source.contains("sidechain")
        && !source.contains("sc")
        && !source.contains("SIDECHAIN")
        && !source.contains("SC")
    {
        return None;
    }

    // 1. Inspect pipe-style routing via single-pass helper
    let pipe_routes = extract_all_pipe_sidechain_routes(source);
    if let Some(src) = match_pipe_sidechain_route(&pipe_routes, target_track, target_device) {
        return Some(src);
    }

    // 2. Inspect argument-style routing in target track's method chain
    extract_arg_sidechain_source(source, target_track, target_device)
}

/// Helper to extract argument-style `sidechain: source` from `target_track`.
fn extract_arg_sidechain_source(
    source: &str,
    target_track: &str,
    target_device: &str,
) -> Option<String> {
    let resolved_method = resolve_target_device_method_name(source, target_track, target_device);
    let call_prefix = format!(".{}", resolved_method.to_ascii_lowercase());
    let mut in_target_track = false;

    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }

        let stripped = trimmed.strip_prefix("let ").unwrap_or(trimmed).trim();
        if let Some((lhs, _)) = stripped.split_once('=') {
            let ident = lhs.trim().trim_end_matches(':').trim();
            in_target_track = ident.eq_ignore_ascii_case(target_track);
        }

        if in_target_track
            && trimmed.to_ascii_lowercase().contains(&call_prefix)
            && let Some(open_idx) = trimmed.find('(')
            && let Some(close_idx) = trimmed.rfind(')')
            && open_idx < close_idx
            && let Some(sc) = extract_sidechain_from_args_text(&trimmed[open_idx + 1..close_idx])
        {
            return Some(sc);
        }

        if trimmed.ends_with(';') {
            in_target_track = false;
        }
    }

    None
}

/// Lists all declared tracks available as sidechain trigger sources other than `current_track`.
#[must_use]
pub fn list_available_sidechain_sources(source: &str, current_track: &str) -> Vec<String> {
    let parsed = match parse_script(source) {
        Ok(prog) => Some(prog),
        Err(diags) => {
            tracing::debug!(
                error_count = diags.len(),
                "Sidechain source discovery fell back to line scan"
            );
            None
        }
    };
    list_available_sidechain_sources_with_ast(source, parsed.as_ref(), current_track)
}

/// Lists all declared tracks available as sidechain trigger sources using an optional pre-parsed [`crate::types::ast::Program`].
#[must_use]
pub fn list_available_sidechain_sources_with_ast(
    source: &str,
    ast: Option<&crate::types::ast::Program>,
    current_track: &str,
) -> Vec<String> {
    let mut tracks = Vec::new();

    if let Some(prog) = ast {
        for stmt in &prog.body {
            match stmt {
                Statement::Declaration { name, .. } | Statement::SynthDef { name, .. } => {
                    add_candidate_track(&mut tracks, name, current_track);
                }
                Statement::Assignment {
                    target: Expression::Identifier { name, .. },
                    ..
                } => {
                    add_candidate_track(&mut tracks, name.as_str(), current_track);
                }
                _ => {}
            }
        }
    }

    for raw_line in source.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("//") || trimmed.is_empty() {
            continue;
        }
        let stripped = trimmed.strip_prefix("let ").unwrap_or(trimmed).trim();
        if let Some((lhs, _)) = stripped.split_once('=') {
            let ident = lhs.trim().trim_end_matches(':').trim();
            add_candidate_track(&mut tracks, ident, current_track);
        } else if let Some(rest) = stripped
            .strip_prefix("synth ")
            .or_else(|| stripped.strip_prefix("effect "))
            .or_else(|| stripped.strip_prefix("sample "))
            && let Some((ident, _)) = rest.split_once(':')
        {
            add_candidate_track(&mut tracks, ident.trim(), current_track);
        }
    }

    tracks
}

fn add_candidate_track(tracks: &mut Vec<String>, name: &str, current_track: &str) {
    let clean = name.trim();
    if clean.is_empty()
        || clean.eq_ignore_ascii_case(current_track)
        || is_reserved_identifier(clean)
        || clean.contains(' ')
        || clean.contains('.')
        || clean.contains('(')
        || tracks
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(clean))
    {
        return;
    }
    tracks.push(clean.to_string());
}

fn is_reserved_identifier(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "bpm"
            | "root"
            | "scale"
            | "meter"
            | "mastering"
            | "master"
            | "out"
            | "mix"
            | "song"
            | "live"
    )
}

/// Locates byte span `(start_byte, end_byte, has_semicolon)` of an existing pipe routing line.
fn locate_pipe_routing_line(
    source: &str,
    target_track: &str,
    target_device: &str,
) -> Option<(usize, usize, bool)> {
    let mut byte_offset = 0usize;
    for line in source.split_inclusive('\n') {
        let line_start = byte_offset;
        let line_end = line_start + line.len();
        byte_offset = line_end;

        let trimmed = line.trim();
        if trimmed.starts_with("//") || !trimmed.contains('>') {
            continue;
        }

        let hops: Vec<&str> = trimmed.split('>').map(str::trim).collect();
        if hops.len() < 2 {
            continue;
        }

        for i in 0..hops.len() - 1 {
            let dst_part = hops[i + 1].trim().trim_end_matches(';').trim();
            let parts: Vec<&str> = dst_part.split('.').collect();
            if parts.len() >= 3 {
                let track = parts[0];
                let dev = parts[1];
                let port = parts[2];
                if track.eq_ignore_ascii_case(target_track)
                    && matches_device(dev, target_device)
                    && is_sidechain_port(port)
                {
                    let has_semi = trimmed.ends_with(';');
                    return Some((line_start, line_end, has_semi));
                }
            }
        }
    }
    None
}

/// Locates byte span `(arg_start, arg_end, remove_start, remove_end)` of argument-style sidechain.
fn locate_arg_routing_span(
    source: &str,
    target_track: &str,
    target_device: &str,
) -> Option<(usize, usize, usize, usize)> {
    let resolved_method = resolve_target_device_method_name(source, target_track, target_device);
    let call_needle = format!(".{}", resolved_method.to_ascii_lowercase());
    let mut in_track = false;
    let mut current_offset = 0usize;

    for line in source.split_inclusive('\n') {
        let line_start = current_offset;
        current_offset += line.len();

        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }

        let stripped = trimmed.strip_prefix("let ").unwrap_or(trimmed).trim();
        if let Some((lhs, _)) = stripped.split_once('=') {
            let ident = lhs.trim().trim_end_matches(':').trim();
            in_track = ident.eq_ignore_ascii_case(target_track);
        }

        if in_track
            && line.to_ascii_lowercase().contains(&call_needle)
            && let Some(open_rel) = line.find('(')
            && let Some(close_rel) = line.rfind(')')
            && open_rel < close_rel
        {
            let inside = &line[open_rel + 1..close_rel];
            if let Some(sc_pos) = inside.find("sidechain:").or_else(|| inside.find("sc:")) {
                let arg_start = line_start + open_rel + 1 + sc_pos;
                let rest = &inside[sc_pos..];
                let arg_val_len = rest.find(',').unwrap_or(rest.len());
                let arg_end = arg_start + arg_val_len;

                let mut rem_start = arg_start;
                let mut rem_end = arg_end;
                let before = &inside[..sc_pos];
                if let Some(comma_before) = before.rfind(',') {
                    rem_start = line_start + open_rel + 1 + comma_before;
                } else if rest[arg_val_len..].starts_with(',') {
                    let after_comma = rest[arg_val_len + 1..].trim_start();
                    let comma_and_ws = rest[arg_val_len..].len() - after_comma.len();
                    rem_end = arg_end + comma_and_ws;
                }

                return Some((arg_start, arg_end, rem_start, rem_end));
            }
        }

        if trimmed.ends_with(';') {
            in_track = false;
        }
    }

    None
}

/// Locates byte insertion offset directly following `target_track`'s declaration statement.
fn locate_track_declaration_end(source: &str, target_track: &str) -> Result<usize, String> {
    match super::devices::extract_track_device_chain(source, target_track) {
        Ok(lens) => {
            let decl_end = lens.declaration_span.end_byte;
            if let Some(nl) = source[decl_end..].find('\n') {
                return Ok(decl_end + nl + 1);
            }
            return Ok(source.len());
        }
        Err(err) => {
            tracing::debug!(track = %target_track, error = %err, "Declaration end fallback to line scan");
        }
    }

    let mut in_track = false;
    let mut current_offset = 0usize;

    for line in source.split_inclusive('\n') {
        current_offset += line.len();

        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }

        let stripped = trimmed.strip_prefix("let ").unwrap_or(trimmed).trim();
        if let Some((lhs, _)) = stripped.split_once('=') {
            let ident = lhs.trim().trim_end_matches(':').trim();
            if ident.eq_ignore_ascii_case(target_track) {
                in_track = true;
            }
        }

        if in_track && (trimmed.ends_with(';') || !line.trim_end().ends_with('\\')) {
            return Ok(current_offset);
        }
    }

    Err(format!("Target track '{target_track}' not found in source"))
}

/// Surgically sets, updates, or clears the sidechain routing for `target_track`'s `target_device`.
///
/// - If `sidechain_source` is `Some("kick")`: updates existing routing or inserts a new
///   `kick -> target_track.target_device.sidechain` routing statement.
/// - If `sidechain_source` is `None`: surgically removes existing pipe or argument routing.
/// - Validates through `compile` and returns a [`SurgicalEditResult`].
///
/// # Errors
/// Returns an error string if `target_track` is not found when inserting a fresh routing,
/// or if byte replacement boundaries are invalid.
pub fn set_sidechain_source(
    source: &str,
    target_track: &str,
    target_device: &str,
    sidechain_source: Option<&str>,
) -> Result<SurgicalEditResult, String> {
    let resolved_device = resolve_target_device_method_name(source, target_track, target_device);

    // 1. Check existing pipe-style routing
    if let Some((pipe_start, pipe_end, has_semi)) =
        locate_pipe_routing_line(source, target_track, &resolved_device)
    {
        return match sidechain_source {
            Some(new_src) => {
                let semi_str = if has_semi { ";" } else { "" };
                let replacement =
                    format!("{new_src} -> {target_track}.{resolved_device}.sidechain{semi_str}\n");
                apply_surgical_replacement(source, pipe_start, pipe_end, replacement)
            }
            None => apply_surgical_replacement(source, pipe_start, pipe_end, String::new()),
        };
    }

    // 2. Check existing argument-style routing
    if let Some((arg_start, arg_end, rem_start, rem_end)) =
        locate_arg_routing_span(source, target_track, &resolved_device)
    {
        return match sidechain_source {
            Some(new_src) => {
                let replacement = format!("sidechain: {new_src}");
                apply_surgical_replacement(source, arg_start, arg_end, replacement)
            }
            None => apply_surgical_replacement(source, rem_start, rem_end, String::new()),
        };
    }

    // 3. If the target device exists as a chained `.method(...)` call, inject `sidechain: <src>` canonically inside its parens.
    if let Some(new_src) = sidechain_source {
        match crate::lens::devices::extract_track_device_chain(source, target_track) {
            Ok(chain) => {
                if let Some(dev) = chain
                    .devices
                    .iter()
                    .find(|d| d.method_name.eq_ignore_ascii_case(&resolved_device))
                    && dev.span.end_byte > dev.span.start_byte
                    && source.as_bytes().get(dev.span.end_byte - 1) == Some(&b')')
                {
                    let close_paren = dev.span.end_byte - 1;
                    let replacement = if dev.args_text.trim().is_empty() {
                        format!("sidechain: {new_src}")
                    } else {
                        format!(", sidechain: {new_src}")
                    };
                    return apply_surgical_replacement(
                        source,
                        close_paren,
                        close_paren,
                        replacement,
                    );
                }
            }
            Err(err) => {
                tracing::debug!(
                    track = target_track,
                    error = %err,
                    "Skipped chained sidechain injection lookup"
                );
            }
        }
    }

    // 4. Fallback: insert standalone pipe routing if requested, or no-op if clearing.
    match sidechain_source {
        Some(new_src) => {
            let insert_offset = locate_track_declaration_end(source, target_track)?;
            let replacement = format!("{new_src} -> {target_track}.{resolved_device}.sidechain\n");
            apply_surgical_replacement(source, insert_offset, insert_offset, replacement)
        }
        None => apply_surgical_replacement(source, 0, 0, String::new()),
    }
}
