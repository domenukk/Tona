//! Canonical file group ordering, number/unit normalization, and default argument pruning (SPEC.md §2, §18).
//!
//! Group order:
//! 1. Header comments
//! 2. Imports (`use "..."`)
//! 3. Song settings (`bpm:`, `meter:`, `root:`, `scale:`, `groove:`, `swing:`, `seed:`, `kit:`, `tuning:`, `mastering:`, `harmony [...]`)
//! 4. Values, patterns, functions, presets, macros (`fn`, `preset`, `macro`, `riff = [...]`)
//! 5. Tracks: instruments, audio, video, buses, returns (`bass = Saw(...)`, `drums = Bus(...)`)
//! 6. Routing statements (`kick.duck(...)`, `kick.env(...) -> ...`)
//! 7. `mix { }`
//! 8. Sections, in song order (`#intro 8bars { ... }`)
//! 9. `song { }`
//! 10. `live { }`

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CanonicalGroup {
    Header = 0,
    FileUse = 1,
    Modules = 2,
    LocalUse = 3,
    Settings = 4,
    ValuesPresetsMacros = 5,
    TracksBusesReturns = 6,
    Routing = 7,
    Mix = 8,
    Sections = 9,
    Song = 10,
    Live = 11,
    Other = 12,
}

#[derive(Debug, Clone)]
pub struct TopLevelItem {
    pub group: CanonicalGroup,
    pub blank_lines_before: usize,
    pub leading_comments: Vec<String>,
    pub lines: Vec<String>,
}

/// Reorders top-level file groups into canonical order (`SPEC.md` §2, §18 Rule 1).
///
/// Enforces a single blank line between distinct top-level groups.
#[must_use]
pub fn order_file_canonical(input: &str) -> String {
    let (header_comments, mut items) = parse_top_level_items(input);
    promote_track_dependent_decls(&mut items);

    let reordered_copy_override = ensure_copy_overrides_after_base_tracks(&mut items);
    let is_already_canonical =
        !reordered_copy_override && items.windows(2).all(|w| w[0].group <= w[1].group);

    if is_already_canonical {
        let mut out_lines = Vec::new();
        for hc in header_comments {
            out_lines.push(hc);
        }

        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                let blanks = if item.group == items[i - 1].group || item.lines.is_empty() {
                    item.blank_lines_before.min(1)
                } else {
                    1
                };
                for _ in 0..blanks {
                    out_lines.push(String::new());
                }
            } else if !out_lines.is_empty() {
                out_lines.push(String::new());
            }
            for lc in &item.leading_comments {
                out_lines.push(lc.clone());
            }
            for l in &item.lines {
                out_lines.push(l.clone());
            }
        }

        return out_lines.join("\n");
    }

    // Stable sort preserves relative order within each group
    items.sort_by_key(|item| item.group);
    ensure_copy_overrides_after_base_tracks(&mut items);

    let mut out_sections: Vec<String> = Vec::new();

    if !header_comments.is_empty() {
        out_sections.push(header_comments.join("\n"));
    }

    let mut current_group: Option<CanonicalGroup> = None;
    let mut current_group_lines: Vec<String> = Vec::new();

    for item in items {
        if Some(item.group) != current_group
            && current_group.is_some()
            && !current_group_lines.is_empty()
        {
            out_sections.push(current_group_lines.join("\n"));
            current_group_lines.clear();
        } else if Some(item.group) == current_group
            && !current_group_lines.is_empty()
            && item.blank_lines_before > 0
        {
            current_group_lines.push(String::new());
        }
        current_group = Some(item.group);

        for lc in &item.leading_comments {
            current_group_lines.push(lc.clone());
        }
        for l in &item.lines {
            current_group_lines.push(l.clone());
        }
    }

    if !current_group_lines.is_empty() {
        out_sections.push(current_group_lines.join("\n"));
    }

    out_sections.join("\n\n")
}

