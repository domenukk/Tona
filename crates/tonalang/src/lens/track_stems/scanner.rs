//! Token-Span Scoped Statement and Section Scope Scanner for Track Stems (`Track S.2`).

use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{ByteSpan, ScopedStatement, StatementMergeKey};
use crate::{
    lexer::{
        Lexer,
        constants::{SECTION_KEYWORDS, SECTION_NAME_KEYWORDS},
    },
    types::{Token, TokenType},
};

#[derive(Debug, Clone)]
pub(super) struct SectionScopeSpan {
    pub normalized_name: String,
    pub header_text: String,
    pub header_start_byte: usize,
    pub body_open_brace_byte: usize,
    pub body_start_tok_idx: usize,
    pub body_end_tok_idx: usize,
    pub statement_start_tok_idx: usize,
    pub statement_end_tok_idx: usize,
}

pub(super) fn parse_scoped_statements_and_sections(
    source: &str,
) -> (Vec<ScopedStatement>, Vec<SectionScopeSpan>) {
    let mut lexer = Lexer::new(source);
    let Ok(tokens) = lexer.tokenize() else {
        return (Vec::new(), Vec::new());
    };
    if tokens.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let sections = collect_section_scopes(source, &tokens);
    let reserved_blocks = collect_reserved_blocks(&tokens);
    let mut statements = Vec::new();
    let mut occurrence_counters: BTreeMap<String, usize> = BTreeMap::new();

    let mut idx = 0usize;
    while idx < tokens.len() && tokens[idx].token_type != TokenType::Eof {
        if let Some(sec) = sections
            .iter()
            .find(|s| idx >= s.statement_start_tok_idx && idx <= s.statement_end_tok_idx)
        {
            idx = sec.statement_end_tok_idx + 1;
            continue;
        }
        if let Some(&(_, block_end)) = reserved_blocks
            .iter()
            .find(|&&(start, end)| idx >= start && idx <= end)
        {
            idx = block_end + 1;
            continue;
        }
        if matches!(
            tokens[idx].token_type,
            TokenType::Semicolon | TokenType::RBrace | TokenType::RParen | TokenType::RBracket
        ) {
            idx += 1;
            continue;
        }
        let end_idx = find_balanced_statement_end(&tokens, idx, tokens.len() - 1);
        if let Some(stmt) = build_scoped_statement(
            source,
            &tokens[idx..=end_idx],
            None,
            None,
            &mut occurrence_counters,
        ) {
            statements.push(stmt);
        }
        idx = end_idx + 1;
    }

    for sec in &sections {
        let mut s_idx = sec.body_start_tok_idx;
        while s_idx < sec.body_end_tok_idx && tokens[s_idx].token_type != TokenType::Eof {
            if matches!(
                tokens[s_idx].token_type,
                TokenType::Semicolon | TokenType::RBrace | TokenType::RParen | TokenType::RBracket
            ) {
                s_idx += 1;
                continue;
            }
            let end_idx =
                find_balanced_statement_end(&tokens, s_idx, sec.body_end_tok_idx.saturating_sub(1));
            if let Some(stmt) = build_scoped_statement(
                source,
                &tokens[s_idx..=end_idx],
                Some(sec.normalized_name.clone()),
                Some(sec.header_text.clone()),
                &mut occurrence_counters,
            ) {
                statements.push(stmt);
            }
            s_idx = end_idx + 1;
        }
    }

    (statements, sections)
}

fn is_reserved_top_level_block(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "mix" | "song" | "arrange" | "arrangement" | "live" | "perform"
    )
}

fn collect_reserved_blocks(tokens: &[Token]) -> Vec<(usize, usize)> {
    let mut blocks = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if (tok.token_type == TokenType::Ident || tok.token_type == TokenType::Section)
            && is_reserved_top_level_block(&tok.value)
            && tokens
                .get(i + 1)
                .is_some_and(|n| n.token_type == TokenType::LBrace)
            && let Some(rbrace) =
                find_matching_delim(tokens, i + 1, TokenType::LBrace, TokenType::RBrace)
        {
            blocks.push((i, rbrace));
            i = rbrace + 1;
            continue;
        }
        i += 1;
    }
    blocks
}

