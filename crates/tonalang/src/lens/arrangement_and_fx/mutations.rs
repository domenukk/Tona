//! Surgical arrangement section CRUD (`add`, `rename`, `delete`, `resize`, `duplicate`, `reorder`)
//! with lossless `song { }` and `live { }` synchronization (`SPEC.md` §12, §13, §16).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    Lexer, SurgicalEditResult, apply_surgical_replacement, extract_meter_beats_per_bar,
    extract_sections_and_routing, format_clean_number,
};
use crate::{
    ast::{SongClipContent, SongRow, SongSectionRow},
    lens::workspace::song_mutations::{find_song_block_span, format_song_block_content},
    types::{SourceLocation, Statement, TokenType},
};

const WHOLE_EPSILON: f64 = 1e-4;

fn parse_usize_ascii(s: &str) -> Option<usize> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut val = 0usize;
    for b in s.bytes() {
        val = val.checked_mul(10)?.checked_add(usize::from(b - b'0'))?;
    }
    Some(val)
}

/// Sanitizes a section name into a valid canonical `#<slug>` identifier (`[a-z0-9_]+`).
#[must_use]
pub fn sanitize_section_slug(raw: &str) -> String {
    let mut slug: String = raw
        .trim()
        .trim_start_matches(['#', ':'])
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    while slug.contains("__") {
        slug = slug.replace("__", "_");
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        String::from("section")
    } else if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("sec_{trimmed}")
    } else {
        String::from(trimmed)
    }
}

fn format_section_header_bars_or_beats(length_bars: f64, bpb: f64) -> String {
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let clamped_bars = length_bars.max(1.0 / safe_bpb);
    let rounded_bars = clamped_bars.round();
    if rounded_bars >= 1.0 && (clamped_bars - rounded_bars).abs() < WHOLE_EPSILON {
        let bars_int = rounded_bars as usize;
        if bars_int == 1 {
            String::from("1bar")
        } else {
            format!("{bars_int}bars")
        }
    } else {
        let beats = (clamped_bars * safe_bpb).max(1.0);
        if (beats - 1.0).abs() < WHOLE_EPSILON {
            String::from("1beat")
        } else {
            format!("{}beats", format_clean_number(beats))
        }
    }
}

fn parse_song_rows_in_source(source: &str) -> Option<((usize, usize), Vec<SongRow>)> {
    let (s_start, s_end) = find_song_block_span(source)?;
    let prog = crate::parser::parse_script_lenient(source);
    let sb = prog.body.into_iter().find_map(|stmt| match stmt {
        Statement::Song(b) => Some(b),
        _ => None,
    })?;
    Some(((s_start, s_end), sb.rows))
}

fn make_section_row(slug: &str) -> SongSectionRow {
    SongSectionRow {
        pos: None,
        section_name: String::from(slug),
        repeats: 1,
        dur: None,
        morph: None,
        props: Vec::new(),
        loc: SourceLocation::default(),
        span: None,
    }
}

/// Inserts `#<clean_name> <1bar|Nbars> {\n}` before `song {}` / `live {}` / `mix {}`
/// and appends `#<clean_name>` to the section-rows group of `song {}` when `song {}` exists.
///
/// # Errors
/// Returns an error string if `name` is empty, `length_bars <= 0.0`, or the section already exists.
pub fn add_section_in_script(
    source: &str,
    name: &str,
    length_bars: f64,
) -> Result<SurgicalEditResult, String> {
    if name.trim().is_empty() {
        return Err(String::from("Section name must not be empty"));
    }
    if !length_bars.is_finite() || length_bars <= 0.0 {
        return Err(String::from("Section length must be greater than zero"));
    }
    let slug = sanitize_section_slug(name);
    let tokens = Lexer::new(source).tokenize()?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    if sections
        .iter()
        .any(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(&slug))
    {
        return Err(format!("Section '#{slug}' already exists"));
    }

    let bpb = extract_meter_beats_per_bar(source);
    let dur_str = format_section_header_bars_or_beats(length_bars, bpb);
    let section_block = format!("#{slug} {dur_str} {{\n}}\n");

    let mut working = String::from(source);
    if let Some(((s_start, s_end), mut rows)) = parse_song_rows_in_source(&working) {
        let insert_at = rows
            .iter()
            .rposition(|r| matches!(r, SongRow::Section(_)))
            .map_or(0, |idx| idx + 1);
        rows.insert(insert_at, SongRow::Section(make_section_row(&slug)));
        working.replace_range(s_start..s_end, &format_song_block_content(&rows));
    }

    let insert_byte = find_song_block_span(&working)
        .map(|(s, _)| s)
        .or_else(|| working.find("\nlive {").map(|idx| idx + 1))
        .unwrap_or(working.len());
    let prefix_sep = if insert_byte > 0 && !working[..insert_byte].ends_with("\n\n") {
        if working[..insert_byte].ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        }
    } else {
        ""
    };
    let suffix_sep = if insert_byte < working.len() {
        "\n"
    } else {
        ""
    };
    working.insert_str(
        insert_byte,
        &format!("{prefix_sep}{section_block}{suffix_sep}"),
    );

    let formatted = crate::formatter::format_script(&working);
    apply_surgical_replacement(source, 0, source.len(), formatted)
}

