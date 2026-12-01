//! Direct-AST Lenses and Surgical Mutators for Interactive Device Curves (`SPEC.md` §9, `instruments_fx_audio.md` §B.2).
//!
//! Provides AST lenses for 4-band Parametric EQ curves (including per-band `Q` and 6 filter shapes),
//! Filter Frequency Response curves (Bode plots), and ADSR Envelopes bound directly to real AST nodes
//! on track device declarations.

extern crate alloc;

mod eq;
mod filter_and_adsr;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub use eq::{
    EqBandId, EqBandLens, TrackEqLens, extract_track_eq_lens, parse_eq_band_shape_wire,
    update_track_eq_band, update_track_eq_band_with_shape,
};
pub use filter_and_adsr::{
    TrackAdsrLens, TrackFilterLens, extract_track_adsr_lens, extract_track_filter_lens,
    update_track_adsr, update_track_filter,
};

use super::{ByteSpan, values::format_clean_number};
use crate::{
    lexer::Lexer,
    types::{Token, TokenType},
};

/// Formats a frequency in Hz cleanly using `khz` when `>= 1000.0`, else `hz`.
#[must_use]
pub fn format_frequency_hz(hz: f64) -> String {
    let positive_hz = hz.max(20.0);
    if positive_hz >= 1000.0 {
        let khz = positive_hz / 1000.0;
        format!("{}khz", format_clean_number(khz))
    } else {
        format!("{}hz", format_clean_number(positive_hz))
    }
}

/// Formats a decibel value cleanly with explicit `+` for positive gain (e.g. `+3db`, `-6db`, `0db`).
#[must_use]
pub fn format_gain_db_value(gain_db: f64) -> String {
    let rounded = (gain_db * 10.0).round() / 10.0;
    let clean = format_clean_number(rounded.abs());
    if rounded > 0.0 {
        format!("+{clean}db")
    } else if rounded < 0.0 {
        format!("-{clean}db")
    } else {
        "0db".to_string()
    }
}

/// Formats a duration in milliseconds cleanly with unit `ms` (or `s` when `>= 1000ms`).
#[must_use]
pub fn format_time_ms(ms: f64) -> String {
    let positive_ms = ms.max(0.1);
    if positive_ms >= 1000.0 {
        format!("{}s", format_clean_number(positive_ms / 1000.0))
    } else {
        format!("{}ms", format_clean_number(positive_ms))
    }
}

/// Formats a dimensionless normalized parameter (e.g. resonance or sustain).
#[must_use]
pub fn format_dimensionless(val: f64) -> String {
    format_clean_number(val)
}

/// Internal representation of a parsed call argument inside `callee(...)`.
#[derive(Debug, Clone)]
pub(super) struct ParsedArg {
    pub(super) name: Option<String>,
    pub(super) full_text: String,
    pub(super) num_value: Option<f64>,
    pub(super) unit: Option<String>,
    pub(super) symbol_tag: Option<String>,
    pub(super) value_span: ByteSpan,
}

/// Internal representation of a call found on a track.
#[derive(Debug, Clone)]
pub(super) struct CallSite {
    pub(super) name: String,
    pub(super) close_paren_idx: usize,
    pub(super) open_paren_offset: usize,
    pub(super) close_paren_offset: usize,
    pub(super) call_span: ByteSpan,
    pub(super) args: Vec<ParsedArg>,
}

