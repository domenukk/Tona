//! Token-aware track reference renaming and deletion cleanup helpers for [`super::LaneWorkspace`].
//!
//! Ensures deleting a track `T` surgically strips named kwargs (`sidechain: T`), positional call
//! arguments (`Bus(T, snare)` -> `Bus(snare)`), mix send pairs (`T: -6db`), macro route targets,
//! and `T`-owned `live {}` rows without wiping sibling track declarations, sibling `mix {}` rows,
//! or the `live {}` block. Also provides lexer-token-aware identifier renaming that never mutates
//! string literals (`"kick.wav"`), parameter keys (`delay:`), or `.method()` names.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::parse_block_text;
use crate::{
    formatter::format_script,
    lexer::Lexer,
    types::{Token, TokenType},
    workspace::{
        derive_track_id_from_path,
        manifest::DEFAULT_MASTER_SOURCE,
        ownership::{
            ItemKind, LaneWorkspaceError, NameReference, is_lane_ident_token, is_track_ident_token,
            segment_items,
        },
    },
};

fn is_reserved_mix_prop_key(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "pan" | "color" | "mute" | "solo" | "width" | "phase" | "pre"
    )
}

fn is_live_follow_keyword(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "then" | "next" | "stop" | "back" | "repeat" | "random" | "first" | "launch"
    )
}

fn is_block_header_name(name: &str) -> bool {
    matches!(
        name,
        "mix" | "song" | "live" | "arrange" | "arrangement" | "perform"
    )
}

/// Scans `text` with the lexer and returns all genuine track/node identifier references:
/// skips string literals, comments, `#tags`, `.method`/`.member` tokens, block headers,
/// `live {}` follow keywords, and all `key:` labels EXCEPT channel/return-bus names in `mix {}`.
///
/// # Errors
///
/// Returns the lexer error string when `text` cannot be tokenized.
pub fn lex_track_ident_references(text: &str) -> Result<Vec<NameReference>, String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum BraceKind {
        Mix,
        Live,
        Other,
    }

    let tokens = Lexer::new(text).tokenize()?;
    let mut refs = Vec::new();
    let mut paren_depth = 0usize;
    let mut brace_stack: Vec<BraceKind> = Vec::new();

    for (idx, tok) in tokens.iter().enumerate() {
        match tok.token_type {
            TokenType::LParen => {
                paren_depth += 1;
                continue;
            }
            TokenType::RParen => {
                paren_depth = paren_depth.saturating_sub(1);
                continue;
            }
            TokenType::LBrace => {
                let prev_val = idx
                    .checked_sub(1)
                    .and_then(|p| tokens.get(p))
                    .map(|t| t.value.as_str());
                let kind = match prev_val {
                    Some(v) if v.eq_ignore_ascii_case("mix") => BraceKind::Mix,
                    Some(v)
                        if v.eq_ignore_ascii_case("live") || v.eq_ignore_ascii_case("perform") =>
                    {
                        BraceKind::Live
                    }
                    _ => BraceKind::Other,
                };
                brace_stack.push(kind);
                continue;
            }
            TokenType::RBrace => {
                brace_stack.pop();
                continue;
            }
            _ => {}
        }

        if !is_lane_ident_token(&tok.token_type) {
            continue;
        }
        let prev_tok = idx.checked_sub(1).and_then(|p| tokens.get(p));
        let next_tok = tokens.get(idx + 1);

        if prev_tok.is_some_and(|p| p.token_type == TokenType::Dot) {
            continue;
        }
        if is_block_header_name(&tok.value)
            && next_tok.is_some_and(|n| n.token_type == TokenType::LBrace)
        {
            continue;
        }
        let current_brace = brace_stack.last().copied();
        if current_brace == Some(BraceKind::Live) && is_live_follow_keyword(&tok.value) {
            continue;
        }
        if next_tok.is_some_and(|n| n.token_type == TokenType::Colon) {
            let is_mix_channel_or_send = current_brace == Some(BraceKind::Mix)
                && paren_depth == 0
                && !is_reserved_mix_prop_key(&tok.value);
            if !is_mix_channel_or_send {
                continue;
            }
        }
        refs.push(NameReference {
            name: tok.value.to_string(),
            start: tok.start.offset,
            end: tok.end.offset,
        });
    }
    Ok(refs)
}

fn has_track_reference(text: &str, target: &str) -> Result<bool, String> {
    let refs = lex_track_ident_references(text)?;
    Ok(refs.iter().any(|r| r.name == target))
}

