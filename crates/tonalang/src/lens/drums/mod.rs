//! Bi-Directional Percussion Step Matrix & Euclidean Mutator (`VS.1.3`).
//!
//! Extracts all drum/percussion pattern calls (`.step([...])`, `.four`, `.4`, `.2_4`, `.8`, `.16`,
//! `.on(2, 4)`, `.backbeat`, `.offbeat`, `.off`, `.euclid(hits, steps)`, and bare `kick [...] * N`)
//! into 16/32-step [`DrumPatternLens`] grids and performs surgical byte-span edits for step toggles,
//! accents, ghost notes, rolls, velocities, and Euclidean rhythm parameters.

pub mod drum_rack;
mod mutations;
mod pad_mute_solo;
mod step_tokens;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

pub use self::{drum_rack::*, mutations::*, pad_mute_solo::set_drum_rack_pad_mute_solo};
use super::{
    ByteSpan, SurgicalEditResult, apply_surgical_replacement, values::format_clean_number,
};
use crate::{
    lexer::Lexer,
    theory::{generate_euclidean_rhythm, is_chord_symbol, parse_note},
    types::{Token, TokenType},
};

/// Maximum supported drum pattern steps (`8 bars * 16 steps/bar = 128`).
pub const MAX_DRUM_PATTERN_STEPS: usize = 128;

/// State of a single step cell in the Percussion Matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrumStepState {
    /// Silence (`.` or `_`).
    Off,
    /// Standard hit (`x`, default velocity `0.8`).
    Hit,
    /// Accented hit (`X`, default velocity `1.0`).
    Accent,
    /// Ghost hit (`o`, default velocity `0.35`).
    Ghost,
    /// Double-hit roll (`x*2`).
    Roll2,
    /// Quad-hit roll (`x*4`).
    Roll4,
}

/// A single step cell inside a [`DrumPatternLens`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumStepCell {
    /// 0-indexed step position.
    pub step_index: usize,
    /// Hit articulation state.
    pub state: DrumStepState,
    /// Step velocity (`0.0..=1.0`).
    pub velocity: f32,
    /// Ratchet subdivision count (`1`, `2`, `4`).
    pub subdivision: u8,
    /// Trigger probability (`0.0..=1.0`).
    pub probability: f32,
    /// True when this step carries a grace-note flam (`[o@0.4 x]` / `[o X]`).
    #[serde(default)]
    pub is_flam: bool,
}

/// Direct-AST projection of a drum/percussion pattern call in `.tona` source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumPatternLens {
    /// 0-indexed drum pattern index across the document.
    pub pattern_index: usize,
    /// Target drum voice variable name (`"kick"`, `"snare"`, `"hats"`, `"clap"`).
    pub instrument_id: String,
    /// Pattern method name (`"step"`, `"four"`, `"2_4"`, `"8"`, `"16"`, `"backbeat"`, `"offbeat"`, `"euclid"`, `"bare"`).
    pub method_name: String,
    /// Enclosing section name (or `"global"`).
    pub section_name: String,
    /// Optional Euclidean `hits` count when `method_name == "euclid"` or inline `x(k, n)`.
    pub euclidean_hits: Option<usize>,
    /// Optional Euclidean `steps` count when `method_name == "euclid"` or inline `x(k, n)`.
    pub euclidean_steps: Option<usize>,
    /// Optional Euclidean `rotation` count when `method_name == "euclid"` or inline `x(k, n, rot)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub euclidean_rotation: Option<u32>,
    /// Optional per-pattern swing amount (`0.0..=1.0`, from trailing `.swing(amt)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swing: Option<f32>,
    /// Optional active groove template tag (e.g. `"#vintage_swing"`, from script `groove:` or `.groove(...)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groove: Option<String>,
    /// Exact byte span of `.method(...)` or `[...] * N` in source.
    pub call_span: ByteSpan,
    /// Step cells (16..=128 steps across 1..=8 bars, or `euclidean_steps` for Euclidean patterns).
    pub cells: Vec<DrumStepCell>,
}

