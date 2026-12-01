//! Rewriter for legacy / deprecated `Tona` syntax (SPEC.md Appendix B).
//!
//! Upgrades:
//! - legacy `.` rests -> `_` (and `.:4` -> `_:4`)
//! - `arrangement { }` -> `song { }`
//! - `perform { }` -> `live { }`
//! - `@80%` -> `@0.8`, `?70%` -> `?0.7`, `!C3` -> `C3@1`, `~C3` -> `C3@0.35`, `?Eb3` -> `Eb3?`
//! - `~>` -> `->`
//! - `in 4.bars` -> `over 4.bars`
//! - `.step([...])` / `.play([...])` -> `[...]`
//! - `let x =` / `synth x:` / `inst x:` / `const x =` -> `x =`
//! - `> device pipes` -> `.device(...)` method chains
//! - `tempo:` -> `bpm:`, `key:` -> `root:`
//! - `section #name(dur)` -> `#name dur`

extern crate alloc;

mod patterns_and_units;
pub(crate) mod pipes_and_decls;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use self::{
    patterns_and_units::{
        advance_triple_quote_state, find_matching_rbracket,
        find_triple_quote_outside_single_string, is_valid_ident, rewrite_dot_units,
        rewrite_param_and_fx_aliases, rewrite_patterns_in_code, rewrite_removed_brand_tags,
        rewrite_video_out_preset_line, rewrite_voice_and_pitch_lock,
    },
    pipes_and_decls::{
        rejoin_chord_cluster_modifiers, rewrite_bus_sum_pipe, rewrite_declarations,
        rewrite_device_pipes, rewrite_duck_bracket_call, rewrite_sends_into_mix_lines,
    },
};

/// Alias for [`apply_legacy_fixes`] used by single-dialect rewrite callers.
#[must_use]
pub fn fix_deprecated_syntax(input: &str) -> String {
    apply_legacy_fixes(input)
}

