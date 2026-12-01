//! Dedicated cross-track section clip extraction (`[P0-2](b)`).
//!
//! When a `SongClipContent::SectionRef` clip is moved or pasted from `src_ident` onto a different
//! track `dest_ident`, extracts `src_ident`'s musical statements from `#<sec_name>`, rewrites the
//! target identifier to `dest_ident`, and materializes `#<dest>_<sec>_clip <dur> { ... }` before
//! `song { }` so `dest_ident` audibly plays `src_ident`'s notes even if renamed or if `dest_ident`
//! already has its own parts in `#<sec_name>`.

use alloc::{format, string::String, vec::Vec};

use super::{extract_source_beats_per_bar, find_song_block_span};
use crate::{lens::TonaDocumentLens, lexer::Lexer, types::TokenType};

const WHOLE_EPS: f64 = 1e-4;

fn format_clip_sec_dur(beats: f64, bpb: f64) -> String {
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let bars = (beats / safe_bpb).max(1.0 / safe_bpb);
    let rounded = bars.round();
    if rounded >= 1.0 && (bars - rounded).abs() < WHOLE_EPS {
        let whole = rounded as usize;
        if whole == 1 {
            String::from("1bar")
        } else {
            format!("{whole}bars")
        }
    } else {
        let clamped_beats = beats.max(1.0);
        if (clamped_beats - 1.0).abs() < WHOLE_EPS {
            String::from("1beat")
        } else {
            format!("{clamped_beats}beats")
        }
    }
}

fn rewrite_statement_head_track(stmt_text: &str, src_ident: &str, dest_ident: &str) -> String {
    let trimmed = stmt_text.trim_start();
    let Some(rest) = trimmed.strip_prefix(src_ident) else {
        return String::from(trimmed);
    };
    if rest
        .chars()
        .next()
        .is_none_or(|ch| ch.is_whitespace() || matches!(ch, '.' | '[' | '(' | '"'))
    {
        format!("{dest_ident}{rest}")
    } else {
        String::from(trimmed)
    }
}

fn extract_section_body_slice<'a>(
    source: &'a str,
    sec_clean: &str,
    lens: &TonaDocumentLens,
) -> Option<(&'a str, f64)> {
    let sec_lens = lens.sections.iter().find(|s| {
        s.name
            .trim_start_matches('#')
            .eq_ignore_ascii_case(sec_clean)
    })?;
    let sec_text =
        source.get(sec_lens.statement_span.start_byte..sec_lens.statement_span.end_byte)?;
    let open = sec_text.find('{')?;
    let close = sec_text.rfind('}')?;
    if open >= close {
        return None;
    }
    Some((&sec_text[open + 1..close], sec_lens.duration_beats))
}

fn collect_src_statements_from_body(
    body_text: &str,
    src_ident: &str,
    dest_ident: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Ok(tokens) = Lexer::new(body_text).tokenize() else {
        return out;
    };

    let mut i = 0usize;
    while i < tokens.len() && tokens[i].token_type != TokenType::Eof {
        let start_tok = &tokens[i];
        // Find end of logical statement (handling multiline `[... | ...]` and `{ ... }`)
        let mut end = i;
        let mut brace_depth = 0usize;
        let mut bracket_depth = 0usize;
        let mut paren_depth = 0usize;
        while end < tokens.len() && tokens[end].token_type != TokenType::Eof {
            match tokens[end].token_type {
                TokenType::LBrace => brace_depth += 1,
                TokenType::RBrace => brace_depth = brace_depth.saturating_sub(1),
                TokenType::LBracket => bracket_depth += 1,
                TokenType::RBracket => bracket_depth = bracket_depth.saturating_sub(1),
                TokenType::LParen => paren_depth += 1,
                TokenType::RParen => paren_depth = paren_depth.saturating_sub(1),
                TokenType::Semicolon
                    if brace_depth == 0 && bracket_depth == 0 && paren_depth == 0 =>
                {
                    break;
                }
                _ => {}
            }
            if brace_depth == 0 && bracket_depth == 0 && paren_depth == 0 {
                if end + 1 >= tokens.len() || tokens[end + 1].token_type == TokenType::Eof {
                    break;
                }
                let next_tok = &tokens[end + 1];
                let is_lyric_continuation = next_tok.token_type == TokenType::String
                    && next_tok.start.line == tokens[end].end.line + 1
                    && next_tok.start.column > start_tok.start.column;
                if next_tok.start.line > tokens[end].end.line
                    && !matches!(next_tok.token_type, TokenType::Dot | TokenType::Pipe)
                    && tokens[end].token_type != TokenType::Pipe
                    && !is_lyric_continuation
                {
                    break;
                }
            }
            end += 1;
        }

        let stmt_slice = body_text
            .get(start_tok.start.offset..tokens[end].end.offset)
            .unwrap_or("")
            .trim();
        let has_arrow = tokens[i..=end]
            .iter()
            .any(|t| t.token_type == TokenType::Arrow);

        if start_tok.value.eq_ignore_ascii_case("harmony") && !has_arrow {
            out.push(String::from(stmt_slice));
        } else if start_tok.value.eq_ignore_ascii_case(src_ident) && !has_arrow {
            out.push(rewrite_statement_head_track(
                stmt_slice, src_ident, dest_ident,
            ));
        } else if matches!(
            start_tok.value.to_ascii_lowercase().as_str(),
            "at" | "last" | "every"
        ) && let (Some(b_open), Some(b_close)) =
            (stmt_slice.find('{'), stmt_slice.rfind('}'))
            && b_open < b_close
        {
            let sub_stmts = collect_src_statements_from_body(
                &stmt_slice[b_open + 1..b_close],
                src_ident,
                dest_ident,
            );
            if !sub_stmts.is_empty() {
                let header = stmt_slice[..b_open].trim_end();
                let indented: Vec<String> = sub_stmts
                    .into_iter()
                    .map(|s| format!("        {s}"))
                    .collect();
                out.push(format!("{header} {{\n{}\n    }}", indented.join("\n")));
            }
        }
        i = end + 1;
    }
    out
}

