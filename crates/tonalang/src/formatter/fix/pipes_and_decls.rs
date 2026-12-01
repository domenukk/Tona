//! Legacy declaration keyword, bus-sum, device-pipe, duck-bracket, and chord-modifier rewrites.

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::patterns_and_units::{find_matching_rbracket, is_valid_ident};

const COLON_DECL_PREFIXES: &[&str] = &[
    "synth ",
    "syn ",
    "inst ",
    "instrument ",
    "fx ",
    "eff ",
    "effect ",
    "filt ",
    "filter ",
    "smp ",
    "sample ",
    "plugin ",
    "mod ",
    "seq ",
    "drum ",
    "drums ",
    "drumkit ",
];

pub const LEGACY_DECL_PREFIXES: [&str; 19] = [
    "let ",
    "const ",
    "synth ",
    "syn ",
    "inst ",
    "instrument ",
    "fx ",
    "eff ",
    "effect ",
    "filt ",
    "filter ",
    "smp ",
    "sample ",
    "plugin ",
    "mod ",
    "seq ",
    "drum ",
    "drums ",
    "drumkit ",
];

const LEGACY_CTOR_SPELLINGS: [(&str, &str); 16] = [
    ("DrumMachine(", "Drum("),
    ("DrumMachine {", "Drum {"),
    ("DrumMachine{", "Drum{"),
    ("Sampler(", "Sample("),
    ("Sampler {", "Sample {"),
    ("Sampler{", "Sample{"),
    ("Oscillator(", "Osc("),
    ("Oscillator {", "Osc {"),
    ("Oscillator{", "Osc{"),
    ("CvGate(", "CvOut("),
    ("CvGate {", "CvOut {"),
    ("CvGate{", "CvOut{"),
    ("AudioIn()", "Audio(in: 1)"),
    ("Mic()", "Audio(in: 1)"),
    ("AudioIn(", "Audio("),
    ("Mic(", "Audio("),
];

const LEGACY_TERMINAL_HOP_SUFFIXES: [&str; 12] = [
    "|> out",
    "|>out",
    "|> master",
    "|>master",
    "-> out",
    "->out",
    "-> master",
    "->master",
    "> out",
    ">out",
    "> master",
    ">master",
];

#[must_use]
pub(super) fn rewrite_declarations(code: &str) -> String {
    let trimmed = code.trim();
    let mut working = trimmed.to_string();
    if let Some(rest) = trimmed.strip_prefix("macro ") {
        let rest_trimmed = rest.trim_start();
        if let Some((lhs, rhs)) = rest_trimmed.split_once('=')
            && is_valid_ident(lhs.trim())
            && !rhs.contains('{')
        {
            working = rest_trimmed.to_string();
        }
    }
    for prefix in LEGACY_DECL_PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let rest_trimmed = rest.trim_start();
            if COLON_DECL_PREFIXES.contains(&prefix)
                && let Some((before_colon, after_colon)) = rest_trimmed.split_once(':')
                && is_valid_ident(before_colon.trim())
            {
                let converted = convert_curly_config_to_parens(after_colon.trim());
                working = format!("{} = {converted}", before_colon.trim());
                break;
            }
            if let Some((lhs, _)) = rest_trimmed.split_once('=')
                && is_valid_ident(lhs.trim())
            {
                working = rest_trimmed.to_string();
                break;
            }
        }
    }

    for (legacy_ctor, canon_ctor) in LEGACY_CTOR_SPELLINGS {
        if working.contains(legacy_ctor) {
            working = working.replace(legacy_ctor, canon_ctor);
        }
    }
    if let Some((lhs, rhs)) = working.split_once('=')
        && is_valid_ident(lhs.trim())
        && rhs.trim().ends_with('}')
        && rhs.contains('{')
        && !trimmed.starts_with("macro ")
    {
        working = format!(
            "{} = {}",
            lhs.trim(),
            convert_curly_config_to_parens(rhs.trim())
        );
    }
    if working == trimmed {
        code.to_string()
    } else {
        working
    }
}