fn parse_decl_lhs_and_base_override(first_line: &str) -> Option<(&str, Option<&str>)> {
    let (code, _) = crate::formatter::split_code_and_comment(first_line.trim());
    let trimmed = code.trim();
    let (lhs_raw, rhs_raw) = trimmed.split_once('=')?;
    if rhs_raw.starts_with('=') || lhs_raw.ends_with(['!', '<', '>', '=']) {
        return None;
    }
    let lhs = lhs_raw.trim();
    if !is_valid_ident(lhs) {
        return None;
    }
    let rhs = rhs_raw.trim();
    if let Some(inside) = rhs
        .strip_prefix("resample(")
        .or_else(|| rhs.strip_prefix("async_resample("))
    {
        let first_arg = inside
            .split(|c: char| c == ',' || c == ')' || c.is_whitespace() || c == '.')
            .next()
            .unwrap_or("")
            .trim();
        let dep = (is_valid_ident(first_arg) && first_arg != lhs).then_some(first_arg);
        return Some((lhs, dep));
    }
    let first_tok = rhs
        .split(|c: char| c.is_whitespace() || c == '{' || c == '(' || c == '.')
        .next()
        .unwrap_or("");
    let after_tok = rhs[first_tok.len()..].trim_start();
    if first_tok
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase())
        && let Some(inside) = after_tok.strip_prefix('(')
    {
        let arg0 = inside
            .split(|c: char| c == ',' || c == ')' || c.is_whitespace() || c == '.')
            .next()
            .unwrap_or("")
            .trim();
        let dep = (is_valid_ident(arg0)
            && arg0
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            && arg0 != lhs)
            .then_some(arg0);
        return Some((lhs, dep));
    }
    let is_alias_or_chain = after_tok.is_empty()
        || after_tok.starts_with('{')
        || after_tok.starts_with('.')
        || after_tok.starts_with('>');
    let base_opt = if is_valid_ident(first_tok)
        && first_tok
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && is_alias_or_chain
        && first_tok != lhs
    {
        Some(first_tok)
    } else {
        None
    };
    Some((lhs, base_opt))
}