/// Returns `true` when `text` contains a lexer-verified reference to `target` (never matching
/// string literals, comments, `.method()` names, or non-mix `param:` keys).
#[must_use]
pub fn line_references_track_ident(text: &str, target: &str) -> bool {
    if target.is_empty() {
        return false;
    }
    match lex_track_ident_references(text) {
        Ok(refs) => refs.iter().any(|r| r.name.eq_ignore_ascii_case(target)),
        Err(err) => {
            tracing::trace!(error = %err, "Fallback line tokenization skipped during track check");
            false
        }
    }
}

/// Rewrites all genuine track identifier references matching `old_name` to `new_name` in `source`.
pub fn rewrite_identifier_in_source(
    path: &str,
    source: &str,
    old_name: &str,
    new_name: &str,
) -> Result<String, LaneWorkspaceError> {
    let mut refs =
        lex_track_ident_references(source).map_err(|message| LaneWorkspaceError::Lex {
            path: path.to_string(),
            message,
        })?;
    refs.retain(|r| r.name == old_name);
    refs.sort_by_key(|r| core::cmp::Reverse(r.start));
    let mut out = source.to_string();
    for reference in refs {
        out.replace_range(reference.start..reference.end, new_name);
    }
    Ok(out)
}

/// Returns `true` when `new_name` is a valid non-reserved track identifier that does not collide
/// with any existing track or binding declaration in `source`.
#[must_use]
pub fn is_rename_target_available_in_source(source: &str, old_name: &str, new_name: &str) -> bool {
    if super::mutations::validate_track_name(new_name).is_err() {
        return false;
    }
    for item in segment_items(source).items {
        match item.kind {
            ItemKind::Track { name, .. } | ItemKind::Binding { name }
                if name.eq_ignore_ascii_case(new_name) && !name.eq_ignore_ascii_case(old_name) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

#[must_use]
fn split_token_call_items(inner_toks: &[Token]) -> Vec<&[Token]> {
    let mut items = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, tok) in inner_toks.iter().enumerate() {
        match tok.token_type {
            TokenType::LParen | TokenType::LBracket | TokenType::LBrace => depth += 1,
            TokenType::RParen | TokenType::RBracket | TokenType::RBrace => {
                depth = depth.saturating_sub(1);
            }
            TokenType::Comma if depth == 0 => {
                if start < i {
                    items.push(&inner_toks[start..i]);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < inner_toks.len() {
        items.push(&inner_toks[start..]);
    }
    items
}

#[must_use]
fn is_deleted_positional_arg(item: &[Token], deleted: &str) -> bool {
    if item.is_empty() || (item.len() >= 2 && item[1].token_type == TokenType::Colon) {
        return false;
    }
    is_track_ident_token(&item[0].token_type)
        && item[0].value.as_str() == deleted
        && (item.len() == 1 || item[1].token_type == TokenType::Dot)
}

#[must_use]
fn is_deleted_named_arg(item: &[Token], deleted: &str) -> bool {
    if item.len() < 3 || item[1].token_type != TokenType::Colon {
        return false;
    }
    is_track_ident_token(&item[2].token_type)
        && item[2].value.as_str() == deleted
        && (item.len() == 3 || item[3].token_type == TokenType::Dot)
}

#[must_use]
fn is_deleted_call_item(item: &[Token], deleted: &str) -> bool {
    is_deleted_positional_arg(item, deleted) || is_deleted_named_arg(item, deleted)
}

#[must_use]
fn has_remaining_duck_or_send_target(kept_items: &[&[Token]]) -> bool {
    kept_items.iter().any(|it| {
        if it.len() >= 3 && it[1].token_type == TokenType::Colon {
            matches!(
                it[0].value.to_ascii_lowercase().as_str(),
                "sidechain" | "sc" | "target" | "bus" | "source" | "key"
            ) && is_track_ident_token(&it[2].token_type)
        } else {
            it.first()
                .is_some_and(|t| is_track_ident_token(&t.token_type))
        }
    })
}

/// Strips positional (`Bus(kick, snare)` -> `Bus(snare)`) and named (`sidechain: kick`) call
/// arguments referencing `deleted`, and drops orphaned `.duck(kick, ...)` / `.send(verb, ...)` calls.
#[must_use]
pub(super) fn strip_call_references(text: &str, deleted: &str) -> String {
    let tokens = match Lexer::new(text).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(error = %err, "Lexer failed in strip_call_references");
            return text.to_string();
        }
    };
    let mut paren_pairs: Vec<(usize, usize)> = Vec::new();
    let mut open_stack: Vec<usize> = Vec::new();
    for (idx, tok) in tokens.iter().enumerate() {
        match tok.token_type {
            TokenType::LParen => open_stack.push(idx),
            TokenType::RParen => {
                if let Some(open_idx) = open_stack.pop() {
                    paren_pairs.push((open_idx, idx));
                }
            }
            _ => {}
        }
    }
    paren_pairs.sort_by(|a, b| tokens[b.0].start.offset.cmp(&tokens[a.0].start.offset));

    let mut current = text.to_string();
    let mut min_touched_offset = usize::MAX;
    for (open_idx, close_idx) in paren_pairs {
        if tokens[close_idx].end.offset > min_touched_offset {
            continue;
        }
        let inner_toks = &tokens[open_idx + 1..close_idx];
        if !inner_toks.iter().any(|t| t.value.as_str() == deleted) {
            continue;
        }
        let items = split_token_call_items(inner_toks);
        if !items.iter().any(|it| is_deleted_call_item(it, deleted)) {
            continue;
        }
        let kept_items: Vec<&[Token]> = items
            .into_iter()
            .filter(|it| !is_deleted_call_item(it, deleted))
            .collect();
        let is_duck_or_send = open_idx >= 2
            && tokens[open_idx - 2].token_type == TokenType::Dot
            && matches!(
                tokens[open_idx - 1].value.to_ascii_lowercase().as_str(),
                "duck" | "send"
            );
        if is_duck_or_send && !has_remaining_duck_or_send_target(&kept_items) {
            let dot_start = tokens[open_idx - 2].start.offset;
            let call_end = tokens[close_idx].end.offset;
            current.replace_range(dot_start..call_end, "");
            min_touched_offset = dot_start;
        } else {
            let rebuilt: Vec<&str> = kept_items
                .iter()
                .filter_map(|it| {
                    let first = it.first()?;
                    let last = it.last()?;
                    Some(text[first.start.offset..last.end.offset].trim())
                })
                .collect();
            let inner_start = tokens[open_idx].end.offset;
            let inner_end = tokens[close_idx].start.offset;
            current.replace_range(inner_start..inner_end, &rebuilt.join(", "));
            min_touched_offset = tokens[open_idx].start.offset;
        }
    }
    if !current.contains(['=', '(', '[', '{', ':', '>']) {
        return String::new();
    }
    current
}

/// Cleans a single `mix {}` row when deleting `deleted`: drops the row if owned by `deleted`, or
/// surgically removes `deleted: <gain>` send pairs on sibling rows while keeping the sibling row!
fn strip_mix_row_references(
    path: &str,
    row: &str,
    deleted: &str,
) -> Result<Option<String>, LaneWorkspaceError> {
    let tokens = Lexer::new(row)
        .tokenize()
        .map_err(|message| LaneWorkspaceError::Lex {
            path: path.to_string(),
            message,
        })?;
    let non_eof: Vec<&Token> = tokens
        .iter()
        .filter(|t| t.token_type != TokenType::Eof)
        .collect();
    let Some((head_pos, head_tok)) = non_eof
        .iter()
        .enumerate()
        .find(|(_, t)| is_lane_ident_token(&t.token_type))
    else {
        return Ok(Some(row.to_string()));
    };
    if head_tok.value.as_str() == deleted {
        return Ok(None);
    }

    let mut remove_spans: Vec<(usize, usize)> = Vec::new();
    let mut i = head_pos + 1;
    if non_eof
        .get(i)
        .is_some_and(|t| t.token_type == TokenType::Colon)
    {
        i += 1;
    }
    while i < non_eof.len() {
        let tok = non_eof[i];
        if is_lane_ident_token(&tok.token_type)
            && tok.value.as_str() == deleted
            && !is_reserved_mix_prop_key(&tok.value)
            && non_eof
                .get(i + 1)
                .is_some_and(|n| n.token_type == TokenType::Colon)
        {
            let mut end_idx = i + 1;
            if non_eof
                .get(end_idx + 1)
                .is_some_and(|t| matches!(t.token_type, TokenType::Minus | TokenType::Plus))
            {
                end_idx += 1;
            }
            if non_eof
                .get(end_idx + 1)
                .is_some_and(|t| t.token_type == TokenType::Number)
            {
                end_idx += 1;
                if non_eof
                    .get(end_idx + 1)
                    .is_some_and(|t| t.value.eq_ignore_ascii_case("db"))
                {
                    end_idx += 1;
                }
            }
            // Optional `(pre)` send qualifier
            if non_eof
                .get(end_idx + 1)
                .is_some_and(|t| t.token_type == TokenType::LParen)
                && non_eof
                    .get(end_idx + 2)
                    .is_some_and(|t| t.value.eq_ignore_ascii_case("pre"))
                && non_eof
                    .get(end_idx + 3)
                    .is_some_and(|t| t.token_type == TokenType::RParen)
            {
                end_idx += 3;
            }
            let mut span_start = tok.start.offset;
            let bytes = row.as_bytes();
            while span_start > 0 && matches!(bytes[span_start - 1], b' ' | b'\t') {
                span_start -= 1;
            }
            remove_spans.push((span_start, non_eof[end_idx].end.offset));
            i = end_idx + 1;
            continue;
        }
        i += 1;
    }

    if remove_spans.is_empty() {
        return Ok(Some(row.to_string()));
    }
    let mut cleaned = row.to_string();
    for (s, e) in remove_spans.into_iter().rev() {
        cleaned.replace_range(s..e, "");
    }
    Ok(Some(cleaned))
}

/// Cleans a `macro m = v { a: r1, b: r2 }` statement by removing only routes targeting `deleted`.
fn strip_macro_references(raw: &str, deleted: &str) -> Option<String> {
    let open = raw.find('{')?;
    let close = raw.rfind('}')?;
    if open >= close {
        return None;
    }
    let inner = &raw[open + 1..close];
    let prefix = format!("{deleted}.");
    let kept: Vec<&str> = inner
        .split([',', '\n'])
        .map(str::trim)
        .filter(|entry| {
            !entry.is_empty()
                && !entry.starts_with(&prefix)
                && entry
                    .split_once(':')
                    .is_none_or(|(k, _)| k.trim() != deleted && !k.trim().starts_with(&prefix))
        })
        .collect();
    if kept.is_empty() {
        None
    } else {
        let mut out = String::with_capacity(raw.len());
        out.push_str(&raw[..open]);
        out.push_str("{ ");
        out.push_str(&kept.join(", "));
        out.push_str(" }");
        out.push_str(&raw[close + 1..]);
        Some(out)
    }
}

/// Cleans a single `live {}` row: drops rows explicitly owned by `deleted` while preserving
/// `launch:` settings, `#section then ...` follow actions, and sibling rows.
fn strip_live_row_references(
    path: &str,
    row: &str,
    deleted: &str,
) -> Result<Option<String>, LaneWorkspaceError> {
    let tokens = Lexer::new(row)
        .tokenize()
        .map_err(|message| LaneWorkspaceError::Lex {
            path: path.to_string(),
            message,
        })?;
    let non_eof: Vec<&Token> = tokens
        .iter()
        .filter(|t| t.token_type != TokenType::Eof)
        .collect();
    let Some(first) = non_eof.first() else {
        return Ok(Some(row.to_string()));
    };
    if first.value.eq_ignore_ascii_case("launch")
        && non_eof
            .get(1)
            .is_some_and(|t| t.token_type == TokenType::Colon)
    {
        return Ok(Some(row.to_string()));
    }
    if first.token_type == TokenType::SymbolTag {
        return Ok(Some(row.to_string()));
    }
    if is_lane_ident_token(&first.token_type) && first.value.as_str() == deleted {
        return Ok(None);
    }
    clean_deleted_text(path, row, row, deleted)
}

fn clean_deleted_text(
    path: &str,
    raw: &str,
    code: &str,
    deleted: &str,
) -> Result<Option<String>, LaneWorkspaceError> {
    let lex_err = |message| LaneWorkspaceError::Lex {
        path: path.to_string(),
        message,
    };
    if !has_track_reference(code, deleted).map_err(lex_err)? {
        return Ok(Some(raw.to_string()));
    }
    if code.trim_start().starts_with("macro ") {
        return Ok(strip_macro_references(raw, deleted));
    }
    let cleaned = strip_call_references(raw, deleted);
    if !cleaned.trim().is_empty() && !has_track_reference(&cleaned, deleted).map_err(lex_err)? {
        Ok(Some(cleaned))
    } else {
        Ok(None)
    }
}

/// Strips `deleted` and its cross-track references from a single file (`main.tona` or `tracks/*.tona`).
pub(super) fn strip_deleted_from_file(
    path: &str,
    source: &str,
    deleted: &str,
    deleted_path: &str,
) -> Result<String, LaneWorkspaceError> {
    let lex_err = |message| LaneWorkspaceError::Lex {
        path: path.to_string(),
        message,
    };
    let seg = segment_items(source);
    let mut out_pieces: Vec<(ItemKind, bool, String)> = Vec::new();
    if seg.header_end > 0 {
        let header = source[..seg.header_end].trim_end();
        if !header.is_empty() {
            out_pieces.push((ItemKind::Comment, false, header.to_string()));
        }
    }
    let mut prev_end = seg.header_end;

    for item in &seg.items {
        let had_blank = prev_end > 0 && prev_end < item.comment_start;
        prev_end = item.end;
        match &item.kind {
            ItemKind::Use { path: use_path }
                if (!deleted_path.is_empty() && use_path == deleted_path)
                    || derive_track_id_from_path(use_path) == deleted => {}
            ItemKind::Track { name, .. } | ItemKind::Binding { name } if name == deleted => {}
            ItemKind::Mix => {
                let mut block = parse_block_text(source, item);
                let mut kept = Vec::new();
                for row in block.rows {
                    if let Some(cleaned) = strip_mix_row_references(path, &row, deleted)? {
                        kept.push(cleaned);
                    }
                }
                block.rows = kept;
                if !block.rows.is_empty() {
                    let prefix = &source[item.comment_start..item.start];
                    out_pieces.push((
                        ItemKind::Mix,
                        had_blank,
                        format!("{prefix}{}", block.render(false)),
                    ));
                }
            }
            ItemKind::Live => {
                let mut block = parse_block_text(source, item);
                let mut kept = Vec::new();
                for row in block.rows {
                    if let Some(cleaned) = strip_live_row_references(path, &row, deleted)? {
                        kept.push(cleaned);
                    }
                }
                block.rows = kept;
                let prefix = &source[item.comment_start..item.start];
                out_pieces.push((
                    ItemKind::Live,
                    had_blank,
                    format!("{prefix}{}", block.render(true)),
                ));
            }
            ItemKind::Song | ItemKind::Section { .. } => {
                let is_section = matches!(item.kind, ItemKind::Section { .. });
                let mut block = parse_block_text(source, item);
                let mut kept = Vec::new();
                for row in block.rows {
                    if let Some(cleaned) = clean_deleted_text(path, &row, &row, deleted)? {
                        kept.push(cleaned);
                    }
                }
                block.rows = kept;
                if is_section || !block.rows.is_empty() {
                    let prefix = &source[item.comment_start..item.start];
                    out_pieces.push((
                        item.kind.clone(),
                        had_blank,
                        format!("{prefix}{}", block.render(is_section)),
                    ));
                }
            }
            ItemKind::Track { .. } => {
                // Sibling track declaration (name != deleted): strip references to `deleted` and
                // NEVER drop the sibling track's own declaration!
                let raw = source[item.comment_start..item.end].trim_end();
                let code = &source[item.start..item.end];
                let text = if has_track_reference(code, deleted).map_err(lex_err)? {
                    let cleaned = strip_call_references(raw, deleted);
                    if cleaned.trim().is_empty() {
                        raw.to_string()
                    } else {
                        cleaned
                    }
                } else {
                    raw.to_string()
                };
                out_pieces.push((item.kind.clone(), had_blank, text));
            }
            _ => {
                let raw = source[item.comment_start..item.end].trim_end();
                let code = &source[item.start..item.end];
                if let Some(cleaned) = clean_deleted_text(path, raw, code, deleted)? {
                    out_pieces.push((item.kind.clone(), had_blank, cleaned));
                }
            }
        }
    }
    Ok(format_script(&super::render_grouped_pieces(&out_pieces)))
}

/// Strips a track or return bus `deleted` directly from a single-file `Tona` document.
pub fn strip_deleted_track_from_single_source(
    source: &str,
    deleted: &str,
) -> Result<String, LaneWorkspaceError> {
    let deleted_path = super::lane_file_path(deleted);
    strip_deleted_from_file(DEFAULT_MASTER_SOURCE, source, deleted, &deleted_path)
}
