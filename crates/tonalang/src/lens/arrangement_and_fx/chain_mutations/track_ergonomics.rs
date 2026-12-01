//! Track-level structural surgical AST mutations (`M39.6`):
//! instrument swapping, full-fidelity duplication, track reordering,
//! folder bus grouping, and non-destructive freeze/unfreeze.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::sanitize_instrument_identifier;
use crate::{
    lens::{
        SurgicalEditResult, apply_surgical_replacement,
        arrangement_and_fx::{
            extract_sections_and_routing, find_matching_delim, find_statement_end_idx,
        },
        compile_cached, extract_document_lens, mix,
        workspace::{
            extract_source_beats_per_bar, find_song_block_span, format_song_block_content,
            materialize_default_song_block,
        },
    },
    lexer::Lexer,
    types::{Token, TokenType},
};

const FREEZE_DECL_PREFIX: &str = "// @freeze_decl ";
const FREEZE_SEC_PREFIX: &str = "// @freeze_sec ";
const FREEZE_SONG_PREFIX: &str = "// @freeze_song ";
const FREEZE_ADDED_SONG_PREFIX: &str = "// @freeze_added_song ";
const FREEZE_WAV_DIR: &str = "audio/freeze";
const DEFAULT_FREEZE_BARS: f64 = 4.0;

#[derive(Debug, Clone)]
struct TrackDeclSpan {
    track_id: String,
    line_start_byte: usize,
    stmt_end_byte: usize,
    name_start_byte: usize,
    name_end_byte: usize,
    gen_start_byte: usize,
    gen_end_byte: usize,
}

fn line_start_offset(source: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(source.len());
    source[..clamped].rfind('\n').map_or(0, |nl| nl + 1)
}

fn line_end_with_newline(source: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(source.len());
    source[clamped..]
        .find('\n')
        .map_or(source.len(), |rel| clamped + rel + 1)
}

const fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

const fn is_word_boundary_at(text: &str, idx: usize, len: usize) -> bool {
    let bytes = text.as_bytes();
    if idx + len > bytes.len() || !text.is_char_boundary(idx) || !text.is_char_boundary(idx + len) {
        return false;
    }
    let left_ok = idx == 0 || (!is_word_byte(bytes[idx - 1]) && bytes[idx - 1] != b'#');
    let right_ok = idx + len == bytes.len() || !is_word_byte(bytes[idx + len]);
    left_ok && right_ok
}