/// Promotes `lhs = resample(...)` and track aliases (`t2 = t1`, `t2 = t1.fx(...)`) into
/// [`CanonicalGroup::TracksBusesReturns`] so formatting never hoists them above the tracks they
/// reference.
fn promote_track_dependent_decls(items: &mut [TopLevelItem]) {
    let mut track_names: Vec<String> = items
        .iter()
        .filter(|it| it.group == CanonicalGroup::TracksBusesReturns)
        .filter_map(|it| it.lines.first())
        .filter_map(|l| parse_decl_lhs_and_base_override(l).map(|(lhs, _)| lhs.to_string()))
        .collect();
    if items.iter().any(|it| {
        it.lines
            .first()
            .is_some_and(|l| l.trim().starts_with("kit:"))
    }) {
        for preset_drum in [
            "kick", "snare", "clap", "hat_c", "hat_o", "hats", "ride", "crash", "tom_lo", "tom_hi",
            "perc", "rim", "cowbell",
        ] {
            track_names.push(preset_drum.to_string());
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for item in items.iter_mut() {
            if item.group != CanonicalGroup::ValuesPresetsMacros {
                continue;
            }
            let Some(first_line) = item.lines.first() else {
                continue;
            };
            let Some((lhs, Some(base_ref))) = parse_decl_lhs_and_base_override(first_line) else {
                continue;
            };
            if track_names.iter().any(|t| t == base_ref) {
                let lhs_owned = lhs.to_string();
                item.group = CanonicalGroup::TracksBusesReturns;
                if !track_names.iter().any(|t| t == &lhs_owned) {
                    track_names.push(lhs_owned);
                }
                changed = true;
            }
        }
    }
}

fn ensure_copy_overrides_after_base_tracks(items: &mut Vec<TopLevelItem>) -> bool {
    let mut moved_any = false;
    let mut pass = 0usize;
    while pass < items.len() {
        let mut swapped = false;
        for i in 0..items.len() {
            if items[i].group != CanonicalGroup::TracksBusesReturns {
                continue;
            }
            let Some(first_line) = items[i].lines.first() else {
                continue;
            };
            let Some((_, Some(base_track))) = parse_decl_lhs_and_base_override(first_line) else {
                continue;
            };
            if let Some(base_idx) = (i + 1..items.len()).find(|&j| {
                items[j].group == CanonicalGroup::TracksBusesReturns
                    && items[j]
                        .lines
                        .first()
                        .and_then(|l| parse_decl_lhs_and_base_override(l))
                        .is_some_and(|(lhs, _)| lhs == base_track)
            }) {
                let item = items.remove(i);
                items.insert(base_idx, item);
                moved_any = true;
                swapped = true;
                break;
            }
        }
        if !swapped {
            break;
        }
        pass += 1;
    }
    moved_any
}

fn parse_top_level_items(input: &str) -> (Vec<String>, Vec<TopLevelItem>) {
    let raw_lines: Vec<&str> = input.lines().collect();
    let mut header_comments = Vec::new();
    let mut idx = 0;

    // Collect non-doc file header comments before first code statement (`///` stays attached to item)
    while idx < raw_lines.len() {
        let trimmed = raw_lines[idx].trim();
        if trimmed.starts_with("//") && !trimmed.starts_with("///") {
            header_comments.push(raw_lines[idx].to_string());
            idx += 1;
        } else {
            break;
        }
    }

    let mut items = Vec::new();
    let mut current_leading_comments = Vec::new();
    let mut blank_lines_count = 0usize;

    while idx < raw_lines.len() {
        let trimmed = raw_lines[idx].trim();
        if trimmed.is_empty() {
            blank_lines_count += 1;
            idx += 1;
            continue;
        }
        if trimmed.starts_with("//") {
            current_leading_comments.push(raw_lines[idx].to_string());
            idx += 1;
            continue;
        }

        // Start of a statement or block
        let mut item_lines = Vec::new();
        let mut active_triple: Option<super::scan::TripleQuoteKind> = None;
        item_lines.push(raw_lines[idx].to_string());

        let mut delim_depth = count_delimiters_in_line(raw_lines[idx], &mut active_triple);
        idx += 1;

        while idx < raw_lines.len() && (delim_depth > 0 || active_triple.is_some()) {
            item_lines.push(raw_lines[idx].to_string());
            delim_depth += count_delimiters_in_line(raw_lines[idx], &mut active_triple);
            idx += 1;
        }

        // Attach Allman-brace `{ ... }` body to a top-level `fn` header whose `{` is on a following line.
        if delim_depth <= 0
            && active_triple.is_none()
            && item_lines
                .first()
                .is_some_and(|l| super::starts_with_keyword(l.trim(), "fn"))
            && !super::scan::has_open_brace_outside_strings(&item_lines)
        {
            let mut peek = idx;
            while peek < raw_lines.len() {
                let t = raw_lines[peek].trim();
                if t.is_empty() || t.starts_with("//") {
                    peek += 1;
                } else {
                    break;
                }
            }
            if peek < raw_lines.len() && raw_lines[peek].trim().starts_with('{') {
                for line in &raw_lines[idx..=peek] {
                    item_lines.push((*line).to_string());
                }
                delim_depth += count_delimiters_in_line(raw_lines[peek], &mut active_triple);
                idx = peek + 1;
                while idx < raw_lines.len() && (delim_depth > 0 || active_triple.is_some()) {
                    item_lines.push(raw_lines[idx].to_string());
                    delim_depth += count_delimiters_in_line(raw_lines[idx], &mut active_triple);
                    idx += 1;
                }
            }
        }

        // If statement had chained lines (e.g. .delay(...), > AutoTune(...), or lyric lines) on next lines, collect them
        while idx < raw_lines.len() && delim_depth <= 0 && active_triple.is_none() {
            let next_trimmed = raw_lines[idx].trim();
            let continues_concat = super::concat_layout::is_concat_continuation(next_trimmed)
                || (!next_trimmed.is_empty()
                    && !next_trimmed.starts_with("//")
                    && item_lines.last().is_some_and(|last| {
                        super::concat_layout::has_trailing_concat_operator(last)
                    }));
            if (next_trimmed.starts_with('.')
                || next_trimmed.starts_with('>')
                || next_trimmed.starts_with('"')
                || next_trimmed.starts_with("'''")
                || continues_concat)
                && !next_trimmed.is_empty()
            {
                item_lines.push(raw_lines[idx].to_string());
                delim_depth = count_delimiters_in_line(raw_lines[idx], &mut active_triple);
                idx += 1;
                while idx < raw_lines.len() && (delim_depth > 0 || active_triple.is_some()) {
                    item_lines.push(raw_lines[idx].to_string());
                    delim_depth += count_delimiters_in_line(raw_lines[idx], &mut active_triple);
                    idx += 1;
                }
            } else {
                break;
            }
        }

        let group = classify_item_lines(&item_lines);

        items.push(TopLevelItem {
            group,
            blank_lines_before: blank_lines_count,
            leading_comments: core::mem::take(&mut current_leading_comments),
            lines: item_lines,
        });

        blank_lines_count = 0;
    }

    if !current_leading_comments.is_empty() {
        items.push(TopLevelItem {
            group: CanonicalGroup::Other,
            blank_lines_before: blank_lines_count,
            leading_comments: current_leading_comments,
            lines: Vec::new(),
        });
    }

    (header_comments, items)
}

const fn count_delimiters_in_line(
    line: &str,
    active_triple: &mut Option<super::scan::TripleQuoteKind>,
) -> isize {
    super::scan::count_delims_with_triple(line, active_triple, true)
}

fn classify_item_lines(item_lines: &[String]) -> CanonicalGroup {
    let Some(first_line) = item_lines.first() else {
        return CanonicalGroup::Other;
    };
    let group = classify_item_group(first_line);
    if group != CanonicalGroup::Other || item_lines.len() <= 1 {
        return group;
    }
    let (first_code, _) = crate::formatter::split_code_and_comment(first_line.trim());
    if !is_valid_ident(first_code.trim()) {
        return CanonicalGroup::Other;
    }
    if item_lines[1..].iter().any(|line| {
        let (code, _) = crate::formatter::split_code_and_comment(line.trim());
        let trimmed = code.trim();
        trimmed.contains(".duck(")
            || trimmed.contains(".send(")
            || has_top_level_routing_arrow(trimmed)
    }) {
        return CanonicalGroup::Routing;
    }
    let second_trimmed = item_lines[1].trim();
    if second_trimmed.starts_with('.') || second_trimmed.starts_with('>') {
        return CanonicalGroup::TracksBusesReturns;
    }
    CanonicalGroup::Other
}

fn classify_item_group(first_line: &str) -> CanonicalGroup {
    let mut trimmed = first_line.trim();

    // Strip legacy declaration prefixes only when followed by a declaration identifier before `=` or `:`
    for prefix in super::fix::pipes_and_decls::LEGACY_DECL_PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let rest_trimmed = rest.trim_start();
            let sep_opt = rest_trimmed.find('=').or_else(|| rest_trimmed.find(':'));
            if sep_opt.is_some_and(|idx| is_valid_ident(rest_trimmed[..idx].trim())) {
                trimmed = rest_trimmed;
                break;
            }
        }
    }

    // 2. Imports (`use "..."` -> `FileUse`; local module `use` -> `LocalUse`)
    if let Some(rest) = trimmed.strip_prefix("use ") {
        let rest_trimmed = rest.trim_start();
        let is_file_import = rest_trimmed.starts_with('"')
            || rest_trimmed.starts_with('\'')
            || rest_trimmed.contains(" from \"")
            || rest_trimmed.contains(" from '");
        return if is_file_import {
            CanonicalGroup::FileUse
        } else {
            CanonicalGroup::LocalUse
        };
    }

    // 2b. Inline `module <name> { ... }` blocks precede local `use` imports
    if trimmed.starts_with("module ") || trimmed.starts_with("module{") {
        return CanonicalGroup::Modules;
    }

    // 3. Settings (`bpm:`, `meter:`, `root:`, `scale:`, `swing:`, `harmony [...]`, etc.)
    if is_setting_header(trimmed) {
        return CanonicalGroup::Settings;
    }

    // 7. Mix
    if trimmed.starts_with("mix ") || trimmed.starts_with("mix{") {
        return CanonicalGroup::Mix;
    }

    // 9. Song
    if trimmed.starts_with("song ")
        || trimmed.starts_with("song{")
        || trimmed.starts_with("arrangement ")
        || trimmed.starts_with("arrangement{")
    {
        return CanonicalGroup::Song;
    }

    // 10. Live
    if trimmed.starts_with("live ")
        || trimmed.starts_with("live{")
        || trimmed.starts_with("perform ")
        || trimmed.starts_with("perform{")
    {
        return CanonicalGroup::Live;
    }

    // 8. Sections
    if trimmed.starts_with('#') || trimmed.starts_with("section ") || trimmed.starts_with("sec ") {
        return CanonicalGroup::Sections;
    }

    // 4. Values, presets, macros, functions
    if trimmed.starts_with("fn ") || trimmed.starts_with("preset ") || trimmed.starts_with("macro ")
    {
        return CanonicalGroup::ValuesPresetsMacros;
    }

    // 5a. Inline drum kits (`kit { kick #kick (...) }`) declare tracks; named kit definitions
    // (`kit club = { ... }`) are reusable values like presets.
    if let Some(rest) = trimmed.strip_prefix("kit") {
        let rest_trimmed = rest.trim_start();
        if rest_trimmed.starts_with('{') {
            return CanonicalGroup::TracksBusesReturns;
        }
        if rest.starts_with(' ') && !rest_trimmed.starts_with(':') && rest_trimmed.contains('=') {
            return CanonicalGroup::ValuesPresetsMacros;
        }
    }

    // Check for declarations: `<name> = <rhs>` or `<name>: <rhs>`
    let eq_pos = trimmed.find('=').or_else(|| trimmed.find(':'));
    if let Some(idx) = eq_pos {
        let lhs = trimmed[..idx].trim();
        let rhs = trimmed[idx + 1..].trim();
        if is_valid_ident(lhs) {
            if is_track_or_audio_rhs(rhs) {
                return CanonicalGroup::TracksBusesReturns;
            }
            return CanonicalGroup::ValuesPresetsMacros;
        }
    }

    // 5b. Track pipe chains (`lead > chorus`) belong with track declarations
    if trimmed.contains(" > ") && !trimmed.contains('=') {
        return CanonicalGroup::TracksBusesReturns;
    }

    // 6. Routing statements: `<ident>.duck(...)`, `<ident>.send(...)`, top-level `... -> ...`
    if (trimmed.contains(".duck(")
        || trimmed.contains(".send(")
        || has_top_level_routing_arrow(trimmed))
        && !trimmed.contains('=')
    {
        return CanonicalGroup::Routing;
    }

    CanonicalGroup::Other
}