fn collect_section_scopes(source: &str, tokens: &[Token]) -> Vec<SectionScopeSpan> {
    let mut scopes = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }
        if is_reserved_top_level_block(&tok.value)
            && tokens
                .get(i + 1)
                .is_some_and(|n| n.token_type == TokenType::LBrace)
            && let Some(rbrace) =
                find_matching_delim(tokens, i + 1, TokenType::LBrace, TokenType::RBrace)
        {
            i = rbrace + 1;
            continue;
        }
        let is_section_kw = !is_reserved_top_level_block(&tok.value)
            && (tok.token_type == TokenType::Section
                || tok.token_type == TokenType::Loop
                || SECTION_KEYWORDS
                    .iter()
                    .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
                || (tok.token_type == TokenType::SymbolTag
                    && tokens.get(i + 1).is_some_and(|next| {
                        matches!(
                            next.token_type,
                            TokenType::LParen | TokenType::LBrace | TokenType::Number
                        ) && next.start.line == tok.start.line
                    })));

        if is_section_kw {
            let mut cursor = i + 1;
            let mut name = if tok.token_type == TokenType::SymbolTag {
                tok.value.trim_start_matches('#').to_ascii_lowercase()
            } else if SECTION_NAME_KEYWORDS
                .iter()
                .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
            {
                tok.value.to_ascii_lowercase()
            } else if tok.token_type == TokenType::Loop {
                format!("loop_{}", scopes.len() + 1)
            } else {
                format!("section_{}", scopes.len() + 1)
            };

            if tok.token_type != TokenType::SymbolTag
                && let Some(next_tok) = tokens.get(cursor)
                && matches!(
                    next_tok.token_type,
                    TokenType::String | TokenType::SymbolTag | TokenType::Ident
                )
                && !SECTION_NAME_KEYWORDS
                    .iter()
                    .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
                && tok.token_type != TokenType::Loop
            {
                name = next_tok
                    .value
                    .trim_matches('"')
                    .trim_start_matches('#')
                    .to_ascii_lowercase();
                cursor += 1;
            }

            while cursor < tokens.len()
                && tokens[cursor].token_type != TokenType::LBrace
                && tokens[cursor].token_type != TokenType::Eof
            {
                if tokens[cursor].token_type == TokenType::LParen
                    && let Some(rparen) =
                        find_matching_delim(tokens, cursor, TokenType::LParen, TokenType::RParen)
                {
                    cursor = rparen + 1;
                } else {
                    cursor += 1;
                }
            }

            if tokens
                .get(cursor)
                .is_some_and(|t| t.token_type == TokenType::LBrace)
                && let Some(rbrace) =
                    find_matching_delim(tokens, cursor, TokenType::LBrace, TokenType::RBrace)
            {
                let lbrace_tok = &tokens[cursor];
                let header_text = source
                    .get(tok.start.offset..lbrace_tok.start.offset)
                    .unwrap_or("#main 4.bars")
                    .trim()
                    .to_string();
                scopes.push(SectionScopeSpan {
                    normalized_name: name,
                    header_text,
                    header_start_byte: tok.start.offset,
                    body_open_brace_byte: lbrace_tok.end.offset,
                    body_start_tok_idx: cursor + 1,
                    body_end_tok_idx: rbrace,
                    statement_start_tok_idx: i,
                    statement_end_tok_idx: rbrace,
                });
                i = rbrace + 1;
                continue;
            }
        }
        i += 1;
    }
    scopes
}

fn find_matching_delim(
    tokens: &[Token],
    open_idx: usize,
    open_type: TokenType,
    close_type: TokenType,
) -> Option<usize> {
    let mut depth = 1usize;
    let mut idx = open_idx + 1;
    while idx < tokens.len() {
        if tokens[idx].token_type == open_type {
            depth += 1;
        } else if tokens[idx].token_type == close_type {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        } else if tokens[idx].token_type == TokenType::Eof {
            break;
        }
        idx += 1;
    }
    None
}

fn find_balanced_statement_end(tokens: &[Token], start_idx: usize, max_idx: usize) -> usize {
    let mut idx = start_idx;
    while idx <= max_idx && idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LBrace => {
                if let Some(close) =
                    find_matching_delim(tokens, idx, TokenType::LBrace, TokenType::RBrace)
                {
                    idx = close.min(max_idx);
                }
            }
            TokenType::LParen => {
                if let Some(close) =
                    find_matching_delim(tokens, idx, TokenType::LParen, TokenType::RParen)
                {
                    idx = close.min(max_idx);
                }
            }
            TokenType::LBracket => {
                if let Some(close) =
                    find_matching_delim(tokens, idx, TokenType::LBracket, TokenType::RBracket)
                {
                    idx = close.min(max_idx);
                }
            }
            TokenType::Semicolon => return idx,
            _ => {}
        }
        if idx >= max_idx || idx + 1 >= tokens.len() || tokens[idx + 1].token_type == TokenType::Eof
        {
            return idx;
        }
        let next_tok = &tokens[idx + 1];
        let cur_tok = &tokens[idx];
        let continues_across_newline =
            matches!(next_tok.token_type, TokenType::Dot | TokenType::Pipe)
                || matches!(
                    cur_tok.token_type,
                    TokenType::Assign
                        | TokenType::Colon
                        | TokenType::Pipe
                        | TokenType::Arrow
                        | TokenType::Dot
                );
        if next_tok.start.line > cur_tok.end.line && !continues_across_newline {
            return idx;
        }
        idx += 1;
    }
    start_idx.min(max_idx)
}