/// Internal representation of a track declaration and its attached calls.
#[derive(Debug, Clone)]
pub(super) struct TrackDeclSite {
    pub(super) decl_end_offset: usize,
    pub(super) constructor_call: Option<CallSite>,
    pub(super) chained_calls: Vec<CallSite>,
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

fn parse_call_args(
    source: &str,
    tokens: &[Token],
    open_idx: usize,
    close_idx: usize,
) -> Vec<ParsedArg> {
    let mut args = Vec::new();
    if open_idx + 1 >= close_idx {
        return args;
    }

    let mut cursor = open_idx + 1;
    while cursor < close_idx {
        while cursor < close_idx && tokens[cursor].token_type == TokenType::Comma {
            cursor += 1;
        }
        if cursor >= close_idx {
            break;
        }

        let arg_start_idx = cursor;
        let mut name = None;
        let mut val_start_idx = cursor;

        if tokens[cursor].token_type == TokenType::Ident
            && cursor + 1 < close_idx
            && tokens[cursor + 1].token_type == TokenType::Colon
        {
            name = Some(tokens[cursor].value.to_string());
            cursor += 2;
            val_start_idx = cursor;
        }

        let mut depth_paren = 0usize;
        let mut depth_bracket = 0usize;
        let mut depth_brace = 0usize;
        let mut val_end_idx = val_start_idx;

        while cursor < close_idx {
            match tokens[cursor].token_type {
                TokenType::LParen => depth_paren += 1,
                TokenType::RParen => depth_paren = depth_paren.saturating_sub(1),
                TokenType::LBracket => depth_bracket += 1,
                TokenType::RBracket => depth_bracket = depth_bracket.saturating_sub(1),
                TokenType::LBrace => depth_brace += 1,
                TokenType::RBrace => depth_brace = depth_brace.saturating_sub(1),
                TokenType::Comma if depth_paren == 0 && depth_bracket == 0 && depth_brace == 0 => {
                    break;
                }
                _ => {}
            }
            val_end_idx = cursor;
            cursor += 1;
        }

        if val_start_idx <= val_end_idx && val_start_idx < tokens.len() {
            let first_val_tok = &tokens[val_start_idx];
            let last_val_tok = &tokens[val_end_idx];
            let first_arg_tok = &tokens[arg_start_idx];

            let value_span = ByteSpan {
                start_byte: first_val_tok.start.offset,
                end_byte: last_val_tok.end.offset,
                line: first_val_tok.start.line,
                column: first_val_tok.start.column,
            };

            let full_text = source[first_arg_tok.start.offset..last_val_tok.end.offset].to_string();

            let mut num_value = None;
            let mut unit = None;
            let mut symbol_tag = None;
            let mut sign = 1.0f64;

            for t in &tokens[val_start_idx..=val_end_idx] {
                if t.token_type == TokenType::Minus {
                    sign = -1.0;
                } else if t.token_type == TokenType::Plus {
                    sign = 1.0;
                } else if t.token_type == TokenType::SymbolTag {
                    symbol_tag = Some(t.value.trim_start_matches(['#', ':']).to_string());
                } else if let Some(n) = t.num_value {
                    num_value = Some(sign * n);
                    if let Some(ref u) = t.unit {
                        unit = Some(u.to_string());
                    }
                } else if t.token_type == TokenType::Ident {
                    if num_value.is_some() && unit.is_none() {
                        unit = Some(t.value.to_string());
                    } else if num_value.is_none() && symbol_tag.is_none() {
                        symbol_tag = Some(t.value.to_string());
                    }
                }
            }

            args.push(ParsedArg {
                name,
                full_text,
                num_value,
                unit,
                symbol_tag,
                value_span,
            });
        }

        if cursor < close_idx && tokens[cursor].token_type == TokenType::Comma {
            cursor += 1;
        }
    }

    args
}

fn parse_call_at(
    source: &str,
    tokens: &[Token],
    name_idx: usize,
    open_idx: usize,
    is_method: bool,
) -> Option<CallSite> {
    let name_tok = &tokens[name_idx];
    let rparen_idx = find_matching_delim(tokens, open_idx, TokenType::LParen, TokenType::RParen)?;
    let close_tok = &tokens[rparen_idx];
    let start_offset =
        if is_method && name_idx > 0 && tokens[name_idx - 1].token_type == TokenType::Dot {
            tokens[name_idx - 1].start.offset
        } else {
            name_tok.start.offset
        };

    let call_span = ByteSpan {
        start_byte: start_offset,
        end_byte: close_tok.end.offset,
        line: name_tok.start.line,
        column: name_tok.start.column,
    };

    let args = parse_call_args(source, tokens, open_idx, rparen_idx);

    Some(CallSite {
        name: name_tok.value.to_string(),
        close_paren_idx: rparen_idx,
        open_paren_offset: tokens[open_idx].end.offset,
        close_paren_offset: close_tok.start.offset,
        call_span,
        args,
    })
}

pub(super) fn locate_track_declaration(
    source: &str,
    tokens: &[Token],
    track_id: &str,
) -> Option<TrackDeclSite> {
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }

