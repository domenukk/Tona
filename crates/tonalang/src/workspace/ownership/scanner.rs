//! Line, delimiter, string-escape, lyric-continuation, and reference scanners for workspace files.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use super::{BlockLayout, ItemKind, LINE_COMMENT, LineSpan, RowSpan, SegmentedSource, SourceItem};
use crate::{
    lexer::Lexer,
    parser::Parser,
    types::{Statement, TokenType},
    workspace::composition,
};

/// Splits `source` into lines with byte offsets.
#[must_use]
pub fn source_lines(source: &str) -> Vec<LineSpan> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (idx, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            let text_end = if source[start..idx].ends_with('\r') {
                idx - 1
            } else {
                idx
            };
            lines.push(LineSpan {
                start,
                text_end,
                end: idx + 1,
            });
            start = idx + 1;
        }
    }
    if start < source.len() {
        lines.push(LineSpan {
            start,
            text_end: source.len(),
            end: source.len(),
        });
    }
    lines
}

fn line_text(source: &str, line: LineSpan) -> &str {
    &source[line.start..line.text_end]
}

fn is_comment_line(text: &str) -> bool {
    text.trim_start().starts_with(LINE_COMMENT)
}

fn indentation(text: &str) -> usize {
    text.len() - text.trim_start().len()
}

/// Returns `true` when `bytes[idx]` is a `"` not preceded by an odd run of `\` escapes.
#[must_use]
pub fn is_unescaped_quote(bytes: &[u8], idx: usize) -> bool {
    if bytes.get(idx) != Some(&b'"') {
        return false;
    }
    let mut backslashes = 0usize;
    let mut cursor = idx;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes.is_multiple_of(2)
}

/// Returns `true` when a code line is a standalone lyric literal (`"..."` or `"""...`),
/// excluding legacy string-named section headers (`"intro" { ... }`).
#[must_use]
fn starts_lyric_string_line(text: &str) -> bool {
    let code = split_code_comment(text).0.trim();
    if code.starts_with("\"\"\"") {
        return true;
    }
    let bytes = code.as_bytes();
    if bytes.first() != Some(&b'"') || bytes.len() < 2 {
        return false;
    }
    let mut idx = 1usize;
    while idx < bytes.len() {
        if is_unescaped_quote(bytes, idx) {
            return idx + 1 == bytes.len();
        }
        idx += 1;
    }
    false
}

/// Returns `true` when `prev_code` ends a pattern statement that can carry a following lyric line
/// (e.g. `vox [C4 D4]`, `vox [C4 D4]/8`, `vox [C4 D4] * 2`, or `vox riff`).
#[must_use]
fn can_precede_lyric_line(prev_code: &str) -> bool {
    let code = split_code_comment(prev_code).0.trim();
    if code.is_empty()
        || code.starts_with(LINE_COMMENT)
        || code.starts_with('#')
        || code.starts_with('"')
        || code.contains('=')
        || code.ends_with('{')
        || code.ends_with('}')
    {
        return false;
    }
    let mut parts = code.split_whitespace();
    let Some(head) = parts.next() else {
        return false;
    };
    let valid_head = head
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && !matches!(
            head,
            "use"
                | "fn"
                | "preset"
                | "macro"
                | "mix"
                | "song"
                | "live"
                | "marker"
                | "loop"
                | "harmony"
                | "every"
                | "at"
                | "last"
                | "return"
                | "test"
                | "module"
                | "alias"
        )
        && !head.ends_with(':');
    valid_head && parts.next().is_some()
}

/// Net `{[(` minus `}])` outside strings and comments, tracking multi-line `"""` state across lines.
#[must_use]
pub fn count_delimiters_with_triple(line: &str, in_triple_quote: &mut bool) -> isize {
    let mut net = 0isize;
    let mut in_str = false;
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if !in_str
            && i + 2 < bytes.len()
            && is_unescaped_quote(bytes, i)
            && bytes[i + 1] == b'"'
            && bytes[i + 2] == b'"'
        {
            *in_triple_quote = !*in_triple_quote;
            i += 3;
            continue;
        }
        if *in_triple_quote {
            i += 1;
            continue;
        }
        if is_unescaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str {
            if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                break;
            }
            if matches!(b, b'{' | b'[' | b'(') {
                net += 1;
            } else if matches!(b, b'}' | b']' | b')') {
                net -= 1;
            }
        }
        i += 1;
    }
    net
}