/// Applies all SPEC Appendix B legacy syntax fixes to the given source text.
#[must_use]
pub fn apply_legacy_fixes(input: &str) -> String {
    let raw_lines: Vec<&str> = input.lines().collect();
    let mut out_lines = Vec::new();
    let mut voice_lyrics: Vec<(String, String)> = Vec::new();
    let mut pending_voice_lyric: Option<(String, String, usize)> = None;
    let mut section_bar_lengths: Vec<(String, f64)> = Vec::new();
    let mut in_song_block = false;
    let mut song_brace_depth = 0usize;
    let mut song_bar_cursor: Option<f64> = Some(1.0);
    let mut in_live_block = false;
    let mut live_brace_depth = 0usize;
    let mut multiline_bracket_depth = 0usize;
    let mut video_out_paren_depth = 0usize;
    let mut in_multiline_triple_string = false;

    for (line_idx, &line) in raw_lines.iter().enumerate() {
        if in_multiline_triple_string {
            out_lines.push(line.to_string());
            advance_triple_quote_state(line, &mut in_multiline_triple_string);
            continue;
        }
        if let Some(tq_idx) = find_triple_quote_outside_single_string(line) {
            let prefix = &line[..tq_idx];
            let suffix = &line[tq_idx..];
            let rewritten_prefix = if prefix.trim().is_empty() {
                prefix.to_string()
            } else {
                let indent_len = prefix.len() - prefix.trim_start().len();
                let indent = &prefix[..indent_len];
                let decl_fixed = rewrite_declarations(&rewrite_block_and_setting_keywords(prefix));
                let trimmed_decl = decl_fixed.trim_start();
                format!("{indent}{trimmed_decl}")
            };
            out_lines.push(format!("{rewritten_prefix}{suffix}"));
            advance_triple_quote_state(line, &mut in_multiline_triple_string);
            continue;
        }

        let (code, comment) = split_line_and_comment(line);
        if code.trim().is_empty() {
            out_lines.push(line.to_string());
            continue;
        }

        let mut fixed = code.to_string();

        // 1. Keyword upgrades: arrangement -> song, perform -> live, tempo: -> bpm:, key: -> root:
        fixed = rewrite_block_and_setting_keywords(&fixed);

        // 2. Declaration prefixes: let x = / const x = / synth x: / inst x: -> x =
        fixed = rewrite_declarations(&fixed);

        // 3. Section header: section #name(dur) -> #name dur
        fixed = rewrite_section_headers(&fixed);

        // 4. Glides & ramps: ~> -> ->, x -> body lambdas -> =>, in <time> -> over <time>
        fixed = rewrite_glides_and_ramps(&fixed);

        // 5. Bus sum pipes `[k s] > Bus(...)` -> `Bus(k, s, ...)` & bare pipes `> / |> fx(...)` -> `.fx(...)`
        fixed = rewrite_bus_sum_pipe(&fixed);
        fixed = rewrite_device_pipes(&fixed);

        // 6. Step/play/chords calls: .step([...]) / .play([...]) / .chords([...], step: 1bar) -> [...] & .duck [a b] -> .duck(a, b)
        fixed = rewrite_duck_bracket_call(&fixed);
        fixed = rewrite_step_play_calls(&fixed);

        // 7. Voice, VideoOut, and PitchLock upgrades
        fixed = rewrite_voice_and_pitch_lock(&fixed, &mut voice_lyrics);
        fixed = rewrite_video_out_preset_line(&fixed, &mut video_out_paren_depth);

        // 8. Parameter aliases, legacy brand `#tag` migrations, and filter/FX aliases
        fixed = rewrite_param_and_fx_aliases(&fixed);
        let trimmed_pre_tag = fixed.trim();
        let on_arrangement_line = trimmed_pre_tag.starts_with("song ")
            || trimmed_pre_tag.starts_with("song{")
            || trimmed_pre_tag.starts_with("live ")
            || trimmed_pre_tag.starts_with("live{");
        if !in_song_block
            && !in_live_block
            && !on_arrangement_line
            && parse_section_header_bars(trimmed_pre_tag).is_none()
        {
            fixed = rewrite_removed_brand_tags(&fixed);
        }

        let prev_bracket_depth = multiline_bracket_depth;
        // 9. Bracket pattern fixes: . rests -> _, @80% -> @0.8, !C3 -> C3@1, 12^+5 -> 12(pitch: +5semitones), etc.
        fixed = rewrite_patterns_in_code(&fixed, &mut multiline_bracket_depth);
        fixed = rejoin_chord_cluster_modifiers(&fixed);

        // 10. Dot-qualified units -> glued units: 80.ms -> 80ms, 400.hz -> 400hz, 4.bars -> 4bars
        fixed = rewrite_dot_units(&fixed);

        // 10b. Record `#section Nbars` lengths and rewrite legacy `song { start..end #sec }` rows
        if let Some((sec_name, sec_bars)) = parse_section_header_bars(fixed.trim()) {
            if let Some(existing) = section_bar_lengths.iter_mut().find(|(n, _)| n == &sec_name) {
                existing.1 = sec_bars;
            } else {
                section_bar_lengths.push((sec_name, sec_bars));
            }
        }
        if in_song_block && song_brace_depth == 1 {
            fixed = rewrite_song_range_row(&fixed, &section_bar_lengths, &mut song_bar_cursor);
        }

        // Reconstruct line with original indentation and comment
        let indent_len = code.len() - code.trim_start().len();
        let indent = &code[..indent_len];
        let trimmed_fixed = fixed.trim();

        if trimmed_fixed.is_empty() && comment.is_empty() {
            continue;
        }

        // Expand single-line `#sec Nbars { vx [...] }` when `vx` has a pending Voice lyric
        if prev_bracket_depth == 0
            && multiline_bracket_depth == 0
            && let Some(expanded) =
                try_expand_inline_section_voice_lyric(indent, trimmed_fixed, comment, &voice_lyrics)
        {
            out_lines.extend(expanded);
            update_song_block_tracking(
                trimmed_fixed,
                &mut in_song_block,
                &mut song_brace_depth,
                &mut song_bar_cursor,
            );
            update_live_block_tracking(trimmed_fixed, &mut in_live_block, &mut live_brace_depth);
            continue;
        }

        let final_line = if comment.is_empty() {
            format!("{indent}{trimmed_fixed}")
        } else if trimmed_fixed.is_empty() {
            format!("{indent}{comment}")
        } else {
            format!("{indent}{trimmed_fixed}  {comment}")
        };

        out_lines.push(final_line);

        update_song_block_tracking(
            trimmed_fixed,
            &mut in_song_block,
            &mut song_brace_depth,
            &mut song_bar_cursor,
        );
        update_live_block_tracking(trimmed_fixed, &mut in_live_block, &mut live_brace_depth);

        if prev_bracket_depth > 0 {
            if let Some((_, _, ref mut bar_count)) = pending_voice_lyric
                && (trimmed_fixed.starts_with('|') || trimmed_fixed.contains(" | "))
            {
                *bar_count += 1;
            }
            if multiline_bracket_depth == 0
                && let Some((pat_indent, lyric_str, bar_count)) = pending_voice_lyric.take()
            {
                emit_voice_lyric_after_pattern(
                    &mut out_lines,
                    &raw_lines[line_idx + 1..],
                    &pat_indent,
                    &lyric_str,
                    bar_count,
                );
            }
        } else if let Some(b_idx) = trimmed_fixed.find('[')
            && !trimmed_fixed.contains('=')
        {
            let cand_track = trimmed_fixed[..b_idx].trim();
            if let Some((_, lyric_str)) = voice_lyrics.iter().find(|(t, _)| t == cand_track) {
                let lyric_owned = lyric_str.clone();
                let initial_bars = 1 + trimmed_fixed[b_idx..].matches(" | ").count();
                if multiline_bracket_depth == 0 {
                    emit_voice_lyric_after_pattern(
                        &mut out_lines,
                        &raw_lines[line_idx + 1..],
                        indent,
                        &lyric_owned,
                        initial_bars,
                    );
                } else {
                    pending_voice_lyric = Some((indent.to_string(), lyric_owned, initial_bars));
                }
            }
        }
    }

    let out_lines = rewrite_sends_into_mix_lines(out_lines);
    let mut result = out_lines.join("\n");
    if input.ends_with('\n') && !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

fn split_line_and_comment(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut in_triple = false;
    let mut i = 0;
    while i < bytes.len() {
        if !in_string
            && i + 2 < bytes.len()
            && bytes[i] == b'"'
            && bytes[i + 1] == b'"'
            && bytes[i + 2] == b'"'
        {
            in_triple = !in_triple;
            i += 3;
            continue;
        }
        if in_triple {
            i += 1;
            continue;
        }
        if bytes[i] == b'"' && !super::is_escaped_quote(bytes, i) {
            in_string = !in_string;
        } else if !in_string && i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            return (&line[..i], &line[i..]);
        }
        i += 1;
    }
    (line, "")
}

