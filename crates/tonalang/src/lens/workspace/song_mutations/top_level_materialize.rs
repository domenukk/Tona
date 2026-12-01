//! Materializes `#main <dur> { ... }` + `song { #main }` when editing a top-level pattern-only
//! script (no `#section`s and no `song { }` block, e.g. `kick = Drum(#kick)\nkick [x _ x _]`).

use alloc::{format, string::String, vec::Vec};

use super::extract_source_beats_per_bar;
use crate::{lens::TonaDocumentLens, lexer::Lexer, types::TokenType};

const MIN_MAIN_BARS: f64 = 1.0;
const MAX_MAIN_BARS: f64 = 16.0;
const FALLBACK_LOOP_BEATS: f64 = 8.0;
const WHOLE_EPS: f64 = 1e-4;

fn find_delim_close(
    tokens: &[crate::types::Token],
    open_idx: usize,
    open_ty: TokenType,
    close_ty: TokenType,
) -> Option<usize> {
    let mut depth = 1usize;
    let mut idx = open_idx + 1;
    while idx < tokens.len() {
        if tokens[idx].token_type == open_ty {
            depth += 1;
        } else if tokens[idx].token_type == close_ty {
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

fn find_stmt_end(tokens: &[crate::types::Token], start_idx: usize) -> usize {
    let mut idx = start_idx;
    while idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LBrace => {
                if let Some(c) = find_delim_close(tokens, idx, TokenType::LBrace, TokenType::RBrace)
                {
                    idx = c;
                }
            }
            TokenType::LParen => {
                if let Some(c) = find_delim_close(tokens, idx, TokenType::LParen, TokenType::RParen)
                {
                    idx = c;
                }
            }
            TokenType::LBracket => {
                if let Some(c) =
                    find_delim_close(tokens, idx, TokenType::LBracket, TokenType::RBracket)
                {
                    idx = c;
                }
            }
            TokenType::Semicolon => return idx,
            _ => {}
        }
        if idx + 1 >= tokens.len() || tokens[idx + 1].token_type == TokenType::Eof {
            return idx;
        }
        if tokens[idx + 1].start.line > tokens[idx].end.line
            && !matches!(tokens[idx + 1].token_type, TokenType::Dot | TokenType::Pipe)
            && tokens[idx].token_type != TokenType::Pipe
        {
            return idx;
        }
        idx += 1;
    }
    start_idx
}

fn is_top_level_track_sequence_stmt(
    tokens: &[crate::types::Token],
    start: usize,
    end: usize,
    lens: &TonaDocumentLens,
) -> bool {
    if start >= tokens.len() {
        return false;
    }
    let first = &tokens[start];
    if first.token_type != TokenType::Ident {
        return false;
    }
    let is_declared_track = lens
        .instruments
        .iter()
        .any(|i| i.instrument_id.eq_ignore_ascii_case(&first.value));
    if !is_declared_track {
        return false;
    }
    let Some(second) = tokens.get(start + 1) else {
        return false;
    };
    if matches!(
        second.token_type,
        TokenType::Assign
            | TokenType::Colon
            | TokenType::Pipe
            | TokenType::PipeRev
            | TokenType::Arrow
    ) {
        return false;
    }
    // Exclude parameter-only automation ramps like `lead.cutoff 400hz -> 4khz`
    let has_arrow = tokens[start..=end]
        .iter()
        .any(|t| t.token_type == TokenType::Arrow);
    if second.token_type == TokenType::Dot {
        let Some(method_tok) = tokens.get(start + 2) else {
            return false;
        };
        if has_arrow {
            return false;
        }
        return matches!(
            method_tok.value.to_ascii_lowercase().as_str(),
            "play"
                | "step"
                | "steps"
                | "pattern"
                | "notes"
                | "melody"
                | "line"
                | "chord"
                | "chords"
                | "progression"
                | "play_chord"
                | "play_chords"
                | "degrees"
                | "degree_pattern"
                | "arp"
                | "euclid"
                | "roll"
                | "snare_roll"
                | "build"
                | "four"
                | "offbeat"
                | "offbeats"
                | "follow"
                | "drone"
                | "walk"
                | "on"
                | "hits"
                | "hit"
                | "backbeat"
                | "note"
                | "trigger"
                | "every"
                | "repeat"
                | "bend"
                | "grace"
                | "triplets"
                | "triplet"
                | "trill"
                | "phrase"
                | "slide"
                | "strum"
                | "harp"
                | "comp"
                | "voicing"
                | "slop"
                | "scene"
                | "shader"
        );
    }
    !has_arrow && second.start.line == first.start.line
}

/// Wraps top-level track pattern statements into `#main <N>bars { ... }` + `song { #main }`
/// when `source` has zero `#section`s and no `song { }` block, returning `Some((updated_src, updated_lens))`.
#[must_use]
pub fn try_materialize_top_level_patterns_into_main_section(
    source: &str,
    lens: &TonaDocumentLens,
) -> Option<(String, TonaDocumentLens)> {
    if !lens.sections.is_empty() {
        return None;
    }
    let tokens = match Lexer::new(source).tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Skipping top-level pattern materialization on lex error");
            return None;
        }
    };
    let mut seq_spans: Vec<(usize, usize, String)> = Vec::new();
    let mut cursor = 0usize;
    while cursor < tokens.len() && tokens[cursor].token_type != TokenType::Eof {
        let end = find_stmt_end(&tokens, cursor);
        if is_top_level_track_sequence_stmt(&tokens, cursor, end, lens) {
            let s_byte = tokens[cursor].start.offset;
            let mut e_byte = tokens[end].end.offset;
            while e_byte < source.len() && matches!(source.as_bytes()[e_byte], b' ' | b'\t' | b';')
            {
                e_byte += 1;
            }
            let snippet = source[s_byte..tokens[end].end.offset].trim().to_string();
            if source.as_bytes().get(e_byte) == Some(&b'\n') {
                e_byte += 1;
            }
            seq_spans.push((s_byte, e_byte, snippet));
        }
        cursor = end + 1;
    }
    if seq_spans.is_empty() {
        return None;
    }

    let bpb = extract_source_beats_per_bar(source).max(0.25);
    let compiled = crate::lens::compile_cached(source);
    let total_beats = compiled
        .graph
        .as_ref()
        .map_or(FALLBACK_LOOP_BEATS, |g| g.loop_length_beats.max(bpb));
    let raw_bars = (total_beats / bpb).clamp(MIN_MAIN_BARS, MAX_MAIN_BARS);
    let dur_header = if (raw_bars - raw_bars.round()).abs() < WHOLE_EPS {
        let whole = raw_bars.round() as usize;
        if whole == 1 {
            String::from("1bar")
        } else {
            format!("{whole}bars")
        }
    } else {
        let beats = raw_bars * bpb;
        if (beats - 1.0).abs() < WHOLE_EPS {
            String::from("1beat")
        } else {
            format!("{beats}beats")
        }
    };

    let mut working = String::from(source);
    let mut body_lines: Vec<String> = Vec::with_capacity(seq_spans.len());
    for (_, _, text) in &seq_spans {
        for subline in text.lines() {
            body_lines.push(format!("    {}", subline.trim_end()));
        }
    }
    for (s, e, _) in seq_spans.into_iter().rev() {
        working.replace_range(s..e, "");
    }

    let trimmed = working.trim_end();
    let materialized = format!(
        "{trimmed}\n\n#main {dur_header} {{\n{}\n}}\n\nsong {{\n    #main\n}}\n",
        body_lines.join("\n")
    );
    let next_lens = crate::lens::extract_document_lens(&materialized);
    Some((materialized, next_lens))
}