/// Splits a line into its code part (trailing whitespace trimmed) and its trailing `//` comment.
#[must_use]
pub fn split_code_comment(text: &str) -> (&str, Option<&str>) {
    let mut in_str = false;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if !in_str
            && i + 2 < bytes.len()
            && is_unescaped_quote(bytes, i)
            && bytes[i + 1] == b'"'
            && bytes[i + 2] == b'"'
        {
            i += 3;
            continue;
        }
        if is_unescaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return (text[..i].trim_end(), Some(text[i..].trim_end()));
        }
        i += 1;
    }
    (text.trim_end(), None)
}

/// Index past the last line of the item starting at `lines[first]` (bracket depth, chained
/// `.device(...)` lines, and trailing `"..."`/`"""..."""` lyric lines on `Voice` patterns).
fn item_line_end(source: &str, lines: &[LineSpan], first: usize) -> usize {
    let mut idx = first;
    let mut depth = 0isize;
    let mut in_triple_quote = false;
    let mut may_attach_lyric = false;
    loop {
        let Some(line) = lines.get(idx) else {
            return idx;
        };
        let text = line_text(source, *line);
        let trimmed = text.trim_start();
        let is_lyric_continuation =
            may_attach_lyric && depth <= 0 && !in_triple_quote && starts_lyric_string_line(trimmed);
        let continues = idx == first
            || in_triple_quote
            || depth > 0
            || trimmed.starts_with('.')
            || trimmed.starts_with('>')
            || is_lyric_continuation;
        if !continues {
            return idx;
        }
        let was_triple = in_triple_quote;
        let delta = count_delimiters_with_triple(text, &mut in_triple_quote);
        depth = if depth > 0 { depth + delta } else { delta };
        may_attach_lyric = !is_lyric_continuation
            && !was_triple
            && !in_triple_quote
            && depth <= 0
            && can_precede_lyric_line(line_text(source, lines[first]));
        idx += 1;
    }
}

/// Splits a file into header comments and top-level items.
#[must_use]
pub fn segment_items(source: &str) -> SegmentedSource {
    let lines = source_lines(source);
    let mut idx = 0;
    while lines
        .get(idx)
        .is_some_and(|line| is_comment_line(line_text(source, *line)))
    {
        idx += 1;
    }
    let header_end = lines.get(idx).map_or(source.len(), |line| line.start);
    let mut items = Vec::new();
    let mut pending_comment: Option<usize> = None;
    let mut known_roles: hashbrown::HashMap<String, composition::TrackRole> =
        hashbrown::HashMap::new();
    while let Some(line) = lines.get(idx) {
        let text = line_text(source, *line);
        if text.trim().is_empty() {
            idx += 1;
            continue;
        }
        if is_comment_line(text) {
            pending_comment.get_or_insert(line.start);
            idx += 1;
            continue;
        }
        let last = item_line_end(source, &lines, idx);
        let end = lines.get(last - 1).map_or(source.len(), |l| l.end);
        let kind = classify_item_with_roles(&source[line.start..end], &mut known_roles);
        items.push(SourceItem {
            comment_start: pending_comment.take().unwrap_or(line.start),
            start: line.start,
            end,
            kind,
        });
        idx = last;
    }
    if let Some(comment_start) = pending_comment {
        items.push(SourceItem {
            comment_start,
            start: comment_start,
            end: source.len(),
            kind: ItemKind::Comment,
        });
    }
    SegmentedSource { header_end, items }
}

/// Classifies one top-level item by parsing it on its own.
fn classify_item_with_roles(
    text: &str,
    known_roles: &mut hashbrown::HashMap<String, composition::TrackRole>,
) -> ItemKind {
    let tokens = match Lexer::new(text).tokenize() {
        Ok(tokens) => tokens,
        Err(error) => {
            tracing::debug!(%error, "top-level item does not tokenize; it stays in place");
            return ItemKind::Statement;
        }
    };
    let program = Parser::new(tokens).parse();
    program.body.first().map_or(ItemKind::Comment, |stmt| {
        kind_of_statement(stmt, known_roles)
    })
}