fn replace_word_boundary(line: &str, from: &str, to: &str) -> String {
    if from.is_empty() || line.len() < from.len() {
        return line.to_string();
    }
    let (code_part, comment_part) = line
        .find("//")
        .map_or((line, ""), |idx| (&line[..idx], &line[idx..]));
    let mut out = String::with_capacity(line.len() + to.len());
    let mut i = 0usize;
    while i < code_part.len() {
        if is_word_boundary_at(code_part, i, from.len())
            && code_part[i..i + from.len()].eq_ignore_ascii_case(from)
        {
            out.push_str(to);
            i += from.len();
        } else if let Some(ch) = code_part[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out.push_str(comment_part);
    out
}

fn contains_word_boundary(line: &str, ident: &str) -> bool {
    let code_part = line.split("//").next().unwrap_or(line);
    !ident.is_empty()
        && code_part.char_indices().any(|(i, _)| {
            is_word_boundary_at(code_part, i, ident.len())
                && code_part[i..i + ident.len()].eq_ignore_ascii_case(ident)
        })
}

fn line_starts_with_track_ident(trimmed: &str, ident: &str) -> bool {
    if trimmed.len() < ident.len() || trimmed.starts_with("//") {
        return false;
    }
    let prefix = trimmed.get(..ident.len());
    if !prefix.is_some_and(|p| p.eq_ignore_ascii_case(ident)) {
        return false;
    }
    trimmed
        .as_bytes()
        .get(ident.len())
        .is_none_or(|&b| !is_word_byte(b))
}

fn find_generator_end_idx(tokens: &[Token], gen_start_idx: usize, stmt_end_idx: usize) -> usize {
    let mut cur = gen_start_idx;
    if cur >= tokens.len() {
        return gen_start_idx;
    }
    // Optional `std.<Preset>` namespace prefix before call/config args.
    if cur + 2 <= stmt_end_idx
        && tokens[cur].value.eq_ignore_ascii_case("std")
        && tokens[cur + 1].token_type == TokenType::Dot
        && matches!(
            tokens[cur + 2].token_type,
            TokenType::Ident | TokenType::Synth | TokenType::Sample
        )
    {
        cur += 2;
    }
    if cur < stmt_end_idx
        && tokens[cur + 1].token_type == TokenType::LParen
        && let Some(rparen) =
            find_matching_delim(tokens, cur + 1, TokenType::LParen, TokenType::RParen)
    {
        cur = rparen.min(stmt_end_idx);
    } else if cur < stmt_end_idx
        && tokens[cur + 1].token_type == TokenType::LBrace
        && let Some(rbrace) =
            find_matching_delim(tokens, cur + 1, TokenType::LBrace, TokenType::RBrace)
    {
        cur = rbrace.min(stmt_end_idx);
    }
    cur
}

fn is_non_track_rhs_token(tok: &Token) -> bool {
    matches!(
        tok.token_type,
        TokenType::LBracket | TokenType::Number | TokenType::String | TokenType::SymbolTag
    ) || matches!(
        tok.value.to_ascii_lowercase().as_str(),
        "true" | "false" | "lfo" | "env" | "envelope" | "envfollow" | "envelopefollower"
    )
}

const fn is_decl_keyword(tt: &TokenType) -> bool {
    matches!(
        tt,
        TokenType::Synth
            | TokenType::Sample
            | TokenType::Plugin
            | TokenType::Let
            | TokenType::Const
    )
}

fn collect_top_level_track_decls(source: &str, tokens: &[Token]) -> Vec<TrackDeclSpan> {
    let mut decls = Vec::new();
    let mut brace_depth = 0usize;
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        match tok.token_type {
            TokenType::Eof => break,
            TokenType::LBrace => {
                brace_depth += 1;
                i += 1;
                continue;
            }
            TokenType::RBrace => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
                continue;
            }
            _ => {}
        }
        if brace_depth > 0 {
            i += 1;
            continue;
        }
        let is_line_head = i == 0 || tokens[i - 1].end.line < tok.start.line;
        if !is_line_head {
            i += 1;
            continue;
        }
        // Skip `preset Foo = ...`, `macro m = ...`, `fn f(...)`
        if tok.token_type == TokenType::Ident
            && matches!(
                tok.value.to_ascii_lowercase().as_str(),
                "preset" | "macro" | "fn" | "use" | "harmony" | "bpm" | "meter" | "scale" | "root"
            )
        {
            i += 1;
            continue;
        }
        let parsed_pair = if is_decl_keyword(&tok.token_type)
            && tokens
                .get(i + 1)
                .is_some_and(|n| n.token_type == TokenType::Ident)
            && tokens
                .get(i + 2)
                .is_some_and(|eq| eq.token_type == TokenType::Assign)
            && tokens
                .get(i + 3)
                .is_some_and(|m| !is_non_track_rhs_token(m))
        {
            Some((i + 1, i + 3))
        } else if matches!(
            tok.token_type,
            TokenType::Ident | TokenType::Synth | TokenType::Sample | TokenType::Plugin
        ) && tokens
            .get(i + 1)
            .is_some_and(|eq| eq.token_type == TokenType::Assign)
            && tokens
                .get(i + 2)
                .is_some_and(|m| !is_non_track_rhs_token(m))
        {
            Some((i, i + 2))
        } else {
            None
        };

        if let Some((name_idx, gen_start_idx)) = parsed_pair {
            let name_tok = &tokens[name_idx];
            let stmt_end_idx = find_statement_end_idx(tokens, gen_start_idx);
            let gen_end_idx = find_generator_end_idx(tokens, gen_start_idx, stmt_end_idx);
            let stmt_end_byte = tokens
                .get(stmt_end_idx)
                .map_or(name_tok.end.offset, |t| t.end.offset);
            decls.push(TrackDeclSpan {
                track_id: name_tok.value.to_string(),
                line_start_byte: line_start_offset(source, tok.start.offset),
                stmt_end_byte,
                name_start_byte: name_tok.start.offset,
                name_end_byte: name_tok.end.offset,
                gen_start_byte: tokens[gen_start_idx].start.offset,
                gen_end_byte: tokens[gen_end_idx].end.offset,
            });
            i = stmt_end_idx + 1;
            continue;
        }
        i += 1;
    }
    decls
}

fn find_track_decl<'a>(decls: &'a [TrackDeclSpan], track_id: &str) -> Option<&'a TrackDeclSpan> {
    let trimmed = track_id.trim();
    let slug = sanitize_instrument_identifier(trimmed);
    decls.iter().find(|d| {
        d.track_id.eq_ignore_ascii_case(trimmed)
            || (!slug.is_empty() && d.track_id.eq_ignore_ascii_case(&slug))
    })
}

