//! LSP hover documentation, go-to-definition symbol lookup, and semantic token classification.

use alloc::string::String;

use serde::{Deserialize, Serialize};

use super::{ToString, Vec, format, get_all_completions, parse_note};
use crate::{
    Lexer,
    theory::{is_chord_symbol, resolve_chord_notes},
    types::{HoverInfo, SemanticToken},
};

/// Resolved declaration span for Go-to-Definition (`M39.10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefinitionLocation {
    /// Declared symbol name (e.g. `"lead"`, `"#drop"`, `"my_fx"`).
    pub symbol: String,
    /// Declaration category (`"instrument"`, `"section"`, `"function"`, `"preset"`, `"binding"`).
    pub kind: String,
    /// 1-indexed line number of the declaration.
    pub line: usize,
    /// 1-indexed column number of the symbol identifier.
    pub column: usize,
    /// Inclusive UTF-8 byte offset of the symbol in the source text.
    pub start_byte: usize,
    /// Exclusive UTF-8 byte offset of the symbol in the source text.
    pub end_byte: usize,
    /// Trimmed source line preview of the declaration.
    pub preview: String,
}

#[must_use]
const fn is_symbol_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'#' || b == b'_'
}

#[must_use]
const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn extract_word_bounds_at(target_line: &str, column: usize) -> Option<(usize, usize)> {
    let bytes = target_line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let col = column.min(bytes.len());
    let mut start = col;
    while start > 0 && is_symbol_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = col;
    while end < bytes.len() && is_symbol_byte(bytes[end]) {
        end += 1;
    }
    if start == end && col > 0 && is_symbol_byte(bytes[col - 1]) {
        start = col - 1;
        while start > 0 && is_symbol_byte(bytes[start - 1]) {
            start -= 1;
        }
        end = col;
    }
    (start < end).then_some((start, end))
}

fn extract_enclosing_call_on_line(target_line: &str, word_start: usize) -> Option<&str> {
    let prefix = target_line.get(..word_start)?;
    let bytes = prefix.as_bytes();
    let mut depth = 0usize;
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' | b'}' => depth += 1,
            b'(' | b'{' => {
                if depth == 0 {
                    let mut name_end = i;
                    while name_end > 0 && bytes[name_end - 1].is_ascii_whitespace() {
                        name_end -= 1;
                    }
                    let mut name_start = name_end;
                    while name_start > 0 && is_ident_byte(bytes[name_start - 1]) {
                        name_start -= 1;
                    }
                    if name_start < name_end {
                        return prefix.get(name_start..name_end);
                    }
                    return None;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

fn format_param_hover(module_name: &str, param: &crate::lens::ModuleParameterSpec) -> HoverInfo {
    let unit_suffix = if param.unit.is_empty() {
        String::new()
    } else {
        format!(" {}", param.unit)
    };
    let mut contents = format!(
        "**{module_name}.{name}**\n\nRange: `{min}..{max}{unit}` · Default: `{def}{unit}`",
        name = param.name,
        min = param.min_value,
        max = param.max_value,
        def = param.default_value,
        unit = unit_suffix,
    );
    if !param.enum_tags.is_empty() {
        contents.push_str("\n\nTags: `");
        contents.push_str(&param.enum_tags.join("`, `"));
        contents.push('`');
    }
    HoverInfo {
        title: Some(format!("{module_name}.{} (parameter)", param.name)),
        contents,
        detail: Some(format!(
            "{}..{}{unit_suffix} (default: {}{unit_suffix})",
            param.min_value, param.max_value, param.default_value
        )),
    }
}

fn resolve_module_or_param_hover(
    source: &str,
    target_line: &str,
    word_start: usize,
    word_end: usize,
    clean: &str,
) -> Option<HoverInfo> {
    let catalog = crate::lens::get_module_library_catalog();
    let is_param_key = target_line
        .get(word_end..)
        .is_some_and(|rest| rest.trim_start().starts_with(':'));

    if is_param_key {
        if let Some(call_name) = extract_enclosing_call_on_line(target_line, word_start)
            && let Some(mod_entry) = super::resolve_receiver_module_entry(source, call_name)
            && let Some(param) = mod_entry.parameters.iter().find(|p| {
                p.name.eq_ignore_ascii_case(clean)
                    || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(clean))
            })
        {
            return Some(format_param_hover(&mod_entry.canonical_name, param));
        }
        for mod_entry in &catalog {
            if let Some(param) = mod_entry.parameters.iter().find(|p| {
                p.name.eq_ignore_ascii_case(clean)
                    || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(clean))
            }) {
                return Some(format_param_hover(&mod_entry.canonical_name, param));
            }
        }
    }

    if let Some(mod_entry) = catalog.iter().find(|m| {
        m.canonical_name.eq_ignore_ascii_case(clean)
            || m.aliases.iter().any(|a| a.eq_ignore_ascii_case(clean))
    }) {
        let param_preview: Vec<String> = mod_entry
            .parameters
            .iter()
            .take(5)
            .map(|p| {
                if p.unit.is_empty() {
                    format!("{}: {}..{}", p.name, p.min_value, p.max_value)
                } else {
                    format!("{}: {}..{}{}", p.name, p.min_value, p.max_value, p.unit)
                }
            })
            .collect();
        let params_block = if param_preview.is_empty() {
            String::new()
        } else {
            format!("\n\nParameters: `{}`", param_preview.join(", "))
        };
        return Some(HoverInfo {
            title: Some(format!(
                "{} ({})",
                mod_entry.canonical_name, mod_entry.category
            )),
            contents: format!("{}{params_block}", mod_entry.description),
            detail: Some(format!("DSP Module · {}", mod_entry.category)),
        });
    }
    None
}