fn rewrite_arrange_list(bracket_expr: &str) -> Option<String> {
    let close_idx = find_matching_rbracket(bracket_expr, 0)?;
    let inner = bracket_expr[1..close_idx].trim();
    let raw_items: Vec<String> = if inner.contains(',') {
        inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect()
    } else {
        let mut items: Vec<String> = Vec::new();
        for tok in inner.split_whitespace() {
            if (tok.starts_with('x') || tok.starts_with('X'))
                && tok[1..].chars().all(|c| c.is_ascii_digit())
                && !tok[1..].is_empty()
                && let Some(prev) = items.last_mut()
            {
                prev.push(' ');
                prev.push_str(tok);
                continue;
            }
            items.push(tok.to_string());
        }
        items
    };
    let mut body = String::from("song {\n");
    for item in raw_items {
        let formatted = if item.starts_with('#') {
            item
        } else {
            format!("#{item}")
        };
        body.push_str("    ");
        body.push_str(&formatted);
        body.push('\n');
    }
    body.push('}');
    Some(body)
}

fn rewrite_block_and_setting_keywords(code: &str) -> String {
    let trimmed = code.trim();
    if trimmed
        .strip_prefix("arrangement")
        .is_some_and(|r| r.trim_start().starts_with('{'))
    {
        return code.replacen("arrangement", "song", 1);
    }
    if let Some(after_arrange) = trimmed.strip_prefix("arrange") {
        let rest = after_arrange.trim_start();
        if rest.starts_with('{') {
            return code.replacen("arrange", "song", 1);
        }
        if rest.starts_with('[')
            && let Some(song_block) = rewrite_arrange_list(rest)
        {
            return song_block;
        }
    }
    if trimmed
        .strip_prefix("perform")
        .is_some_and(|r| r.trim_start().starts_with('{'))
    {
        return code.replacen("perform", "live", 1);
    }
    for (old_p, new_p) in [
        ("tempo:", "bpm:"),
        ("key:", "root:"),
        ("import \"", "use \""),
        ("kit #", "kit: #"),
    ] {
        if trimmed.starts_with(old_p) {
            return code.replacen(old_p, new_p, 1);
        }
    }
    if let Some(m_idx) = code.find("mastering:") {
        let after = &code[m_idx + "mastering:".len()..];
        let trimmed_after = after.trim_start();
        let ws_len = after.len() - trimmed_after.len();
        let ident_end = trimmed_after
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(trimmed_after.len());
        let ident = &trimmed_after[..ident_end];
        if matches!(
            ident,
            "deep_house" | "club" | "dub_techno" | "lofi" | "boom_bap" | "raw" | "auto"
        ) {
            let prefix = &code[..m_idx + "mastering:".len() + ws_len];
            let suffix = &trimmed_after[ident_end..];
            return format!("{prefix}#{ident}{suffix}");
        }
    }
    if let Some(factor) = trimmed
        .strip_prefix("bpm =*")
        .or_else(|| trimmed.strip_prefix("bpm=*"))
    {
        return format!("bpm = bpm * {}", factor.trim());
    }
    code.to_string()
}