fn snake_to_pascal(raw: &str) -> String {
    raw.split('_')
        .filter(|seg| !seg.is_empty())
        .map(|seg| {
            let mut chars = seg.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect()
}

/// Normalizes a user or picker instrument identifier/expression into a valid `Tona` generator.
#[must_use]
pub fn normalize_instrument_constructor_expr(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(after_std) = trimmed.strip_prefix("std.") {
        if let Some((head, tail)) = after_std.split_once('(') {
            let clean_head = if head.contains('_') {
                snake_to_pascal(head)
            } else {
                head.to_string()
            };
            return format!("{clean_head}({tail}");
        }
        let clean_head = if after_std.contains('_') {
            snake_to_pascal(after_std)
        } else {
            after_std.to_string()
        };
        return format!("{clean_head}()");
    }
    if trimmed.contains('(') || trimmed.contains('{') {
        return trimmed.to_string();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "polysynth" => String::from("PolySynth(waveform: #saw)"),
        "saw" => String::from("Saw()"),
        "square" | "pulse" => String::from("Pulse()"),
        "sine" => String::from("Sine()"),
        "triangle" => String::from("Triangle()"),
        "fm" | "fmsynth" => String::from("Fm(algo: 3, index: 2.4)"),
        "wavetable" => String::from("Wavetable()"),
        "modal" | "modalsynth" => String::from("ModalSynth()"),
        "synth" => String::from("Synth()"),
        "drum" | "drummachine" => String::from("Drum(#kick)"),
        "drumrack" => String::from("DrumRack(sample: \"analog_kick_909\")"),
        "audio" => String::from("Audio()"),
        "sampler" | "sample" => String::from("Sample(\"kick.wav\")"),
        "bus" => String::from("Bus()"),
        _ => format!("{trimmed}()"),
    }
}

fn build_edit_result(
    new_source: String,
    edit_start_byte: usize,
    edit_end_byte: usize,
    replacement_text: String,
) -> SurgicalEditResult {
    let compile_res = compile_cached(&new_source);
    SurgicalEditResult {
        new_source,
        edit_start_byte,
        edit_end_byte,
        replacement_text,
        diagnostics: compile_res.diagnostics,
    }
}

/// Whether swapping a track's instrument preserves its chained `.fx(...)` stages (`Pin FX`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FxPinMode {
    /// Replace only the generator expression while preserving all trailing `.fx(...)` stages.
    #[default]
    PreserveFxChain,
    /// Replace the entire track declaration RHS (generator plus trailing `.fx(...)` chain).
    ReplaceFullChain,
}

/// Replaces ONLY the generator constructor expression of `track_id` while preserving
/// its entire `.fx(...)` chain, `mix { }` row, section patterns, and `song { }` rows.
///
/// # Errors
/// Returns an error if `track_id` is not declared or `new_instrument_expr` is empty.
pub fn swap_track_instrument_in_source(
    source: &str,
    track_id: &str,
    new_instrument_expr: &str,
) -> Result<SurgicalEditResult, String> {
    swap_track_instrument_with_pin_in_source(
        source,
        track_id,
        new_instrument_expr,
        FxPinMode::PreserveFxChain,
    )
}

/// Swaps `track_id`'s generator expression, honoring [`FxPinMode`] (`PreserveFxChain` vs
/// `ReplaceFullChain`) while always preserving `mix { }`, section patterns, and `song { }` rows.
///
/// # Errors
/// Returns an error if `track_id` is not declared or `new_instrument_expr` is empty.
pub fn swap_track_instrument_with_pin_in_source(
    source: &str,
    track_id: &str,
    new_instrument_expr: &str,
    pin_mode: FxPinMode,
) -> Result<SurgicalEditResult, String> {
    let normalized = normalize_instrument_constructor_expr(new_instrument_expr);
    if normalized.is_empty() {
        return Err(String::from("New instrument expression must not be empty"));
    }
    let tokens = Lexer::new(source).tokenize()?;
    let decls = collect_top_level_track_decls(source, &tokens);
    let decl = find_track_decl(&decls, track_id)
        .ok_or_else(|| format!("Track '{track_id}' not found in script"))?;
    let end_byte = match pin_mode {
        FxPinMode::PreserveFxChain => decl.gen_end_byte,
        FxPinMode::ReplaceFullChain => super::find_full_chain_end_byte(
            &tokens,
            decl.gen_start_byte,
            decl.gen_end_byte,
            decl.stmt_end_byte,
        ),
    };
    apply_surgical_replacement(source, decl.gen_start_byte, end_byte, normalized)
}

fn unique_duplicate_track_id(source: &str, decls: &[TrackDeclSpan], base_id: &str) -> String {
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base_id}_{suffix}");
        let taken = decls
            .iter()
            .any(|d| d.track_id.eq_ignore_ascii_case(&candidate))
            || contains_word_boundary(source, &candidate);
        if !taken {
            return candidate;
        }
        suffix += 1;
    }
}

fn clone_mix_row_for_duplicate(source: &str, base_id: &str, new_id: &str) -> String {
    let Some((mix_start, mix_end)) = mix::find_mix_block_span(source) else {
        return source.to_string();
    };
    let block = &source[mix_start..mix_end];
    let mut out_lines: Vec<String> = Vec::new();
    let mut cloned = false;
    for line in block.lines() {
        out_lines.push(line.to_string());
        let trimmed = line.trim_start();
        if !cloned && line_starts_with_track_ident(trimmed, base_id) {
            let lead_ws_len = line.len() - trimmed.len();
            let indent = &line[..lead_ws_len];
            let rest = &trimmed[base_id.len()..];
            out_lines.push(format!("{indent}{new_id}{rest}"));
            cloned = true;
        }
    }
    if !cloned {
        return source.to_string();
    }
    let mut working = source.to_string();
    working.replace_range(mix_start..mix_end, &out_lines.join("\n"));
    working
}

