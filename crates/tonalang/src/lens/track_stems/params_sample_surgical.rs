//! Surgical Chain-Preserving Helpers for `Sample(...)`, `.slice(...)`, Filter, Section Steps,
//! and `VideoOut(...)` Declarations.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    ScopedStatement, StatementMergeKey,
    params::unwrap_surgical_or_source,
    params_sample::{
        SampleChopParamsUpdate, format_sample_slice_invocation, normalize_sample_filter_method,
    },
};
use crate::{
    lens::devices::{ChainedDeviceLens, extract_track_device_chain},
    lexer::Lexer,
    types::TokenType,
};

/// Splits comma-separated call arguments at depth 0, preserving nested `()`, `[]`, `{}`, and `"..."`.
#[must_use]
pub fn split_top_level_call_args(args_src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut in_str = false;
    let mut seg_start = 0usize;
    let bytes = args_src.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b',' if paren == 0 && bracket == 0 && brace == 0 => {
                let piece = args_src[seg_start..idx].trim();
                if !piece.is_empty() {
                    out.push(piece.to_string());
                }
                seg_start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = args_src[seg_start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// Splits a single argument into `(key, value)` if it has a top-level `:`.
#[must_use]
pub fn split_named_call_arg(arg: &str) -> Option<(&str, &str)> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut in_str = false;
    let bytes = arg.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b':' if paren == 0 && bracket == 0 && brace == 0 => {
                let key = arg[..idx].trim();
                let val = arg[idx + 1..].trim();
                if !key.is_empty() && !val.is_empty() {
                    return Some((key, val));
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

fn find_outer_parens(call_src: &str) -> Option<(usize, usize)> {
    let bytes = call_src.as_bytes();
    let open = bytes.iter().position(|&b| b == b'(')?;
    let mut depth = 0usize;
    let mut in_str = false;
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some((open, i));
            }
        }
    }
    None
}

fn count_slice_marker_array_elements(arg: &str) -> Option<usize> {
    let trimmed = arg.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?.trim();
    if inner.is_empty() {
        return Some(0);
    }
    let count = inner
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|tok| !tok.trim().is_empty())
        .count();
    Some(count)
}

fn patch_sample_base_constructor(
    base_ctor: &str,
    new_path: &str,
    normalize: Option<bool>,
) -> String {
    let Some((open, close)) = find_outer_parens(base_ctor) else {
        return base_ctor.to_string();
    };
    let callee = &base_ctor[..open];
    let suffix = &base_ctor[close + 1..];
    let mut args = split_top_level_call_args(&base_ctor[open + 1..close]);
    let clean_path = new_path.trim().trim_matches('"');

    if !clean_path.is_empty() {
        let mut path_updated = false;
        for arg in &mut args {
            if let Some((k, _)) = split_named_call_arg(arg) {
                if matches!(k.to_ascii_lowercase().as_str(), "sample" | "path" | "file") {
                    *arg = format!("{k}: \"{clean_path}\"");
                    path_updated = true;
                    break;
                }
            } else if arg.starts_with('"') && arg.ends_with('"') {
                *arg = format!("\"{clean_path}\"");
                path_updated = true;
                break;
            }
        }
        if !path_updated {
            args.insert(0, format!("\"{clean_path}\""));
        }
    }

    if let Some(norm_flag) = normalize {
        let bool_lit = if norm_flag { "true" } else { "false" };
        let mut norm_updated = false;
        for arg in &mut args {
            if let Some((k, _)) = split_named_call_arg(arg)
                && k.eq_ignore_ascii_case("normalize")
            {
                *arg = format!("normalize: {bool_lit}");
                norm_updated = true;
                break;
            }
        }
        if !norm_updated {
            args.push(format!("normalize: {bool_lit}"));
        }
    }

    format!("{callee}({}){suffix}", args.join(", "))
}

fn patch_sample_slice_call(
    existing_dev: Option<&ChainedDeviceLens>,
    new_slices: usize,
    explicit_slice_change: bool,
    start_ratio: f64,
    end_ratio: f64,
    pitch_semitones: f64,
) -> String {
    let Some(dev) = existing_dev else {
        return format_sample_slice_invocation(new_slices, start_ratio, end_ratio, pitch_semitones);
    };
    let old_args = split_top_level_call_args(&dev.args_text);
    let mut lead_arg = format!("{new_slices}");
    let mut extra_kwargs = Vec::new();

    for (idx, arg) in old_args.iter().enumerate() {
        if let Some((k, _)) = split_named_call_arg(arg) {
            let kl = k.to_ascii_lowercase();
            if !matches!(
                kl.as_str(),
                "start"
                    | "from"
                    | "start_ratio"
                    | "end"
                    | "to"
                    | "end_ratio"
                    | "pitch"
                    | "transpose"
                    | "pitch_shift"
                    | "slice_count"
                    | "slices"
                    | "count"
            ) {
                extra_kwargs.push(arg.clone());
            }
        } else if idx == 0
            && let Some(marker_len) = count_slice_marker_array_elements(arg)
            && marker_len > 0
            && (!explicit_slice_change || marker_len == new_slices)
        {
            // Preserve explicit `.slice([t0, t1, ...])` marker arrays unless slice count changed!
            lead_arg.clone_from(arg);
        }
    }

    let mut out_args = alloc::vec![lead_arg];
    if start_ratio > 0.001 || end_ratio < 0.999 {
        out_args.push(format!("start: {start_ratio:.2}"));
        out_args.push(format!("end: {end_ratio:.2}"));
    }
    if pitch_semitones.abs() >= 0.05 {
        out_args.push(format!("pitch: {pitch_semitones:.1}"));
    }
    out_args.extend(extra_kwargs);
    format!(".slice({})", out_args.join(", "))
}

fn patch_sample_filter_call(
    existing_dev: Option<&ChainedDeviceLens>,
    filter_method: &str,
    new_cutoff: f64,
    new_res: f64,
) -> String {
    let mut use_named_cutoff = false;
    let mut res_key = "res";
    let mut extra_kwargs = Vec::new();

    if let Some(dev) = existing_dev {
        for arg in split_top_level_call_args(&dev.args_text) {
            if let Some((k, _)) = split_named_call_arg(&arg) {
                match k.to_ascii_lowercase().as_str() {
                    "cutoff" | "freq" | "frequency" => use_named_cutoff = true,
                    "q" => res_key = "q",
                    "res" | "resonance" => res_key = "res",
                    _ => extra_kwargs.push(arg),
                }
            }
        }
    }

    let cutoff_arg = if use_named_cutoff {
        format!("cutoff: {new_cutoff:.0}hz")
    } else {
        format!("{new_cutoff:.0}hz")
    };
    let mut out_args = alloc::vec![cutoff_arg, format!("{res_key}: {new_res:.2}")];
    out_args.extend(extra_kwargs);
    format!(".{filter_method}({})", out_args.join(", "))
}

pub(super) fn apply_surgical_sample_chain_update(
    source: &str,
    clean_id: &str,
    default_filter_method: &'static str,
    params: &SampleChopParamsUpdate<'_>,
    normalize: Option<bool>,
) -> Option<String> {
    let chain = match extract_track_device_chain(source, clean_id) {
        Ok(c) => c,
        Err(err) => {
            tracing::debug!(track = clean_id, error = %err, "Sample device chain not found");
            return None;
        }
    };
    let explicit_slice_change = params.slice_count > 0;
    let new_slices = if params.slice_count == 0 {
        chain
            .devices
            .iter()
            .find(|d| matches!(d.method_name.as_str(), "slice" | "chop"))
            .and_then(|d| {
                split_top_level_call_args(&d.args_text)
                    .first()
                    .and_then(|a| {
                        count_slice_marker_array_elements(a).or_else(|| match a.parse::<usize>() {
                            Ok(n) => Some(n),
                            Err(err) => {
                                tracing::trace!(arg = %a, error = %err, "Non-integer slice arg");
                                None
                            }
                        })
                    })
            })
            .unwrap_or(8)
            .clamp(1, 64)
    } else {
        params.slice_count.clamp(1, 64)
    };
    let new_start = params.start_ratio.clamp(0.0, 0.95);
    let new_end = params.end_ratio.clamp(new_start + 0.05, 1.0);
    let new_pitch = params.pitch_semitones.clamp(-12.0, 12.0);
    let new_cutoff = params.cutoff_hz.clamp(80.0, 18_000.0);
    let new_res = params.resonance_q.clamp(0.05, 0.95);
    let filter_method = if params.filter_mode.trim().is_empty() {
        default_filter_method
    } else {
        normalize_sample_filter_method(params.filter_mode)
    };

    let new_base =
        patch_sample_base_constructor(&chain.base_constructor, params.sample_path, normalize);
    let slice_dev = chain
        .devices
        .iter()
        .find(|d| matches!(d.method_name.as_str(), "slice" | "chop"));
    let filter_dev = chain
        .devices
        .iter()
        .find(|d| matches!(d.method_name.as_str(), "lpf" | "hpf" | "bpf" | "filter"));

    let new_slice = patch_sample_slice_call(
        slice_dev,
        new_slices,
        explicit_slice_change,
        new_start,
        new_end,
        new_pitch,
    );
    let filter_requested = filter_dev.is_some()
        || !params.filter_mode.trim().is_empty()
        || (new_cutoff - 5200.0).abs() > 0.5
        || (new_res - 0.35).abs() > 0.005;
    let new_filter = patch_sample_filter_call(filter_dev, filter_method, new_cutoff, new_res);
    let sep = if chain.is_multiline { "\n    " } else { "" };

    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    match (slice_dev, filter_dev) {
        (Some(sd), Some(fd)) => {
            edits.push((
                chain.base_span.start_byte,
                chain.base_span.end_byte,
                new_base,
            ));
            edits.push((sd.span.start_byte, sd.span.end_byte, new_slice));
            edits.push((fd.span.start_byte, fd.span.end_byte, new_filter));
        }
        (Some(sd), None) => {
            edits.push((
                chain.base_span.start_byte,
                chain.base_span.end_byte,
                new_base,
            ));
            let combined = if filter_requested {
                format!("{new_slice}{sep}{new_filter}")
            } else {
                new_slice
            };
            edits.push((sd.span.start_byte, sd.span.end_byte, combined));
        }
        (None, Some(fd)) => {
            edits.push((
                chain.base_span.start_byte,
                chain.base_span.end_byte,
                format!("{new_base}{sep}{new_slice}"),
            ));
            edits.push((fd.span.start_byte, fd.span.end_byte, new_filter));
        }
        (None, None) => {
            let tail = if filter_requested {
                format!("{sep}{new_slice}{sep}{new_filter}")
            } else {
                format!("{sep}{new_slice}")
            };
            edits.push((
                chain.base_span.start_byte,
                chain.base_span.end_byte,
                format!("{new_base}{tail}"),
            ));
        }
    }

    // Remove redundant standalone `.trim(...)`/`.window(...)` only when `.slice(...)` now carries trim bounds.
    for extra_trim in chain
        .devices
        .iter()
        .filter(|d| matches!(d.method_name.as_str(), "trim" | "window"))
    {
        edits.push((
            extra_trim.leading_ws_start_byte,
            extra_trim.span.end_byte,
            String::new(),
        ));
    }

    edits.sort_by_key(|e| core::cmp::Reverse(e.0));
    let mut working = source.to_string();
    for (start, end, rep) in edits {
        if start <= end
            && end <= working.len()
            && working.is_char_boundary(start)
            && working.is_char_boundary(end)
        {
            working.replace_range(start..end, &rep);
        } else {
            return None;
        }
    }
    Some(working)
}

pub(super) fn matches_sample_chop_stmt_target(stmt: &ScopedStatement, clean_id: &str) -> bool {
    match &stmt.key {
        StatementMergeKey::BracketPattern { target, .. } => {
            target == clean_id
                || target
                    .strip_prefix(clean_id)
                    .is_some_and(|rest| rest.starts_with('.'))
        }
        StatementMergeKey::MethodCall { target, method, .. } => {
            target == clean_id && matches!(method.as_str(), "play" | "slice" | "chop")
        }
        _ => false,
    }
}

pub(super) fn locate_sample_chop_stmt_for_section(
    stmts: &[ScopedStatement],
    clean_id: &str,
    section_name: Option<&str>,
) -> Option<ScopedStatement> {
    if let Some(raw_sec) = section_name {
        let clean_sec = raw_sec.trim().trim_start_matches('#');
        if !clean_sec.is_empty() {
            return stmts
                .iter()
                .find(|s| {
                    matches_sample_chop_stmt_target(s, clean_id)
                        && s.section_name
                            .as_deref()
                            .is_some_and(|sec| sec.eq_ignore_ascii_case(clean_sec))
                })
                .cloned();
        }
    }
    stmts
        .iter()
        .find(|s| matches_sample_chop_stmt_target(s, clean_id))
        .cloned()
}

pub(super) fn insert_pattern_into_named_section(
    source: &str,
    section_name: &str,
    clean_id: &str,
    pattern_body: &str,
) -> Option<String> {
    let clean_sec = section_name.trim().trim_start_matches('#');
    if clean_sec.is_empty() {
        return None;
    }
    let tokens = match Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(section = clean_sec, error = %err, "Lexer failed for section step insert");
            return None;
        }
    };
    let (sections, _) =
        super::super::arrangement_and_fx::extract_sections_and_routing(source, &tokens);
    let sec = sections.iter().find(|s| {
        s.name
            .trim_start_matches('#')
            .eq_ignore_ascii_case(clean_sec)
    })?;
    let sec_slice = source.get(sec.statement_span.start_byte..sec.statement_span.end_byte)?;
    let rel_rbrace = sec_slice.rfind('}')?;
    let pos = sec.statement_span.start_byte + rel_rbrace;
    let prefix = if pos > 0 && source.as_bytes()[pos - 1] != b'\n' {
        "\n"
    } else {
        ""
    };
    let line = format!("{prefix}    {clean_id} [{pattern_body}]\n");
    Some(unwrap_surgical_or_source(
        super::super::apply_surgical_replacement(source, pos, pos, line),
        source,
    ))
}