fn rewrite_section_headers(code: &str) -> String {
    let trimmed = code.trim();
    // section #name(dur) { -> #name dur {
    // sec #name(dur) { -> #name dur {
    // section "name" (dur) { -> #name dur {
    for prefix in ["section ", "sec "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let rest_trimmed = rest.trim_start();
            if rest_trimmed.starts_with('#') {
                if let Some(paren_open) = rest_trimmed.find('(')
                    && let Some(paren_close) = rest_trimmed.find(')')
                {
                    let name = rest_trimmed[..paren_open].trim();
                    let dur =
                        normalize_section_dur(rest_trimmed[paren_open + 1..paren_close].trim());
                    let remainder = rest_trimmed[paren_close + 1..].trim();
                    return format!("{name} {dur} {remainder}");
                }
                return rest_trimmed.to_string();
            }
            if let Some(after_open_quote) = rest_trimmed.strip_prefix('"')
                && let Some(close_quote) = after_open_quote.find('"')
            {
                let raw_name = &after_open_quote[..close_quote];
                let slug: String = raw_name
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_lowercase()
                        } else {
                            '_'
                        }
                    })
                    .collect();
                let clean_slug = slug.trim_matches('_');
                let after_name = after_open_quote[close_quote + 1..].trim_start();
                if let Some(paren_open) = after_name.find('(')
                    && let Some(paren_close) = after_name.find(')')
                {
                    let dur = normalize_section_dur(after_name[paren_open + 1..paren_close].trim());
                    let remainder = after_name[paren_close + 1..].trim();
                    return format!("#{clean_slug} {dur} {remainder}");
                }
            }
        }
    }
    // Bare #name(dur) { -> #name dur {
    if trimmed.starts_with('#')
        && trimmed.ends_with('{')
        && let Some(paren_open) = trimmed.find('(')
        && let Some(paren_close) = trimmed.find(')')
        && paren_open < paren_close
    {
        let name = trimmed[..paren_open].trim();
        if is_valid_ident(name.trim_start_matches('#')) {
            let dur = normalize_section_dur(trimmed[paren_open + 1..paren_close].trim());
            let remainder = trimmed[paren_close + 1..].trim();
            return format!("{name} {dur} {remainder}");
        }
    }
    code.to_string()
}

fn normalize_section_dur(dur: &str) -> String {
    if let Some(num) = dur.strip_prefix("bars:").map(str::trim) {
        if num == "1" {
            "1bar".to_string()
        } else {
            format!("{num}bars")
        }
    } else {
        dur.to_string()
    }
}

fn body_mentions_ident(body: &str, ident: &str) -> bool {
    let bytes = body.as_bytes();
    let mut pos = 0;
    while let Some(rel) = body[pos..].find(ident) {
        let start = pos + rel;
        let end = start + ident.len();
        let prev_ok = start == 0
            || !(bytes[start - 1].is_ascii_alphanumeric()
                || bytes[start - 1] == b'_'
                || bytes[start - 1] == b'#');
        let next_ok =
            end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if prev_ok && next_ok {
            return true;
        }
        pos = start + 1;
    }
    false
}

fn rewrite_call_arg_lambdas(code: &str) -> String {
    if !code.contains("->") || !code.contains('(') {
        return code.to_string();
    }
    let mut out = code.to_string();
    let mut search_from = 0usize;
    while let Some(rel_arrow) = out[search_from..].find("->") {
        let arrow_idx = search_from + rel_arrow;
        let before = &out[..arrow_idx];
        let mut depth = 0isize;
        let mut open_paren_pos = None;
        let mut arg_start = 0usize;
        let mut in_str = false;
        let b_bytes = before.as_bytes();
        for (k, &b) in b_bytes.iter().enumerate() {
            if b == b'"' && !super::is_escaped_quote(b_bytes, k) {
                in_str = !in_str;
            } else if !in_str {
                match b {
                    b'(' => {
                        depth += 1;
                        open_paren_pos = Some(k);
                        arg_start = k + 1;
                    }
                    b')' => depth -= 1,
                    b',' if depth > 0 => arg_start = k + 1,
                    _ => {}
                }
            }
        }
        if depth <= 0 {
            search_from = arrow_idx + 2;
            continue;
        }
        let lhs = before[arg_start..].trim();
        let rhs = out[arrow_idx + 2..].trim_start();
        let is_tuple_params = lhs.starts_with('(')
            && lhs.ends_with(')')
            && lhs[1..lhs.len() - 1]
                .split(',')
                .all(|p| is_valid_ident(p.trim()) && crate::theory::parse_note(p.trim()).is_none());
        let is_hof_call = open_paren_pos.is_some_and(|op| {
            let callee = before[..op].trim_end();
            [".filter", ".map", ".map_velocity", "fold", "curve_dist"]
                .iter()
                .any(|h| callee.ends_with(h))
        });
        let is_single_param = is_valid_ident(lhs)
            && lhs.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            && crate::theory::parse_note(lhs).is_none()
            && !rhs.contains(" over ")
            && (body_mentions_ident(rhs, lhs) || is_hof_call);

        if is_tuple_params || is_single_param {
            let trimmed_before = out[..arrow_idx].trim_end();
            let trimmed_after = out[arrow_idx + 2..].trim_start();
            let next_out = format!("{trimmed_before} => {trimmed_after}");
            search_from = trimmed_before.len() + 4;
            out = next_out;
        } else {
            search_from = arrow_idx + 2;
        }
    }
    out
}