fn is_setting_header(trimmed: &str) -> bool {
    const SETTINGS: [&str; 13] = [
        "bpm:",
        "meter:",
        "root:",
        "scale:",
        "groove:",
        "swing:",
        "seed:",
        "kit:",
        "tuning:",
        "automix:",
        "mastering:",
        "tempo:",
        "key:",
    ];
    SETTINGS.iter().any(|s| trimmed.starts_with(s))
        || ((trimmed.starts_with("harmony ") || trimmed.starts_with("harmony["))
            && !trimmed.contains('='))
}

const fn has_top_level_routing_arrow(code: &str) -> bool {
    super::scan::has_top_level_routing_arrow(code)
}

fn is_track_or_audio_rhs(rhs: &str) -> bool {
    let first_token = rhs
        .split(|c: char| c.is_whitespace() || c == '(' || c == '.' || c == '{')
        .next()
        .unwrap_or("");
    if first_token.is_empty() {
        return false;
    }
    if first_token
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase())
    {
        return true;
    }
    let after_tok = rhs[first_token.len()..].trim_start();
    if matches!(first_token, "resample" | "async_resample") && after_tok.starts_with('(') {
        return true;
    }
    if is_valid_ident(first_token) && after_tok.starts_with('{') {
        return true;
    }
    rhs.starts_with('.')
}