fn find_line_symbol_col(line: &str, symbol: &str) -> Option<usize> {
    let mut search_from = 0usize;
    while let Some(rel) = line.get(search_from..)?.find(symbol) {
        let idx = search_from + rel;
        let before_ok = idx == 0
            || line
                .as_bytes()
                .get(idx - 1)
                .is_none_or(|&b| !is_ident_byte(b));
        let after_idx = idx + symbol.len();
        let after_ok = line
            .as_bytes()
            .get(after_idx)
            .is_none_or(|&b| !is_ident_byte(b));
        if before_ok && after_ok {
            return Some(idx);
        }
        search_from = idx + 1;
    }
    None
}

/// Resolves the declaration [`DefinitionLocation`] for `symbol` (`"lead"`, `"#drop"`, `"my_fx"`) in `source` (`M39.10`).
#[must_use]
pub fn find_definition_for_symbol(source: &str, symbol: &str) -> Option<DefinitionLocation> {
    let trimmed_sym = symbol.trim();
    if trimmed_sym.is_empty() {
        return None;
    }
    let wants_section = trimmed_sym.starts_with('#');
    let bare_sym = trimmed_sym.trim_start_matches('#');
    if bare_sym.is_empty() {
        return None;
    }

    let mut line_start_byte = 0usize;
    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line_num = idx + 1;
        let line_no_nl = raw_line.trim_end_matches(['\r', '\n']);
        let code_line = match line_no_nl.find("//") {
            Some(c_idx) => &line_no_nl[..c_idx],
            None => line_no_nl,
        };
        let trimmed = code_line.trim_start();
        let leading_ws = code_line.len().saturating_sub(trimmed.len());

        if wants_section {
            let tag = format!("#{bare_sym}");
            let is_sec_decl = (trimmed.starts_with("section ")
                && trimmed.contains(&tag)
                && trimmed.contains('{'))
                || (trimmed.starts_with(&tag)
                    && trimmed.contains('{')
                    && trimmed
                        .as_bytes()
                        .get(tag.len())
                        .is_none_or(|&b| !is_ident_byte(b)));
            if is_sec_decl && let Some(rel_col) = code_line.find(&tag) {
                let start_byte = line_start_byte + rel_col;
                return Some(DefinitionLocation {
                    symbol: tag.clone(),
                    kind: String::from("section"),
                    line: line_num,
                    column: rel_col + 1,
                    start_byte,
                    end_byte: start_byte + tag.len(),
                    preview: String::from(trimmed.trim_end()),
                });
            }
            line_start_byte += raw_line.len();
            continue;
        }

        let (kind, rest_after_kw) = if let Some(r) = trimmed.strip_prefix("fn ") {
            ("function", r.trim_start())
        } else if let Some(r) = trimmed.strip_prefix("preset ") {
            ("preset", r.trim_start())
        } else if let Some(r) = trimmed.strip_prefix("macro ") {
            ("macro", r.trim_start())
        } else if let Some(r) = trimmed.strip_prefix("synth ") {
            ("instrument", r.trim_start())
        } else if let Some(r) = trimmed.strip_prefix("effect ") {
            ("effect", r.trim_start())
        } else if let Some(r) = trimmed.strip_prefix("sample ") {
            ("instrument", r.trim_start())
        } else if let Some(r) = trimmed.strip_prefix("let ") {
            ("binding", r.trim_start())
        } else if let Some(r) = trimmed.strip_prefix("const ") {
            ("binding", r.trim_start())
        } else {
            ("binding", trimmed)
        };

        if let Some(after_name) = rest_after_kw.strip_prefix(bare_sym) {
            let next_byte = after_name.as_bytes().first().copied();
            let valid_boundary = next_byte.is_none_or(|b| !is_ident_byte(b));
            let after_ws = after_name.trim_start();
            let is_decl = valid_boundary
                && ((after_ws.starts_with('=') && !after_ws.starts_with("=="))
                    || (matches!(kind, "function" | "preset" | "macro")
                        && after_ws.starts_with('(')));
            if is_decl {
                let rel_col = find_line_symbol_col(code_line, bare_sym).unwrap_or(leading_ws);
                let resolved_kind = if kind == "binding"
                    && after_ws.strip_prefix('=').is_some_and(|rhs| {
                        let r = rhs.trim_start();
                        r.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    }) {
                    "instrument"
                } else {
                    kind
                };
                let start_byte = line_start_byte + rel_col;
                return Some(DefinitionLocation {
                    symbol: String::from(bare_sym),
                    kind: String::from(resolved_kind),
                    line: line_num,
                    column: rel_col + 1,
                    start_byte,
                    end_byte: start_byte + bare_sym.len(),
                    preview: String::from(trimmed.trim_end()),
                });
            }
        }
        line_start_byte += raw_line.len();
    }
    None
}