fn build_scoped_statement(
    source: &str,
    stmt_tokens: &[Token],
    section_name: Option<String>,
    section_header: Option<String>,
    occurrence_counters: &mut BTreeMap<String, usize>,
) -> Option<ScopedStatement> {
    let (first, end_tok) = (stmt_tokens.first()?, stmt_tokens.last()?);
    let (start_byte, end_byte) = (first.start.offset, end_tok.end.offset);
    if start_byte >= end_byte || end_byte > source.len() {
        return None;
    }
    let raw_text = source.get(start_byte..end_byte)?.to_string();
    let span = ByteSpan {
        start_byte,
        end_byte,
        line: first.start.line,
        column: first.start.column,
    };
    let next_occ = |counters: &mut BTreeMap<String, usize>, k: String| -> usize {
        *counters.entry(k).and_modify(|c| *c += 1).or_insert(0)
    };

    if section_name.is_none()
        && matches!(
            first.value.to_ascii_lowercase().as_str(),
            "bpm" | "root" | "scale"
        )
        && stmt_tokens
            .get(1)
            .is_some_and(|t| matches!(t.token_type, TokenType::Colon | TokenType::Assign))
    {
        return Some(ScopedStatement {
            section_name: None,
            section_header: None,
            span,
            raw_text,
            primary_ident: None,
            key: StatementMergeKey::Header {
                name: first.value.to_ascii_lowercase(),
            },
        });
    }

    if matches!(
        first.token_type,
        TokenType::Let
            | TokenType::Const
            | TokenType::Synth
            | TokenType::Effect
            | TokenType::Filter
            | TokenType::Sample
            | TokenType::Mod
            | TokenType::Plugin
    ) && let Some(name_tok) = stmt_tokens.get(1)
        && stmt_tokens
            .get(2)
            .is_some_and(|t| matches!(t.token_type, TokenType::Assign | TokenType::Colon))
    {
        let ident = name_tok.value.to_string();
        return Some(ScopedStatement {
            section_name: section_name.clone(),
            section_header,
            span,
            raw_text,
            primary_ident: Some(ident.clone()),
            key: StatementMergeKey::Declaration {
                section: section_name,
                ident,
            },
        });
    }

    if stmt_tokens
        .get(1)
        .is_some_and(|t| t.token_type == TokenType::Assign)
    {
        let ident = first.value.to_string();
        return Some(ScopedStatement {
            section_name: section_name.clone(),
            section_header,
            span,
            raw_text,
            primary_ident: Some(ident.clone()),
            key: StatementMergeKey::Declaration {
                section: section_name,
                ident,
            },
        });
    }

    if stmt_tokens
        .get(1)
        .is_some_and(|t| t.token_type == TokenType::Pipe)
    {
        let ident = first.value.to_string();
        let occ = next_occ(
            occurrence_counters,
            format!("pipe:{section_name:?}:{ident}"),
        );
        return Some(ScopedStatement {
            section_name: section_name.clone(),
            section_header,
            span,
            raw_text,
            primary_ident: Some(ident.clone()),
            key: StatementMergeKey::PipeChain {
                section: section_name,
                source_ident: ident,
                occurrence: occ,
            },
        });
    }

    if stmt_tokens
        .get(1)
        .is_some_and(|t| t.token_type == TokenType::Dot)
        && let Some(member_tok) = stmt_tokens.get(2)
    {
        let (target, member) = (first.value.to_string(), member_tok.value.to_string());
        if stmt_tokens
            .get(3)
            .is_some_and(|t| matches!(t.token_type, TokenType::Assign | TokenType::Colon))
        {
            let occ = next_occ(
                occurrence_counters,
                format!("prop:{section_name:?}:{target}:{member}"),
            );
            return Some(ScopedStatement {
                section_name: section_name.clone(),
                section_header,
                span,
                raw_text,
                primary_ident: Some(target.clone()),
                key: StatementMergeKey::PropertyAssign {
                    section: section_name,
                    target,
                    property: member,
                    occurrence: occ,
                },
            });
        }
        let qualifier = extract_method_qualifier(stmt_tokens, &member);
        let occ = next_occ(
            occurrence_counters,
            format!("call:{section_name:?}:{target}:{member}:{qualifier}"),
        );
        return Some(ScopedStatement {
            section_name: section_name.clone(),
            section_header,
            span,
            raw_text,
            primary_ident: Some(target.clone()),
            key: StatementMergeKey::MethodCall {
                section: section_name,
                target,
                method: member,
                qualifier,
                occurrence: occ,
            },
        });
    }

    let target = first.value.to_string();
    let occ = next_occ(
        occurrence_counters,
        format!("pat:{section_name:?}:{target}"),
    );
    Some(ScopedStatement {
        section_name: section_name.clone(),
        section_header,
        span,
        raw_text,
        primary_ident: Some(target.clone()),
        key: StatementMergeKey::BracketPattern {
            section: section_name,
            target,
            occurrence: occ,
        },
    })
}

fn extract_method_qualifier(stmt_tokens: &[Token], method: &str) -> String {
    if method == "automate" {
        let mut clip = String::new();
        let mut pt = String::new();
        for window in stmt_tokens.windows(3) {
            if window[0].value == "clip" && window[1].token_type == TokenType::Colon {
                clip = window[2].value.to_string();
            } else if window[0].value == "pt" && window[1].token_type == TokenType::Colon {
                pt = window[2].value.to_string();
            }
        }
        return format!("{clip}:{pt}");
    }
    String::new()
}
