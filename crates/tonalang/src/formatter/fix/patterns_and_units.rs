//! Pattern token, voice/pitch-lock, parameter alias, and dot-unit legacy rewrites.

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

#[must_use]
pub(super) fn replace_outside_strings(src: &str, needle: &str, replacement: &str) -> String {
    if !src.contains(needle) {
        return src.to_string();
    }
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut in_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_str = !in_str;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_str && src[i..].starts_with(needle) {
            out.push_str(replacement);
            i += needle.len();
            continue;
        }
        if let Some(ch) = src[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn replace_tag_word_boundary(src: &str, legacy_tag: &str, canon_tag: &str) -> String {
    if !src.contains(legacy_tag) {
        return src.to_string();
    }
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut in_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_str = !in_str;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_str && src[i..].starts_with(legacy_tag) {
            let end = i + legacy_tag.len();
            let next_is_word =
                end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
            if !next_is_word {
                out.push_str(canon_tag);
                i = end;
                continue;
            }
        }
        if let Some(ch) = src[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Rewrites all `SPEC.md` Appendix B legacy brand/hardware `#tag` spellings (`#rhodes -> #tine_piano`,
/// `#mpc60 -> #vintage_swing`, `#sp1200 -> #gritty_12bit`, `#tr808 -> #sub_boom`, `#tr909 -> #punchy_dance`,
/// `#korg35 -> #sallen_key`, `#moog -> #ladder24`, etc.) outside quoted strings.
#[must_use]
pub(super) fn rewrite_removed_brand_tags(src: &str) -> String {
    if !src.contains('#') {
        return src.to_string();
    }
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut in_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_str = !in_str;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_str && bytes[i] == b'#' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start {
                let lower = src[start..end].to_ascii_lowercase();
                if let Some(canon) =
                    crate::evaluator::constants::removed_brand_tag_replacement(&lower)
                {
                    out.push_str(canon);
                    i = end;
                    continue;
                }
            }
        }
        if let Some(ch) = src[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub(super) fn rewrite_voice_and_pitch_lock(
    code: &str,
    voice_lyrics: &mut Vec<(String, String)>,
) -> String {
    let mut res = code.to_string();

    // 1. #tts / #neural / #ferrislm -> #flm (outside quoted strings)
    for legacy_model in ["#tts", "#neural", "#ferrislm"] {
        res = replace_tag_word_boundary(&res, legacy_model, "#flm");
    }

    // 2. .PitchLock / .pitchlock -> .pitch_lock; standalone `x = PitchLock(...)` -> `x = Audio().pitch_lock(...)`
    for legacy_pl in [".PitchLock(", ".pitchlock("] {
        res = replace_outside_strings(&res, legacy_pl, ".pitch_lock(");
    }
    if res.contains("PitchLock(") {
        let repl = if res.trim_start().starts_with("preset ") {
            ".pitch_lock("
        } else {
            "Audio().pitch_lock("
        };
        res = replace_outside_strings(&res, "PitchLock(", repl);
    }
    res = rewrite_pitch_lock_key_kwarg(&res);

    // 3. Voice("words", ...) -> Voice(...) + record lyric line for track
    if let Some(idx) = res.find("Voice(") {
        let lhs_track = res[..idx]
            .split('=')
            .next()
            .map(str::trim)
            .filter(|s| is_valid_ident(s))
            .map(ToString::to_string);
        let rest = &res[idx + 6..];
        if let Some(rparen) = rest.find(')') {
            let inside = rest[..rparen].trim();
            if let Some(after_open) = inside.strip_prefix('"')
                && let Some(close_quote) = after_open.find('"')
            {
                let words = &after_open[..close_quote];
                if let Some(track) = lhs_track
                    && !words.is_empty()
                {
                    voice_lyrics.push((track, format!("\"{words}\"")));
                }
                let after_quote = after_open[close_quote + 1..].trim();
                let new_inside = if let Some(comma_rest) = after_quote.strip_prefix(',') {
                    comma_rest.trim()
                } else {
                    ""
                };
                res = format!("{}Voice({new_inside}){}", &res[..idx], &rest[rparen + 1..]);
            }
        }
    }

    // 4. <track>.text("...") or <track>.text = "..." -> record lyric line and remove statement
    let trimmed = res.trim();
    if let Some((lhs, rhs)) = trimmed.split_once(".text") {
        let track = lhs.trim();
        let after_text = rhs.trim_start();
        if (after_text.starts_with('=') || after_text.starts_with('('))
            && let Some(q1) = after_text.find('"')
            && let Some(q2) = after_text[q1 + 1..].find('"')
        {
            let words = &after_text[q1 + 1..q1 + 1 + q2];
            if is_valid_ident(track) && !words.is_empty() {
                voice_lyrics.push((track.to_string(), format!("\"{words}\"")));
            }
            if after_text.starts_with('=') {
                return String::new();
            }
        }
    }
    if trimmed.starts_with(".text(") || trimmed.starts_with(".text =") {
        return String::new();
    }
    if let Some(pos) = res.find(".text(")
        && let Some(end) = res[pos..].find(')')
    {
        let before = res[..pos].trim();
        if is_valid_ident(before) {
            return String::new();
        }
        res = format!("{}{}", &res[..pos], &res[pos + end + 1..]);
    }

    res
}

fn rewrite_pitch_lock_key_kwarg(src: &str) -> String {
    let needle = ".pitch_lock(";
    let Some(mut search_pos) = src.find(needle) else {
        return src.to_string();
    };
    let mut work = src.to_string();
    loop {
        let open_paren = search_pos + needle.len() - 1;
        let bytes = work.as_bytes();
        let mut depth = 0usize;
        let mut close_paren = None;
        for (idx, &b) in bytes.iter().enumerate().skip(open_paren) {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    close_paren = Some(idx);
                    break;
                }
            }
        }
        let Some(cp) = close_paren else {
            break;
        };
        let inside = &work[open_paren + 1..cp];
        let mut rewritten = String::with_capacity(inside.len());
        let ib = inside.as_bytes();
        let mut k = 0usize;
        while k < ib.len() {
            let prev_word =
                k > 0 && (ib[k - 1].is_ascii_alphanumeric() || matches!(ib[k - 1], b'_' | b'#'));
            if !prev_word && inside[k..].starts_with("key:") {
                rewritten.push_str("root:");
                k += 4;
                continue;
            }
            if let Some(ch) = inside[k..].chars().next() {
                rewritten.push(ch);
                k += ch.len_utf8();
            } else {
                break;
            }
        }
        work.replace_range(open_paren + 1..cp, &rewritten);
        let next_start = open_paren + 1 + rewritten.len() + 1;
        if next_start >= work.len() {
            break;
        }
        if let Some(rel) = work[next_start..].find(needle) {
            search_pos = next_start + rel;
        } else {
            break;
        }
    }
    work
}

fn rewrite_legacy_filter_call(mut work: String, call_prefix: &str, filter_tag: &str) -> String {
    let open_prefix = format!("{call_prefix}(");
    while let Some(l_idx) = work.find(&open_prefix) {
        let open_paren = l_idx + call_prefix.len();
        let bytes = work.as_bytes();
        let mut depth = 0usize;
        let mut in_str = false;
        let mut close_paren = None;
        for (j, &b) in bytes.iter().enumerate().skip(open_paren) {
            if b == b'"' && !is_escaped_quote(bytes, j) {
                in_str = !in_str;
            } else if !in_str {
                if b == b'(' {
                    depth += 1;
                } else if b == b')' {
                    depth -= 1;
                    if depth == 0 {
                        close_paren = Some(j);
                        break;
                    }
                }
            }
        }
        if let Some(cp) = close_paren {
            let inside = work[open_paren + 1..cp].trim();
            let replacement = if inside.is_empty() {
                format!(".lpf(type: {filter_tag})")
            } else if inside.contains("type:") {
                format!(".lpf({inside})")
            } else {
                format!(".lpf({inside}, type: {filter_tag})")
            };
            work.replace_range(l_idx..=cp, &replacement);
        } else {
            break;
        }
    }
    work
}

pub(super) fn rewrite_param_and_fx_aliases(code: &str) -> String {
    const PARAM_ALIASES: &[(&str, &str)] = &[
        ("resonance:", "res:"),
        ("threshold:", "thresh:"),
        ("low_gain:", "low:"),
        ("mid_gain:", "mid:"),
        ("high_gain:", "high:"),
        ("room_size:", "room:"),
        ("damping:", "damp:"),
        ("duration:", "dur:"),
        ("length:", "dur:"),
        ("len:", "dur:"),
        ("cut:", "cutoff:"),
        ("dec:", "decay:"),
        ("att:", "attack:"),
        ("sus:", "sustain:"),
        ("rel:", "release:"),
        ("volume:", "gain:"),
        ("vol:", "gain:"),
        ("level:", "gain:"),
        ("amp:", "gain:"),
        ("backend:", "model:"),
        ("engine:", "model:"),
        ("retune:", "speed:"),
        ("formant_shift:", "formant:"),
        ("pitch_shift:", "transpose:"),
        ("palette:", "theme:"),
    ];

    let mut work = code.replace(".ping_pong_delay(", ".ping_pong(");
    for (legacy_filter, filter_tag) in [(".ladder", "#ladder"), (".zdf", "#svf"), (".svf", "#svf")]
    {
        work = rewrite_legacy_filter_call(work, legacy_filter, filter_tag);
    }

    let bytes = work.as_bytes();
    let mut out = String::with_capacity(work.len());
    let mut i = 0usize;
    let mut in_string = false;

    while i < bytes.len() {
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_string = !in_string;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_string {
            let dot_ident_start = if i > 0 && bytes[i - 1] == b'.' {
                trailing_ident_before_dot(&out)
            } else {
                None
            };
            let prev_blocks_alias = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b'#'
                    || (bytes[i - 1] == b'.' && dot_ident_start.is_none()));
            if !prev_blocks_alias {
                let rest = &work[i..];
                if let Some(&(old_k, new_k)) = PARAM_ALIASES
                    .iter()
                    .find(|&&(old_k, _)| rest.starts_with(old_k))
                {
                    if let Some(ident_start) = dot_ident_start {
                        let prefix_ident = &out[ident_start..out.len() - 1];
                        let new_leaf = new_k.trim_end_matches(':');
                        if crate::audio_engine_bridge::drum_params::is_known_drum_voice(
                            prefix_ident,
                        ) && !crate::audio_engine_bridge::drum_params::is_valid_drum_subpad_param(
                            new_leaf,
                        ) {
                            out.truncate(ident_start);
                        }
                    }
                    out.push_str(new_k);
                    i += old_k.len();
                    continue;
                }
            }
        }
        if let Some(ch) = work[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

#[must_use]
fn trailing_ident_before_dot(out: &str) -> Option<usize> {
    let without_dot = out.strip_suffix('.')?;
    let ident_start = without_dot
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |p| p + 1);
    let ident = &without_dot[ident_start..];
    if ident.is_empty() || !ident.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some(ident_start)
}

pub(super) fn rewrite_video_out_preset_line(
    code: &str,
    video_out_paren_depth: &mut usize,
) -> String {
    let starts_video_out = code.contains("VideoOut(");
    if !starts_video_out && *video_out_paren_depth == 0 {
        return code.to_string();
    }
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut i = 0usize;
    let mut in_str = false;
    let mut active = *video_out_paren_depth > 0;
    while i < bytes.len() {
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_str = !in_str;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_str {
            if !active && code[i..].starts_with("VideoOut(") {
                active = true;
                *video_out_paren_depth = 1;
                out.push_str("VideoOut(");
                i += "VideoOut(".len();
                continue;
            }
            if active {
                if bytes[i] == b'(' {
                    *video_out_paren_depth += 1;
                } else if bytes[i] == b')' {
                    *video_out_paren_depth = video_out_paren_depth.saturating_sub(1);
                    if *video_out_paren_depth == 0 {
                        active = false;
                    }
                }
                let prev_word = i > 0
                    && (bytes[i - 1].is_ascii_alphanumeric()
                        || matches!(bytes[i - 1], b'_' | b'#' | b'.'));
                if !prev_word && code[i..].starts_with("preset:") {
                    out.push_str("scene:");
                    i += "preset:".len();
                    continue;
                }
            }
        }
        if let Some(ch) = code[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub(super) fn rewrite_patterns_in_code(code: &str, bracket_depth: &mut usize) -> String {
    let mut out = String::with_capacity(code.len());
    let mut i = 0usize;
    let bytes = code.as_bytes();

    if *bracket_depth > 0 {
        let mut in_str = false;
        let mut close_pos = None;
        for (j, &b) in bytes.iter().enumerate() {
            if b == b'"' && !is_escaped_quote(bytes, j) {
                in_str = !in_str;
            } else if !in_str {
                if b == b'[' {
                    *bracket_depth += 1;
                } else if b == b']' {
                    *bracket_depth = bracket_depth.saturating_sub(1);
                    if *bracket_depth == 0 {
                        close_pos = Some(j);
                        break;
                    }
                }
            }
        }
        if let Some(cp) = close_pos {
            out.push_str(&fix_pattern_tokens(&code[..cp]));
            out.push(']');
            i = cp + 1;
        } else {
            return fix_pattern_tokens(code);
        }
    }

    let mut line_in_str = false;
    while i < bytes.len() {
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            line_in_str = !line_in_str;
            out.push('"');
            i += 1;
            continue;
        }
        if !line_in_str && bytes[i] == b'[' {
            let expr_array_ctx = is_expression_array_context(&code[..i]);
            if let Some(close_idx) = find_matching_rbracket(code, i) {
                let bracket_slice = &code[i..=close_idx];
                let inner = &code[i + 1..close_idx];
                if !expr_array_ctx
                    && let Some(hold_rewritten) =
                        try_rewrite_hold_or_vel_tuple(bracket_slice, false)
                {
                    if hold_rewritten.contains(" * ") {
                        out.push_str(&hold_rewritten);
                    } else {
                        out.push('[');
                        out.push_str(&hold_rewritten);
                        out.push(']');
                    }
                    i = close_idx + 1;
                    continue;
                }
                let fixed_inner = fix_bracket_tokens(inner, expr_array_ctx);
                out.push('[');
                out.push_str(&fixed_inner);
                out.push(']');
                i = close_idx + 1;
                continue;
            }
            let mut in_str = false;
            for (rel_idx, &b) in bytes[i..].iter().enumerate() {
                if b == b'"' && !is_escaped_quote(bytes, i + rel_idx) {
                    in_str = !in_str;
                } else if !in_str {
                    if b == b'[' {
                        *bracket_depth += 1;
                    } else if b == b']' {
                        *bracket_depth = bracket_depth.saturating_sub(1);
                    }
                }
            }
            out.push('[');
            out.push_str(&fix_pattern_tokens(&code[i + 1..]));
            return out;
        }
        if let Some(ch) = code[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

#[must_use]
pub(super) const fn is_escaped_quote(bytes: &[u8], quote_idx: usize) -> bool {
    crate::formatter::is_escaped_quote(bytes, quote_idx)
}

#[must_use]
pub(super) const fn find_triple_quote_outside_single_string(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_str
            && i + 2 < bytes.len()
            && bytes[i] == b'"'
            && bytes[i + 1] == b'"'
            && bytes[i + 2] == b'"'
        {
            return Some(i);
        }
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str && i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        i += 1;
    }
    None
}

pub(super) const fn advance_triple_quote_state(line: &str, in_triple: &mut bool) {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_str
            && i + 2 < bytes.len()
            && bytes[i] == b'"'
            && bytes[i + 1] == b'"'
            && bytes[i + 2] == b'"'
        {
            *in_triple = !*in_triple;
            i += 3;
            continue;
        }
        if *in_triple {
            i += 1;
            continue;
        }
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str && i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        i += 1;
    }
}

#[must_use]
fn is_expression_array_context(prefix: &str) -> bool {
    let trimmed = prefix.trim_end();
    if trimmed.is_empty() {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.ends_with(".play(") || low.ends_with(".step(") || low.ends_with(".steps(") {
        return false;
    }
    if trimmed.ends_with(['=', ':', ',', '(']) {
        return true;
    }
    low.strip_suffix("return").is_some_and(|before| {
        before
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
    })
}

pub(super) fn find_matching_rbracket(code: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_str = false;
    let bytes = code.as_bytes();
    for (j, &b) in bytes.iter().enumerate().skip(open_idx) {
        if b == b'"' && !is_escaped_quote(bytes, j) {
            in_str = !in_str;
        } else if !in_str {
            if b == b'[' {
                depth += 1;
            } else if b == b']' {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
        }
    }
    None
}

#[must_use]
fn is_note_pitch_token(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if !matches!(bytes[0], b'A'..=b'G') {
        return false;
    }
    let mut idx = 1;
    if idx < bytes.len() && (bytes[idx] == b'#' || bytes[idx] == b'b') {
        idx += 1;
    }
    idx + 1 == bytes.len() && bytes[idx].is_ascii_digit()
}

fn try_rewrite_hold_or_vel_tuple(bracket_tok: &str, expr_array_ctx: bool) -> Option<String> {
    const MAX_SLICE_VELOCITY_TUPLE_INDEX: u32 = 31;
    const MAX_NOTE_VELOCITY_TUPLE: f64 = 1.5;
    const MAX_SLICE_VELOCITY_TUPLE: f64 = 1.0;
    let trimmed = bracket_tok.trim().trim_end_matches(',');
    if !(trimmed.starts_with('[') && trimmed.ends_with(']')) {
        return None;
    }
    if find_matching_rbracket(trimmed, 0) != Some(trimmed.len() - 1) {
        return None;
    }
    let inner = trimmed[1..trimmed.len() - 1].trim();
    let (first, second, has_comma) = if let Some(comma_idx) = find_top_level_comma(inner) {
        (
            inner[..comma_idx].trim(),
            inner[comma_idx + 1..].trim(),
            true,
        )
    } else if let [f, s] = inner.split_whitespace().collect::<Vec<_>>().as_slice() {
        (*f, *s, false)
    } else {
        return None;
    };
    if first.is_empty() || second.is_empty() || find_top_level_comma(second).is_some() {
        return None;
    }
    if !expr_array_ctx && let Some(hold_val) = second.strip_prefix("hold:").map(str::trim) {
        let fixed_first = if first.starts_with('[') && first.ends_with(']') {
            format!("[{}]", fix_pattern_tokens(&first[1..first.len() - 1]))
        } else {
            fix_single_step_token(first, false)
        };
        for bar_suf in [".bars", ".bar", "bars", "bar"] {
            if let Some(num_str) = hold_val.strip_suffix(bar_suf) {
                let n = num_str.trim();
                if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    return Some(format!("{fixed_first} * {n}"));
                }
            }
        }
        if !hold_val.is_empty() && hold_val.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return Some(format!("{fixed_first}:{hold_val}"));
        }
    }
    let is_note_vel = is_note_pitch_token(first) && (!expr_array_ctx || !has_comma);
    let is_slice_vel = !expr_array_ctx
        && has_comma
        && first
            .parse::<u32>()
            .is_ok_and(|idx| idx <= MAX_SLICE_VELOCITY_TUPLE_INDEX)
        && second.contains('.');
    let max_vel = if is_note_vel {
        MAX_NOTE_VELOCITY_TUPLE
    } else {
        MAX_SLICE_VELOCITY_TUPLE
    };
    if (is_note_vel || is_slice_vel)
        && second.bytes().any(|b| b.is_ascii_digit())
        && second.chars().all(|c| c.is_ascii_digit() || c == '.')
        && let Ok(vel) = second.parse::<f64>()
        && (0.0..=max_vel).contains(&vel)
    {
        let norm_vel = if vel > MAX_SLICE_VELOCITY_TUPLE {
            "1"
        } else {
            second
        };
        return Some(format!("{first}@{norm_vel}"));
    }
    None
}

fn find_top_level_comma(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut in_str = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'"' && !is_escaped_quote(bytes, idx) {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        match b {
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b',' if bracket_depth == 0 && paren_depth == 0 => return Some(idx),
            _ => {}
        }
    }
    None
}

fn fix_pattern_tokens(inner: &str) -> String {
    fix_bracket_tokens(inner, false)
}

#[must_use]
fn is_plain_expr_literal_token(tok: &str) -> bool {
    let clean = tok.trim().trim_end_matches(',').trim();
    if clean.starts_with('"')
        && clean.ends_with('"')
        && clean != "\".\""
        && !clean.starts_with("\".:")
    {
        return true;
    }
    if clean.starts_with('[')
        && clean.ends_with(']')
        && find_matching_rbracket(clean, 0) == Some(clean.len() - 1)
    {
        let inner = clean[1..clean.len() - 1].trim();
        return inner.is_empty()
            || split_top_level_expr_items(inner)
                .into_iter()
                .all(is_plain_expr_literal_token);
    }
    let num_part = clean.strip_prefix(['+', '-']).unwrap_or(clean);
    !num_part.is_empty()
        && num_part != "."
        && num_part.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

#[must_use]
fn split_top_level_expr_items(inner: &str) -> Vec<&str> {
    let bytes = inner.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut in_str = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'"' && !is_escaped_quote(bytes, idx) {
            in_str = !in_str;
            continue;
        }
        if !in_str {
            match b {
                b'[' => bracket_depth += 1,
                b']' => bracket_depth = bracket_depth.saturating_sub(1),
                b'(' => paren_depth += 1,
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b',' if bracket_depth == 0 && paren_depth == 0 => {
                    let seg = inner[start..idx].trim();
                    if !seg.is_empty() {
                        out.push(seg);
                    }
                    start = idx + 1;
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

fn fix_bracket_tokens(inner: &str, expr_array_ctx: bool) -> String {
    let mut tokens = Vec::new();
    let mut idx = 0;
    let bytes = inner.as_bytes();

    while idx < bytes.len() {
        if bytes[idx].is_ascii_whitespace() || bytes[idx] == b',' {
            idx += 1;
            continue;
        }
        if bytes[idx] == b'"' {
            let start = idx;
            idx += 1;
            while idx < bytes.len() {
                if bytes[idx] == b'"' && !is_escaped_quote(bytes, idx) {
                    idx += 1;
                    break;
                }
                idx += 1;
            }
            tokens.push(&inner[start..idx]);
            continue;
        }
        if bytes[idx] == b'['
            && let Some(close_idx) = find_matching_rbracket(inner, idx)
        {
            let mut end = close_idx + 1;
            if end < bytes.len() && bytes[end] == b',' {
                end += 1;
            }
            tokens.push(&inner[idx..end]);
            idx = end;
            continue;
        }
        if bytes[idx] == b'<' {
            let start = idx;
            while idx < bytes.len() && bytes[idx] != b'>' {
                idx += 1;
            }
            if idx < bytes.len() {
                idx += 1;
            }
            let mut paren_depth = 0usize;
            while idx < bytes.len() {
                if bytes[idx] == b'(' {
                    paren_depth += 1;
                } else if bytes[idx] == b')' {
                    paren_depth = paren_depth.saturating_sub(1);
                } else if (bytes[idx].is_ascii_whitespace() || bytes[idx] == b',')
                    && paren_depth == 0
                {
                    break;
                }
                idx += 1;
            }
            tokens.push(&inner[start..idx]);
            continue;
        }
        let start = idx;
        let mut paren_depth = 0usize;
        let mut in_str = false;
        while idx < bytes.len() {
            if bytes[idx] == b'"' && !is_escaped_quote(bytes, idx) {
                in_str = !in_str;
            } else if !in_str {
                if bytes[idx] == b'(' {
                    paren_depth += 1;
                } else if bytes[idx] == b')' {
                    paren_depth = paren_depth.saturating_sub(1);
                } else if (bytes[idx].is_ascii_whitespace() || bytes[idx] == b',')
                    && paren_depth == 0
                {
                    break;
                }
            }
            idx += 1;
        }
        tokens.push(&inner[start..idx]);
    }

    let preserve_commas = !tokens.is_empty()
        && inner.contains(',')
        && (tokens.iter().all(|t| {
            t.starts_with('"') && t.ends_with('"') && *t != "\".\"" && !t.starts_with("\".:")
        }) || (expr_array_ctx && tokens.iter().all(|t| is_plain_expr_literal_token(t))));

    let mut fixed_tokens = Vec::with_capacity(tokens.len());
    for tok in tokens {
        fixed_tokens.push(fix_single_step_token(tok, expr_array_ctx));
    }

    if preserve_commas {
        fixed_tokens.join(", ")
    } else {
        fixed_tokens.join(" ")
    }
}

fn fix_single_step_token(token: &str, expr_array_ctx: bool) -> String {
    if let Some(rewritten) = try_rewrite_hold_or_vel_tuple(token, expr_array_ctx) {
        return rewritten;
    }
    let clean_tok = token.trim_end_matches(',');
    if clean_tok.starts_with('[')
        && clean_tok.ends_with(']')
        && find_matching_rbracket(clean_tok, 0) == Some(clean_tok.len() - 1)
    {
        let inner = &clean_tok[1..clean_tok.len() - 1];
        return format!("[{}]", fix_bracket_tokens(inner, expr_array_ctx));
    }
    // Legacy . rests -> _, standalone - tie -> ~
    if clean_tok == "." || clean_tok == "\".\"" {
        return "_".to_string();
    }
    if clean_tok.starts_with('"') && clean_tok.ends_with('"') && clean_tok.len() >= 2 {
        return clean_tok.to_string();
    }
    if clean_tok == "-" {
        return "~".to_string();
    }
    if let Some(dur) = clean_tok.strip_prefix(".:") {
        return format!("_:{dur}");
    }

    // Velocity / probability percentage: @80% -> @0.8, @8 -> @0.8, ?70% -> ?0.7
    let mut res = clean_tok.to_string();
    if let Some(at_idx) = res.find('@') {
        let after_at = &res[at_idx + 1..];
        if let Some(pct_idx) = after_at.find('%') {
            let num_str = &after_at[..pct_idx];
            match num_str.parse::<f64>() {
                Ok(pct) => {
                    let dec_str = format_clean_dec(pct / 100.0);
                    let trailing = &after_at[pct_idx + 1..];
                    res = format!("{}{dec_str}{trailing}", &res[..=at_idx]);
                }
                Err(err) => {
                    tracing::trace!(num_str, error = %err, "Skipping @% normalization on non-numeric modifier");
                }
            }
        } else if let Some(first_ch) = after_at.chars().next()
            && matches!(first_ch, '2'..='9')
            && !after_at[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.')
        {
            let dec = f64::from(first_ch as u8 - b'0') / 10.0;
            let dec_str = format_clean_dec(dec);
            let trailing = &after_at[1..];
            res = format!("{}{dec_str}{trailing}", &res[..=at_idx]);
        }
    }
    if let Some(q_idx) = res.find('?') {
        let after_q = &res[q_idx + 1..];
        if let Some(pct_idx) = after_q.find('%') {
            let num_str = &after_q[..pct_idx];
            match num_str.parse::<f64>() {
                Ok(pct) => {
                    let dec_str = format_clean_dec(pct / 100.0);
                    let trailing = &after_q[pct_idx + 1..];
                    res = format!("{}{dec_str}{trailing}", &res[..=q_idx]);
                }
                Err(err) => {
                    tracing::trace!(num_str, error = %err, "Skipping ?% normalization on non-numeric modifier");
                }
            }
        }
    }

    // Legacy loop condition suffixes: :1st, :2nd, :3rd, :4th, :last, :not_1st, :odd, :even, :fill, :2of4 -> ?1st, ..., ?2of4
    for cond in [
        "1st", "2nd", "3rd", "4th", "last", "not_1st", "odd", "even", "fill", "2of4",
    ] {
        let legacy_suf = format!(":{cond}");
        if let Some(prefix) = res.strip_suffix(&legacy_suf)
            && !prefix.is_empty()
        {
            res = format!("{prefix}?{cond}");
            break;
        }
    }

    // Dynamic prefixes: !C3 -> C3@1, ~C3 -> C3@0.35, ?Eb3 -> Eb3?, ~6 -> 6.rev, 12^+5 -> 12(pitch: +5semitones)
    if res.starts_with('!') && res[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return format!("{}@1", &res[1..]);
    }
    if res.starts_with('~') && res[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return format!("{}@0.35", &res[1..]);
    }
    if res.starts_with('~')
        && !res[1..].is_empty()
        && res[1..].chars().all(|c: char| c.is_ascii_digit())
    {
        return format!("{}.rev", &res[1..]);
    }
    if res.starts_with('?') && res[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return format!("{}?", &res[1..]);
    }
    if let Some((slice_str, shift_str)) = res.split_once('^')
        && !slice_str.is_empty()
        && slice_str.chars().all(|c: char| c.is_ascii_digit())
        && !shift_str.is_empty()
    {
        let (sign, digits) = if let Some(d) = shift_str.strip_prefix('+') {
            ("+", d)
        } else if let Some(d) = shift_str.strip_prefix('-') {
            ("-", d)
        } else {
            ("+", shift_str)
        };
        if !digits.is_empty() && digits.chars().all(|c: char| c.is_ascii_digit()) {
            let unit = if digits == "1" {
                "semitone"
            } else {
                "semitones"
            };
            return format!("{slice_str}(pitch: {sign}{digits}{unit})");
        }
    }

    res
}

fn format_clean_dec(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub(super) fn is_valid_ident(s: &str) -> bool {
    let trimmed = s.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn rewrite_dot_units(code: &str) -> String {
    const UNITS: [&str; 20] = [
        "semitones",
        "semitone",
        "octaves",
        "octave",
        "beats",
        "beat",
        "cents",
        "cent",
        "bars",
        "bar",
        "khz",
        "secs",
        "sec",
        "oct",
        "bt",
        "hz",
        "ms",
        "db",
        "st",
        "s",
    ];
    const LEGACY_UNITS: [(&str, &str); 4] = [
        ("secs", "s"),
        ("sec", "s"),
        ("oct", "octaves"),
        ("bt", "beats"),
    ];
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        if bytes[i] == b'"' && !is_escaped_quote(bytes, i) {
            in_string = !in_string;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_string && bytes[i] == b'.' && i > 0 && bytes[i - 1].is_ascii_digit() {
            let rest = &code[i + 1..];
            if let Some(&u) = UNITS.iter().find(|&&u| {
                rest.strip_prefix(u).is_some_and(|after| {
                    !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                })
            }) {
                let canon_u = match u {
                    "sec" | "secs" => "s",
                    "bt" => "beats",
                    "oct" => "octaves",
                    other => other,
                };
                out.push_str(canon_u);
                i += 1 + u.len();
                continue;
            }
        }
        if !in_string && i > 0 && bytes[i - 1].is_ascii_digit() {
            let rest = &code[i..];
            if let Some(&(legacy_u, canon_u)) = LEGACY_UNITS.iter().find(|&&(legacy_u, _)| {
                rest.strip_prefix(legacy_u).is_some_and(|after| {
                    !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                })
            }) {
                out.push_str(canon_u);
                i += legacy_u.len();
                continue;
            }
        }
        if !in_string
            && bytes[i].is_ascii_digit()
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || matches!(bytes[i - 1], b'_' | b'@' | b'?')))
        {
            let mut k = i + 1;
            let mut saw_dot = false;
            while k < bytes.len() {
                if bytes[k].is_ascii_digit() {
                    k += 1;
                } else if !saw_dot
                    && bytes[k] == b'.'
                    && k + 1 < bytes.len()
                    && bytes[k + 1].is_ascii_digit()
                {
                    saw_dot = true;
                    k += 1;
                } else {
                    break;
                }
            }
            if k < bytes.len()
                && bytes[k] == b'%'
                && (k + 1 >= bytes.len()
                    || !(bytes[k + 1].is_ascii_alphanumeric()
                        || matches!(bytes[k + 1], b'_' | b'(')))
                && let Ok(num_val) = code[i..k].parse::<f64>()
            {
                out.push_str(&format_clean_dec(num_val / 100.0));
                i = k + 1;
                continue;
            }
        }
        if let Some(ch) = code[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}