fn clone_section_rows_for_duplicate(source: &str, base_id: &str, new_id: &str) -> String {
    let tokens = match Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(error = %err, "Lexer skipped section clone during duplicate_track");
            return source.to_string();
        }
    };
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    if sections.is_empty() {
        return source.to_string();
    }
    let mut working = source.to_string();
    for sec in sections.iter().rev() {
        let s = sec.statement_span.start_byte.min(working.len());
        let e = sec.statement_span.end_byte.min(working.len());
        if s >= e || !working.is_char_boundary(s) || !working.is_char_boundary(e) {
            continue;
        }
        let body = &working[s..e];
        let lines: Vec<&str> = body.lines().collect();
        let mut out: Vec<String> = Vec::with_capacity(lines.len() + 2);
        let mut idx = 0usize;
        let mut changed = false;
        while idx < lines.len() {
            let line = lines[idx];
            let trimmed = line.trim_start();
            out.push(line.to_string());
            if idx > 0 && idx + 1 < lines.len() && line_starts_with_track_ident(trimmed, base_id) {
                let mut stmt_lines = Vec::new();
                stmt_lines.push(line);
                let mut bracket_balance: isize = line
                    .chars()
                    .map(|c| match c {
                        '[' => 1,
                        ']' => -1,
                        _ => 0,
                    })
                    .sum();
                while bracket_balance > 0 && idx + 1 < lines.len() {
                    idx += 1;
                    let cont = lines[idx];
                    out.push(cont.to_string());
                    stmt_lines.push(cont);
                    bracket_balance += cont
                        .chars()
                        .map(|c| match c {
                            '[' => 1,
                            ']' => -1,
                            _ => 0,
                        })
                        .sum::<isize>();
                }
                for s_line in stmt_lines {
                    out.push(replace_word_boundary(s_line, base_id, new_id));
                }
                changed = true;
            }
            idx += 1;
        }
        if changed {
            working.replace_range(s..e, &out.join("\n"));
        }
    }
    working
}

fn clone_song_rows_for_duplicate(source: &str, base_id: &str, new_id: &str) -> String {
    let Some((song_start, song_end)) = find_song_block_span(source) else {
        return source.to_string();
    };
    let prog = match crate::parse_script(source) {
        Ok(p) => p,
        Err(err) => {
            tracing::debug!(error = %err, "parse_script skipped song clone during duplicate_track");
            return source.to_string();
        }
    };
    let Some(mut sb) = prog.body.into_iter().find_map(|s| match s {
        crate::types::ast::Statement::Song(b) => Some(b),
        _ => None,
    }) else {
        return source.to_string();
    };
    let mut additions = Vec::new();
    for row in &sb.rows {
        match row {
            crate::ast::SongRow::Track(trk) if trk.track.eq_ignore_ascii_case(base_id) => {
                let mut dup = trk.clone();
                dup.track = new_id.to_string();
                for entry in &mut dup.props {
                    if let crate::ast::SongClipProp::Name(ref mut clip_name) = entry.prop {
                        *clip_name = replace_word_boundary(clip_name, base_id, new_id);
                    }
                }
                additions.push(crate::ast::SongRow::Track(dup));
            }
            crate::ast::SongRow::Rest(rst) if rst.track.eq_ignore_ascii_case(base_id) => {
                let mut dup = rst.clone();
                dup.track = new_id.to_string();
                additions.push(crate::ast::SongRow::Rest(dup));
            }
            _ => {}
        }
    }
    if additions.is_empty() {
        return source.to_string();
    }
    sb.rows.extend(additions);
    let mut working = source.to_string();
    working.replace_range(song_start..song_end, &format_song_block_content(&sb.rows));
    working
}

/// Performs full-fidelity track duplication (`M39.6`).
///
/// Clones the source track's full generator, all arguments, entire `.fx(...)` chain,
/// `mix { }` row, section pattern rows, and `song { }` clip rows onto `<track>_2` (uniquified).
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn duplicate_track_in_source(
    source: &str,
    track_id: &str,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let decls = collect_top_level_track_decls(source, &tokens);
    let decl = find_track_decl(&decls, track_id)
        .ok_or_else(|| format!("Track '{track_id}' not found in script"))?;
    let base_id = decl.track_id.clone();
    let new_id = unique_duplicate_track_id(source, &decls, &base_id);

    let raw_decl = &source[decl.line_start_byte..decl.stmt_end_byte];
    let rel_name_start = decl.name_start_byte.saturating_sub(decl.line_start_byte);
    let rel_name_end = decl.name_end_byte.saturating_sub(decl.line_start_byte);
    let mut dup_decl = String::with_capacity(raw_decl.len() + new_id.len());
    dup_decl.push_str(&raw_decl[..rel_name_start]);
    dup_decl.push_str(&new_id);
    dup_decl.push_str(&raw_decl[rel_name_end..]);

    let insert_pos = line_end_with_newline(source, decl.stmt_end_byte);
    let mut working = String::with_capacity(source.len() + dup_decl.len() + 4);
    working.push_str(&source[..insert_pos]);
    if !working.ends_with('\n') {
        working.push('\n');
    }
    working.push_str(&dup_decl);
    working.push('\n');
    working.push_str(&source[insert_pos..]);

    working = clone_mix_row_for_duplicate(&working, &base_id, &new_id);
    working = clone_section_rows_for_duplicate(&working, &base_id, &new_id);
    working = clone_song_rows_for_duplicate(&working, &base_id, &new_id);

    Ok(build_edit_result(working, insert_pos, insert_pos, dup_decl))
}