        let is_bare = tok.token_type == TokenType::Ident
            && tok.value.as_str() == track_id
            && (i == 0 || tokens[i - 1].token_type != TokenType::Dot)
            && tokens
                .get(i + 1)
                .is_some_and(|s| s.token_type == TokenType::Assign);

        let is_kw = matches!(
            tok.token_type,
            TokenType::Let | TokenType::Synth | TokenType::Const
        ) && tokens
            .get(i + 1)
            .is_some_and(|n| n.value.as_str() == track_id)
            && tokens
                .get(i + 2)
                .is_some_and(|s| matches!(s.token_type, TokenType::Assign | TokenType::Colon));

        if is_bare || is_kw {
            let assign_idx = if is_bare { i + 1 } else { i + 2 };
            let mut cursor = assign_idx + 1;
            let decl_start_offset = tok.start.offset;

            let mut constructor_call = None;
            let mut chained_calls = Vec::new();
            let mut decl_end_offset = tokens
                .get(cursor)
                .map_or(decl_start_offset, |t| t.end.offset);

            if cursor < tokens.len()
                && (tokens[cursor].token_type == TokenType::Ident
                    || matches!(
                        tokens[cursor].token_type,
                        TokenType::Synth | TokenType::Sample
                    ))
                && cursor + 1 < tokens.len()
                && tokens[cursor + 1].token_type == TokenType::LParen
                && let Some(call) = parse_call_at(source, tokens, cursor, cursor + 1, false)
            {
                decl_end_offset = call.call_span.end_byte;
                cursor = call.close_paren_idx + 1;
                constructor_call = Some(call);
            }

            while cursor + 2 < tokens.len()
                && tokens[cursor].token_type == TokenType::Dot
                && tokens[cursor + 1].token_type == TokenType::Ident
                && tokens[cursor + 2].token_type == TokenType::LParen
            {
                if let Some(call) = parse_call_at(source, tokens, cursor + 1, cursor + 2, true) {
                    decl_end_offset = call.call_span.end_byte;
                    cursor = call.close_paren_idx + 1;
                    chained_calls.push(call);
                } else {
                    break;
                }
            }

            let mut scan = cursor;
            while scan + 3 < tokens.len() {
                if tokens[scan].token_type == TokenType::Ident
                    && tokens[scan].value.as_str() == track_id
                    && tokens[scan + 1].token_type == TokenType::Dot
                    && tokens[scan + 2].token_type == TokenType::Ident
                    && tokens[scan + 3].token_type == TokenType::LParen
                    && let Some(call) = parse_call_at(source, tokens, scan + 2, scan + 3, true)
                {
                    scan = call.close_paren_idx + 1;
                    chained_calls.push(call);
                    continue;
                }
                scan += 1;
            }

            return Some(TrackDeclSite {
                decl_end_offset,
                constructor_call,
                chained_calls,
            });
        }

        i += 1;
    }

    None
}

pub(super) fn resolve_freq_hz(arg: &ParsedArg) -> Option<f64> {
    let num = arg.num_value?;
    let unit = arg.unit.as_deref().unwrap_or("hz").to_ascii_lowercase();
    if unit == "khz" {
        Some(num * 1000.0)
    } else {
        Some(num)
    }
}

pub(super) const fn resolve_gain_db(arg: &ParsedArg) -> Option<f64> {
    arg.num_value
}