fn rewrite_glides_and_ramps(code: &str) -> String {
    let mut out = patterns_and_units::replace_outside_strings(code, "~>", "->");

    // Rewrite `macro name = init -> { ... }` to `macro name = init { ... }`
    if out.trim_start().starts_with("macro ")
        && let Some(arrow_brace) = out.find("->")
        && out[arrow_brace + 2..].trim_start().starts_with('{')
    {
        let before = out[..arrow_brace].trim_end();
        let after = out[arrow_brace + 2..].trim_start();
        out = format!("{before} {after}");
    }

    // Rewrite `x -> body` and `(i, v) -> body` lambdas inside call arguments to `=>`
    out = rewrite_call_arg_lambdas(&out);

    // Rewrite `in <time>` on ramps to `over <time>` (outside quoted strings)
    if out.contains("->") && out.contains(" in ") && !out.contains('"') {
        let parts: Vec<&str> = out.split(" in ").collect();
        if parts.len() == 2 {
            let rhs = parts[1].trim_start();
            if is_time_or_duration_token(rhs) {
                out = format!("{} over {}", parts[0], parts[1]);
            }
        }
    }

    // Rewrite `curve: #tag` on ramps (`over <dur> curve: #exp` -> `over <dur> #exp`)
    if out.contains("->") && out.contains(" over ") {
        for curve_tag in ["#exp", "#log", "#step", "#sine", "#linear", "#smooth"] {
            let legacy_curve = format!(" curve: {curve_tag}");
            out = patterns_and_units::replace_outside_strings(
                &out,
                &legacy_curve,
                &format!(" {curve_tag}"),
            );
        }
    }

    // Rewrite `pickup(` -> `last(`, `.chop(` / `.slices(` -> `.slice(`, `.legato()` / `.staccato()` -> `.gate(...)`
    if out.trim_start().starts_with("pickup(") {
        out = out.replacen("pickup(", "last(", 1);
    }
    for (legacy_m, canon_m) in [
        (".chop(", ".slice("),
        (".slices(", ".slice("),
        (".legato()", ".gate(0.95)"),
        (".staccato()", ".gate(0.4)"),
    ] {
        out = patterns_and_units::replace_outside_strings(&out, legacy_m, canon_m);
    }

    // Rewrite `target.param(from: a, to: b, dur: d)` -> `target.param a -> b over d`
    if let Some(p_open) = out.find("(from:")
        && out.trim_end().ends_with(')')
    {
        let target_path = out[..p_open].trim();
        if !target_path.contains('=')
            && !target_path.contains(' ')
            && target_path.contains('.')
            && let Some(p_close) = out.rfind(')')
        {
            let inside = &out[p_open + 1..p_close];
            let mut from_val = None;
            let mut to_val = None;
            let mut dur_val = None;
            let mut other_arg = false;
            for part in inside.split(',') {
                let p = part.trim();
                if let Some(v) = p.strip_prefix("from:") {
                    from_val = Some(v.trim());
                } else if let Some(v) = p.strip_prefix("to:") {
                    to_val = Some(v.trim());
                } else if let Some(v) = p
                    .strip_prefix("dur:")
                    .or_else(|| p.strip_prefix("duration:"))
                {
                    dur_val = Some(v.trim());
                } else if !p.is_empty() {
                    other_arg = true;
                }
            }
            if !other_arg && let (Some(f), Some(t)) = (from_val, to_val) {
                let indent_len = out.len() - out.trim_start().len();
                let indent = &out[..indent_len];
                out = if let Some(d) = dur_val {
                    format!("{indent}{target_path} {f} -> {t} over {d}")
                } else {
                    format!("{indent}{target_path} {f} -> {t}")
                };
            }
        }
    }

    out
}

fn is_time_or_duration_token(s: &str) -> bool {
    let first_word = s.split_whitespace().next().unwrap_or("");
    [
        ".bars", ".bar", ".beats", ".beat", ".ms", ".s", "bars", "bar", "beats", "beat", "ms", "s",
    ]
    .iter()
    .any(|suf| {
        first_word.strip_suffix(suf).is_some_and(|prefix| {
            !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit() || c == '.')
        })
    })
}

fn emit_voice_lyric_after_pattern(
    out_lines: &mut Vec<String>,
    remaining_raw_lines: &[&str],
    pattern_indent: &str,
    lyric_str: &str,
    bar_count: usize,
) {
    let next_has_lyric = remaining_raw_lines
        .iter()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.trim_start().starts_with('"'));
    if next_has_lyric {
        return;
    }
    let lyric_indent = format!("{pattern_indent}    ");
    if bar_count >= 2
        && lyric_str.starts_with('"')
        && lyric_str.ends_with('"')
        && lyric_str.len() >= 2
        && !lyric_str.starts_with("\"\"\"")
    {
        let inner = &lyric_str[1..lyric_str.len() - 1];
        out_lines.push(format!("{lyric_indent}\"\"\""));
        for _ in 0..bar_count {
            out_lines.push(format!("{lyric_indent}{inner}"));
        }
        out_lines.push(format!("{lyric_indent}\"\"\""));
    } else {
        out_lines.push(format!("{lyric_indent}{lyric_str}"));
    }
}