fn reorder_mix_block_rows(source: &str, ordered_ids: &[String]) -> String {
    let Some((mix_start, mix_end)) = mix::find_mix_block_span(source) else {
        return source.to_string();
    };
    let block = &source[mix_start..mix_end];
    let lines: Vec<&str> = block.lines().collect();
    if lines.len() < 3 {
        return source.to_string();
    }
    let header = lines[0];
    let footer = lines[lines.len() - 1];
    let body = &lines[1..lines.len() - 1];

    let mut matched_slots: Vec<(usize, String, String)> = Vec::new();
    for (idx, &line) in body.iter().enumerate() {
        let trimmed = line.trim_start();
        if let Some(track) = ordered_ids
            .iter()
            .find(|id| line_starts_with_track_ident(trimmed, id))
        {
            matched_slots.push((idx, track.clone(), line.to_string()));
        }
    }
    if matched_slots.len() < 2 {
        return source.to_string();
    }
    let fallback_order = ordered_ids.len();
    let mut sorted_rows = matched_slots.clone();
    sorted_rows.sort_by_key(|(_, id, _)| {
        ordered_ids
            .iter()
            .position(|o| o.eq_ignore_ascii_case(id))
            .unwrap_or(fallback_order)
    });
    let mut rebuilt: Vec<String> = body.iter().map(|s| (*s).to_string()).collect();
    for ((slot_idx, _, _), (_, _, line_text)) in matched_slots.iter().zip(sorted_rows) {
        rebuilt[*slot_idx] = line_text;
    }
    let mut new_block = String::with_capacity(block.len());
    new_block.push_str(header);
    new_block.push('\n');
    for r in rebuilt {
        new_block.push_str(&r);
        new_block.push('\n');
    }
    new_block.push_str(footer);
    let mut working = source.to_string();
    working.replace_range(mix_start..mix_end, &new_block);
    working
}

/// Reorders `track_id` vertically to `new_index` across both top-level declarations and `mix { }`.
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn reorder_track_in_source(
    source: &str,
    track_id: &str,
    new_index: usize,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let decls = collect_top_level_track_decls(source, &tokens);
    let Some(from_idx) = decls.iter().position(|d| {
        d.track_id.eq_ignore_ascii_case(track_id.trim())
            || d.track_id
                .eq_ignore_ascii_case(&sanitize_instrument_identifier(track_id))
    }) else {
        return Err(format!("Track '{track_id}' not found in script"));
    };
    if decls.len() < 2 {
        return Ok(build_edit_result(source.to_string(), 0, 0, String::new()));
    }
    let to_idx = new_index.min(decls.len() - 1);
    if from_idx == to_idx {
        return Ok(build_edit_result(source.to_string(), 0, 0, String::new()));
    }

    let mut snippets: Vec<(String, String)> = decls
        .iter()
        .map(|d| {
            (
                d.track_id.clone(),
                source[d.line_start_byte..d.stmt_end_byte].to_string(),
            )
        })
        .collect();
    let moved = snippets.remove(from_idx);
    snippets.insert(to_idx, moved);

    let ordered_ids: Vec<String> = snippets.iter().map(|(id, _)| id.clone()).collect();
    let mut working = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for (slot, (_, new_text)) in decls.iter().zip(snippets.iter()) {
        working.push_str(&source[cursor..slot.line_start_byte]);
        working.push_str(new_text);
        cursor = slot.stmt_end_byte;
    }
    working.push_str(&source[cursor..]);
    working = reorder_mix_block_rows(&working, &ordered_ids);

    Ok(build_edit_result(
        working,
        decls[0].line_start_byte,
        decls[decls.len() - 1].stmt_end_byte,
        String::new(),
    ))
}

/// Groups `child_tracks` into a canonical folder bus (`<bus_name> = Bus(child1, child2, ...)`).
///
/// # Errors
/// Returns an error if `bus_name` or `child_tracks` are empty/invalid.
pub fn group_tracks_into_folder_bus_in_source(
    source: &str,
    bus_name: &str,
    child_tracks: &[&str],
) -> Result<SurgicalEditResult, String> {
    let clean_bus = sanitize_instrument_identifier(bus_name);
    if clean_bus.is_empty() {
        return Err(String::from("Folder bus name must not be empty"));
    }
    let valid_children: Vec<String> = child_tracks
        .iter()
        .map(|t| sanitize_instrument_identifier(t))
        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case(&clean_bus))
        .collect();
    if valid_children.is_empty() {
        return Err(String::from(
            "At least one child track is required to create a folder bus",
        ));
    }
    let mut working = source.to_string();
    for child in &valid_children {
        working = mix::route_track_to_bus_in_source(&working, child, Some(&clean_bus))?;
    }
    if mix::find_mix_block_span(&working).is_some() {
        match mix::update_mix_row(&working, &clean_bus, &mix::TrackMixMutation::volume(0.0)) {
            Ok(with_mix) => working = with_mix,
            Err(err) => {
                tracing::debug!(
                    bus = %clean_bus,
                    error = %err,
                    "Skipped folder bus mix row insertion"
                );
            }
        }
    }
    Ok(build_edit_result(working, 0, source.len(), String::new()))
}

/// Returns `true` when `track_id` currently carries a non-destructive freeze metadata stash.
#[must_use]
pub fn is_track_frozen_in_source(source: &str, track_id: &str) -> bool {
    let clean = sanitize_instrument_identifier(track_id);
    if clean.is_empty() {
        return false;
    }
    let tag = format!("{FREEZE_DECL_PREFIX}{clean}:");
    let raw_tag = format!("{FREEZE_DECL_PREFIX}{}:", track_id.trim());
    source.lines().any(|line| {
        let t = line.trim_start();
        t.starts_with(&tag) || t.starts_with(&raw_tag)
    })
}