pub(super) fn resolve_time_ms(arg: &ParsedArg) -> Option<f64> {
    let num = arg.num_value?;
    let unit = arg.unit.as_deref().unwrap_or("ms").to_ascii_lowercase();
    if unit == "s" || unit == "sec" {
        Some(num * 1000.0)
    } else {
        Some(num)
    }
}

pub(super) fn tokenize_for_curve_lens(source: &str) -> Option<Vec<Token>> {
    match Lexer::new(source).tokenize() {
        Ok(tokens) => Some(tokens),
        Err(err) => {
            tracing::debug!(error = %err, "Curve lens tokenization failed on partial source");
            None
        }
    }
}

/// Pre-indexed map of track declarations and attached standalone method calls built in a
/// single `O(|tokens|)` pass (`M40.8`).
#[derive(Debug, Default)]
pub struct TrackCurveDeclIndex<'a> {
    decls: hashbrown::HashMap<&'a str, TrackDeclSite>,
}

/// Builds a [`TrackCurveDeclIndex`] across all tracks in `source` in one linear pass over `tokens`.
#[must_use]
pub fn index_track_curve_declarations<'a>(
    source: &str,
    tokens: &'a [Token],
) -> TrackCurveDeclIndex<'a> {
    let mut decls: hashbrown::HashMap<&'a str, TrackDeclSite> = hashbrown::HashMap::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }
        let is_bare = tok.token_type == TokenType::Ident
            && (i == 0 || tokens[i - 1].token_type != TokenType::Dot)
            && tokens
                .get(i + 1)
                .is_some_and(|s| s.token_type == TokenType::Assign);
        let is_kw = matches!(
            tok.token_type,
            TokenType::Let | TokenType::Synth | TokenType::Const
        ) && tokens
            .get(i + 1)
            .is_some_and(|n| n.token_type == TokenType::Ident)
            && tokens
                .get(i + 2)
                .is_some_and(|s| matches!(s.token_type, TokenType::Assign | TokenType::Colon));

        if is_bare || is_kw {
            let track_name = if is_bare {
                tok.value.as_str()
            } else {
                tokens[i + 1].value.as_str()
            };
            let assign_idx = if is_bare { i + 1 } else { i + 2 };
            let mut cursor = assign_idx + 1;
            if decls.contains_key(track_name) {
                i = cursor;
                continue;
            }
            let decl_start_offset = tok.start.offset;
            let mut constructor_call = None;
            let mut chained_calls = Vec::new();
            let mut decl_end_offset = tokens
                .get(cursor)
                .map_or(decl_start_offset, |t| t.end.offset);

            if cursor < tokens.len()
                && (tokens[cursor].token_type == TokenType::Ident
                    || matches!(
                        tokens[cursor].token_type,
                        TokenType::Synth | TokenType::Sample
                    ))
                && cursor + 1 < tokens.len()
                && tokens[cursor + 1].token_type == TokenType::LParen
                && let Some(call) = parse_call_at(source, tokens, cursor, cursor + 1, false)
            {
                decl_end_offset = call.call_span.end_byte;
                cursor = call.close_paren_idx + 1;
                constructor_call = Some(call);
            }

            while cursor + 2 < tokens.len()
                && tokens[cursor].token_type == TokenType::Dot
                && tokens[cursor + 1].token_type == TokenType::Ident
                && tokens[cursor + 2].token_type == TokenType::LParen
            {
                if let Some(call) = parse_call_at(source, tokens, cursor + 1, cursor + 2, true) {
                    decl_end_offset = call.call_span.end_byte;
                    cursor = call.close_paren_idx + 1;
                    chained_calls.push(call);
                } else {
                    break;
                }
            }

            decls.insert(
                track_name,
                TrackDeclSite {
                    decl_end_offset,
                    constructor_call,
                    chained_calls,
                },
            );
            i = cursor;
            continue;
        }

        if tok.token_type == TokenType::Ident
            && i + 3 < tokens.len()
            && tokens[i + 1].token_type == TokenType::Dot
            && tokens[i + 2].token_type == TokenType::Ident
            && tokens[i + 3].token_type == TokenType::LParen
            && let Some(existing) = decls.get_mut(tok.value.as_str())
            && let Some(call) = parse_call_at(source, tokens, i + 2, i + 3, true)
        {
            i = call.close_paren_idx + 1;
            existing.chained_calls.push(call);
            continue;
        }

        i += 1;
    }
    TrackCurveDeclIndex { decls }
}

