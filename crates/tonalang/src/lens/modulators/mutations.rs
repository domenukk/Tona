//! Surgical attachment, depth scrubbing, and removal mutations for modulators and macro routes.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    DEFAULT_ENV_ATTACK, DEFAULT_ENV_RELEASE, DEFAULT_LFO_RATE, DEFAULT_LFO_SHAPE,
    DEFAULT_MACRO_INIT_VALUE, DEFAULT_MACRO_RANGE, MOD_KIND_ENV_FOLLOW, MOD_KIND_LFO,
    ModulatorKind, ROUTE_ARROW, SurgicalEditResult, apply_surgical_replacement,
    expand_span_to_full_line, extract_modulators,
};

fn extract_inline_call_kwarg<'a>(trimmed: &'a str, key_colon: &str, default: &'a str) -> &'a str {
    if let Some(start) = trimmed.find(key_colon) {
        let after = trimmed[start + key_colon.len()..].trim();
        let end = after.find([',', ')']).unwrap_or(after.len());
        let val = after[..end].trim();
        if !val.is_empty() {
            return val;
        }
    }
    default
}

/// Generates the canonical declaration string for a given modulator type and name.
fn format_canonical_declaration(mod_name: &str, mod_type: &str) -> String {
    let trimmed = mod_type.trim();

    match ModulatorKind::from_type_name(trimmed) {
        ModulatorKind::Lfo => {
            let rate = extract_inline_call_kwarg(trimmed, "rate:", DEFAULT_LFO_RATE);
            let shape = extract_inline_call_kwarg(trimmed, "shape:", DEFAULT_LFO_SHAPE);
            format!("{mod_name} = {MOD_KIND_LFO}(rate: {rate}, shape: {shape})")
        }
        ModulatorKind::EnvFollow => {
            let attack = extract_inline_call_kwarg(trimmed, "attack:", DEFAULT_ENV_ATTACK);
            let release = extract_inline_call_kwarg(trimmed, "release:", DEFAULT_ENV_RELEASE);
            format!("{mod_name} = {MOD_KIND_ENV_FOLLOW}(attack: {attack}, release: {release})")
        }
        ModulatorKind::Macro => format!("macro {mod_name} = {DEFAULT_MACRO_INIT_VALUE} {{ }}"),
        ModulatorKind::Custom => format!("{mod_name} = {trimmed}"),
    }
}

/// Surgically attaches a modulator to a target parameter in `.tona` source code (`SPEC.md` §11, `ML.14`, `M4.7`).
///
/// # Errors
/// Returns an error string if arguments are empty or the resulting edit cannot be parsed.
pub fn attach_modulator_to_param(
    source: &str,
    mod_name: &str,
    mod_type: &str,
    target_path: &str,
    depth: &str,
) -> Result<SurgicalEditResult, String> {
    let clean_mod_name = mod_name.trim();
    let clean_target = target_path.trim();
    let clean_depth = depth.trim();

    if clean_mod_name.is_empty() {
        return Err("Modulator name must not be empty".to_string());
    }
    if clean_target.is_empty() {
        return Err("Target parameter path must not be empty".to_string());
    }

    let is_macro = ModulatorKind::from_type_name(mod_type) == ModulatorKind::Macro;

    if is_macro {
        attach_macro_to_param(source, clean_mod_name, clean_target, clean_depth)
    } else {
        attach_signal_modulator_to_param(
            source,
            clean_mod_name,
            mod_type,
            clean_target,
            clean_depth,
        )
    }
}

fn strip_inline_macro_comment(raw: &str) -> &str {
    raw.find("//").map_or(raw, |idx| &raw[..idx])
}