fn comment_out_section_lines_for_freeze(source: &str, ident: &str) -> String {
    let tokens = match Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(error = %err, "Lexer skipped section freeze comment pass");
            return source.to_string();
        }
    };
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    let mut working = source.to_string();
    for sec in sections.iter().rev() {
        let s = sec.statement_span.start_byte.min(working.len());
        let e = sec.statement_span.end_byte.min(working.len());
        if s >= e || !working.is_char_boundary(s) || !working.is_char_boundary(e) {
            continue;
        }
        let body = &working[s..e];
        let lines: Vec<&str> = body.lines().collect();
        let mut out: Vec<String> = Vec::with_capacity(lines.len());
        let mut idx = 0usize;
        let mut changed = false;
        while idx < lines.len() {
            let line = lines[idx];
            let trimmed = line.trim_start();
            if idx > 0 && idx + 1 < lines.len() && line_starts_with_track_ident(trimmed, ident) {
                out.push(format!("{FREEZE_SEC_PREFIX}{ident}: {line}"));
                let mut bracket_balance: isize = line
                    .chars()
                    .map(|c| match c {
                        '[' => 1,
                        ']' => -1,
                        _ => 0,
                    })
                    .sum();
                while bracket_balance > 0 && idx + 1 < lines.len() {
                    idx += 1;
                    let cont = lines[idx];
                    out.push(format!("{FREEZE_SEC_PREFIX}{ident}: {cont}"));
                    bracket_balance += cont
                        .chars()
                        .map(|c| match c {
                            '[' => 1,
                            ']' => -1,
                            _ => 0,
                        })
                        .sum::<isize>();
                }
                changed = true;
            } else {
                out.push(line.to_string());
            }
            idx += 1;
        }
        if changed {
            working.replace_range(s..e, &out.join("\n"));
        }
    }
    working
}

fn format_freeze_bars(bars: f64) -> String {
    let clamped = bars.max(1.0);
    let rounded = clamped.round();
    if (clamped - rounded).abs() < 1e-4 {
        let whole = rounded as u32;
        if whole == 1 {
            String::from("1bar")
        } else {
            format!("{whole}bars")
        }
    } else {
        format!("{clamped:.2}bars")
    }
}

/// FX tail added (in whole bars) when freezing a track with active reverb/delay insert FX (`M40.2`).
pub const FREEZE_FX_TAIL_BARS: f64 = 2.0;

/// Exact duration breakdown for freezing a track across the compiled `song { }` arrangement (`M40.2`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreezeTrackDurationSpec {
    pub arrangement_beats: f64,
    pub tail_beats: f64,
    pub total_beats: f64,
    pub total_bars: f64,
    pub beats_per_bar: f64,
}

pub use crate::evaluator::bounce::{FreezeTrackStemResult, freeze_track_with_rendered_stem};

/// Restored `.tona` script plus retired frozen WAV alias path returned by [`unfreeze_track_with_retired_path`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnfreezeTrackOutcome {
    pub edit: SurgicalEditResult,
    pub retired_wav_path: Option<String>,
}

fn track_has_tail_producing_fx(source: &str, track_ident: &str) -> bool {
    let Ok(chain) = crate::lens::devices::extract_track_device_chain(source, track_ident) else {
        return false;
    };
    chain.devices.iter().any(|dev| {
        if dev.is_bypassed {
            return false;
        }
        let m = dev.method_name.to_ascii_lowercase();
        let dt = crate::audio_engine_bridge::resolve_canonical_module(&dev.method_name)
            .to_ascii_lowercase();
        [m.as_str(), dt.as_str()].iter().any(|name| {
            name.contains("reverb")
                || name.contains("delay")
                || name.contains("echo")
                || name.contains("shimmer")
                || name.contains("hall")
                || name.contains("plate")
                || name.contains("spring")
                || name.contains("convol")
                || name.contains("ping_pong")
        })
    })
}

/// Beat multiplier matching `ffi_clip_derivation::METADATA_BEATS_PER_BAR` when decoding `StudioArrangementClipState`.
const CLIP_METADATA_BEATS_PER_BAR: f64 = 4.0;
/// Exact dB compensation (`20 * log10(sqrt(2))`) countering `SamplerNode`'s equal-power center pan (`cos(pi/4)`).
pub const SAMPLER_CENTER_PAN_COMP_GAIN_DB_LITERAL: &str = "+3.0103db";