#[must_use]
fn convert_curly_config_to_parens(expr: &str) -> String {
    let trimmed = expr.trim();
    if let Some(brace_open) = trimmed.find('{')
        && trimmed.ends_with('}')
    {
        let ctor = trimmed[..brace_open].trim();
        if is_valid_ident(ctor) && ctor.starts_with(|c: char| c.is_ascii_uppercase()) {
            let inside = trimmed[brace_open + 1..trimmed.len() - 1].trim();
            return format!("{ctor}({inside})");
        }
    }
    trimmed.to_string()
}

#[must_use]
pub(super) fn rewrite_bus_sum_pipe(code: &str) -> String {
    let trimmed = code.trim();
    let (lhs_prefix, rhs) = if let Some((lhs, r)) = trimmed.split_once('=')
        && is_valid_ident(lhs.trim())
    {
        (format!("{} = ", lhs.trim()), r.trim_start())
    } else {
        (String::new(), trimmed)
    };
    if !rhs.starts_with('[') {
        return code.to_string();
    }
    let Some(close_b) = find_matching_rbracket(rhs, 0) else {
        return code.to_string();
    };
    let members: Vec<&str> = rhs[1..close_b]
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect();
    if members.is_empty() || !members.iter().all(|m| is_valid_ident(m)) {
        return code.to_string();
    }
    let after_b = rhs[close_b + 1..].trim_start();
    let after_op = if let Some(r) = after_b.strip_prefix("|>") {
        r.trim_start()
    } else if let Some(r) = after_b.strip_prefix("+>") {
        r.trim_start()
    } else if let Some(r) = after_b.strip_prefix('>')
        && !r.starts_with('=')
    {
        r.trim_start()
    } else {
        return code.to_string();
    };
    let Some(after_bus_kw) = after_op.strip_prefix("Bus(") else {
        return code.to_string();
    };
    let mut depth = 1usize;
    let mut close_p = None;
    for (idx, b) in after_bus_kw.bytes().enumerate() {
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                close_p = Some(idx);
                break;
            }
        }
    }
    let Some(cp) = close_p else {
        return code.to_string();
    };
    let inside_bus = after_bus_kw[..cp].trim();
    let trailing = &after_bus_kw[cp + 1..];
    let joined_members = members.join(", ");
    if inside_bus.is_empty() {
        format!("{lhs_prefix}Bus({joined_members}){trailing}")
    } else {
        format!("{lhs_prefix}Bus({joined_members}, {inside_bus}){trailing}")
    }
}