fn find_fn_statements_for_track(
    source: &str,
    fn_name: &str,
    src_ident: &str,
    dest_ident: &str,
) -> Vec<String> {
    let needle = format!("fn {fn_name}");
    let Some(fn_pos) = source.find(&needle) else {
        return Vec::new();
    };
    let rest = &source[fn_pos..];
    let Some(open_b) = rest.find('{') else {
        return Vec::new();
    };
    let mut depth = 0usize;
    let mut close_b = None;
    for (idx, ch) in rest[open_b..].char_indices() {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
            if depth == 0 {
                close_b = Some(open_b + idx);
                break;
            }
        }
    }
    let Some(end_b) = close_b else {
        return Vec::new();
    };
    collect_src_statements_from_body(&rest[open_b + 1..end_b], src_ident, dest_ident)
}

fn is_drum_track(source: &str, ident: &str, lens: &TonaDocumentLens) -> bool {
    if lens.instruments.iter().any(|i| {
        i.instrument_id.eq_ignore_ascii_case(ident)
            && i.module_type.to_ascii_lowercase().contains("drum")
    }) {
        return true;
    }
    source.lines().any(|line| {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            return false;
        }
        let body = trimmed
            .strip_prefix("let ")
            .map_or(trimmed, str::trim_start);
        body.split_once('=').is_some_and(|(lhs, rhs)| {
            let r = rhs.trim_start();
            lhs.trim().eq_ignore_ascii_case(ident)
                && (r.starts_with("Drum(")
                    || r.starts_with("DrumRack(")
                    || r.starts_with("DrumKit(")
                    || r.starts_with("DrumMachine"))
        })
    })
}

fn adapt_inner_steps_domain(inner: &str, to_drum: bool) -> String {
    let Ok(tokens) = Lexer::new(inner).tokenize() else {
        return String::from(inner);
    };
    let mut out = String::with_capacity(inner.len());
    let mut cursor = 0usize;
    let mut paren_depth = 0usize;
    let mut idx = 0usize;
    while idx < tokens.len() && tokens[idx].token_type != TokenType::Eof {
        let tok = &tokens[idx];
        if tok.token_type == TokenType::LParen {
            paren_depth += 1;
            idx += 1;
            continue;
        }
        if tok.token_type == TokenType::RParen {
            paren_depth = paren_depth.saturating_sub(1);
            idx += 1;
            continue;
        }
        if paren_depth > 0 {
            idx += 1;
            continue;
        }
        if to_drum {
            if tok.token_type == TokenType::PipeRev {
                let mut close = idx + 1;
                while close < tokens.len()
                    && tokens[close].token_type != TokenType::Pipe
                    && tokens[close].token_type != TokenType::Eof
                {
                    close += 1;
                }
                if close < tokens.len() && tokens[close].token_type == TokenType::Pipe {
                    if let Some(prefix) = inner.get(cursor..tok.start.offset) {
                        out.push_str(prefix);
                    }
                    out.push('x');
                    cursor = tokens[close].end.offset;
                    idx = close + 1;
                    continue;
                }
            }
            if matches!(tok.token_type, TokenType::Note | TokenType::RomanNum) {
                if let Some(prefix) = inner.get(cursor..tok.start.offset) {
                    out.push_str(prefix);
                }
                out.push('x');
                cursor = tok.end.offset;
            }
        } else if tok.token_type == TokenType::Ident {
            let next_is_at = tokens
                .get(idx + 1)
                .is_some_and(|n| n.token_type == TokenType::At);
            let replacement = match tok.value.as_str() {
                "X" if !next_is_at => Some("C3@0.95"),
                "o" if !next_is_at => Some("C3@0.45"),
                "X" | "x" | "o" => Some("C3"),
                _ => None,
            };
            if let Some(rep) = replacement {
                if let Some(prefix) = inner.get(cursor..tok.start.offset) {
                    out.push_str(prefix);
                }
                out.push_str(rep);
                cursor = tok.end.offset;
            }
        }
        idx += 1;
    }
    if let Some(tail) = inner.get(cursor..) {
        out.push_str(tail);
    }
    out
}