fn is_valid_ident(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_unit_ident(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "hz" | "khz"
            | "ms"
            | "s"
            | "sec"
            | "secs"
            | "db"
            | "bars"
            | "bar"
            | "beats"
            | "beat"
            | "bt"
            | "semitones"
            | "semitone"
            | "cents"
            | "cent"
            | "octaves"
            | "octave"
            | "oct"
    )
}

fn format_scaled_decimal(val: f64) -> String {
    let fixed = format!("{val:.6}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        String::from("0")
    } else {
        trimmed.to_string()
    }
}

fn format_unscaled_decimal(parse_str: &str) -> String {
    if parse_str.contains('.') {
        let trimmed = parse_str.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            String::from("0")
        } else {
            trimmed.to_string()
        }
    } else {
        parse_str.to_string()
    }
}

/// Normalizes numbers and physical/musical units (`SPEC.md` §18 Rule 5):
/// - Strips dots before units (`120.hz` -> `120hz`, `-3.db` -> `-3db`, `4.bars` -> `4bars`)
/// - Converts frequencies `>= 1000hz` to `khz` (`1250hz` -> `1.25khz`, `9000hz` -> `9khz`)
/// - Converts times `>= 1000ms` to `s` (`1500ms` -> `1.5s`)
/// - Strips trailing `.0` (`2.0` -> `2`, `-3.0db` -> `-3db`)
/// - Adds leading zero on `.5` -> `0.5`
/// - Normalizes singular units for `1` (`1bar`, `1beat`, `1semitone`, `1octave`, `1cent`)
#[must_use]
pub fn normalize_singular_units(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut i = 0usize;
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<super::scan::TripleQuoteKind> = None;

    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if super::scan::triple_quote_at(bytes, i) == Some(tk) {
                out.push_str(tk.delimiter());
                active_triple = None;
                i += 3;
                continue;
            }
            if let Some(ch) = code[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if quote_char.is_none()
            && let Some(tk) = super::scan::triple_quote_at(bytes, i)
        {
            out.push_str(tk.delimiter());
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && !crate::formatter::is_escaped_quote(bytes, i) {
            match quote_char {
                None => quote_char = Some(bytes[i]),
                Some(q) if q == bytes[i] => quote_char = None,
                Some(_) => {}
            }
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if quote_char.is_some() {
            if let Some(ch) = code[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }

        let prev = if i > 0 { bytes[i - 1] } else { 0 };
        let starts_digit = bytes[i].is_ascii_digit()
            && !matches!(
                prev,
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'#' | b'.' | b'/'
            );
        let starts_dot_num = bytes[i] == b'.'
            && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
            && !matches!(
                prev,
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'#' | b'.' | b')' | b']'
            );

        if starts_digit || starts_dot_num {
            let start = i;
            let mut j = i;
            if starts_dot_num {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
            } else {
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'/') && bytes.get(j + 1).is_some_and(u8::is_ascii_digit) {
                    // Fraction like `1/16`, `3/16`, `1/8t`, `4/4` — preserve verbatim
                    j += 1;
                    while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b't') {
                        j += 1;
                    }
                    out.push_str(&code[start..j]);
                    i = j;
                    continue;
                }
                if bytes.get(j) == Some(&b'.') && bytes.get(j + 1).is_some_and(u8::is_ascii_digit) {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_digit() {
                        j += 1;
                    }
                }
            }

            let num_end = j;
            let raw_num = &code[start..num_end];

            // Check for unit after `num_end`
            let mut unit_opt: Option<&str> = None;
            let mut token_end = num_end;

            if bytes.get(num_end) == Some(&b'.')
                && bytes.get(num_end + 1).is_some_and(u8::is_ascii_alphabetic)
            {
                let mut u_end = num_end + 1;
                while u_end < bytes.len()
                    && (bytes[u_end].is_ascii_alphanumeric() || bytes[u_end] == b'_')
                {
                    u_end += 1;
                }
                let candidate = &code[num_end + 1..u_end];
                if is_unit_ident(candidate) {
                    unit_opt = Some(candidate);
                    token_end = u_end;
                }
            } else if bytes
                .get(num_end)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            {
                let mut u_end = num_end;
                while u_end < bytes.len()
                    && (bytes[u_end].is_ascii_alphanumeric() || bytes[u_end] == b'_')
                {
                    u_end += 1;
                }
                let candidate = &code[num_end..u_end];
                if is_unit_ident(candidate) {
                    unit_opt = Some(candidate);
                    token_end = u_end;
                } else {
                    // Glued non-unit identifier such as `1st`, `2nd`, `2of4` — keep verbatim
                    out.push_str(&code[start..u_end]);
                    i = u_end;
                    continue;
                }
            }

            let parse_str = if raw_num.starts_with('.') {
                format!("0{raw_num}")
            } else {
                raw_num.to_string()
            };

            match parse_str.parse::<f64>() {
                Ok(mut val) => {
                    let mut scaled = false;
                    let canon_unit = unit_opt.map(|u_raw| {
                        let mut u = match u_raw.to_ascii_lowercase().as_str() {
                            "sec" | "secs" => String::from("s"),
                            "bt" => String::from("beats"),
                            "oct" => String::from("octaves"),
                            other => String::from(other),
                        };
                        if u == "hz" && val >= 1000.0 {
                            val /= 1000.0;
                            u = String::from("khz");
                            scaled = true;
                        } else if u == "ms" && val >= 1000.0 {
                            val /= 1000.0;
                            u = String::from("s");
                            scaled = true;
                        }
                        if (val - 1.0).abs() < 1e-9 {
                            match u.as_str() {
                                "bars" => String::from("bar"),
                                "beats" => String::from("beat"),
                                "semitones" => String::from("semitone"),
                                "octaves" => String::from("octave"),
                                "cents" => String::from("cent"),
                                _ => u,
                            }
                        } else {
                            match u.as_str() {
                                "bar" => String::from("bars"),
                                "beat" => String::from("beats"),
                                "semitone" => String::from("semitones"),
                                "octave" => String::from("octaves"),
                                "cent" => String::from("cents"),
                                _ => u,
                            }
                        }
                    });

                    let num_formatted = if scaled {
                        format_scaled_decimal(val)
                    } else {
                        format_unscaled_decimal(&parse_str)
                    };

                    out.push_str(&num_formatted);
                    if let Some(u) = canon_unit {
                        out.push_str(&u);
                    }
                    i = token_end;
                    continue;
                }
                Err(err) => {
                    tracing::trace!(raw = %parse_str, error = %err, "Skipping unit canonicalization on non-float token");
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

/// Prunes default arguments (e.g. `gain: 0db`, `gain: 0.db`, `pan: 0`, `from: 0beats`, `#smooth` on ramps).
#[must_use]
pub fn prune_default_arguments(code: &str) -> String {
    const DEFAULT_NAMED_ARGS: &[&str] = &[
        "gain: 0.0.db",
        "gain: 0.0db",
        "gain: 0.db",
        "gain: 0db",
        "pan: 0.0",
        "pan: 0",
        "from: 0.0.beats",
        "from: 0.0beats",
        "from: 0.beats",
        "from: 0beats",
        "from: 0.0.bars",
        "from: 0.0bars",
        "from: 0.bars",
        "from: 0bars",
    ];

    let mut out = code.to_string();

    // Ramps: omit #smooth / curve: #smooth outside single-, double-, and triple-quoted strings.
    if super::scan::contains_token_outside_strings(&out, "->") {
        if out.ends_with(" #smooth") && !super::scan::ends_inside_string(&out) {
            out.truncate(out.len() - " #smooth".len());
        }
        out = super::scan::remove_literal_outside_strings(&out, " curve: #smooth");
    }
    loop {
        let before = out.clone();
        for def_arg in DEFAULT_NAMED_ARGS {
            out = super::scan::strip_default_arg_outside_strings(&out, def_arg);
        }
        if out == before {
            break;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::prune_default_arguments;
    use crate::formatter::format_script;

    #[test]
    fn prune_default_arguments_preserves_fractional_pan_and_strings() {
        let tom_line = "tom_hi #tom (pitch: 0.6, decay: 300ms, pan: 0.25)";
        assert_eq!(prune_default_arguments(tom_line), tom_line);

        let shaker_line = "shaker = Drum(type: #shaker, decay: 48ms, pan: 0.08, gain: 0.22)";
        assert_eq!(prune_default_arguments(shaker_line), shaker_line);

        let amp_line = "lead.amp(gain: 2db, pan: 0.42)";
        assert_eq!(prune_default_arguments(amp_line), amp_line);
        assert_eq!(
            format_script("lead.amp(gain: 2db, pan: 0.42)\n"),
            "lead.amp(gain: 2db, pan: 0.42)\n"
        );

        let quoted = "clip = Sample(\"voice, pan: 0\", pan: 0.15)";
        assert_eq!(prune_default_arguments(quoted), quoted);
    }

    #[test]
    fn prune_default_arguments_strips_exact_default_tokens() {
        assert_eq!(
            prune_default_arguments("tom_hi #tom (pitch: 0.6, pan: 0)"),
            "tom_hi #tom (pitch: 0.6)"
        );
        assert_eq!(
            prune_default_arguments("tom_hi #tom (pan: 0.0, pitch: 0.6)"),
            "tom_hi #tom (pitch: 0.6)"
        );
        assert_eq!(
            prune_default_arguments("Drum { pan: 0, decay: 200ms }"),
            "Drum { decay: 200ms }"
        );
        assert_eq!(
            prune_default_arguments("lead.amp(gain: 0db, pan: 0)"),
            "lead.amp()"
        );
        assert_eq!(
            prune_default_arguments("clip.play(from: 0beats, gain: 2db)"),
            "clip.play(gain: 2db)"
        );
    }
}