/// Surgically upserts `(key, formatted_val)` entries onto an existing `VideoOut(...)` track in
/// `source`, preserving its variable name, sibling arguments, and any chained calls.
/// Returns `None` if no `VideoOut(...)` declaration exists in `source`.
#[must_use]
pub fn upsert_video_out_kwargs_in_source(
    source: &str,
    preferred_var: Option<&str>,
    updates: &[(&str, String)],
) -> Option<String> {
    let tokens = match Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(error = %err, "Lexer failed in upsert_video_out_kwargs_in_source");
            return None;
        }
    };
    let mut best_match: Option<(usize, usize, bool)> = None;
    let mut i = 0usize;
    while i + 3 < tokens.len() {
        if tokens[i].token_type == TokenType::Ident
            && tokens[i + 1].token_type == TokenType::Assign
            && tokens[i + 2].token_type == TokenType::Ident
            && tokens[i + 2].value == "VideoOut"
            && matches!(
                tokens[i + 3].token_type,
                TokenType::LParen | TokenType::LBrace
            )
        {
            let var_name = tokens[i].value.as_str();
            let open_ty = &tokens[i + 3].token_type;
            let close_ty = if *open_ty == TokenType::LParen {
                TokenType::RParen
            } else {
                TokenType::RBrace
            };
            let mut depth = 1usize;
            let mut j = i + 4;
            while j < tokens.len() && depth > 0 {
                if tokens[j].token_type == *open_ty {
                    depth += 1;
                } else if tokens[j].token_type == close_ty {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                } else if tokens[j].token_type == TokenType::Eof {
                    break;
                }
                j += 1;
            }
            if depth == 0 && j < tokens.len() {
                let call_start = tokens[i + 2].start.offset;
                let call_end = tokens[j].end.offset;
                let exact_var = preferred_var
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_some_and(|pv| pv == var_name);
                if exact_var {
                    best_match = Some((call_start, call_end, true));
                    break;
                }
                if best_match.is_none() {
                    best_match = Some((call_start, call_end, false));
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }

    let (call_start, call_end, _) = best_match?;
    let call_slice = source.get(call_start..call_end)?;
    let inner = if let Some((open, close)) = find_outer_parens(call_slice) {
        &call_slice[open + 1..close]
    } else {
        let open = call_slice.find('{')?;
        let close = call_slice.rfind('}')?;
        &call_slice[open + 1..close]
    };
    let mut args = split_top_level_call_args(inner);
    for (key, val) in updates {
        let clean_key = key.trim();
        if clean_key.is_empty() {
            continue;
        }
        let mut found = false;
        for arg in &mut args {
            if let Some((existing_k, _)) = split_named_call_arg(arg) {
                let is_same_key = existing_k.eq_ignore_ascii_case(clean_key)
                    || (matches!(clean_key, "color_theme" | "theme")
                        && matches!(
                            existing_k.to_ascii_lowercase().as_str(),
                            "color_theme" | "theme"
                        ));
                if is_same_key {
                    *arg = format!("{existing_k}: {val}");
                    found = true;
                    break;
                }
            }
        }
        if !found {
            args.push(format!("{clean_key}: {val}"));
        }
    }
    let replacement = format!("VideoOut({})", args.join(", "));
    let was_canonical = crate::formatter::tona_fmt(source) == source;
    let edited = unwrap_surgical_or_source(
        super::super::apply_surgical_replacement(source, call_start, call_end, replacement),
        source,
    );
    Some(if was_canonical {
        crate::formatter::tona_fmt(&edited)
    } else {
        edited
    })
}