/// Resolves Go-to-Definition for the symbol under 1-indexed `(line, column)` in `source` (`M39.10`).
#[must_use]
pub fn find_definition_span(
    source: &str,
    line: usize,
    column: usize,
) -> Option<DefinitionLocation> {
    let lines: Vec<&str> = source.lines().collect();
    if line == 0 || line > lines.len() {
        return None;
    }
    let target_line = lines[line - 1];
    let col_zero = column.saturating_sub(1);
    let (start, end) = extract_word_bounds_at(target_line, col_zero)
        .or_else(|| extract_word_bounds_at(target_line, column))?;
    let word = target_line.get(start..end)?;
    find_definition_for_symbol(source, word)
}

/// Returns hover documentation for the token at the specified source position.
///
/// Recognizes musical note literals, chord symbols, DSP modules & parameter ranges,
/// user-declared variables/sections, keywords, kits, and methods, returning formatted
/// documentation with MIDI/frequency and parameter range details.
#[must_use]
pub fn get_hover_info(source: &str, line: usize, column: usize) -> Option<HoverInfo> {
    let lines: Vec<&str> = source.lines().collect();
    if line == 0 || line > lines.len() {
        return None;
    }
    let target_line = lines[line - 1];
    let (start, end) = extract_word_bounds_at(target_line, column)?;
    let word = &target_line[start..end];
    let clean = word.trim_start_matches('#');

    // 1. Check if Note Literal
    if !word.starts_with('#')
        && let Some(note) = parse_note(clean)
    {
        return Some(HoverInfo {
            title: Some(format!("Note: {}", note.name)),
            contents: format!(
                "**{}** (MIDI: `{:.1}`)\n\nFundamental Frequency: **{:.2} Hz**",
                note.name, note.midi, note.freq
            ),
            detail: Some(format!("{:.2} Hz", note.freq)),
        });
    }

    // 2. Check if Chord Symbol
    if !word.starts_with('#') && is_chord_symbol(clean) {
        let notes = resolve_chord_notes(clean, "C3", "minor");
        let note_names: Vec<alloc::string::String> = notes
            .iter()
            .map(|&m| crate::theory::midi_to_note_name(m))
            .collect();
        return Some(HoverInfo {
            title: Some(format!("Chord: {clean}")),
            contents: format!(
                "**Chord:** `{clean}`\n\nPitches: `[{}]` (MIDI: `{:?}`)",
                note_names.join(", "),
                notes
            ),
            detail: Some(note_names.join("-")),
        });
    }

    // 3. Check Authoritative ModuleRegistry Parameter Ranges (`param:`)
    let is_param_key = target_line
        .get(end..)
        .is_some_and(|rest| rest.trim_start().starts_with(':'));
    if !word.starts_with('#')
        && is_param_key
        && let Some(param_hover) =
            resolve_module_or_param_hover(source, target_line, start, end, clean)
    {
        return Some(param_hover);
    }

    // 4. Check User-Declared Variables, Instruments, Functions, & Sections in Source
    let starts_upper = clean.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    if !starts_upper && let Some(def) = find_definition_for_symbol(source, word) {
        return Some(HoverInfo {
            title: Some(format!("{} ({})", def.symbol, def.kind)),
            contents: format!(
                "`{}`\n\nDefined at line {}:{}",
                def.preview, def.line, def.column
            ),
            detail: Some(format!("Ln {}:{}", def.line, def.column)),
        });
    }

    // 5. Check Authoritative ModuleRegistry DSP Modules
    if !word.starts_with('#')
        && let Some(mod_hover) =
            resolve_module_or_param_hover(source, target_line, start, end, clean)
    {
        return Some(mod_hover);
    }

    // 6. Fallback to User-Declared Uppercase Bindings, Completions, Kits, & Methods
    if let Some(def) = find_definition_for_symbol(source, word) {
        return Some(HoverInfo {
            title: Some(format!("{} ({})", def.symbol, def.kind)),
            contents: format!(
                "`{}`\n\nDefined at line {}:{}",
                def.preview, def.line, def.column
            ),
            detail: Some(format!("Ln {}:{}", def.line, def.column)),
        });
    }

    // 5. Check Completions, Kits, & Methods
    let all = get_all_completions();
    if let Some(item) = all
        .iter()
        .find(|c| c.label.eq_ignore_ascii_case(clean) || c.label.eq_ignore_ascii_case(word))
    {
        return Some(HoverInfo {
            title: Some(format!("{} ({})", item.label, item.kind)),
            contents: item.detail.clone().unwrap_or_else(|| item.label.clone()),
            detail: Some(item.kind.clone()),
        });
    }

    None
}