fn try_expand_inline_section_voice_lyric(
    indent: &str,
    trimmed_fixed: &str,
    comment: &str,
    voice_lyrics: &[(String, String)],
) -> Option<Vec<String>> {
    if voice_lyrics.is_empty() || !trimmed_fixed.starts_with('#') || !trimmed_fixed.ends_with('}') {
        return None;
    }
    let open_brace = trimmed_fixed.find('{')?;
    let header = trimmed_fixed[..=open_brace].trim_end();
    let inner = trimmed_fixed[open_brace + 1..trimmed_fixed.len() - 1].trim();
    let b_idx = inner.find('[')?;
    if inner[..b_idx].contains('=') {
        return None;
    }
    let cand_track = inner[..b_idx].trim();
    let (_, lyric_str) = voice_lyrics.iter().find(|(t, _)| t == cand_track)?;
    let close_b = find_matching_rbracket(inner, b_idx)?;
    let after_pat = inner[close_b + 1..].trim_start();
    if after_pat.starts_with('"') {
        return None;
    }
    let mut lines = alloc::vec![
        format!("{indent}{header}"),
        format!("{indent}    {inner}"),
        format!("{indent}        {lyric_str}"),
    ];
    let closer = if comment.is_empty() {
        format!("{indent}}}")
    } else {
        format!("{indent}}}  {comment}")
    };
    lines.push(closer);
    Some(lines)
}

fn update_song_block_tracking(
    trimmed: &str,
    in_song_block: &mut bool,
    brace_depth: &mut usize,
    bar_cursor: &mut Option<f64>,
) {
    let opens = trimmed.bytes().filter(|&b| b == b'{').count();
    let closes = trimmed.bytes().filter(|&b| b == b'}').count();
    if !*in_song_block {
        if (trimmed.starts_with("song ") || trimmed.starts_with("song{")) && opens > closes {
            *in_song_block = true;
            *brace_depth = opens - closes;
            *bar_cursor = Some(1.0);
        }
        return;
    }
    *brace_depth = (*brace_depth + opens).saturating_sub(closes);
    if *brace_depth == 0 {
        *in_song_block = false;
        *bar_cursor = None;
    }
}

fn update_live_block_tracking(trimmed: &str, in_live_block: &mut bool, brace_depth: &mut usize) {
    let opens = trimmed.bytes().filter(|&b| b == b'{').count();
    let closes = trimmed.bytes().filter(|&b| b == b'}').count();
    if !*in_live_block {
        if (trimmed.starts_with("live ") || trimmed.starts_with("live{")) && opens > closes {
            *in_live_block = true;
            *brace_depth = opens - closes;
        }
        return;
    }
    *brace_depth = (*brace_depth + opens).saturating_sub(closes);
    if *brace_depth == 0 {
        *in_live_block = false;
    }
}

fn parse_positive_f64(text: &str) -> Option<f64> {
    match text.parse::<f64>() {
        Ok(val) if val.is_finite() && val > 0.0 => Some(val),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(token = text, error = %err, "Ignoring non-numeric bar duration token");
            None
        }
    }
}

fn parse_section_header_bars(trimmed: &str) -> Option<(String, f64)> {
    if !trimmed.starts_with('#') || !trimmed.contains('{') {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let tag = parts.next()?.trim_start_matches('#');
    if !is_valid_ident(tag) {
        return None;
    }
    let len_tok = parts.next()?.trim_end_matches(',');
    let num_str = len_tok
        .strip_suffix("bars")
        .or_else(|| len_tok.strip_suffix("bar"))?;
    let bars = parse_positive_f64(num_str)?;
    Some((tag.to_string(), bars))
}

fn format_bar_count(value: f64) -> String {
    if (value - value.round()).abs() < 1.0e-6 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value}")
    }
}