/// Extracts [`TrackEqLens`], [`TrackFilterLens`], and [`TrackAdsrLens`] in `O(1)` from a prebuilt [`TrackCurveDeclIndex`].
#[must_use]
pub fn extract_track_curves_indexed(
    index: &TrackCurveDeclIndex<'_>,
    track_id: &str,
) -> Option<(TrackEqLens, TrackFilterLens, TrackAdsrLens)> {
    let decl = index.decls.get(track_id)?;
    Some((
        eq::build_track_eq_lens_from_decl(decl, track_id),
        filter_and_adsr::build_track_filter_lens_from_decl(decl, track_id),
        filter_and_adsr::build_track_adsr_lens_from_decl(decl, track_id),
    ))
}

/// Extracts [`TrackEqLens`], [`TrackFilterLens`], and [`TrackAdsrLens`] for `track_id` in a single declaration scan over `tokens`.
#[must_use]
pub fn extract_track_curves_with_tokens(
    source: &str,
    tokens: &[Token],
    track_id: &str,
) -> Option<(TrackEqLens, TrackFilterLens, TrackAdsrLens)> {
    let decl = locate_track_declaration(source, tokens, track_id)?;
    Some((
        eq::build_track_eq_lens_from_decl(&decl, track_id),
        filter_and_adsr::build_track_filter_lens_from_decl(&decl, track_id),
        filter_and_adsr::build_track_adsr_lens_from_decl(&decl, track_id),
    ))
}

/// Mutates arguments inside a [`CallSite`], updating existing named arguments (including EQ/filter aliases)
/// or appending newly specified parameters.
pub(super) fn rebuild_call_arguments(
    call: &CallSite,
    updates: &[(&str, String)],
) -> (usize, usize, String) {
    let mut updated_args = Vec::new();
    let mut handled_keys: Vec<String> = Vec::new();

    for arg in &call.args {
        if let Some(ref name) = arg.name
            && let Some((canon_k, new_val)) = updates.iter().find(|(k, _)| {
                k.eq_ignore_ascii_case(name)
                    || (*k == "res" && name.eq_ignore_ascii_case("resonance"))
                    || (*k == "low" && name.eq_ignore_ascii_case("low_gain"))
                    || (*k == "mid"
                        && (name.eq_ignore_ascii_case("mid_gain")
                            || name.eq_ignore_ascii_case("peak1_gain")
                            || name.eq_ignore_ascii_case("peak1")))
                    || (*k == "mid_freq" && name.eq_ignore_ascii_case("peak1_freq"))
                    || (*k == "mid_q"
                        && (name.eq_ignore_ascii_case("peak1_q") || name.eq_ignore_ascii_case("q")))
                    || (*k == "peak1_shape" && name.eq_ignore_ascii_case("mid_shape"))
                    || (*k == "high" && name.eq_ignore_ascii_case("high_gain"))
            })
        {
            updated_args.push(format!("{canon_k}: {new_val}"));
            handled_keys.push((*canon_k).to_ascii_lowercase());
            continue;
        }
        updated_args.push(arg.full_text.clone());
    }

    for (k, new_val) in updates {
        if !handled_keys.iter().any(|h| h.eq_ignore_ascii_case(k)) {
            updated_args.push(format!("{k}: {new_val}"));
        }
    }

    (
        call.open_paren_offset,
        call.close_paren_offset,
        updated_args.join(", "),
    )
}