/// Computes the full compiled `song { }` arrangement duration (plus up to `2 bars` FX tail when
/// reverb/delay FX are chained) for freezing `track_id` (`M40.2`).
#[must_use]
pub fn compute_track_freeze_duration(source: &str, track_id: &str) -> FreezeTrackDurationSpec {
    let bpb = extract_source_beats_per_bar(source).max(0.25);
    let pre_lens = extract_document_lens(source);
    let pre_compile = crate::lens::compile_cached(source);
    let pre_song = pre_compile.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|stmt| match stmt {
            crate::types::ast::Statement::Song(sb) => Some(sb.clone()),
            _ => None,
        })
    });
    let compiled_end = pre_compile
        .graph
        .as_ref()
        .map_or(0.0, |g| g.loop_length_beats);
    let track_clip_end =
        crate::ffi_clip_derivation::extract_clips_from_source_for_track_with_song_block(
            track_id,
            source,
            &pre_lens,
            pre_compile.graph.as_ref(),
            pre_song.as_ref(),
        )
        .into_iter()
        .map(|clip| {
            ((clip.start_bar - 1.0).max(0.0) + clip.length_bars.max(0.0))
                * CLIP_METADATA_BEATS_PER_BAR
        })
        .fold(0.0_f64, f64::max);
    let arrangement_beats = if let Some(ref sb) = pre_song {
        let ast_end = crate::evaluator::bounce::estimate_ast_song_end_beats(
            sb,
            &pre_lens,
            bpb,
            pre_lens.bpm.max(20.0),
        );
        compiled_end.max(track_clip_end).max(ast_end)
    } else {
        let section_sum: f64 = pre_lens.sections.iter().map(|s| s.duration_beats).sum();
        compiled_end.max(track_clip_end).max(section_sum)
    };
    let base_beats = if arrangement_beats > 0.0 {
        arrangement_beats
    } else {
        DEFAULT_FREEZE_BARS * bpb
    };
    let tail_beats = if track_has_tail_producing_fx(source, track_id) {
        FREEZE_FX_TAIL_BARS * bpb
    } else {
        0.0
    };
    let total_beats = base_beats + tail_beats;
    let total_bars = (total_beats / bpb).max(1.0);
    FreezeTrackDurationSpec {
        arrangement_beats: base_beats,
        tail_beats,
        total_beats,
        total_bars,
        beats_per_bar: bpb,
    }
}

/// Non-destructively freezes `track_id` into an `Audio()` stem track.
///
/// Stashes the exact original generator + FX chain, section patterns, and `song { }` rows into
/// canonical `// @freeze_*` metadata comments, swaps the track to `Audio()`, and inserts a
/// `song { }` row referencing `audio/freeze/<track>.wav`.
///
/// # Errors
/// Returns an error if `track_id` is not declared or is already frozen.
pub fn freeze_track_in_source(
    source: &str,
    track_id: &str,
    freeze_wav_path: Option<&str>,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let decls = collect_top_level_track_decls(source, &tokens);
    let decl = find_track_decl(&decls, track_id)
        .ok_or_else(|| format!("Track '{track_id}' not found in script"))?;
    let ident = decl.track_id.clone();
    if is_track_frozen_in_source(source, &ident) {
        return Err(format!("Track '{ident}' is already frozen"));
    }

    let wav_path = freeze_wav_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("{FREEZE_WAV_DIR}/{ident}.wav"), String::from);

    let orig_decl_text = &source[decl.line_start_byte..decl.stmt_end_byte];
    let mut frozen_decl_block = String::new();
    for line in orig_decl_text.lines() {
        frozen_decl_block.push_str(FREEZE_DECL_PREFIX);
        frozen_decl_block.push_str(&ident);
        frozen_decl_block.push_str(": ");
        frozen_decl_block.push_str(line);
        frozen_decl_block.push('\n');
    }
    frozen_decl_block.push_str(&ident);
    frozen_decl_block.push_str(" = Audio()");

    let mut working = String::with_capacity(source.len() + frozen_decl_block.len() + 64);
    working.push_str(&source[..decl.line_start_byte]);
    working.push_str(&frozen_decl_block);
    working.push_str(&source[decl.stmt_end_byte..]);

    let freeze_dur = compute_track_freeze_duration(source, &ident);
    working = comment_out_section_lines_for_freeze(&working, &ident);
    let lens_after_sec = extract_document_lens(&working);
    let dur_str = format_freeze_bars(freeze_dur.total_bars);
    let had_song_block = find_song_block_span(&working).is_some();
    if !had_song_block {
        let materialized = materialize_default_song_block(&working, &lens_after_sec);
        if let Some((ms, _)) = find_song_block_span(&materialized) {
            let mut tagged = String::with_capacity(materialized.len() + 32);
            tagged.push_str(&materialized[..ms]);
            tagged.push_str(FREEZE_ADDED_SONG_PREFIX);
            tagged.push_str(&ident);
            tagged.push('\n');
            tagged.push_str(&materialized[ms..]);
            working = tagged;
        } else {
            working = materialized;
        }
    }

    if let Some((song_start, song_end)) = find_song_block_span(&working) {
        let block = &working[song_start..song_end];
        let lines: Vec<&str> = block.lines().collect();
        let mut out_lines: Vec<String> = Vec::with_capacity(lines.len() + 2);
        let mut inserted_freeze_row = false;
        let freeze_row = format!(
            "    {ident} 1 \"{wav_path}\" dur: {dur_str} gain: {SAMPLER_CENTER_PAN_COMP_GAIN_DB_LITERAL} warp: #off name: \"{ident}_frozen\""
        );
        for (idx, &line) in lines.iter().enumerate() {
            let trimmed = line.trim_start();
            let is_closing = idx + 1 == lines.len() && trimmed == "}";
            if is_closing && !inserted_freeze_row {
                out_lines.push(freeze_row.clone());
                inserted_freeze_row = true;
            }
            if !is_closing && idx > 0 && line_starts_with_track_ident(trimmed, &ident) {
                out_lines.push(format!("    {FREEZE_SONG_PREFIX}{ident}: {line}"));
                if !inserted_freeze_row {
                    out_lines.push(freeze_row.clone());
                    inserted_freeze_row = true;
                }
            } else {
                out_lines.push(line.to_string());
            }
        }
        working.replace_range(song_start..song_end, &out_lines.join("\n"));
    }

    Ok(build_edit_result(
        working,
        decl.line_start_byte,
        decl.stmt_end_byte,
        frozen_decl_block,
    ))
}