/// Renames `#old` -> `#new` across the section header, `< #old` inheritance, `song { }` section
/// rows and `SectionRef` track rows, and `live { }` section references using exact token spans.
///
/// # Errors
/// Returns an error string if `new_name` is empty, target section is missing, or lexing fails.
pub fn rename_section_in_script(
    source: &str,
    section_idx_or_old_name: &str,
    new_name: &str,
) -> Result<SurgicalEditResult, String> {
    if new_name.trim().is_empty() {
        return Err(String::from("New section name must not be empty"));
    }
    let tokens = Lexer::new(source).tokenize()?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    let raw_query = section_idx_or_old_name.trim().trim_start_matches('#');
    let old_name = sections
        .iter()
        .find(|s| {
            s.name
                .trim_start_matches('#')
                .eq_ignore_ascii_case(raw_query)
        })
        .map(|s| s.name.clone())
        .or_else(|| {
            parse_usize_ascii(raw_query).and_then(|idx| sections.get(idx).map(|s| s.name.clone()))
        })
        .unwrap_or_else(|| String::from(raw_query));

    if old_name.trim().is_empty() {
        return Err(String::from("Old section name must not be empty"));
    }
    let old_slug = sanitize_section_slug(&old_name);
    let old_trimmed = old_name.trim().trim_start_matches('#');
    let new_slug = sanitize_section_slug(new_name);
    if old_slug.eq_ignore_ascii_case(&new_slug) {
        let formatted = crate::formatter::format_script(source);
        return apply_surgical_replacement(source, 0, source.len(), formatted);
    }

    let matches_old = |cand: &str| -> bool {
        cand.eq_ignore_ascii_case(&old_slug)
            || (!old_trimmed.is_empty() && cand.eq_ignore_ascii_case(old_trimmed))
    };

    let mut paren_depth: usize = 0;
    let mut brace_depth: usize = 0;
    let mut live_block_depth: Option<usize> = None;
    let mut pending_live_brace = false;
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();

    for (idx, tok) in tokens.iter().enumerate() {
        match tok.token_type {
            TokenType::LParen => {
                paren_depth = paren_depth.saturating_add(1);
                pending_live_brace = false;
            }
            TokenType::RParen => {
                paren_depth = paren_depth.saturating_sub(1);
                pending_live_brace = false;
            }
            TokenType::LBrace => {
                brace_depth = brace_depth.saturating_add(1);
                if pending_live_brace {
                    live_block_depth = Some(brace_depth);
                    pending_live_brace = false;
                }
            }
            TokenType::RBrace => {
                if live_block_depth == Some(brace_depth) {
                    live_block_depth = None;
                }
                brace_depth = brace_depth.saturating_sub(1);
                pending_live_brace = false;
            }
            TokenType::Ident => {
                let raw = source
                    .get(tok.start.offset..tok.end.offset)
                    .unwrap_or(tok.value.as_str());
                if paren_depth == 0 && raw.eq_ignore_ascii_case("live") {
                    pending_live_brace = true;
                    continue;
                }
                pending_live_brace = false;
                let preceded_by_section_kw =
                    idx > 0 && tokens[idx - 1].token_type == TokenType::Section;
                let preceded_by_live_kw = live_block_depth.is_some()
                    && idx > 0
                    && tokens[idx - 1].token_type == TokenType::Ident
                    && matches!(
                        tokens[idx - 1].value.as_str(),
                        "scene" | "go" | "jump" | "morph" | "then"
                    );
                if (preceded_by_section_kw || preceded_by_live_kw) && matches_old(raw) {
                    replacements.push((tok.start.offset, tok.end.offset, new_slug.clone()));
                }
            }
            TokenType::SymbolTag => {
                pending_live_brace = false;
                let is_section_named_arg = idx >= 2
                    && tokens[idx - 1].token_type == TokenType::Colon
                    && tokens[idx - 2].value.eq_ignore_ascii_case("section");
                if (paren_depth == 0 || live_block_depth.is_some() || is_section_named_arg)
                    && let Some(raw) = source.get(tok.start.offset..tok.end.offset)
                {
                    let tag_body = raw.trim_start_matches('#');
                    if matches_old(tag_body) {
                        replacements.push((
                            tok.start.offset,
                            tok.end.offset,
                            format!("#{new_slug}"),
                        ));
                    }
                }
            }
            _ => {
                pending_live_brace = false;
            }
        }
    }

    if replacements.is_empty() {
        return Err(format!("Section '#{old_trimmed}' not found in script"));
    }

    let mut updated = String::from(source);
    for (start, end, rep) in replacements.into_iter().rev() {
        updated.replace_range(start..end, &rep);
    }
    let formatted = crate::formatter::format_script(&updated);
    apply_surgical_replacement(source, 0, source.len(), formatted)
}