const DRUM_METHODS: &[&str] = &[
    "step",
    "four",
    "4",
    "four_on_floor",
    "four_on_the_floor",
    "backbeat",
    "2_4",
    "on",
    "8",
    "8ths",
    "16",
    "16ths",
    "offbeat",
    "offbeats",
    "off",
    "euclid",
    "play",
];

fn is_drum_method(name: &str) -> bool {
    DRUM_METHODS.iter().any(|m| m.eq_ignore_ascii_case(name))
}

fn is_bare_drum_track_ident(tok: &Token) -> bool {
    if tok.token_type != TokenType::Ident {
        return false;
    }
    let lower = tok.value.to_ascii_lowercase();
    !crate::lexer::constants::GLOBAL_SETTING_KEYWORDS
        .iter()
        .any(|k| k.eq_ignore_ascii_case(&lower))
        && !crate::lexer::constants::SECTION_KEYWORDS
            .iter()
            .any(|k| k.eq_ignore_ascii_case(&lower))
        && !matches!(
            lower.as_str(),
            "let"
                | "const"
                | "synth"
                | "effect"
                | "filter"
                | "sample"
                | "mod"
                | "plugin"
                | "fn"
                | "arrange"
        )
}

fn extract_script_groove_tag(source: &str) -> Option<String> {
    for line in source.lines() {
        let t = line.trim_start();
        if let Some(rest) = t
            .strip_prefix("groove:")
            .or_else(|| t.strip_prefix("groove "))
        {
            let tag = rest
                .split("//")
                .next()
                .map_or("", str::trim)
                .split_whitespace()
                .next()
                .unwrap_or("");
            if let Some(norm) = drum_rack::normalize_groove_tag(tag) {
                return Some(norm.to_string());
            }
        }
    }
    None
}

fn extract_trailing_swing_and_groove(
    tokens: &[Token],
    end_idx: usize,
    script_groove: Option<&str>,
) -> (Option<f32>, Option<String>) {
    let base_line = tokens.get(end_idx).map_or(0, |t| t.start.line);
    let mut swing: Option<f32> = None;
    let mut groove: Option<String> = script_groove.map(ToString::to_string);
    let mut k = end_idx + 1;
    while let Some(tok) = tokens.get(k) {
        if tok.token_type == TokenType::Eof || tok.start.line > base_line {
            break;
        }
        if tok.token_type == TokenType::Dot
            && let Some(method_tok) = tokens.get(k + 1)
            && tokens
                .get(k + 2)
                .is_some_and(|p| p.token_type == TokenType::LParen)
        {
            if method_tok.value.eq_ignore_ascii_case("swing")
                && let Some(val_tok) = tokens.get(k + 3)
                && let Some(v) = val_tok.num_value
            {
                swing = Some((v as f32).clamp(0.0, 1.0));
            } else if method_tok.value.eq_ignore_ascii_case("groove")
                && let Some(tag_tok) = tokens.get(k + 3)
                && let Some(norm) = drum_rack::normalize_groove_tag(&tag_tok.value)
            {
                groove = Some(norm.to_string());
            }
        }
        k += 1;
    }
    (swing, groove)
}

/// Extracts all drum/percussion pattern lenses from `.tona` source and token stream.
#[must_use]
pub fn extract_drum_patterns(source: &str, tokens: &[Token]) -> Vec<DrumPatternLens> {
    let (_, instruments) = super::arrangement_and_fx::extract_sections_and_routing(source, tokens);
    extract_drum_patterns_with_instruments(source, tokens, &instruments, 0)
}