fn kind_of_statement(
    stmt: &Statement,
    known_roles: &mut hashbrown::HashMap<String, composition::TrackRole>,
) -> ItemKind {
    if let Some(header) = composition::section_header_info(stmt) {
        return ItemKind::Section {
            name: header.name,
            has_length: header.has_length,
        };
    }
    match stmt {
        Statement::GlobalSetting { .. } => ItemKind::Setting,
        Statement::Use {
            source: crate::types::Expression::StringLiteral { value, .. },
            ..
        } => ItemKind::Use {
            path: value.clone(),
        },
        Statement::Assignment { value, .. } => binding_kind(stmt, Some(value), known_roles),
        Statement::Declaration { init, .. } => binding_kind(stmt, init.as_ref(), known_roles),
        Statement::PresetDef { name, body, .. } => {
            if let crate::types::PresetBody::Instrument(expr) = body {
                let role = composition::track_role_of_with_roles(expr, known_roles)
                    .unwrap_or(composition::TrackRole::Instrument);
                known_roles.insert(name.clone(), role);
            }
            ItemKind::Binding { name: name.clone() }
        }
        Statement::SynthDef { name, .. } => {
            known_roles.insert(name.clone(), composition::TrackRole::Instrument);
            ItemKind::Binding { name: name.clone() }
        }
        Statement::FunctionDef { name, .. } | Statement::LegacyMacroDef { name, .. } => {
            ItemKind::Binding { name: name.clone() }
        }
        Statement::MacroDef(def) => ItemKind::Binding {
            name: def.name.clone(),
        },
        Statement::Mix(_) => ItemKind::Mix,
        Statement::Song(_) => ItemKind::Song,
        Statement::Live(_) => ItemKind::Live,
        _ => ItemKind::Statement,
    }
}

fn binding_kind(
    stmt: &Statement,
    rhs: Option<&crate::types::Expression>,
    known_roles: &mut hashbrown::HashMap<String, composition::TrackRole>,
) -> ItemKind {
    let Some(name) = composition::top_level_binding_name(stmt) else {
        return ItemKind::Statement;
    };
    match rhs.and_then(|e| composition::track_role_of_with_roles(e, known_roles)) {
        Some(role) => {
            known_roles.insert(name.to_string(), role);
            ItemKind::Track {
                name: name.to_string(),
                role,
            }
        }
        None => ItemKind::Binding {
            name: name.to_string(),
        },
    }
}

/// Lays out a multi-line `{ }` block item (`mix`, `song`, section). Returns `None` for one-line
/// blocks such as `#intro 4.bars { }`.
#[must_use]
pub fn block_layout(source: &str, item: &SourceItem) -> Option<BlockLayout> {
    let lines: Vec<LineSpan> = source_lines(source)
        .into_iter()
        .filter(|line| line.start >= item.start && line.end <= item.end)
        .collect();
    let (header, rest) = lines.split_first()?;
    let (close, middle) = rest.split_last()?;
    let opens_block = split_code_comment(line_text(source, *header))
        .0
        .ends_with('{');
    let closes_block = line_text(source, *close).trim_start().starts_with('}');
    if !opens_block || !closes_block {
        return None;
    }
    Some(BlockLayout {
        header: *header,
        rows: block_rows(source, middle),
        close: *close,
    })
}

fn block_rows(source: &str, middle: &[LineSpan]) -> Vec<RowSpan> {
    let base_indent = middle
        .iter()
        .map(|line| line_text(source, *line))
        .find(|text| !text.trim().is_empty() && !is_comment_line(text))
        .map_or(0, indentation);
    let mut rows: Vec<RowSpan> = Vec::new();
    let mut pending_comment: Option<usize> = None;
    let mut depth = 0isize;
    let mut in_triple_quote = false;
    let mut may_attach_lyric = false;
    for line in middle {
        let text = line_text(source, *line);
        if text.trim().is_empty() && !in_triple_quote {
            may_attach_lyric = false;
            continue;
        }
        if is_comment_line(text) && depth <= 0 && !in_triple_quote {
            pending_comment.get_or_insert(line.start);
            may_attach_lyric = false;
            continue;
        }
        let trimmed = text.trim_start();
        let is_lyric_continuation =
            may_attach_lyric && depth <= 0 && !in_triple_quote && starts_lyric_string_line(trimmed);
        let continues = in_triple_quote
            || depth > 0
            || indentation(text) > base_indent
            || trimmed.starts_with('.')
            || is_lyric_continuation;
        let was_triple = in_triple_quote;
        let delta = count_delimiters_with_triple(text, &mut in_triple_quote);
        match rows.last_mut() {
            Some(row) if continues && pending_comment.is_none() => {
                row.end = line.end;
                depth += delta;
                may_attach_lyric = !is_lyric_continuation
                    && !was_triple
                    && !in_triple_quote
                    && depth <= 0
                    && can_precede_lyric_line(&source[row.start..row.end]);
            }
            _ => {
                rows.push(RowSpan {
                    comment_start: pending_comment.take().unwrap_or(line.start),
                    start: line.start,
                    end: line.end,
                });
                depth = delta;
                may_attach_lyric =
                    !was_triple && !in_triple_quote && depth <= 0 && can_precede_lyric_line(text);
            }
        }
    }
    if let Some(comment_start) = pending_comment {
        let end = middle.last().map_or(comment_start, |line| line.end);
        rows.push(RowSpan {
            comment_start,
            start: comment_start,
            end,
        });
    }
    rows
}