fn adapt_statement_step_domain(stmt: &str, src_is_drum: bool, dest_is_drum: bool) -> String {
    if src_is_drum == dest_is_drum {
        return String::from(stmt);
    }
    let to_drum = dest_is_drum;
    let mut out = String::with_capacity(stmt.len());
    let mut rest = stmt;
    while let Some(open_b) = rest.find('[') {
        out.push_str(&rest[..=open_b]);
        let after_open = &rest[open_b + 1..];
        let mut depth = 1usize;
        let mut close_rel = None;
        for (i, ch) in after_open.char_indices() {
            if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth -= 1;
                if depth == 0 {
                    close_rel = Some(i);
                    break;
                }
            }
        }
        let Some(c_idx) = close_rel else {
            out.push_str(after_open);
            return out;
        };
        out.push_str(&adapt_inner_steps_domain(&after_open[..c_idx], to_drum));
        out.push(']');
        rest = &after_open[c_idx + 1..];
    }
    out.push_str(rest);
    out
}

/// Materializes (or reuses an identical) `#<dest>_<sec>_clip <dur> { ... }` section clip.
///
/// Extracts `src_ident`'s musical statements from `#<sec_name>` rewritten to target `dest_ident`,
/// inserting it into `working_source` before `song { }` and returning `(new_sec_name, new_song_span)`.
#[must_use]
pub fn materialize_cross_track_section_clip(
    working_source: &mut String,
    sec_name: &str,
    src_ident: &str,
    dest_ident: &str,
    lens: &TonaDocumentLens,
) -> Option<(String, (usize, usize))> {
    let sec_clean = sec_name.trim_start_matches(['#', ':']);
    let (body_slice, dur_beats) = extract_section_body_slice(working_source, sec_clean, lens)?;
    let src_is_drum = is_drum_track(working_source, src_ident, lens);
    let dest_is_drum = is_drum_track(working_source, dest_ident, lens);
    let mut stmts = collect_src_statements_from_body(body_slice, src_ident, dest_ident);

    // Also expand `fn foo()` calls in `#sec_clean` if `src_ident` came from a helper function
    if stmts.iter().all(|s| s.starts_with("harmony")) {
        for line in body_slice.lines() {
            let t = line.trim();
            if let Some(paren_idx) = t.find('(') {
                let cand_fn = t[..paren_idx].trim();
                if !cand_fn.is_empty()
                    && cand_fn
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    stmts.extend(find_fn_statements_for_track(
                        working_source,
                        cand_fn,
                        src_ident,
                        dest_ident,
                    ));
                }
            }
        }
    }

    if dest_is_drum {
        stmts.retain(|s| !s.starts_with("harmony"));
    }
    if src_is_drum != dest_is_drum {
        stmts = stmts
            .into_iter()
            .map(|s| {
                if s.starts_with("harmony") {
                    s
                } else {
                    adapt_statement_step_domain(&s, src_is_drum, dest_is_drum)
                }
            })
            .collect();
    }

    let has_dest_music = stmts.iter().any(|s| !s.starts_with("harmony"));
    if !has_dest_music {
        return None;
    }

    let bpb = extract_source_beats_per_bar(working_source).max(0.25);
    let dur_str = format_clip_sec_dur(dur_beats, bpb);
    let sec_slug: String = sec_clean
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let base_name = format!("{}_{sec_slug}_clip", dest_ident.to_ascii_lowercase());
    let body_formatted: String = stmts
        .iter()
        .map(|s| format!("    {s}"))
        .collect::<Vec<_>>()
        .join("\n");

    // Reuse existing clip section if identical body already exists
    let cur_lens = crate::lens::extract_document_lens(working_source);
    let mut candidate = base_name.clone();
    let mut suffix = 2usize;
    while let Some(existing) = cur_lens.sections.iter().find(|s| {
        s.name
            .trim_start_matches('#')
            .eq_ignore_ascii_case(&candidate)
    }) {
        if let Some((ex_body, _)) =
            extract_section_body_slice(working_source, &existing.name, &cur_lens)
            && ex_body.trim() == body_formatted.trim()
        {
            let span = find_song_block_span(working_source)?;
            return Some((candidate, span));
        }
        candidate = format!("{base_name}_{suffix}");
        suffix += 1;
    }

    let new_sec_block = format!("#{candidate} {dur_str} {{\n{body_formatted}\n}}\n\n");
    let (song_start, _) = find_song_block_span(working_source)?;
    working_source.insert_str(song_start, &new_sec_block);
    let updated_span = find_song_block_span(working_source)?;
    Some((candidate, updated_span))
}