/// Extracts drum/percussion pattern lenses using pre-resolved `instruments` and a starting `base_pattern_index` (`M40.8`).
#[must_use]
pub(crate) fn extract_drum_patterns_with_instruments(
    source: &str,
    tokens: &[Token],
    instruments: &[super::arrangement_and_fx::InstrumentRoutingLens],
    base_pattern_index: usize,
) -> Vec<DrumPatternLens> {
    let script_groove = extract_script_groove_tag(source);
    let sampler_tracks: alloc::collections::BTreeSet<String> = instruments
        .iter()
        .filter(|inst| {
            inst.module_type.eq_ignore_ascii_case("Sampler")
                || inst.module_type.eq_ignore_ascii_case("Sample")
        })
        .map(|inst| inst.instrument_id.to_ascii_lowercase())
        .collect();
    let declared_non_drum_tracks: alloc::collections::BTreeSet<String> = instruments
        .iter()
        .filter(|inst| {
            let m = inst
                .module_type
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect::<String>();
            !matches!(
                m.as_str(),
                "drum"
                    | "drummachine"
                    | "drumrack"
                    | "drumsynth"
                    | "kicksynth"
                    | "snaresynth"
                    | "hihatsynth"
                    | "clapsynth"
            )
        })
        .map(|inst| inst.instrument_id.to_ascii_lowercase())
        .collect();
    let mut patterns = Vec::new();
    let mut current_section = "global".to_string();
    let mut i = 0usize;

    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }

        // Track current section name (`section #drop`, `#drop 16.bars {`, `drop(16.bars) {`)
        if tok.token_type == TokenType::Section
            || crate::lexer::constants::SECTION_NAME_KEYWORDS
                .iter()
                .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
        {
            if crate::lexer::constants::SECTION_NAME_KEYWORDS
                .iter()
                .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
            {
                current_section = tok.value.to_string();
            } else if let Some(name_tok) = tokens.get(i + 1)
                && matches!(
                    name_tok.token_type,
                    TokenType::String | TokenType::SymbolTag | TokenType::Ident
                )
            {
                current_section = name_tok.value.trim_start_matches('#').to_string();
            }
        } else if tok.token_type == TokenType::SymbolTag
            && tokens.get(i + 1).is_some_and(|next| {
                matches!(
                    next.token_type,
                    TokenType::LParen | TokenType::LBrace | TokenType::Number
                ) && next.start.line == tok.start.line
            })
        {
            current_section = tok.value.trim_start_matches('#').to_string();
        }

        if let Some((next_i, pat)) = try_extract_dot_method_drum(
            tokens,
            i,
            &current_section,
            base_pattern_index + patterns.len(),
            script_groove.as_deref(),
        ) {
            if !sampler_tracks.contains(&pat.instrument_id.to_ascii_lowercase())
                || pat.euclidean_hits.is_some()
            {
                patterns.push(pat);
            }
            i = next_i;
            continue;
        }

        if let Some((next_i, pat)) = try_extract_bare_bracket_drum(
            tokens,
            i,
            &current_section,
            base_pattern_index + patterns.len(),
            script_groove.as_deref(),
        ) {
            let lower_id = pat.instrument_id.to_ascii_lowercase();
            let is_all_off_non_drum = declared_non_drum_tracks.contains(&lower_id)
                && pat.euclidean_hits.is_none()
                && pat
                    .cells
                    .iter()
                    .all(|c| c.state == super::DrumStepState::Off);
            if !sampler_tracks.contains(&lower_id) && !is_all_off_non_drum {
                patterns.push(pat);
            }
            i = next_i;
            continue;
        }

        i += 1;
    }

    patterns
}