fn rewrite_song_range_row(
    code: &str,
    section_bars: &[(String, f64)],
    bar_cursor: &mut Option<f64>,
) -> String {
    let indent_len = code.len() - code.trim_start().len();
    let indent = &code[..indent_len];
    let trimmed = code.trim();
    if trimmed.is_empty() || trimmed.starts_with("loop ") || trimmed.starts_with("marker ") {
        return code.to_string();
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() >= 2
        && let Some((s_str, e_str)) = tokens[0].split_once("..")
        && tokens[1].starts_with('#')
        && let (Ok(start), Ok(end)) = (s_str.parse::<f64>(), e_str.parse::<f64>())
        && end > start
    {
        let sec_tok = tokens[1];
        let sec_name = sec_tok.trim_start_matches('#');
        let dur_bars = end - start;
        let declared = section_bars
            .iter()
            .find(|(n, _)| n == sec_name)
            .map(|(_, b)| *b);
        let is_sequential = bar_cursor.is_some_and(|cur| (cur - start).abs() < 1.0e-6);
        let matches_declared = declared.is_some_and(|d| (d - dur_bars).abs() < 1.0e-6);
        let has_explicit_dur = tokens[2..].iter().any(|t| t.starts_with("dur:"));
        let mut out_parts: Vec<String> = Vec::new();
        if !is_sequential {
            out_parts.push(format_bar_count(start));
        }
        out_parts.push(sec_tok.to_string());
        if !matches_declared && !has_explicit_dur {
            let dur_num = format_bar_count(dur_bars);
            let unit = if (dur_bars - 1.0).abs() < 1.0e-6 {
                "bar"
            } else {
                "bars"
            };
            out_parts.push(format!("dur: {dur_num}{unit}"));
        }
        for rest_tok in &tokens[2..] {
            out_parts.push((*rest_tok).to_string());
        }
        *bar_cursor = Some(end);
        return format!("{indent}{}", out_parts.join("  "));
    }

    // Track cursor across regular sequential/positioned section rows too.
    if tokens[0].starts_with('#') {
        let sec_name = tokens[0].trim_start_matches('#');
        let reps = parse_repeat_mult(&tokens[1..]);
        let row_bars = parse_explicit_dur_bars(&tokens[1..]).or_else(|| {
            section_bars
                .iter()
                .find(|(n, _)| n == sec_name)
                .map(|(_, b)| *b)
        });
        *bar_cursor = match (*bar_cursor, row_bars) {
            (Some(cur), Some(b)) => Some(cur + b * reps),
            _ => None,
        };
    } else if tokens.len() >= 2
        && tokens[1].starts_with('#')
        && let Ok(pos_bar) = tokens[0].parse::<f64>()
    {
        let sec_name = tokens[1].trim_start_matches('#');
        let reps = parse_repeat_mult(&tokens[2..]);
        let row_bars = parse_explicit_dur_bars(&tokens[2..]).or_else(|| {
            section_bars
                .iter()
                .find(|(n, _)| n == sec_name)
                .map(|(_, b)| *b)
        });
        *bar_cursor = row_bars.map(|b| pos_bar + b * reps);
    }
    code.to_string()
}

fn parse_repeat_mult(tokens: &[&str]) -> f64 {
    for tok in tokens {
        if let Some(d) = tok.strip_prefix('x').or_else(|| tok.strip_prefix('X'))
            && !d.is_empty()
            && d.bytes().all(|b| b.is_ascii_digit())
            && let Ok(n) = d.parse::<f64>()
        {
            return n.max(1.0);
        }
    }
    1.0
}

fn parse_explicit_dur_bars(tokens: &[&str]) -> Option<f64> {
    for (i, tok) in tokens.iter().enumerate() {
        let val_str = if *tok == "dur:" {
            tokens.get(i + 1).copied()?
        } else if let Some(rest) = tok.strip_prefix("dur:") {
            if rest.is_empty() {
                tokens.get(i + 1).copied()?
            } else {
                rest
            }
        } else {
            continue;
        };
        let num = val_str
            .strip_suffix("bars")
            .or_else(|| val_str.strip_suffix("bar"))?;
        return parse_positive_f64(num);
    }
    None
}

fn find_matching_rparen(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 1usize;
    let mut in_str = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'"' && !super::is_escaped_quote(bytes, idx) {
            in_str = !in_str;
        } else if !in_str {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
        }
    }
    None
}

fn rewrite_step_play_calls(code: &str) -> String {
    let methods = [
        ".step(",
        ".play(",
        ".notes(",
        ".melody(",
        ".degrees(",
        ".chords(",
        ".progression(",
        ".riff(",
        ".stab(",
    ];
    for m in methods {
        if let Some(idx) = code.find(m) {
            let prefix = code[..idx].trim_end();
            let prefix_trimmed = prefix.trim();
            let inline_block_ok = prefix_trimmed.rsplit_once('{').is_some_and(|(_, after)| {
                let t = after.trim();
                !t.is_empty() && is_valid_ident(t)
            });
            let prefix_ok = prefix.is_empty()
                || is_valid_ident(prefix_trimmed)
                || prefix.ends_with('=')
                || inline_block_ok;
            if prefix_ok {
                let rest = &code[idx + m.len()..];
                if let Some(rparen) = find_matching_rparen(rest) {
                    let inside = rest[..rparen].trim();
                    let trailing = &rest[rparen + 1..];
                    let sep = if prefix.is_empty() { "" } else { " " };
                    if inside.starts_with('[')
                        && let Some(close_b) = find_matching_rbracket(inside, 0)
                    {
                        if close_b == inside.len() - 1 {
                            if m == ".chords(" || m == ".progression(" {
                                let items: Vec<&str> = inside[1..close_b]
                                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                return format!("{prefix}{sep}[{}]{trailing}", items.join(" "));
                            }
                            return format!("{prefix}{sep}{inside}{trailing}");
                        }
                        if let Some(rewritten_bracket) = rewrite_bracket_with_step_and_vels(
                            &inside[1..close_b],
                            &inside[close_b + 1..],
                        ) {
                            return format!("{prefix}{sep}{rewritten_bracket}{trailing}");
                        }
                    }
                    if is_valid_ident(inside)
                        || (inside.starts_with('(') && inside.ends_with(')'))
                        || (inside.starts_with('"') && inside.ends_with('"'))
                        || inside.starts_with('#')
                    {
                        return format!("{prefix}{sep}{inside}{trailing}");
                    }
                }
            }
        }
    }
    code.to_string()
}