/// One identifier reference with its byte range in the scanned text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameReference {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

/// True when `tt` is a valid track/node identifier token (`Ident`, legacy declaration-role
/// keyword aliases `smp`/`sample`, `syn`/`synth`, `filt`/`filter`, `fx`/`eff`/`effect`, `mod`,
/// `plugin`, `seq`, or non-reserved contextual tokens `as`, `sample_pack`, `assert`).
#[must_use]
pub const fn is_track_ident_token(tt: &TokenType) -> bool {
    matches!(
        tt,
        TokenType::Ident
            | TokenType::Sample
            | TokenType::Synth
            | TokenType::Filter
            | TokenType::Effect
            | TokenType::Mod
            | TokenType::Plugin
            | TokenType::Seq
            | TokenType::As
            | TokenType::SamplePack
            | TokenType::Assert
    )
}

/// True when `tt` can appear as a lane/row head or reference token in workspace files.
#[must_use]
pub const fn is_lane_ident_token(tt: &TokenType) -> bool {
    is_track_ident_token(tt) || matches!(tt, TokenType::Loop | TokenType::Bpm)
}

/// Identifier references in `text`: identifiers that are not `.member` names and not named
/// argument keys inside a call (`amount:` in `kick.duck(bass, amount: 0.8)`).
///
/// # Errors
///
/// Returns the lexer message when `text` does not tokenize.
pub fn name_references(text: &str) -> Result<Vec<NameReference>, String> {
    let tokens = Lexer::new(text).tokenize()?;
    let mut references = Vec::new();
    let mut paren_depth = 0usize;
    for (idx, token) in tokens.iter().enumerate() {
        match token.token_type {
            TokenType::LParen => paren_depth += 1,
            TokenType::RParen => paren_depth = paren_depth.saturating_sub(1),
            _ => {}
        }
        if !is_lane_ident_token(&token.token_type) {
            continue;
        }
        let after_dot = idx
            .checked_sub(1)
            .and_then(|prev| tokens.get(prev))
            .is_some_and(|prev| prev.token_type == TokenType::Dot);
        let named_key = paren_depth > 0
            && tokens
                .get(idx + 1)
                .is_some_and(|next| next.token_type == TokenType::Colon);
        let block_header = matches!(
            &*token.value,
            "mix" | "song" | "live" | "arrange" | "arrangement" | "perform"
        ) && tokens
            .get(idx + 1)
            .is_some_and(|next| next.token_type == TokenType::LBrace);
        if !after_dot && !named_key && !block_header {
            references.push(NameReference {
                name: token.value.to_string(),
                start: token.start.offset,
                end: token.end.offset,
            });
        }
    }
    Ok(references)
}

/// Distinct names from `candidates` that `text` references, in first-reference order.
///
/// # Errors
///
/// Returns the lexer message when `text` does not tokenize.
pub fn referenced_candidates(text: &str, candidates: &[String]) -> Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    for reference in name_references(text)? {
        if candidates.contains(&reference.name) && !found.contains(&reference.name) {
            found.push(reference.name);
        }
    }
    Ok(found)
}

/// 1-based `(line, column)` of byte `offset` in `source`.
#[must_use]
pub fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset.min(source.len())];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |idx| idx + 1);
    (line, before[line_start..].chars().count() + 1)
}