fn split_macro_target_entries(inner: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut push_piece = |raw: &str| {
        let piece = strip_inline_macro_comment(raw).trim();
        if let Some((k, v)) = piece.split_once(':')
            && !k.trim().is_empty()
            && !v.trim().is_empty()
        {
            entries.push((k.trim().to_string(), v.trim().to_string()));
        }
    };
    for (idx, ch) in inner.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' | ';' | '\n' if depth == 0 => {
                push_piece(&inner[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    push_piece(&inner[start..]);
    entries
}

fn format_macro_brace_body(entries: &[(String, String)], multiline: bool) -> String {
    if entries.is_empty() {
        return String::from("{ }");
    }
    if multiline {
        let joined: Vec<String> = entries
            .iter()
            .map(|(k, v)| format!("    {k}: {v}"))
            .collect();
        format!("{{\n{}\n}}", joined.join(",\n"))
    } else {
        let joined: Vec<String> = entries.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        format!("{{ {} }}", joined.join(", "))
    }
}

/// Attaches a performance macro knob binding.
fn attach_macro_to_param(
    source: &str,
    macro_name: &str,
    target_path: &str,
    depth_range: &str,
) -> Result<SurgicalEditResult, String> {
    let resolved_range = if depth_range.is_empty() {
        DEFAULT_MACRO_RANGE
    } else {
        depth_range
    };

    let lens = extract_modulators(source);

    // If macro already declared, surgically upsert the target without emitting leading commas.
    if let Some(decl) = lens
        .declarations
        .iter()
        .find(|d| d.name == macro_name && d.kind == ModulatorKind::Macro)
    {
        let decl_text = &source[decl.span.start_byte..decl.span.end_byte];
        if let (Some(lbrace_pos), Some(rbrace_pos)) = (decl_text.find('{'), decl_text.rfind('}'))
            && lbrace_pos < rbrace_pos
        {
            let inner = &decl_text[lbrace_pos + 1..rbrace_pos];
            let multiline = inner.contains('\n');
            let mut entries = split_macro_target_entries(inner);
            if let Some((_, existing_range)) = entries.iter_mut().find(|(k, _)| k == target_path) {
                *existing_range = resolved_range.to_string();
            } else {
                entries.push((target_path.to_string(), resolved_range.to_string()));
            }
            let body = format_macro_brace_body(&entries, multiline);
            return apply_surgical_replacement(
                source,
                decl.span.start_byte + lbrace_pos,
                decl.span.start_byte + rbrace_pos + 1,
                body,
            );
        }
    }

    // Otherwise, create a new macro definition statement
    let macro_stmt = format!(
        "macro {macro_name} = {DEFAULT_MACRO_INIT_VALUE} {{ {target_path}: {resolved_range} }}"
    );
    let track_ident = target_path.split('.').next().unwrap_or("");
    let insert_pos = find_track_declaration_end(source, track_ident).unwrap_or(source.len());
    let formatted_insert = if insert_pos == source.len() {
        if source.ends_with('\n') {
            format!("{macro_stmt}\n")
        } else {
            format!("\n{macro_stmt}\n")
        }
    } else {
        format!("\n{macro_stmt}")
    };
    apply_surgical_replacement(source, insert_pos, insert_pos, formatted_insert)
}

/// Attaches a signal modulator (`Lfo`, `EnvFollow`) to a parameter path.
fn attach_signal_modulator_to_param(
    source: &str,
    mod_name: &str,
    mod_type: &str,
    target_path: &str,
    depth: &str,
) -> Result<SurgicalEditResult, String> {
    let lens = extract_modulators(source);
    if lens.declarations.iter().any(|d| d.name == mod_name) {
        return add_modulation_cable(source, mod_name, depth, target_path);
    }
    let track_ident = target_path.split('.').next().unwrap_or("");
    if find_track_declaration_end(source, track_ident).is_none() {
        let decl_res = add_modulator_declaration(source, mod_name, mod_type, "")?;
        return add_modulation_cable(&decl_res.new_source, mod_name, depth, target_path);
    }
    let route_stmt = if depth.is_empty() {
        format!("{mod_name} {ROUTE_ARROW} {target_path}")
    } else {
        format!("{mod_name} * {depth} {ROUTE_ARROW} {target_path}")
    };
    let decl_stmt = format_canonical_declaration(mod_name, mod_type);
    let combined_block = format!("\n{decl_stmt}\n{route_stmt}");
    let insert_pos = find_track_declaration_end(source, track_ident)
        .unwrap_or_else(|| find_first_track_or_section_start(source).unwrap_or(source.len()));
    apply_surgical_replacement(source, insert_pos, insert_pos, combined_block)
}

/// Updates the modulation depth / multiplier for an existing route or macro mapping.
///
/// # Errors
/// Returns an error string if the route or target is not found in `source`.
pub fn set_modulation_depth(
    source: &str,
    mod_name: &str,
    target_path: &str,
    new_depth: &str,
) -> Result<SurgicalEditResult, String> {
    let clean_depth = new_depth.trim();
    let lens = extract_modulators(source);
    if let Some(route) = lens
        .routes
        .iter()
        .find(|r| r.mod_name == mod_name.trim() && r.target_path == target_path)
    {
        let route_line = &source[route.span.start_byte..route.span.end_byte];
        if route_line.contains(':') && !route_line.contains(ROUTE_ARROW) {
            return apply_surgical_replacement(
                source,
                route.span.start_byte,
                route.span.end_byte,
                format!("{target_path}: {clean_depth}"),
            );
        }
        let replacement = if clean_depth.is_empty() {
            format!("{mod_name} {ROUTE_ARROW} {target_path}")
        } else {
            format!("{mod_name} * {clean_depth} {ROUTE_ARROW} {target_path}")
        };
        return apply_surgical_replacement(
            source,
            route.span.start_byte,
            route.span.end_byte,
            replacement,
        );
    }
    Err(format!(
        "Modulation route from '{mod_name}' to '{target_path}' not found in source"
    ))
}

/// Surgically removes a modulator declaration and all its associated routing lines.
///
/// # Errors
/// Returns an error string if `mod_name` is not found.
pub fn remove_modulator(source: &str, mod_name: &str) -> Result<SurgicalEditResult, String> {
    let clean_name = mod_name.trim();
    let lens = extract_modulators(source);
    let matching_routes: Vec<_> = lens
        .routes
        .iter()
        .filter(|r| r.mod_name == clean_name)
        .collect();
    if let [route] = matching_routes.as_slice()
        && lens
            .declarations
            .iter()
            .filter(|d| d.name == clean_name)
            .count()
            == 1
    {
        let without_cable = remove_modulation_cable(source, clean_name, &route.target_path)?;
        return remove_modulator_declaration(&without_cable.new_source, clean_name);
    }
    let mut spans_to_remove: Vec<(usize, usize)> = lens
        .routes
        .iter()
        .filter(|r| r.mod_name == clean_name)
        .map(|r| expand_span_to_full_line(source, r.span.start_byte, r.span.end_byte))
        .chain(
            lens.declarations
                .iter()
                .filter(|d| d.name == clean_name)
                .map(|d| expand_span_to_full_line(source, d.span.start_byte, d.span.end_byte)),
        )
        .collect();
    if spans_to_remove.is_empty() {
        return Err(format!("Modulator '{clean_name}' not found in source"));
    }
    spans_to_remove.sort_by_key(|a| core::cmp::Reverse(a.0));
    spans_to_remove.dedup();
    let mut current_source = source.to_string();
    let mut last_res = None;
    for (start, end) in spans_to_remove {
        let res = apply_surgical_replacement(&current_source, start, end, String::new())?;
        current_source.clone_from(&res.new_source);
        last_res = Some(res);
    }
    last_res.ok_or_else(|| "No edits applied".to_string())
}

/// Surgically removes a single modulation route between `mod_name` and `target_path`.
///
/// For `macro` declarations, removes only `target_path` from `{ ... }` without deleting sibling
/// targets or wiping single-line macros.
///
/// # Errors
/// Returns an error string if the route is not found.
pub fn remove_modulation_route(
    source: &str,
    mod_name: &str,
    target_path: &str,
) -> Result<SurgicalEditResult, String> {
    let clean_mod = mod_name.trim();
    let clean_target = target_path.trim();
    let lens = extract_modulators(source);
    if let Some(decl) = lens
        .declarations
        .iter()
        .find(|d| d.name == clean_mod && d.kind == ModulatorKind::Macro)
    {
        let decl_text = &source[decl.span.start_byte..decl.span.end_byte];
        if let (Some(lbrace_pos), Some(rbrace_pos)) = (decl_text.find('{'), decl_text.rfind('}'))
            && lbrace_pos < rbrace_pos
        {
            let inner = &decl_text[lbrace_pos + 1..rbrace_pos];
            let multiline = inner.contains('\n');
            let mut entries = split_macro_target_entries(inner);
            let before_len = entries.len();
            entries.retain(|(k, _)| k != clean_target);
            if entries.len() < before_len {
                let body = format_macro_brace_body(&entries, multiline);
                return apply_surgical_replacement(
                    source,
                    decl.span.start_byte + lbrace_pos,
                    decl.span.start_byte + rbrace_pos + 1,
                    body,
                );
            }
        }
    }
    if let Some(route) = lens
        .routes
        .iter()
        .find(|r| r.mod_name == clean_mod && r.target_path == clean_target)
    {
        let (start, end) =
            expand_span_to_full_line(source, route.span.start_byte, route.span.end_byte);
        apply_surgical_replacement(source, start, end, String::new())
    } else {
        Err(format!(
            "Modulation route from '{mod_name}' to '{target_path}' not found in source"
        ))
    }
}

/// Helper to find the CRLF-safe end byte offset of a track's declaration line in `source`
/// (pointing immediately before any trailing `\r\n` or `\n`).
fn find_track_declaration_end(source: &str, track_name: &str) -> Option<usize> {
    if track_name.is_empty() {
        return None;
    }
    match crate::lens::devices::extract_track_device_chain(source, track_name) {
        Ok(chain) => {
            let clamped = chain.declaration_span.end_byte.min(source.len());
            let trimmed_cr = if clamped > 0 && source.as_bytes()[clamped - 1] == b'\r' {
                clamped - 1
            } else {
                clamped
            };
            return Some(trimmed_cr);
        }
        Err(err) => {
            tracing::debug!(track = %track_name, error = %err, "Declaration end fallback to CRLF-safe line scan");
        }
    }
    let mut current_offset = 0usize;
    for raw_line in source.split_inclusive('\n') {
        let line_start = current_offset;
        current_offset += raw_line.len();
        let content = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = content.trim();
        if let Some(eq_idx) = trimmed.find('=') {
            let candidate = trimmed[..eq_idx]
                .trim()
                .trim_start_matches("let ")
                .trim_start_matches("synth ")
                .trim_end_matches(':')
                .trim();
            if candidate == track_name {
                return Some(line_start + content.len());
            }
        }
    }
    None
}

/// Helper to find the CRLF-safe start byte offset of the first track or section in `source`.
fn find_first_track_or_section_start(source: &str) -> Option<usize> {
    let mut current_offset = 0usize;
    for raw_line in source.split_inclusive('\n') {
        let line_start = current_offset;
        current_offset += raw_line.len();
        let t = raw_line.trim();
        if !t.is_empty()
            && !["//", "bpm:", "meter:", "root:", "scale:", "swing:"]
                .iter()
                .any(|p| t.starts_with(p))
        {
            return Some(line_start);
        }
    }
    None
}

/// Surgically declares a modulator in `.tona` source text (`SPEC.md` §11, `M4.7`).
///
/// # Errors
/// Returns an error string if `mod_name` is empty or surgical replacement fails.
pub fn add_modulator_declaration(
    source: &str,
    mod_name: &str,
    mod_type: &str,
    args: &str,
) -> Result<SurgicalEditResult, String> {
    let clean_name = mod_name.trim();
    if clean_name.is_empty() {
        return Err("Modulator name must not be empty".to_string());
    }
    let trimmed_type = mod_type.trim();
    let is_lfo =
        trimmed_type.eq_ignore_ascii_case(MOD_KIND_LFO) || trimmed_type.starts_with(MOD_KIND_LFO);
    let is_env = trimmed_type.eq_ignore_ascii_case("envfollow")
        || trimmed_type.starts_with(MOD_KIND_ENV_FOLLOW);
    let decl_stmt = if args.trim().is_empty() {
        format_canonical_declaration(clean_name, trimmed_type)
    } else {
        let stripped_args = args
            .trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or_else(|| args.trim())
            .trim();
        if is_lfo {
            match (
                stripped_args.contains("rate:"),
                stripped_args.contains("shape:"),
            ) {
                (true, true) => format!("{clean_name} = {MOD_KIND_LFO}({stripped_args})"),
                (true, false) => format!(
                    "{clean_name} = {MOD_KIND_LFO}({stripped_args}, shape: {DEFAULT_LFO_SHAPE})"
                ),
                (false, true) => format!(
                    "{clean_name} = {MOD_KIND_LFO}(rate: {DEFAULT_LFO_RATE}, {stripped_args})"
                ),
                (false, false) => format!(
                    "{clean_name} = {MOD_KIND_LFO}(rate: {stripped_args}, shape: {DEFAULT_LFO_SHAPE})"
                ),
            }
        } else if is_env {
            format!("{clean_name} = {MOD_KIND_ENV_FOLLOW}({stripped_args})")
        } else {
            format!("{clean_name} = {trimmed_type}({stripped_args})")
        }
    };
    let lens = extract_modulators(source);
    if let Some(existing) = lens.declarations.iter().find(|d| d.name == clean_name) {
        return apply_surgical_replacement(
            source,
            existing.span.start_byte,
            existing.span.end_byte,
            decl_stmt,
        );
    }
    let insert_pos = if let Some(last_decl) = lens.declarations.last() {
        expand_span_to_full_line(source, last_decl.span.start_byte, last_decl.span.end_byte).1
    } else {
        find_first_track_or_section_start(source).unwrap_or(source.len())
    };
    let formatted = if insert_pos == source.len() && !source.ends_with('\n') {
        format!("\n{decl_stmt}\n")
    } else {
        format!("{decl_stmt}\n")
    };
    apply_surgical_replacement(source, insert_pos, insert_pos, formatted)
}

/// Adds or updates a modulation cable connecting `mod_name` to `target_param` (`SPEC.md` §11, `M4.7`).
///
/// # Errors
/// Returns an error string if `mod_name` or `target_param` is empty, or if surgical replacement fails.
pub fn add_modulation_cable(
    source: &str,
    mod_name: &str,
    depth: &str,
    target_param: &str,
) -> Result<SurgicalEditResult, String> {
    let (clean_name, clean_target, clean_depth) =
        (mod_name.trim(), target_param.trim(), depth.trim());
    if clean_name.is_empty() {
        return Err("Modulator name must not be empty".to_string());
    }
    if clean_target.is_empty() {
        return Err("Target parameter path must not be empty".to_string());
    }
    if extract_modulators(source)
        .routes
        .iter()
        .any(|r| r.mod_name == clean_name && r.target_path == clean_target)
    {
        return set_modulation_depth(source, clean_name, clean_target, clean_depth);
    }
    let route_stmt = if clean_depth.is_empty() {
        format!("{clean_name} {ROUTE_ARROW} {clean_target}")
    } else {
        format!("{clean_name} * {clean_depth} {ROUTE_ARROW} {clean_target}")
    };
    let track_ident = clean_target.split('.').next().unwrap_or("");
    let insert_pos = find_track_declaration_end(source, track_ident).unwrap_or(source.len());
    let formatted = if insert_pos == source.len() {
        if source.ends_with('\n') {
            format!("{route_stmt}\n")
        } else {
            format!("\n{route_stmt}\n")
        }
    } else {
        format!("\n{route_stmt}")
    };
    apply_surgical_replacement(source, insert_pos, insert_pos, formatted)
}

/// Surgically removes a modulation cable connecting `mod_name` to `target_param`.
///
/// # Errors
/// Returns an error string if the cable is not found.
pub fn remove_modulation_cable(
    source: &str,
    mod_name: &str,
    target_param: &str,
) -> Result<SurgicalEditResult, String> {
    remove_modulation_route(source, mod_name, target_param)
}

/// Surgically removes a modulator declaration for `mod_name`.
///
/// # Errors
/// Returns an error string if `mod_name` declaration is not found.
pub fn remove_modulator_declaration(
    source: &str,
    mod_name: &str,
) -> Result<SurgicalEditResult, String> {
    let clean_name = mod_name.trim();
    let lens = extract_modulators(source);
    if let Some(decl) = lens.declarations.iter().find(|d| d.name == clean_name) {
        let (start, end) =
            expand_span_to_full_line(source, decl.span.start_byte, decl.span.end_byte);
        apply_surgical_replacement(source, start, end, String::new())
    } else {
        Err(format!(
            "Modulator declaration '{clean_name}' not found in source"
        ))
    }
}