/// Produces semantic tokens for the given source code for LSP syntax highlighting.
///
/// Classifies each lexer token and comment span into semantic categories
/// (`keyword`, `note`, `chord`, `tag`, `number`, `string`, `operator`, `type`,
/// `function`, `property`, `variable`, `comment`) for rich editor coloring.
#[must_use]
pub fn get_semantic_tokens(source: &str) -> Vec<SemanticToken> {
    let mut lexer = Lexer::new(source);
    let tokens = match lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Lexer failed during semantic token extraction; returning comment tokens only");
            Vec::new()
        }
    };
    get_semantic_tokens_with_tokens(source, &tokens)
}

/// Produces semantic tokens from `source` and pre-tokenized `tokens` without re-lexing.
#[must_use]
pub fn get_semantic_tokens_with_tokens(
    source: &str,
    tokens: &[crate::types::Token],
) -> Vec<SemanticToken> {
    let mut semantic = Vec::new();
    let lines: Vec<&str> = source.lines().collect();

    // 1. Collect comment tokens (`// ...`) line by line since the AST lexer skips comments,
    //    respecting odd/even backslash escapes and multi-line `"""..."""` / `'''...'''` literals.
    let mut active_triple: Option<crate::formatter::scan::TripleQuoteKind> = None;
    for (line_idx, raw_line) in lines.iter().copied().enumerate() {
        let bytes = raw_line.as_bytes();
        let mut quote_char: Option<u8> = None;
        let mut i = 0;
        while i < bytes.len() {
            if let Some(tk) = active_triple {
                if crate::formatter::scan::triple_quote_at(bytes, i)
                    .is_some_and(|found| found.same_kind(tk))
                {
                    active_triple = None;
                    i += 3;
                    continue;
                }
                i += 1;
                continue;
            }
            if let Some(q) = quote_char {
                if bytes[i] == q && !crate::formatter::scan::is_escaped_quote(bytes, i) {
                    quote_char = None;
                }
                i += 1;
                continue;
            }
            if let Some(tk) = crate::formatter::scan::triple_quote_at(bytes, i) {
                active_triple = Some(tk);
                i += 3;
                continue;
            }
            if matches!(bytes[i], b'"' | b'\'')
                && !crate::formatter::scan::is_escaped_quote(bytes, i)
            {
                quote_char = Some(bytes[i]);
            } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                semantic.push(SemanticToken {
                    line: line_idx + 1,
                    column: i + 1,
                    length: raw_line
                        .chars()
                        .count()
                        .saturating_sub(raw_line[..i].chars().count()),
                    token_type: "comment".to_string(),
                });
                break;
            }
            i += 1;
        }
    }

    let mut bracket_depth: usize = 0;
    for (idx, tok) in tokens.iter().enumerate() {
        match tok.token_type {
            crate::types::TokenType::LBracket => {
                bracket_depth += 1;
                continue;
            }
            crate::types::TokenType::RBracket => {
                bracket_depth = bracket_depth.saturating_sub(1);
                continue;
            }
            crate::types::TokenType::Eof => continue,
            _ => {}
        }

        let prev_tok = idx.checked_sub(1).and_then(|i| tokens.get(i));
        let next_tok = tokens.get(idx + 1);

        let (t_type, span_len) = match tok.token_type {
            crate::types::TokenType::Ident => {
                let len = tok.value.len();
                if (bracket_depth > 0
                    && matches!(
                        tok.value.as_str(),
                        "x" | "X" | "o" | "O" | "x*2" | "x*4" | "X*2" | "X*4"
                    ))
                    || parse_note(&tok.value).is_some()
                {
                    ("note", len)
                } else if is_chord_symbol(&tok.value) {
                    ("chord", len)
                } else if tok
                    .value
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_uppercase())
                {
                    ("type", len)
                } else if matches!(
                    tok.value.as_str(),
                    "song"
                        | "mix"
                        | "live"
                        | "import"
                        | "export"
                        | "preset"
                        | "macro"
                        | "kit"
                        | "meter"
                        | "swing"
                        | "groove"
                ) {
                    ("keyword", len)
                } else if next_tok.is_some_and(|n| n.token_type == crate::types::TokenType::Colon) {
                    ("property", len)
                } else if prev_tok.is_some_and(|p| p.token_type == crate::types::TokenType::Dot)
                    || next_tok.is_some_and(|n| n.token_type == crate::types::TokenType::LParen)
                {
                    ("function", len)
                } else {
                    ("variable", len)
                }
            }
            crate::types::TokenType::Note => ("note", tok.value.len()),
            crate::types::TokenType::RomanNum => ("chord", tok.value.len()),
            crate::types::TokenType::SymbolTag => ("tag", tok.value.len() + 1),
            crate::types::TokenType::Number => {
                let unit_extra = tok
                    .unit
                    .as_ref()
                    .map_or(0, |u| if u.is_empty() { 0 } else { u.len() + 1 });
                ("number", tok.value.len() + unit_extra)
            }
            crate::types::TokenType::String => {
                if tok.end.line > tok.start.line {
                    for line_num in tok.start.line..=tok.end.line {
                        let line_char_len = lines
                            .get(line_num.saturating_sub(1))
                            .map_or(0, |l| l.chars().count());
                        let col_start = if line_num == tok.start.line {
                            tok.start.column
                        } else {
                            1
                        };
                        let col_end = if line_num == tok.end.line {
                            tok.end.column
                        } else {
                            line_char_len + 1
                        };
                        let seg_len = col_end.saturating_sub(col_start);
                        if seg_len > 0 {
                            semantic.push(SemanticToken {
                                line: line_num,
                                column: col_start,
                                length: seg_len,
                                token_type: "string".to_string(),
                            });
                        }
                    }
                    continue;
                }
                let raw_span = tok
                    .end
                    .column
                    .saturating_sub(tok.start.column)
                    .max(tok.value.chars().count() + 2);
                ("string", raw_span)
            }
            crate::types::TokenType::Pipe
            | crate::types::TokenType::PipeRev
            | crate::types::TokenType::SumPipe
            | crate::types::TokenType::Arrow
            | crate::types::TokenType::Assign
            | crate::types::TokenType::At => ("operator", tok.value.len().max(1)),
            crate::types::TokenType::Synth
            | crate::types::TokenType::Filter
            | crate::types::TokenType::Effect
            | crate::types::TokenType::Sample
            | crate::types::TokenType::Section
            | crate::types::TokenType::Fn
            | crate::types::TokenType::Let
            | crate::types::TokenType::Const
            | crate::types::TokenType::Loop
            | crate::types::TokenType::Every
            | crate::types::TokenType::Bpm
            | crate::types::TokenType::Root
            | crate::types::TokenType::Scale
            | crate::types::TokenType::Return
            | crate::types::TokenType::Mod
            | crate::types::TokenType::Module
            | crate::types::TokenType::Use
            | crate::types::TokenType::Alias
            | crate::types::TokenType::From
            | crate::types::TokenType::As
            | crate::types::TokenType::SamplePack
            | crate::types::TokenType::Test
            | crate::types::TokenType::Assert
            | crate::types::TokenType::Seq => ("keyword", tok.value.len()),
            _ => continue,
        };

        semantic.push(SemanticToken {
            line: tok.start.line,
            column: tok.start.column,
            length: span_len,
            token_type: t_type.to_string(),
        });
    }

    semantic.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.column.cmp(&b.column)));
    semantic
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hover_info_resolves_musical_note_and_chord() {
        let note_hover = get_hover_info("F2", 1, 1).expect("expected hover for F2");
        assert!(note_hover.title.as_deref().unwrap_or("").contains("Note:"));
        assert!(note_hover.contents.contains("Hz"));

        let chord_hover = get_hover_info("Fm7", 1, 2).expect("expected hover for Fm7");
        assert!(
            chord_hover
                .title
                .as_deref()
                .unwrap_or("")
                .contains("Chord: Fm7")
        );
    }

    #[test]
    fn test_semantic_tokens_classifies_keywords_and_notes() {
        let tokens = get_semantic_tokens("bpm: 138; synth acid = PolySynth {};");
        assert!(tokens.iter().any(|t| t.token_type == "keyword"));
        assert!(tokens.iter().any(|t| t.token_type == "number"));
        assert!(tokens.iter().any(|t| t.token_type == "type"));
    }

    #[test]
    fn test_semantic_tokens_exact_span_for_escaped_and_triple_quoted_strings() {
        let escaped_line = "rack = Clap(\"TonaRack.clap\", patch: \"{\\\"v\\\":1}\")";
        let tokens = get_semantic_tokens(escaped_line);
        let patch_tok = tokens
            .iter()
            .filter(|t| t.token_type == "string")
            .nth(1)
            .expect("second string token");
        let expected_raw = "\"{\\\"v\\\":1}\"";
        assert_eq!(patch_tok.length, expected_raw.len());

        let multiline =
            "rack = Clap(\"TonaRack.clap\", patch: \"\"\"\n{\"v\": 1} // not a comment\n\"\"\")";
        let ml_tokens = get_semantic_tokens(multiline);
        assert!(
            !ml_tokens.iter().any(|t| t.token_type == "comment"),
            "double-slash inside triple-quoted string must not be tagged as comment"
        );
        let ml_string_lines: Vec<usize> = ml_tokens
            .iter()
            .filter(|t| t.token_type == "string")
            .map(|t| t.line)
            .collect();
        assert!(ml_string_lines.contains(&1));
        assert!(ml_string_lines.contains(&2));
        assert!(ml_string_lines.contains(&3));
    }
}