fn try_extract_dot_method_drum(
    tokens: &[Token],
    i: usize,
    current_section: &str,
    pattern_index: usize,
    script_groove: Option<&str>,
) -> Option<(usize, DrumPatternLens)> {
    let tok = &tokens[i];
    if tok.token_type != TokenType::Dot || i < 1 {
        return None;
    }
    let method_tok = tokens.get(i + 1)?;
    let (method_name, arg_start_idx) = if method_tok.token_type == TokenType::Number
        && method_tok.value == "2"
        && tokens
            .get(i + 2)
            .is_some_and(|t| t.token_type == TokenType::Ident && t.value == "_4")
    {
        ("2_4".to_string(), i + 3)
    } else {
        (method_tok.value.to_string(), i + 2)
    };

    if !is_drum_method(&method_name) {
        return None;
    }
    let instrument_id = tokens[i - 1].value.to_string();
    let lower_method = method_name.to_ascii_lowercase();

    let (call_end_idx, cells, euclid_triple) =
        parse_drum_method_invocation(tokens, arg_start_idx, &lower_method)?;
    let end_tok = &tokens[call_end_idx];
    let (swing, groove) = extract_trailing_swing_and_groove(tokens, call_end_idx, script_groove);
    Some((
        call_end_idx + 1,
        DrumPatternLens {
            pattern_index,
            instrument_id,
            method_name,
            section_name: current_section.to_string(),
            euclidean_hits: euclid_triple.map(|(h, _, _)| h),
            euclidean_steps: euclid_triple.map(|(_, s, _)| s),
            euclidean_rotation: euclid_triple.and_then(|(_, _, r)| r),
            swing,
            groove,
            call_span: ByteSpan {
                start_byte: tok.start.offset,
                end_byte: end_tok.end.offset,
                line: tok.start.line,
                column: tok.start.column,
            },
            cells,
        },
    ))
}

fn try_extract_bare_bracket_drum(
    tokens: &[Token],
    i: usize,
    current_section: &str,
    pattern_index: usize,
    script_groove: Option<&str>,
) -> Option<(usize, DrumPatternLens)> {
    let tok = &tokens[i];
    if !is_bare_drum_track_ident(tok)
        || !tokens.get(i + 1).is_some_and(|next| {
            next.token_type == TokenType::LBracket && next.start.line == tok.start.line
        })
        || (i > 0
            && matches!(
                tokens[i - 1].token_type,
                TokenType::Colon | TokenType::Assign
            ))
    {
        return None;
    }
    let instrument_id = if i >= 2
        && tokens[i - 1].token_type == TokenType::Dot
        && tokens[i - 2].token_type == TokenType::Ident
    {
        format!("{}.{}", tokens[i - 2].value, tok.value)
    } else if i > 0 && tokens[i - 1].token_type == TokenType::Dot {
        return None;
    } else {
        tok.value.to_string()
    };

    let (call_end_idx, cells, euclid_triple) = parse_drum_method_invocation(tokens, i + 1, "play")?;
    let (start_tok, end_tok) = (&tokens[i + 1], &tokens[call_end_idx]);
    let (swing, groove) = extract_trailing_swing_and_groove(tokens, call_end_idx, script_groove);
    Some((
        call_end_idx + 1,
        DrumPatternLens {
            pattern_index,
            instrument_id,
            method_name: "bare".to_string(),
            section_name: current_section.to_string(),
            euclidean_hits: euclid_triple.map(|(h, _, _)| h),
            euclidean_steps: euclid_triple.map(|(_, s, _)| s),
            euclidean_rotation: euclid_triple.and_then(|(_, _, r)| r),
            swing,
            groove,
            call_span: ByteSpan {
                start_byte: start_tok.start.offset,
                end_byte: end_tok.end.offset,
                line: start_tok.start.line,
                column: start_tok.start.column,
            },
            cells,
        },
    ))
}

type DrumInvocationParseResult = (usize, Vec<DrumStepCell>, Option<step_tokens::EuclidTriple>);

fn parse_drum_method_invocation(
    tokens: &[Token],
    arg_start_idx: usize,
    lower_method: &str,
) -> Option<DrumInvocationParseResult> {
    if let Some(res) = parse_drum_preset_rhythm(tokens, arg_start_idx, lower_method) {
        return Some(res);
    }
    if lower_method == "euclid" {
        return parse_drum_euclid_invocation(tokens, arg_start_idx);
    }
    if lower_method == "step" || lower_method == "play" {
        return parse_drum_step_invocation(tokens, arg_start_idx, lower_method);
    }
    None
}