fn scrub_deleted_section_from_live_block(source: &str, target_clean: &str) -> String {
    let mut in_live = false;
    let mut out_lines: Vec<String> = Vec::with_capacity(source.lines().count());
    let target_tag = format!("#{target_clean}");

    for line in source.lines() {
        let trimmed = line.trim();
        if (trimmed.starts_with("live") || trimmed.starts_with("perform")) && trimmed.ends_with('{')
        {
            in_live = true;
            out_lines.push(String::from(line));
            continue;
        }
        if in_live && trimmed == "}" {
            in_live = false;
            out_lines.push(String::from(line));
            continue;
        }
        if in_live && !trimmed.starts_with("//") {
            let toks: Vec<&str> = trimmed.split_whitespace().collect();
            if toks
                .first()
                .is_some_and(|first| first.eq_ignore_ascii_case(&target_tag))
            {
                continue;
            }
            if toks.windows(2).any(|w| {
                w[0].eq_ignore_ascii_case("then") && w[1].eq_ignore_ascii_case(&target_tag)
            }) {
                let rewritten: Vec<&str> = toks
                    .iter()
                    .enumerate()
                    .map(|(i, &tok)| {
                        if i > 0
                            && toks[i - 1].eq_ignore_ascii_case("then")
                            && tok.eq_ignore_ascii_case(&target_tag)
                        {
                            "next"
                        } else {
                            tok
                        }
                    })
                    .collect();
                out_lines.push(format!("    {}", rewritten.join(" ")));
                continue;
            }
        }
        out_lines.push(String::from(line));
    }
    let mut joined = out_lines.join("\n");
    if source.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn strip_deleted_section_inheritance(source: &str, target_clean: &str) -> String {
    let Ok(tokens) = Lexer::new(source).tokenize() else {
        return String::from(source);
    };
    let mut spans_to_remove: Vec<(usize, usize)> = Vec::new();
    for idx in 0..tokens.len().saturating_sub(1) {
        if tokens[idx].token_type == TokenType::PipeRev
            && tokens[idx + 1].token_type == TokenType::SymbolTag
            && tokens[idx + 1]
                .value
                .trim_start_matches('#')
                .eq_ignore_ascii_case(target_clean)
        {
            spans_to_remove.push((tokens[idx].start.offset, tokens[idx + 1].end.offset));
        }
    }
    if spans_to_remove.is_empty() {
        return String::from(source);
    }
    let mut out = String::from(source);
    for (s, e) in spans_to_remove.into_iter().rev() {
        out.replace_range(s..e, "");
    }
    out
}

/// Deletes `#sec ... { ... }` and removes all references to `#sec` from `song {}` and `live {}`
/// so `compile()` never fails with `UnknownSection`.
///
/// # Errors
/// Returns an error string if the target section is not found or lexing fails.
pub fn delete_section_in_script(
    source: &str,
    section_idx_or_name: &str,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    let raw_query = section_idx_or_name.trim().trim_start_matches('#');
    let target_name = sections
        .iter()
        .find(|s| {
            s.name
                .trim_start_matches('#')
                .eq_ignore_ascii_case(raw_query)
        })
        .map(|s| s.name.clone())
        .or_else(|| {
            parse_usize_ascii(raw_query).and_then(|idx| sections.get(idx).map(|s| s.name.clone()))
        })
        .ok_or_else(|| format!("Section '{section_idx_or_name}' not found"))?;
    let target_clean = target_name.trim().trim_start_matches('#').to_string();

    let mut working = String::from(source);
    // Remove all `#sec ... { ... }` blocks (including multi-file part blocks) in reverse order.
    let mut matching_spans: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    let beats_per_bar = extract_meter_beats_per_bar(&working);
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }
        let is_sec = super::is_section_declaration_keyword(tok)
            || (tok.token_type == TokenType::SymbolTag
                && tokens.get(i + 1).is_some_and(|next| {
                    matches!(
                        next.token_type,
                        TokenType::LParen | TokenType::LBrace | TokenType::Number
                    ) && next.start.line == tok.start.line
                }));
        if is_sec {
            let mut dummy_beat = 0.0;
            if let Some((sec_lens, next_i)) =
                super::parse_section_block(&working, &tokens, i, 0, &mut dummy_beat, beats_per_bar)
            {
                if sec_lens
                    .name
                    .trim_start_matches('#')
                    .eq_ignore_ascii_case(&target_clean)
                {
                    let start = sec_lens.statement_span.start_byte.min(working.len());
                    let mut end = sec_lens.statement_span.end_byte.min(working.len());
                    if working.as_bytes().get(end) == Some(&b'\n') {
                        end += 1;
                    }
                    matching_spans.push((start, end));
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }

    for (s, e) in matching_spans.into_iter().rev() {
        if s <= e && e <= working.len() {
            working.replace_range(s..e, "");
        }
    }

    working = strip_deleted_section_inheritance(&working, &target_clean);

    if let Some(((s_start, s_end), mut rows)) = parse_song_rows_in_source(&working) {
        rows.retain(|row| match row {
            SongRow::Section(sec) => !sec
                .section_name
                .trim_start_matches('#')
                .eq_ignore_ascii_case(&target_clean),
            SongRow::Track(trk) => !matches!(
                &trk.content,
                SongClipContent::SectionRef(r)
                    if r.trim_start_matches('#').eq_ignore_ascii_case(&target_clean)
            ),
            _ => true,
        });
        working.replace_range(s_start..s_end, &format_song_block_content(&rows));
    }

    working = scrub_deleted_section_from_live_block(&working, &target_clean);
    let formatted = crate::formatter::format_script(&working);
    apply_surgical_replacement(source, 0, source.len(), formatted)
}

/// Surgically reorders arrangement sections moving `from_idx` to `to_idx`, updating both
/// top-level `#section` declarations and matching `SongRow::Section` rows in `song {}`.
///
/// # Errors
///
/// Returns an error string if either section index is out of bounds.
pub fn reorder_sections(
    source: &str,
    from_idx: usize,
    to_idx: usize,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    if from_idx >= sections.len() || to_idx >= sections.len() {
        return Err(format!(
            "Section indices ({from_idx}, {to_idx}) out of bounds (len {})",
            sections.len()
        ));
    }
    if from_idx == to_idx {
        let formatted = crate::formatter::format_script(source);
        return apply_surgical_replacement(source, 0, source.len(), formatted);
    }

    let moved_sec_name = sections[from_idx].name.trim_start_matches('#').to_string();
    let target_sec_name = sections[to_idx].name.trim_start_matches('#').to_string();

    let min_idx = from_idx.min(to_idx);
    let max_idx = from_idx.max(to_idx);
    let mut slot_texts: Vec<&str> = (min_idx..=max_idx)
        .map(|idx| {
            let sp = &sections[idx].statement_span;
            &source[sp.start_byte..sp.end_byte]
        })
        .collect();
    let gaps: Vec<&str> = (min_idx..max_idx)
        .map(|idx| {
            &source
                [sections[idx].statement_span.end_byte..sections[idx + 1].statement_span.start_byte]
        })
        .collect();

    let rel_from = from_idx - min_idx;
    let rel_to = to_idx - min_idx;
    let moved_text = slot_texts.remove(rel_from);
    slot_texts.insert(rel_to, moved_text);

    let mut combined = String::new();
    for (idx, text) in slot_texts.iter().enumerate() {
        combined.push_str(text);
        if let Some(gap) = gaps.get(idx) {
            combined.push_str(gap);
        }
    }

    let mut working = String::from(source);
    working.replace_range(
        sections[min_idx].statement_span.start_byte..sections[max_idx].statement_span.end_byte,
        &combined,
    );

    if let Some(((s_start, s_end), mut rows)) = parse_song_rows_in_source(&working) {
        let from_row_pos = rows.iter().position(|r| {
            matches!(
                r,
                SongRow::Section(s)
                    if s.section_name.trim_start_matches('#').eq_ignore_ascii_case(&moved_sec_name)
            )
        });
        let to_row_pos = rows.iter().position(|r| {
            matches!(
                r,
                SongRow::Section(s)
                    if s.section_name.trim_start_matches('#').eq_ignore_ascii_case(&target_sec_name)
            )
        });
        if let (Some(f_pos), Some(t_pos)) = (from_row_pos, to_row_pos)
            && f_pos != t_pos
        {
            let moved_row = rows.remove(f_pos);
            rows.insert(t_pos, moved_row);
            working.replace_range(s_start..s_end, &format_song_block_content(&rows));
        }
    }

    let formatted = crate::formatter::format_script(&working);
    apply_surgical_replacement(source, 0, source.len(), formatted)
}

/// Surgically updates the duration of a section in beats (`1bar`/`Nbars` in 4/4 whole bars, else `1beat`/`Nbeats`).
///
/// # Errors
///
/// Returns an error string if `section_idx` is out of bounds or lacks a duration header.
pub fn resize_section_beats(
    source: &str,
    section_idx: usize,
    new_duration_beats: f64,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    let sec = sections.get(section_idx).ok_or_else(|| {
        format!(
            "Section index {section_idx} out of bounds (len {})",
            sections.len()
        )
    })?;
    let dur_span = sec
        .duration_span
        .as_ref()
        .ok_or_else(|| format!("Section '{}' does not have a duration header", sec.name))?;

    let bpb = extract_meter_beats_per_bar(source);
    let clamped_beats = new_duration_beats.max(1.0);
    let replacement =
        if (bpb - 4.0).abs() < WHOLE_EPSILON && (clamped_beats % 4.0).abs() < WHOLE_EPSILON {
            let bars = (clamped_beats / 4.0).round() as usize;
            if bars == 1 {
                "1bar".to_string()
            } else {
                format!("{bars}bars")
            }
        } else if (clamped_beats - 1.0).abs() < WHOLE_EPSILON {
            "1beat".to_string()
        } else {
            format!("{}beats", format_clean_number(clamped_beats))
        };

    let mut working = String::from(source);
    working.replace_range(dur_span.start_byte..dur_span.end_byte, &replacement);
    let formatted = crate::formatter::format_script(&working);
    let mut edit = apply_surgical_replacement(source, 0, source.len(), formatted)?;
    if edit
        .diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::HarmonyLengthMismatch))
        && let Some(reconciled) =
            reconcile_section_harmony_duration(&edit.new_source, section_idx, clamped_beats, bpb)
    {
        let fmt_reconciled = crate::formatter::format_script(&reconciled);
        edit = apply_surgical_replacement(source, 0, source.len(), fmt_reconciled)?;
    }
    if edit
        .diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
    {
        return super::super::piano_roll::fix_progression_loops_in_source(&edit.new_source);
    }
    Ok(edit)
}