fn extract_first_quoted_wav_path(line: &str) -> Option<String> {
    let (_, after_open) = line.split_once('"')?;
    let (candidate, _) = after_open.split_once('"')?;
    let trimmed = candidate.trim();
    (!trimmed.is_empty()).then(|| String::from(trimmed))
}

/// Restores a non-destructively frozen track back to its exact original generator, FX chain,
/// section patterns, and `song { }` rows.
///
/// # Errors
/// Returns an error if `track_id` is not currently frozen.
pub fn unfreeze_track_in_source(
    source: &str,
    track_id: &str,
) -> Result<SurgicalEditResult, String> {
    unfreeze_track_with_retired_path(source, track_id).map(|out| out.edit)
}

/// Restores a frozen track and returns the retired `audio/freeze/<track>.wav` path so callers can
/// purge the frozen stem asset from runtime memory and CAS storage (`M40.2`).
///
/// # Errors
/// Returns an error if `track_id` is not currently frozen.
pub fn unfreeze_track_with_retired_path(
    source: &str,
    track_id: &str,
) -> Result<UnfreezeTrackOutcome, String> {
    let clean = sanitize_instrument_identifier(track_id);
    if !is_track_frozen_in_source(source, track_id) {
        return Err(format!("Track '{track_id}' is not frozen"));
    }
    let decl_prefix = format!("{FREEZE_DECL_PREFIX}{clean}: ");
    let sec_prefix = format!("{FREEZE_SEC_PREFIX}{clean}: ");
    let song_prefix = format!("{FREEZE_SONG_PREFIX}{clean}: ");
    let added_song_marker = format!("{FREEZE_ADDED_SONG_PREFIX}{clean}");
    let frozen_name_marker = format!("name: \"{clean}_frozen\"");
    let frozen_wav_marker = format!("\"{FREEZE_WAV_DIR}/{clean}.wav\"");

    let lines: Vec<&str> = source.lines().collect();
    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len());
    let mut retired_wav_path: Option<String> = None;
    let mut i = 0usize;
    let mut drop_added_song = false;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if trimmed == added_song_marker {
            drop_added_song = true;
            i += 1;
            continue;
        }
        if drop_added_song && trimmed.starts_with("song") && trimmed.contains('{') {
            let mut depth = 0isize;
            while i < lines.len() {
                let cur = lines[i];
                let cur_trim = cur.trim_start();
                if retired_wav_path.is_none()
                    && line_starts_with_track_ident(cur_trim, &clean)
                    && (cur_trim.contains(&frozen_name_marker)
                        || cur_trim.contains(&frozen_wav_marker))
                {
                    retired_wav_path = extract_first_quoted_wav_path(cur_trim);
                }
                depth += cur
                    .chars()
                    .map(|c| match c {
                        '{' => 1,
                        '}' => -1,
                        _ => 0,
                    })
                    .sum::<isize>();
                i += 1;
                if depth <= 0 {
                    break;
                }
            }
            while out_lines.last().is_some_and(|l| l.trim().is_empty()) {
                out_lines.pop();
            }
            drop_added_song = false;
            continue;
        }
        if trimmed.starts_with(&decl_prefix) {
            let mut restored = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with(&decl_prefix) {
                if let Some(orig) = lines[i].trim_start().strip_prefix(&decl_prefix) {
                    restored.push(orig.to_string());
                }
                i += 1;
            }
            if i < lines.len() {
                let next_trimmed = lines[i].trim();
                if line_starts_with_track_ident(next_trimmed, &clean)
                    && next_trimmed.contains("Audio(")
                {
                    i += 1;
                }
            }
            out_lines.extend(restored);
            continue;
        }
        if let Some(orig_sec) = trimmed.strip_prefix(&sec_prefix) {
            out_lines.push(orig_sec.to_string());
            i += 1;
            continue;
        }
        if let Some(orig_song) = trimmed.strip_prefix(&song_prefix) {
            out_lines.push(orig_song.to_string());
            i += 1;
            continue;
        }
        if line_starts_with_track_ident(trimmed, &clean)
            && (trimmed.contains(&frozen_name_marker) || trimmed.contains(&frozen_wav_marker))
        {
            if retired_wav_path.is_none() {
                retired_wav_path = extract_first_quoted_wav_path(trimmed);
            }
            i += 1;
            continue;
        }
        out_lines.push(line.to_string());
        i += 1;
    }

    let mut rebuilt = out_lines.join("\n");
    if source.ends_with('\n') && !rebuilt.ends_with('\n') {
        rebuilt.push('\n');
    }
    Ok(UnfreezeTrackOutcome {
        edit: build_edit_result(rebuilt, 0, source.len(), String::new()),
        retired_wav_path,
    })
}