fn parse_drum_preset_rhythm(
    tokens: &[Token],
    arg_start_idx: usize,
    lower_method: &str,
) -> Option<DrumInvocationParseResult> {
    let end_idx = find_closing_paren_or_self(tokens, arg_start_idx)?;
    let make_step = |step_index, state, velocity| DrumStepCell {
        step_index,
        state,
        velocity,
        subdivision: 1,
        probability: 1.0,
        is_flam: false,
    };
    let cells: Vec<DrumStepCell> = match lower_method {
        "four" | "4" | "four_on_floor" | "four_on_the_floor" => (0..16)
            .map(|idx| {
                if idx % 4 == 0 {
                    make_step(idx, DrumStepState::Hit, 0.9)
                } else {
                    make_step(idx, DrumStepState::Off, 0.0)
                }
            })
            .collect(),
        "backbeat" | "2_4" | "on" => (0..16)
            .map(|idx| {
                if idx == 4 || idx == 12 {
                    make_step(idx, DrumStepState::Accent, 0.95)
                } else {
                    make_step(idx, DrumStepState::Off, 0.0)
                }
            })
            .collect(),
        "offbeat" | "offbeats" | "off" => (0..16)
            .map(|idx| {
                if idx % 4 == 2 {
                    make_step(idx, DrumStepState::Hit, 0.8)
                } else {
                    make_step(idx, DrumStepState::Off, 0.0)
                }
            })
            .collect(),
        "8" | "8ths" => (0..16)
            .map(|idx| {
                if idx % 2 == 0 {
                    make_step(idx, DrumStepState::Hit, 0.8)
                } else {
                    make_step(idx, DrumStepState::Off, 0.0)
                }
            })
            .collect(),
        "16" | "16ths" => (0..16)
            .map(|idx| {
                make_step(
                    idx,
                    DrumStepState::Hit,
                    if idx % 4 == 0 { 0.88 } else { 0.72 },
                )
            })
            .collect(),
        _ => return None,
    };
    Some((end_idx, cells, None))
}

fn parse_drum_euclid_invocation(
    tokens: &[Token],
    arg_start_idx: usize,
) -> Option<DrumInvocationParseResult> {
    if tokens.get(arg_start_idx)?.token_type != TokenType::LParen {
        return None;
    }
    let end_idx = find_closing_paren_or_self(tokens, arg_start_idx)?;
    let inner = &tokens[arg_start_idx + 1..end_idx];
    let mut nums = inner.iter().filter_map(|t| t.num_value);
    let raw_hits = nums.next().unwrap_or(3.0);
    let steps = (nums.next().unwrap_or(8.0).round().max(1.0) as usize).clamp(1, 64);
    let hits = (raw_hits.round().max(0.0) as usize).min(steps);
    let rot_steps = nums.next().map_or(0usize, |r| {
        (r.round() as isize).rem_euclid(steps as isize) as usize
    });
    let mut rhythm = generate_euclidean_rhythm(hits, steps);
    if rot_steps > 0 && !rhythm.is_empty() {
        let r_len = rhythm.len();
        rhythm.rotate_right(rot_steps % r_len);
    }
    let cells = rhythm
        .into_iter()
        .enumerate()
        .map(|(idx, hit)| DrumStepCell {
            step_index: idx,
            state: if hit {
                DrumStepState::Hit
            } else {
                DrumStepState::Off
            },
            velocity: if hit { 0.85 } else { 0.0 },
            subdivision: 1,
            probability: 1.0,
            is_flam: false,
        })
        .collect();
    let rot_u32 = rot_steps.min(64) as u32;
    Some((end_idx, cells, Some((hits, steps, Some(rot_u32)))))
}