fn parse_harmony_item_beats(item: &str, beats_per_bar: f64) -> f64 {
    let Some((_, dur_raw)) = item.rsplit_once(':') else {
        return beats_per_bar;
    };
    let clean = dur_raw.trim().to_ascii_lowercase();
    if let Some(n) = clean
        .strip_suffix("bars")
        .or_else(|| clean.strip_suffix("bar"))
    {
        return n.trim().parse::<f64>().unwrap_or(1.0) * beats_per_bar;
    }
    if let Some(n) = clean
        .strip_suffix("beats")
        .or_else(|| clean.strip_suffix("beat"))
    {
        return n.trim().parse::<f64>().unwrap_or(1.0);
    }
    clean.parse::<f64>().unwrap_or(beats_per_bar)
}

fn reconcile_section_harmony_duration(
    source: &str,
    section_idx: usize,
    target_beats: f64,
    beats_per_bar: f64,
) -> Option<String> {
    let tokens = match Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(error = %err, "Failed lexing source while reconciling section harmony");
            return None;
        }
    };
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    let sec = sections.get(section_idx)?;
    let sec_start = sec.statement_span.start_byte;
    let sec_end = sec.statement_span.end_byte;
    let mut idx = 0usize;
    while idx + 1 < tokens.len() {
        let tok = &tokens[idx];
        if tok.start.offset >= sec_start
            && tok.end.offset <= sec_end
            && tok.token_type == TokenType::Ident
            && tok.value.eq_ignore_ascii_case("harmony")
            && tokens[idx + 1].token_type == TokenType::LBracket
        {
            let lbr = idx + 1;
            let mut depth = 0usize;
            let mut rbr = None;
            for (j, t) in tokens.iter().enumerate().skip(lbr) {
                match t.token_type {
                    TokenType::LBracket => depth += 1,
                    TokenType::RBracket => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            rbr = Some(j);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let rbr_idx = rbr?;
            let bracket_start = tokens[lbr].start.offset;
            let mut replace_end = tokens[rbr_idx].end.offset;
            if rbr_idx + 2 < tokens.len()
                && tokens[rbr_idx + 1].token_type == TokenType::Star
                && tokens[rbr_idx + 2].token_type == TokenType::Number
                && tokens[rbr_idx + 2].end.offset <= sec_end
            {
                replace_end = tokens[rbr_idx + 2].end.offset;
            }
            let inner = source.get(bracket_start + 1..tokens[rbr_idx].start.offset)?;
            let items: Vec<&str> = inner
                .split_whitespace()
                .filter(|s| !s.is_empty() && *s != "|")
                .collect();
            if items.is_empty() {
                return None;
            }
            let durs: Vec<f64> = items
                .iter()
                .map(|it| parse_harmony_item_beats(it, beats_per_bar))
                .collect();
            let total: f64 = durs.iter().sum();
            if total <= WHOLE_EPSILON {
                return None;
            }
            let ratio = target_beats / total;
            let rounded_k = ratio.round();
            let replacement = if rounded_k >= 2.0 && (ratio - rounded_k).abs() <= WHOLE_EPSILON {
                let base = &source[bracket_start..tokens[rbr_idx].end.offset];
                format!("{base} * {}", rounded_k as usize)
            } else {
                let mut tiled: Vec<&str> = Vec::new();
                let mut accum = 0.0_f64;
                let mut cursor = 0usize;
                while accum + WHOLE_EPSILON < target_beats && tiled.len() < 128 {
                    let d = durs[cursor % durs.len()];
                    if accum + d > target_beats + WHOLE_EPSILON {
                        break;
                    }
                    tiled.push(items[cursor % items.len()]);
                    accum += d;
                    cursor += 1;
                }
                if (accum - target_beats).abs() > WHOLE_EPSILON || tiled.is_empty() {
                    return None;
                }
                format!("[{}]", tiled.join("  "))
            };
            let mut updated = String::from(source);
            updated.replace_range(bracket_start..replace_end, &replacement);
            return Some(updated);
        }
        idx += 1;
    }
    None
}

/// Surgically duplicates `section_idx` immediately after its closing brace under `new_name`
/// and inserts `#<new_name>` cleanly into `song {}` via AST (never substring `.find`).
///
/// # Errors
///
/// Returns an error string if `section_idx` is out of bounds.
pub fn duplicate_section(
    source: &str,
    section_idx: usize,
    new_name: &str,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    let sec = sections.get(section_idx).ok_or_else(|| {
        format!(
            "Section index {section_idx} out of bounds (len {})",
            sections.len()
        )
    })?;
    let orig_text = &source[sec.statement_span.start_byte..sec.statement_span.end_byte];
    let slug = sanitize_section_slug(new_name);
    let brace_offset = orig_text.find('{').unwrap_or(orig_text.len());
    let body_and_close = &orig_text[brace_offset..];
    let bpb = extract_meter_beats_per_bar(source).max(0.25);
    let dur_str = format_section_header_bars_or_beats(sec.duration_beats / bpb, bpb);
    let duplicated = format!("\n\n#{slug} {dur_str} {body_and_close}");

    let mut working = String::from(source);
    working.insert_str(sec.statement_span.end_byte, &duplicated);

    let orig_clean = sec.name.trim_start_matches('#');
    if let Some(((s_start, s_end), mut rows)) = parse_song_rows_in_source(&working)
        && let Some(last_match) = rows.iter().rposition(|r| {
            matches!(
                r,
                SongRow::Section(s)
                    if s.section_name.trim_start_matches('#').eq_ignore_ascii_case(orig_clean)
            )
        })
    {
        rows.insert(last_match + 1, SongRow::Section(make_section_row(&slug)));
        working.replace_range(s_start..s_end, &format_song_block_content(&rows));
    }

    let formatted = crate::formatter::format_script(&working);
    apply_surgical_replacement(source, 0, source.len(), formatted)
}