fn rewrite_bracket_with_step_and_vels(arr_inner: &str, after_bracket: &str) -> Option<String> {
    let extra = after_bracket.trim().trim_start_matches(',').trim();
    if extra.is_empty() {
        return None;
    }
    let mut step_opt: Option<String> = None;
    let mut vels: Vec<String> = Vec::new();

    if let Some(s_idx) = extra.find("step:") {
        let after_step = extra[s_idx + "step:".len()..].trim_start();
        let end = after_step.find(',').unwrap_or(after_step.len());
        let raw_step = after_step[..end].trim();
        if !raw_step.is_empty() {
            step_opt = Some(rewrite_dot_units(raw_step));
        }
    }
    if let Some(v_idx) = extra.find("vels:") {
        let after_vels = extra[v_idx + "vels:".len()..].trim_start();
        if after_vels.starts_with('[')
            && let Some(close_v) = find_matching_rbracket(after_vels, 0)
        {
            vels = after_vels[1..close_v]
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
        }
    }

    if step_opt.is_none() && vels.is_empty() {
        return None;
    }

    let items: Vec<&str> = arr_inner
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect();
    if items.is_empty() {
        return None;
    }

    let mut out_items = Vec::with_capacity(items.len());
    for (i, &item) in items.iter().enumerate() {
        let mut tok = item.trim().to_string();
        if let Some(v) = vels.get(i).filter(|v| !v.is_empty())
            && !tok.contains('@')
        {
            tok.push('@');
            tok.push_str(v);
        }
        if let Some(ref st) = step_opt
            && !tok.contains(':')
        {
            tok.push(':');
            tok.push_str(st);
        }
        out_items.push(tok);
    }
    Some(format!("[{}]", out_items.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::fix_deprecated_syntax;
    use crate::formatter::tona_fmt_fix;

    #[test]
    fn test_fix_preserves_chord_clusters_while_rewriting_legacy_device_pipes() {
        let chord_src = "stb = [_ <B3 D4 F#4>@0.48 _ <F#3 B3 D4>@0.6]\npad = <C4 Eb4 G4>@0.7\n";
        for fixed in [fix_deprecated_syntax(chord_src), tona_fmt_fix(chord_src)] {
            assert!(
                fixed.contains("<B3 D4 F#4>@0.48"),
                "Expected `<B3 D4 F#4>@0.48` intact, got:\n{fixed}"
            );
            assert!(
                fixed.contains("<F#3 B3 D4>@0.6"),
                "Expected `<F#3 B3 D4>@0.6` intact, got:\n{fixed}"
            );
            assert!(
                fixed.contains("<C4 Eb4 G4>@0.7"),
                "Expected `<C4 Eb4 G4>@0.7` intact, got:\n{fixed}"
            );
        }

        let multiline_chords = "chd = [<C3 E3 G3>:2 <D3 F3 A3>?0.5\n     | <G3 B3 D4>@0.9:1bar]\n";
        for fixed in [
            fix_deprecated_syntax(multiline_chords),
            tona_fmt_fix(multiline_chords),
        ] {
            assert!(
                fixed.contains("<C3 E3 G3>:2")
                    && fixed.contains("<D3 F3 A3>?0.5")
                    && fixed.contains("<G3 B3 D4>@0.9:1bar"),
                "Expected multiline chord clusters and modifiers intact, got:\n{fixed}"
            );
        }

        let pipe_src = "lead = PolySynth() > LowPass(1200hz) > out\n";
        let pipe_fixed = fix_deprecated_syntax(pipe_src);
        assert_eq!(pipe_fixed, "lead = PolySynth().low_pass(1200hz)\n");
        let pipe_fmt = tona_fmt_fix(pipe_src);
        assert!(
            pipe_fmt.contains("PolySynth().low_pass(") && !pipe_fmt.contains("> out"),
            "Expected legacy device pipe rewritten to method chain without `> out`, got:\n{pipe_fmt}"
        );

        let inherit_src = "#theme_a2 8bars {\n    stb [_ <B3 D4 F#4>@0.5]\n}\n#theme_a3 8bars < #theme_a2 {\n    lead [B4 _ D5 _]\n}\n";
        for fixed in [
            fix_deprecated_syntax(inherit_src),
            tona_fmt_fix(inherit_src),
        ] {
            assert!(
                fixed.contains("#theme_a3 8bars < #theme_a2 {"),
                "Expected section inheritance `#theme_a3 8bars < #theme_a2 {{` intact, got:\n{fixed}"
            );
        }

        let clone_src = "kick = kick { punch: 0.62, decay: 150ms, gain: 0.34 }\n";
        for fixed in [fix_deprecated_syntax(clone_src), tona_fmt_fix(clone_src)] {
            assert!(
                fixed.contains("kick = kick { punch: 0.62, decay: 150ms, gain: 0.34 }"),
                "Expected canonical track override braces preserved, got:\n{fixed}"
            );
        }
    }
}