#[must_use]
fn pascal_to_snake(ident: &str) -> String {
    let chars: Vec<char> = ident.chars().collect();
    let mut out = String::with_capacity(ident.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                let prev = chars[idx - 1];
                let next_is_lower = chars.get(idx + 1).is_some_and(char::is_ascii_lowercase);
                if prev != '_'
                    && (prev.is_ascii_lowercase()
                        || prev.is_ascii_digit()
                        || (prev.is_ascii_uppercase() && next_is_lower))
                {
                    out.push('_');
                }
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

#[must_use]
fn strip_terminal_pipe_hop(code: &str) -> String {
    let trimmed = code.trim_end();
    let has_trailing_semi = trimmed.ends_with(';');
    let without_semi = if has_trailing_semi {
        trimmed.trim_end_matches(';').trim_end()
    } else {
        trimmed
    };
    for suffix in LEGACY_TERMINAL_HOP_SUFFIXES {
        if let Some(stripped) = without_semi.strip_suffix(suffix) {
            let cand = stripped.trim_end();
            let valid_tail = !cand.is_empty()
                && !cand.ends_with('-')
                && !cand.ends_with('~')
                && !cand.ends_with('=')
                && !cand.ends_with('>')
                && !cand.ends_with('|');
            if !valid_tail {
                continue;
            }
            if cand.contains('=') || cand.contains('>') || cand.contains('(') || cand.contains('}')
            {
                return if has_trailing_semi {
                    format!("{cand};")
                } else {
                    cand.to_string()
                };
            }
            if let Some(dest) = suffix.strip_prefix("|>") {
                let clean_dest = dest.trim();
                return if has_trailing_semi {
                    format!("{cand} > {clean_dest};")
                } else {
                    format!("{cand} > {clean_dest}")
                };
            }
            return code.to_string();
        }
    }
    code.to_string()
}

#[must_use]
pub(super) fn rewrite_device_pipes(code: &str) -> String {
    let cleaned = strip_terminal_pipe_hop(code);
    if !cleaned.contains('=')
        && cleaned
            .trim_end()
            .trim_end_matches(';')
            .trim_end()
            .ends_with(".sidechain")
    {
        return cleaned;
    }

    let mut out = String::with_capacity(cleaned.len());
    let chars: Vec<char> = cleaned.chars().collect();
    let mut i = 0usize;
    let mut in_string = false;
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut chord_angle_depth = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' && !super::super::is_escaped_char_quote(&chars, i) {
            in_string = !in_string;
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_string {
            match ch {
                '[' => bracket_depth += 1,
                ']' => bracket_depth = bracket_depth.saturating_sub(1),
                '(' => paren_depth += 1,
                ')' => paren_depth = paren_depth.saturating_sub(1),
                '|' if bracket_depth == 0 && paren_depth == 0 && chars.get(i + 1) == Some(&'>') => {
                    i = rewrite_bar_gt_pipe(&chars, i, &mut out);
                    continue;
                }
                '<' if starts_chord_cluster(&chars, i, bracket_depth) => chord_angle_depth += 1,
                '>' => {
                    let prev = if i > 0 { chars[i - 1] } else { '\0' };
                    let next = chars.get(i + 1).copied().unwrap_or('\0');
                    let is_plain_gt = !matches!(prev, '-' | '~' | '=' | '<' | '|') && next != '=';
                    if chord_angle_depth > 0 && is_plain_gt {
                        chord_angle_depth -= 1;
                    } else if bracket_depth == 0 && paren_depth == 0 && is_plain_gt {
                        let mut k = i + 1;
                        while k < chars.len() && matches!(chars[k], ' ' | '.') {
                            k += 1;
                        }
                        let ident_start = k;
                        while k < chars.len()
                            && (chars[k].is_ascii_alphanumeric() || chars[k] == '_')
                        {
                            k += 1;
                        }
                        if k > ident_start && chars.get(k) == Some(&'(') {
                            while out.ends_with(' ') {
                                out.pop();
                            }
                            if out.ends_with('=') {
                                out.push(' ');
                            }
                            out.push('.');
                            let dev_ident: String = chars[ident_start..k].iter().collect();
                            out.push_str(&pascal_to_snake(&dev_ident));
                            i = k;
                            continue;
                        }
                    }
                }
                _ => {}
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn rewrite_bar_gt_pipe(chars: &[char], start_idx: usize, out: &mut String) -> usize {
    const BAR_GT_LEN: usize = 2;
    let mut k = start_idx + BAR_GT_LEN;
    while k < chars.len() && matches!(chars[k], ' ' | '.') {
        k += 1;
    }
    let ident_start = k;
    while k < chars.len() && (chars[k].is_ascii_alphanumeric() || chars[k] == '_') {
        k += 1;
    }
    while out.ends_with(' ') {
        out.pop();
    }
    if k > ident_start && chars.get(k) == Some(&'(') {
        if out.ends_with('=') {
            out.push(' ');
        }
        out.push('.');
        let dev_ident: String = chars[ident_start..k].iter().collect();
        out.push_str(&pascal_to_snake(&dev_ident));
        k
    } else {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str("-> ");
        let mut next_i = start_idx + BAR_GT_LEN;
        while next_i < chars.len() && chars[next_i] == ' ' {
            next_i += 1;
        }
        next_i
    }
}

#[must_use]
pub(super) fn rewrite_duck_bracket_call(code: &str) -> String {
    let Some(duck_pos) = code.find(".duck") else {
        return code.to_string();
    };
    let after_duck = &code[duck_pos + ".duck".len()..];
    let trimmed_after = after_duck.trim_start();
    if !trimmed_after.starts_with('[') {
        return code.to_string();
    }
    let Some(close_b) = find_matching_rbracket(trimmed_after, 0) else {
        return code.to_string();
    };
    let members: Vec<&str> = trimmed_after[1..close_b]
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect();
    if members.is_empty() {
        return code.to_string();
    }
    let joined = members.join(", ");
    let tail = trimmed_after[close_b + 1..].trim_start();
    let prefix = &code[..duck_pos + ".duck".len()];
    if let Some(comma_tail) = tail.strip_prefix(',') {
        format!("{prefix}({joined}, {})", comma_tail.trim_start())
    } else if tail.is_empty() {
        format!("{prefix}({joined})")
    } else {
        format!("{prefix}({joined}) {tail}")
    }
}

#[must_use]
fn starts_chord_cluster(chars: &[char], open_idx: usize, bracket_depth: usize) -> bool {
    let next = chars.get(open_idx + 1).copied().unwrap_or('\0');
    if matches!(next, '=' | '~' | '+' | '-' | '\0') {
        return false;
    }
    if bracket_depth > 0 {
        return true;
    }
    let mut k = open_idx + 1;
    while k < chars.len() && chars[k].is_whitespace() {
        k += 1;
    }
    let Some(&first) = chars.get(k) else {
        return false;
    };
    if first == '#' && !chars.get(k + 1).is_some_and(char::is_ascii_digit) {
        return false;
    }
    let mut paren_depth = 0usize;
    for (j, &c) in chars.iter().enumerate().skip(k) {
        match c {
            '(' => paren_depth += 1,
            ')' if paren_depth == 0 => return false,
            ')' => paren_depth -= 1,
            '{' | '}' | '[' | ']' | ';' | '"' => return false,
            '>' if paren_depth == 0
                && !matches!(chars[j - 1], '-' | '~' | '=' | '<')
                && chars.get(j + 1) != Some(&'=') =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

#[must_use]
pub(super) fn rejoin_chord_cluster_modifiers(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut bracket_depth = 0usize;
    let mut in_chord = false;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' && !super::super::is_escaped_char_quote(&chars, i) {
            in_string = !in_string;
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_string {
            match ch {
                '[' => bracket_depth += 1,
                ']' => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    in_chord = false;
                }
                '<' if bracket_depth > 0
                    && !matches!(chars.get(i + 1).copied().unwrap_or('\0'), '=' | '~') =>
                {
                    in_chord = true;
                }
                '>' if in_chord && (i == 0 || !matches!(chars[i - 1], '-' | '~' | '=')) => {
                    in_chord = false;
                    out.push(ch);
                    if chars.get(i + 1) == Some(&' ')
                        && chars.get(i + 2).is_some_and(|&next_tok| {
                            matches!(next_tok, '@' | ':' | '?' | '(' | '^')
                                || (next_tok == '*'
                                    && chars.get(i + 3).is_some_and(char::is_ascii_digit))
                        })
                    {
                        i += 2;
                    } else {
                        i += 1;
                    }
                    continue;
                }
                _ => {}
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

const DEFAULT_SEND_DB_STR: &str = "-9.12db";
const SILENT_SEND_DB_STR: &str = "-60db";
const DB_SCALE_FACTOR: f64 = 20.0;
const DB_ROUND_HUNDREDTHS: f64 = 100.0;

fn flush_pending_bare_owner(
    kept_lines: &mut Vec<String>,
    pending_bare: &mut Option<(usize, String)>,
    extracted_send: &mut bool,
    had_kept_cont: &mut bool,
) {
    if let Some((bare_idx, comment_only)) = pending_bare.take()
        && *extracted_send
        && !*had_kept_cont
        && bare_idx < kept_lines.len()
    {
        if comment_only.is_empty() {
            kept_lines.remove(bare_idx);
        } else {
            kept_lines[bare_idx] = comment_only;
        }
    }
    *extracted_send = false;
    *had_kept_cont = false;
}

#[must_use]
pub(super) fn rewrite_sends_into_mix_lines(lines: Vec<String>) -> Vec<String> {
    let mut kept_lines: Vec<String> = Vec::with_capacity(lines.len());
    let mut extracted: Vec<(String, String)> = Vec::new();
    let mut brace_depth = 0isize;
    let mut last_owner_track: Option<String> = None;
    let mut pending_bare: Option<(usize, String)> = None;
    let mut bare_extracted_send = false;
    let mut bare_had_kept_cont = false;

    for line in lines {
        if brace_depth == 0 {
            let (raw_code, _) = super::split_line_and_comment(&line);
            let raw_trim = raw_code.trim().trim_end_matches(';').trim();
            if !raw_trim.is_empty() && !raw_trim.starts_with('.') {
                flush_pending_bare_owner(
                    &mut kept_lines,
                    &mut pending_bare,
                    &mut bare_extracted_send,
                    &mut bare_had_kept_cont,
                );
            }
            let mut cur_line_opt = Some(line);
            let mut extracted_any = false;
            while let Some(ref cur_line) = cur_line_opt {
                let (c_code, c_comment) = super::split_line_and_comment(cur_line);
                let c_trim = c_code.trim().trim_end_matches(';').trim();
                let cont_owner = c_trim
                    .starts_with('.')
                    .then_some(last_owner_track.as_deref())
                    .flatten();
                let Some((kept_opt, track, send_prop)) =
                    try_extract_top_level_send(c_trim, c_comment, cont_owner)
                else {
                    break;
                };
                extracted_any = true;
                if pending_bare.is_some() {
                    bare_extracted_send = true;
                }
                last_owner_track = Some(track.clone());
                extracted.push((track, send_prop));
                cur_line_opt = kept_opt;
            }
            if extracted_any {
                if let Some(kept) = cur_line_opt {
                    let (k_code, _) = super::split_line_and_comment(&kept);
                    if !k_code.trim().is_empty() && pending_bare.is_some() {
                        bare_had_kept_cont = true;
                    }
                    brace_depth = (brace_depth + brace_delta_in_code(k_code)).max(0);
                    kept_lines.push(kept);
                }
                continue;
            }
            if let Some(orig) = cur_line_opt {
                let (code, comment) = super::split_line_and_comment(&orig);
                let t = code.trim().trim_end_matches(';').trim();
                if t.starts_with('.') {
                    if pending_bare.is_some() {
                        bare_had_kept_cont = true;
                    }
                } else if let Some((lhs, _)) = t.split_once('=')
                    && is_valid_ident(lhs.trim())
                {
                    last_owner_track = Some(lhs.trim().to_string());
                } else if let Some((head, _)) = t.split_once('.')
                    && is_valid_ident(head.trim())
                {
                    last_owner_track = Some(head.trim().to_string());
                } else if is_valid_ident(t) {
                    last_owner_track = Some(t.to_string());
                    pending_bare = Some((kept_lines.len(), comment.trim().to_string()));
                } else if !t.is_empty() {
                    last_owner_track = None;
                }
                brace_depth = (brace_depth + brace_delta_in_code(code)).max(0);
                kept_lines.push(orig);
            }
            continue;
        }
        flush_pending_bare_owner(
            &mut kept_lines,
            &mut pending_bare,
            &mut bare_extracted_send,
            &mut bare_had_kept_cont,
        );
        let (code, _) = super::split_line_and_comment(&line);
        brace_depth = (brace_depth + brace_delta_in_code(code)).max(0);
        kept_lines.push(line);
    }
    flush_pending_bare_owner(
        &mut kept_lines,
        &mut pending_bare,
        &mut bare_extracted_send,
        &mut bare_had_kept_cont,
    );

    let kept_lines = normalize_semicolon_mix_blocks(kept_lines);
    if extracted.is_empty() {
        return kept_lines;
    }
    merge_extracted_sends_into_mix(kept_lines, &extracted)
}

#[must_use]
fn brace_delta_in_code(code: &str) -> isize {
    let bytes = code.as_bytes();
    let mut in_str = false;
    let mut delta = 0isize;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' && !super::super::is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str {
            if b == b'{' {
                delta += 1;
            } else if b == b'}' {
                delta -= 1;
            }
        }
    }
    delta
}

#[must_use]
fn find_matching_rparen_slice(s: &str, open_idx: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.get(open_idx) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_str = false;
    for (i, &b) in bytes.iter().enumerate().skip(open_idx) {
        if b == b'"' && !super::super::is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
    }
    None
}

#[must_use]
fn split_top_level_comma_args(inner: &str) -> Vec<&str> {
    let bytes = inner.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' && !super::super::is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str {
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => {
                    let piece = inner[start..i].trim();
                    if !piece.is_empty() {
                        out.push(piece);
                    }
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

#[must_use]
fn normalize_send_gain_to_db(raw_gain: Option<&str>) -> String {
    let Some(raw) = raw_gain.map(str::trim).filter(|s| !s.is_empty()) else {
        return DEFAULT_SEND_DB_STR.to_string();
    };
    let lower = raw.to_ascii_lowercase();
    if let Some(num_part) = lower.strip_suffix("db") {
        return format!("{}db", num_part.trim().trim_end_matches('.'));
    }
    match raw.parse::<f64>() {
        Ok(val) => {
            if val < 0.0 {
                return format!("{raw}db");
            }
            if val <= 0.0 {
                return SILENT_SEND_DB_STR.to_string();
            }
            let db = DB_SCALE_FACTOR * libm::log10(val);
            let rounded = libm::round(db * DB_ROUND_HUNDREDTHS) / DB_ROUND_HUNDREDTHS;
            let formatted = format!("{rounded:.2}");
            let clean = formatted.trim_end_matches('0').trim_end_matches('.');
            let clean = if clean == "-0" || clean.is_empty() {
                "0"
            } else {
                clean
            };
            format!("{clean}db")
        }
        Err(_non_numeric) => DEFAULT_SEND_DB_STR.to_string(),
    }
}

#[must_use]
fn parse_send_call_args(inner: &str) -> Option<String> {
    let parts = split_top_level_comma_args(inner);
    let mut positional: Vec<&str> = Vec::new();
    let mut named_bus: Option<&str> = None;
    let mut named_gain: Option<&str> = None;
    for part in parts {
        if let Some((k, v)) = part.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if is_valid_ident(key) {
                match key.to_ascii_lowercase().as_str() {
                    "bus" | "to" | "target" => named_bus = Some(val),
                    "amount" | "amt" | "gain" | "level" | "val" => named_gain = Some(val),
                    _ => {}
                }
                continue;
            }
        }
        positional.push(part);
    }
    let raw_bus = named_bus.or_else(|| positional.first().copied())?;
    let clean_bus = raw_bus
        .trim()
        .trim_start_matches('#')
        .trim_matches('"')
        .trim_matches('\'');
    if !is_valid_ident(clean_bus) {
        return None;
    }
    let raw_gain = named_gain.or_else(|| {
        if named_bus.is_some() {
            positional.first().copied()
        } else {
            positional.get(1).copied()
        }
    });
    let db_str = normalize_send_gain_to_db(raw_gain);
    Some(format!("{clean_bus}: {db_str}"))
}

#[must_use]
fn with_optional_trailing_comment(code: String, comment: &str) -> String {
    if comment.is_empty() {
        code
    } else {
        format!("{code}  {comment}")
    }
}

#[must_use]
fn find_top_level_send_call(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' && !super::super::is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str {
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b'.' if depth == 0 && s[i..].starts_with(".send(") => return Some(i),
                _ => {}
            }
        }
    }
    None
}

#[must_use]
fn try_extract_top_level_send(
    trimmed: &str,
    comment: &str,
    continuation_owner: Option<&str>,
) -> Option<(Option<String>, String, String)> {
    let send_idx = find_top_level_send_call(trimmed)?;
    let open_paren = send_idx + ".send".len();
    let close_paren = find_matching_rparen_slice(trimmed, open_paren)?;
    let inner = &trimmed[open_paren + 1..close_paren];
    let send_prop = parse_send_call_args(inner)?;
    let before_send = trimmed[..send_idx].trim();
    let after_send = trimmed[close_paren + 1..].trim();

    if is_valid_ident(before_send) {
        if after_send.is_empty() {
            let kept = (!comment.trim().is_empty()).then(|| comment.trim().to_string());
            return Some((kept, before_send.to_string(), send_prop));
        }
        if after_send.starts_with('.') {
            let rebuilt =
                with_optional_trailing_comment(format!("{before_send}{after_send}"), comment);
            return Some((Some(rebuilt), before_send.to_string(), send_prop));
        }
    }
    if let Some((lhs, rhs_before)) = before_send.split_once('=') {
        let track = lhs.trim();
        let rhs_head = rhs_before.trim();
        if is_valid_ident(track) && !rhs_head.is_empty() {
            let rebuilt = with_optional_trailing_comment(
                format!("{track} = {rhs_head}{after_send}"),
                comment,
            );
            return Some((Some(rebuilt), track.to_string(), send_prop));
        }
    }
    if !before_send.contains('=')
        && let Some((head, rest)) = before_send.split_once('.')
        && is_valid_ident(head.trim())
        && !rest.trim().is_empty()
        && (after_send.is_empty() || after_send.starts_with('.'))
    {
        let rebuilt = with_optional_trailing_comment(format!("{before_send}{after_send}"), comment);
        return Some((Some(rebuilt), head.trim().to_string(), send_prop));
    }
    if let Some(owner) = continuation_owner {
        if before_send.is_empty() && after_send.is_empty() {
            let kept = (!comment.trim().is_empty()).then(|| comment.trim().to_string());
            return Some((kept, owner.to_string(), send_prop));
        }
        if (before_send.is_empty() && after_send.starts_with('.')) || before_send.starts_with('.') {
            let rebuilt =
                with_optional_trailing_comment(format!("    {before_send}{after_send}"), comment);
            return Some((Some(rebuilt), owner.to_string(), send_prop));
        }
    }
    None
}

#[must_use]
pub fn expand_single_line_mix_block(line: &str) -> Vec<String> {
    let (code, comment) = super::split_line_and_comment(line);
    let header = with_optional_trailing_comment("mix {".to_string(), comment);
    let mut expanded = alloc::vec![header];
    if let (Some(open_b), Some(close_b)) = (code.find('{'), code.rfind('}'))
        && open_b < close_b
    {
        for raw_row in code[open_b + 1..close_b].split(';') {
            let row = raw_row.trim();
            if !row.is_empty() {
                expanded.push(format!("    {row}"));
            }
        }
    }
    expanded.push("}".to_string());
    expanded
}

#[must_use]
pub fn split_semicolon_mix_body_lines(body_lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(body_lines.len());
    for line in body_lines {
        let (code, comment) = super::split_line_and_comment(line);
        if code.contains(';') {
            let mut first = true;
            for raw_row in code.split(';') {
                let row = raw_row.trim();
                if !row.is_empty() {
                    let row_line = if first {
                        first = false;
                        with_optional_trailing_comment(format!("    {row}"), comment)
                    } else {
                        format!("    {row}")
                    };
                    out.push(row_line);
                }
            }
        } else {
            out.push(line.clone());
        }
    }
    out
}

#[must_use]
fn normalize_semicolon_mix_blocks(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0usize;
    while i < lines.len() {
        let (code, _) = super::split_line_and_comment(&lines[i]);
        let t = code.trim();
        if (t.starts_with("mix ") || t.starts_with("mix{")) && t.contains('{') {
            let delta = brace_delta_in_code(code);
            if delta <= 0 {
                if code.contains(';') {
                    out.extend(expand_single_line_mix_block(&lines[i]));
                } else {
                    out.push(lines[i].clone());
                }
                i += 1;
                continue;
            }
            let header = lines[i].clone();
            let mut depth = delta;
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() && depth > 0 {
                let (b_code, _) = super::split_line_and_comment(&lines[i]);
                depth = (depth + brace_delta_in_code(b_code)).max(0);
                if depth == 0 {
                    break;
                }
                body.push(lines[i].clone());
                i += 1;
            }
            out.push(header);
            out.extend(split_semicolon_mix_body_lines(&body));
            if i < lines.len() {
                out.push(lines[i].clone());
                i += 1;
            }
            continue;
        }
        out.push(lines[i].clone());
        i += 1;
    }
    out
}

#[must_use]
fn send_prop_bus_key(prop: &str) -> &str {
    prop.split_once(':').map_or(prop, |(b, _)| b.trim())
}

#[must_use]
fn upsert_mix_row_send_props(code: &str, props: &[String]) -> String {
    let indent_len = code.len() - code.trim_start().len();
    let indent = &code[..indent_len];
    let mut tokens: Vec<String> = code.split_whitespace().map(ToString::to_string).collect();
    if tokens.is_empty() {
        return format!("{indent}{}", props.join(" "));
    }
    for prop in props {
        let bus_colon = format!("{}:", send_prop_bus_key(prop));
        let mut replaced = false;
        let mut idx = 1usize;
        while idx < tokens.len() {
            if tokens[idx] == bus_colon && idx + 1 < tokens.len() {
                if replaced {
                    tokens.drain(idx..=idx + 1);
                } else {
                    tokens[idx..=idx + 1].clone_from_slice(&[
                        bus_colon.clone(),
                        prop[bus_colon.len()..].trim().to_string(),
                    ]);
                    replaced = true;
                    idx += 2;
                }
                continue;
            }
            if tokens[idx].starts_with(&bus_colon) && tokens[idx].len() > bus_colon.len() {
                if replaced {
                    tokens.remove(idx);
                } else {
                    let val = prop[bus_colon.len()..].trim().to_string();
                    tokens.splice(idx..=idx, [bus_colon.clone(), val]);
                    replaced = true;
                    idx += 2;
                }
                continue;
            }
            idx += 1;
        }
        if !replaced {
            tokens.push(bus_colon.clone());
            tokens.push(prop[bus_colon.len()..].trim().to_string());
        }
    }
    format!("{indent}{}", tokens.join(" "))
}

#[must_use]
fn merge_extracted_sends_into_mix(
    mut lines: Vec<String>,
    extracted: &[(String, String)],
) -> Vec<String> {
    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    for (track, prop) in extracted {
        let key = send_prop_bus_key(prop);
        if let Some((_, list)) = grouped.iter_mut().find(|(t, _)| t == track) {
            if let Some(existing) = list.iter_mut().find(|p| send_prop_bus_key(p) == key) {
                existing.clone_from(prop);
            } else {
                list.push(prop.clone());
            }
        } else {
            grouped.push((track.clone(), alloc::vec![prop.clone()]));
        }
    }

    let mut mix_span: Option<(usize, usize)> = None;
    let mut depth = 0isize;
    let mut mix_start: Option<usize> = None;
    for (idx, line) in lines.iter().enumerate() {
        let (code, _) = super::split_line_and_comment(line);
        let t = code.trim();
        if depth == 0 && (t.starts_with("mix ") || t.starts_with("mix{")) && t.contains('{') {
            mix_start = Some(idx);
        }
        depth = (depth + brace_delta_in_code(code)).max(0);
        if let Some(s_idx) = mix_start
            && depth == 0
        {
            mix_span = Some((s_idx, idx));
            break;
        }
    }

    if let Some((s_idx, mut e_idx)) = mix_span {
        if s_idx == e_idx {
            let expanded = expand_single_line_mix_block(&lines[s_idx]);
            let added_len = expanded.len();
            lines.splice(s_idx..=s_idx, expanded);
            e_idx = s_idx + added_len - 1;
        }
        for (track, props) in grouped {
            let mut updated_existing = false;
            for line in &mut lines[s_idx + 1..e_idx] {
                let (code, comment) = super::split_line_and_comment(line);
                let row_trim = code.trim();
                let first_tok = row_trim.split_whitespace().next().unwrap_or("");
                if first_tok.trim_end_matches(':') == track {
                    let merged_code = upsert_mix_row_send_props(code, &props);
                    *line = with_optional_trailing_comment(merged_code, comment);
                    updated_existing = true;
                    break;
                }
            }
            if !updated_existing {
                lines.insert(e_idx, format!("    {track} {}", props.join(" ")));
                e_idx += 1;
            }
        }
        return lines;
    }

    lines.push("mix {".to_string());
    for (track, props) in grouped {
        lines.push(format!("    {track} {}", props.join(" ")));
    }
    lines.push("}".to_string());
    lines
}