fn parse_drum_step_invocation(
    tokens: &[Token],
    arg_start_idx: usize,
    lower_method: &str,
) -> Option<DrumInvocationParseResult> {
    let has_paren = tokens
        .get(arg_start_idx)
        .is_some_and(|t| t.token_type == TokenType::LParen);
    let lbracket_idx = if has_paren {
        arg_start_idx + 1
    } else {
        arg_start_idx
    };
    let pattern_vars = super::pattern_vars::collect_pattern_var_ranges(tokens);
    let first_tok = tokens.get(lbracket_idx)?;
    let (raw_inner, rbracket_idx) = if first_tok.token_type == TokenType::LBracket {
        let mut r_idx = lbracket_idx + 1;
        let mut depth = 1usize;
        while r_idx < tokens.len() {
            match tokens[r_idx].token_type {
                TokenType::LBracket => depth += 1,
                TokenType::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                TokenType::Eof => return None,
                _ => {}
            }
            r_idx += 1;
        }
        if r_idx >= tokens.len() {
            return None;
        }
        (&tokens[lbracket_idx + 1..r_idx], r_idx)
    } else if has_paren
        && first_tok.token_type == TokenType::Ident
        && pattern_vars.contains_key(first_tok.value.as_str())
    {
        (&tokens[lbracket_idx..=lbracket_idx], lbracket_idx)
    } else {
        return None;
    };

    let expanded = super::pattern_vars::expand_pattern_var_tokens(tokens, raw_inner, &pattern_vars);
    let inner = super::pattern_vars::flatten_expanded_tokens(&expanded);
    if lower_method == "play" && is_melodic_bracket(&inner) {
        return None;
    }

    let (mut cells, inline_euclid) = step_tokens::parse_drum_step_tokens(&inner);
    if cells.is_empty() {
        return None;
    }

    let mut call_end = if has_paren {
        find_closing_paren_or_self(tokens, arg_start_idx).unwrap_or(rbracket_idx)
    } else {
        rbracket_idx
    };

    // Check for trailing `* N` pattern repeat (`kick [x _ _ _] * 4`) up to 128 steps (8 bars)
    if !has_paren
        && tokens
            .get(call_end + 1)
            .is_some_and(|t| t.token_type == TokenType::Star)
        && let Some(mult_tok) = tokens.get(call_end + 2)
        && let Some(mult_val) = mult_tok.num_value
    {
        let repeat_count = (mult_val.round() as usize).clamp(1, 8);
        if repeat_count > 1 && cells.len() * repeat_count <= MAX_DRUM_PATTERN_STEPS {
            let base = cells.clone();
            cells.clear();
            for _ in 0..repeat_count {
                for item in &base {
                    let step_index = cells.len();
                    cells.push(DrumStepCell {
                        step_index,
                        state: item.state,
                        velocity: item.velocity,
                        subdivision: item.subdivision,
                        probability: item.probability,
                        is_flam: item.is_flam,
                    });
                }
            }
        }
        call_end += 2;
    }

    Some((call_end, cells, inline_euclid))
}

fn is_melodic_bracket(inner: &[Token]) -> bool {
    inner.iter().any(|t| {
        t.token_type == TokenType::Note
            || t.token_type == TokenType::RomanNum
            || t.token_type == TokenType::PipeRev
            || (t.token_type == TokenType::Ident
                && (parse_note(&t.value).is_some()
                    || is_chord_symbol(&t.value)
                    || ((t.value.starts_with('b') || t.value.starts_with('#'))
                        && t.value[1..]
                            .parse::<usize>()
                            .is_ok_and(|d| (1..=14).contains(&d)))))
    })
}

fn find_closing_paren_or_self(tokens: &[Token], start_idx: usize) -> Option<usize> {
    if tokens.get(start_idx)?.token_type != TokenType::LParen {
        return Some(start_idx.saturating_sub(1));
    }
    let mut depth = 1usize;
    let mut idx = start_idx + 1;
    while idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LParen => depth += 1,
            TokenType::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            TokenType::Eof => break,
            _ => {}
        }
        idx += 1;
    }
    None
}
