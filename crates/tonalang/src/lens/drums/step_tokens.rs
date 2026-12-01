//! Step-token, flam, inline Euclidean `x(k, n, rot)`, compact glyph, and modifier parsing
//! for Percussion Matrix patterns (`M39.8` / `M41.9`).

use alloc::vec::Vec;

use super::{DrumStepCell, DrumStepState};
use crate::{
    theory::generate_euclidean_rhythm,
    types::{Token, TokenType},
};

pub(super) type EuclidTriple = (usize, usize, Option<u32>);
pub(super) type ParsedDrumSteps = (Vec<DrumStepCell>, Option<EuclidTriple>);
type ParsedEuclidStep = (usize, Vec<DrumStepCell>, EuclidTriple);

const MAX_STEP_SUBDIVISION: u8 = 8;
const MAX_STEP_REPEAT: usize = 64;
const STEPS_PER_BAR_F64: f64 = 16.0;
const STEPS_PER_BEAT_F64: f64 = 4.0;
const PERCENT_DIVISOR: f32 = 100.0;
const TEN_POINT_VELOCITY_DIVISOR: f32 = 10.0;
const DEFAULT_QUESTION_PROBABILITY: f32 = 0.5;
const PROBABILITY_OVERRIDE_EPSILON: f32 = 0.01;
const MIN_CLAMPED_VELOCITY: f32 = 0.01;
const HIT_VELOCITY: f32 = 0.8;
const ACCENT_VELOCITY: f32 = 1.0;
const GHOST_VELOCITY: f32 = 0.35;
const NUMBER_HIT_VELOCITY: f32 = 0.85;

/// Parses `:N`, `:Nbar(s)`, `:Nbeat(s)`, `:N.bar(s)`, or `:N.beat(s)` colon repeat modifiers.
///
/// Returns `Some((next_idx, repeat_steps))` when `tokens[colon_idx]` is `:` followed by a numeric
/// step/beat/bar count, or `None` otherwise.
#[must_use]
pub(super) fn parse_colon_repeat_steps(
    tokens: &[Token],
    colon_idx: usize,
) -> Option<(usize, usize)> {
    if tokens.get(colon_idx)?.token_type != TokenType::Colon {
        return None;
    }
    let num_tok = tokens.get(colon_idx + 1)?;
    let val = num_tok.num_value?;
    let mut mult = match num_tok.unit.as_deref() {
        Some(u) if u.eq_ignore_ascii_case("bar") || u.eq_ignore_ascii_case("bars") => {
            STEPS_PER_BAR_F64
        }
        Some(u) if u.eq_ignore_ascii_case("beat") || u.eq_ignore_ascii_case("beats") => {
            STEPS_PER_BEAT_F64
        }
        _ => 1.0,
    };
    let mut next_idx = colon_idx + 2;
    if tokens
        .get(next_idx)
        .is_some_and(|t| t.token_type == TokenType::Dot)
        && let Some(u_tok) = tokens.get(next_idx + 1)
    {
        let u_low = u_tok.value.to_ascii_lowercase();
        if matches!(u_low.as_str(), "bar" | "bars") {
            mult = STEPS_PER_BAR_F64;
            next_idx += 2;
        } else if matches!(u_low.as_str(), "beat" | "beats") {
            mult = STEPS_PER_BEAT_F64;
            next_idx += 2;
        }
    }
    let repeat_steps = ((val * mult).round() as usize).clamp(1, MAX_STEP_REPEAT);
    Some((next_idx, repeat_steps))
}

#[must_use]
fn is_ordinal_unit(unit: &str) -> bool {
    matches!(
        unit.to_ascii_lowercase().as_str(),
        "st" | "nd" | "rd" | "th"
    )
}

#[must_use]
fn drum_glyph_state_vel(glyph: &str) -> Option<(DrumStepState, f32)> {
    match glyph {
        "x" => Some((DrumStepState::Hit, HIT_VELOCITY)),
        "X" => Some((DrumStepState::Accent, ACCENT_VELOCITY)),
        "o" => Some((DrumStepState::Ghost, GHOST_VELOCITY)),
        "_" | "~" | "rest" => Some((DrumStepState::Off, 0.0)),
        _ => None,
    }
}

pub(super) fn parse_drum_step_tokens(inner: &[Token]) -> ParsedDrumSteps {
    let mut cells = Vec::new();
    let mut euclid_triple = None;
    let mut idx = 0usize;

    while let Some(tok) = inner.get(idx) {
        if matches!(
            tok.token_type,
            TokenType::Comma | TokenType::BarLine | TokenType::PipeChar
        ) {
            idx += 1;
            continue;
        }

        if let Some((next_idx, flam_cell)) = try_parse_flam_group(inner, idx, cells.len()) {
            cells.push(flam_cell);
            idx = next_idx;
            continue;
        }

        if let Some((next_idx, new_cells, triple)) =
            try_parse_inline_euclid(inner, idx, cells.len())
        {
            euclid_triple = Some(triple);
            cells.extend(new_cells);
            idx = next_idx;
            continue;
        }

        if let Some(new_cells) = try_parse_compact_glyphs(tok, cells.len()) {
            cells.extend(new_cells);
            idx += 1;
            continue;
        }

        let (state, velocity) = match tok.token_type {
            TokenType::Dot | TokenType::Minus => (DrumStepState::Off, 0.0),
            TokenType::Ident => {
                let Some(pair) = drum_glyph_state_vel(tok.value.as_str()) else {
                    idx += 1;
                    continue;
                };
                pair
            }
            TokenType::Number => {
                if tok.num_value.is_some_and(|v| v > 0.0) {
                    (DrumStepState::Hit, NUMBER_HIT_VELOCITY)
                } else {
                    (DrumStepState::Off, 0.0)
                }
            }
            _ => {
                idx += 1;
                continue;
            }
        };
        idx += 1;

        let (next_idx, final_state, final_vel, subdivision, probability, repeat_steps) =
            parse_step_modifiers(inner, idx, state, velocity);
        idx = next_idx;

        for r_idx in 0..repeat_steps {
            let step_index = cells.len();
            let is_first = r_idx == 0;
            cells.push(DrumStepCell {
                step_index,
                state: if is_first {
                    final_state
                } else {
                    DrumStepState::Off
                },
                velocity: if is_first { final_vel } else { 0.0 },
                subdivision: if is_first { subdivision } else { 1 },
                probability: if is_first { probability } else { 1.0 },
                is_flam: false,
            });
        }
    }

    (cells, euclid_triple)
}

fn try_parse_flam_group(
    inner: &[Token],
    idx: usize,
    step_index: usize,
) -> Option<(usize, DrumStepCell)> {
    if inner.get(idx)?.token_type != TokenType::LBracket {
        return None;
    }
    let mut depth = 1usize;
    let mut close_idx = idx + 1;
    while let Some(cur) = inner.get(close_idx) {
        if depth == 0 {
            break;
        }
        match cur.token_type {
            TokenType::LBracket => depth += 1,
            TokenType::RBracket => depth -= 1,
            _ => {}
        }
        if depth > 0 {
            close_idx += 1;
        }
    }
    if depth != 0 {
        return None;
    }
    let group = inner.get(idx + 1..close_idx)?;
    let first = group.first()?;
    let (base_state, base_vel, inner_sub, inner_prob, is_flam) =
        if first.token_type == TokenType::Ident && first.value.as_str() == "o" {
            let mut g_idx = 1usize;
            if group
                .get(g_idx)
                .is_some_and(|t| t.token_type == TokenType::At)
                && group.get(g_idx + 1).is_some()
            {
                g_idx += 2;
            }
            if let Some(main_tok) = group.get(g_idx)
                && main_tok.token_type == TokenType::Ident
                && let Some((st, vel)) = drum_glyph_state_vel(main_tok.value.as_str())
                && st != DrumStepState::Off
            {
                let (after_mod, final_st, final_v, sub, prob, _) =
                    parse_step_modifiers(group, g_idx + 1, st, vel);
                if after_mod >= group.len() {
                    (final_st, final_v, sub, prob, true)
                } else {
                    parse_subdivision_group_summary(group)?
                }
            } else {
                parse_subdivision_group_summary(group)?
            }
        } else {
            parse_subdivision_group_summary(group)?
        };
    let (next_idx, final_state, final_vel, outer_sub, outer_prob, _) =
        parse_step_modifiers(inner, close_idx + 1, base_state, base_vel);
    let subdivision = outer_sub.max(inner_sub);
    let probability = if (outer_prob - 1.0).abs() > PROBABILITY_OVERRIDE_EPSILON {
        outer_prob
    } else {
        inner_prob
    };
    Some((
        next_idx,
        DrumStepCell {
            step_index,
            state: final_state,
            velocity: final_vel,
            subdivision,
            probability,
            is_flam,
        },
    ))
}

fn parse_subdivision_group_summary(group: &[Token]) -> Option<(DrumStepState, f32, u8, f32, bool)> {
    let mut best_state = DrumStepState::Off;
    let mut best_vel = 0.0f32;
    let mut hit_count = 0usize;
    let mut saw_glyph = false;
    let mut idx = 0usize;
    while let Some(tok) = group.get(idx) {
        if tok.token_type == TokenType::Ident
            && let Some((st, vel)) = drum_glyph_state_vel(tok.value.as_str())
        {
            saw_glyph = true;
            let (next_idx, eff_st, eff_vel, _, _, _) =
                parse_step_modifiers(group, idx + 1, st, vel);
            if eff_st != DrumStepState::Off {
                hit_count += 1;
                if eff_vel > best_vel {
                    best_vel = eff_vel;
                    best_state = eff_st;
                }
            }
            idx = next_idx;
            continue;
        }
        idx += 1;
    }
    if !saw_glyph {
        return None;
    }
    let sub = (hit_count.clamp(1, usize::from(MAX_STEP_SUBDIVISION))) as u8;
    Some((best_state, best_vel, sub, 1.0, false))
}

fn try_parse_inline_euclid(
    inner: &[Token],
    idx: usize,
    start_step_index: usize,
) -> Option<ParsedEuclidStep> {
    let tok = inner.get(idx)?;
    if tok.token_type != TokenType::Ident
        || matches!(tok.value.as_str(), "_" | "~" | "rest")
        || !inner
            .get(idx + 1)
            .is_some_and(|t| t.token_type == TokenType::LParen)
    {
        return None;
    }

    let after_ident = inner.get(idx + 1..)?;
    let rparen_rel = after_ident
        .iter()
        .position(|t| t.token_type == TokenType::RParen)?;
    let arg_tokens = inner.get(idx + 2..idx + 1 + rparen_rel)?;
    if !arg_tokens.iter().any(|t| t.token_type == TokenType::Comma)
        || arg_tokens.iter().any(|t| {
            !matches!(
                t.token_type,
                TokenType::Number | TokenType::Comma | TokenType::Minus | TokenType::Plus
            )
        })
    {
        return None;
    }
    let mut nums = Vec::new();
    let mut a_idx = 0usize;
    while let Some(arg_tok) = arg_tokens.get(a_idx) {
        match arg_tok.token_type {
            TokenType::Comma | TokenType::Plus => a_idx += 1,
            TokenType::Minus => {
                let val = arg_tokens.get(a_idx + 1).and_then(|t| t.num_value)?;
                nums.push(-val);
                a_idx += 2;
            }
            TokenType::Number => {
                if let Some(val) = arg_tok.num_value {
                    nums.push(val);
                }
                a_idx += 1;
            }
            _ => return None,
        }
    }
    if !(2..=3).contains(&nums.len()) {
        return None;
    }
    let (&raw_hits, &raw_steps) = (nums.first()?, nums.get(1)?);

    let steps = (raw_steps.round().clamp(1.0, MAX_STEP_REPEAT as f64) as usize).max(1);
    let hits = (raw_hits.round().max(0.0) as usize).min(steps);
    let rot_opt = nums
        .get(2)
        .map(|&r| (r.round() as isize).rem_euclid(steps as isize) as usize);
    let mut rhythm = generate_euclidean_rhythm(hits, steps);
    if let Some(rot) = rot_opt
        && rot > 0
        && !rhythm.is_empty()
    {
        let r_len = rhythm.len();
        rhythm.rotate_right(rot % r_len);
    }
    let (base_hit_state, base_hit_vel) = match tok.value.as_str() {
        "X" => (DrumStepState::Accent, ACCENT_VELOCITY),
        "o" => (DrumStepState::Ghost, GHOST_VELOCITY),
        _ => (DrumStepState::Hit, HIT_VELOCITY),
    };
    let (after_mods, hit_state, hit_vel, subdivision, probability, _) =
        parse_step_modifiers(inner, idx + 2 + rparen_rel, base_hit_state, base_hit_vel);
    let cells = rhythm
        .into_iter()
        .enumerate()
        .map(|(i, active)| DrumStepCell {
            step_index: start_step_index + i,
            state: if active {
                hit_state
            } else {
                DrumStepState::Off
            },
            velocity: if active { hit_vel } else { 0.0 },
            subdivision: if active { subdivision } else { 1 },
            probability: if active { probability } else { 1.0 },
            is_flam: false,
        })
        .collect();
    Some((after_mods, cells, (hits, steps, rot_opt.map(|r| r as u32))))
}

fn try_parse_compact_glyphs(tok: &Token, start_step_index: usize) -> Option<Vec<DrumStepCell>> {
    if tok.token_type != TokenType::Ident
        || tok.value.len() <= 1
        || !tok
            .value
            .chars()
            .all(|c| matches!(c, 'x' | 'X' | 'o' | '_'))
    {
        return None;
    }
    Some(
        tok.value
            .chars()
            .enumerate()
            .map(|(i, ch)| {
                let (state, velocity) = match ch {
                    'X' => (DrumStepState::Accent, ACCENT_VELOCITY),
                    'x' => (DrumStepState::Hit, HIT_VELOCITY),
                    'o' => (DrumStepState::Ghost, GHOST_VELOCITY),
                    _ => (DrumStepState::Off, 0.0),
                };
                DrumStepCell {
                    step_index: start_step_index + i,
                    state,
                    velocity,
                    subdivision: 1,
                    probability: 1.0,
                    is_flam: false,
                }
            })
            .collect(),
    )
}

fn parse_step_modifiers(
    inner: &[Token],
    mut idx: usize,
    mut state: DrumStepState,
    mut velocity: f32,
) -> (usize, DrumStepState, f32, u8, f32, usize) {
    let (mut subdivision, mut probability, mut repeat_steps) = (1u8, 1.0f32, 1usize);

    while let Some(cur_tok) = inner.get(idx) {
        match cur_tok.token_type {
            TokenType::Colon => {
                if let Some((next_idx, steps)) = parse_colon_repeat_steps(inner, idx) {
                    repeat_steps = steps;
                    idx = next_idx;
                } else {
                    break;
                }
            }
            TokenType::Star => {
                if let Some(num_tok) = inner.get(idx + 1)
                    && let Some(val) = num_tok.num_value
                {
                    let sub = (val.round() as u8).clamp(1, MAX_STEP_SUBDIVISION);
                    subdivision = sub;
                    if state == DrumStepState::Hit {
                        if sub == 2 {
                            state = DrumStepState::Roll2;
                        } else if sub >= 4 {
                            state = DrumStepState::Roll4;
                        }
                    }
                    idx += 2;
                } else {
                    break;
                }
            }
            TokenType::At => {
                if let Some(num_tok) = inner.get(idx + 1)
                    && let Some(val) = num_tok.num_value
                {
                    let mut v = val as f32;
                    if inner
                        .get(idx + 2)
                        .is_some_and(|t| t.token_type == TokenType::Percent)
                    {
                        v /= PERCENT_DIVISOR;
                        idx += 3;
                    } else {
                        if v > 1.0 && v <= TEN_POINT_VELOCITY_DIVISOR {
                            v /= TEN_POINT_VELOCITY_DIVISOR;
                        } else if v > TEN_POINT_VELOCITY_DIVISOR {
                            v /= PERCENT_DIVISOR;
                        }
                        idx += 2;
                    }
                    velocity = v.clamp(MIN_CLAMPED_VELOCITY, 1.0);
                } else {
                    break;
                }
            }
            TokenType::Question => {
                if inner
                    .get(idx + 1)
                    .is_some_and(|t| t.token_type == TokenType::Exclamation)
                {
                    idx += 2;
                    if inner.get(idx).is_some_and(|t| {
                        matches!(t.token_type, TokenType::Ident | TokenType::Number)
                    }) {
                        idx += 1;
                    }
                } else if let Some(num_tok) = inner.get(idx + 1)
                    && let Some(val) = num_tok.num_value
                {
                    if num_tok.unit.as_deref().is_some_and(is_ordinal_unit) {
                        idx += 2;
                    } else if inner
                        .get(idx + 2)
                        .is_some_and(|t| t.token_type == TokenType::Slash)
                        && inner
                            .get(idx + 3)
                            .is_some_and(|t| t.token_type == TokenType::Number)
                    {
                        idx += 4;
                    } else {
                        let mut p = val as f32;
                        if inner
                            .get(idx + 2)
                            .is_some_and(|t| t.token_type == TokenType::Percent)
                        {
                            p /= PERCENT_DIVISOR;
                            idx += 3;
                        } else {
                            if p > 1.0 {
                                p /= PERCENT_DIVISOR;
                            }
                            idx += 2;
                        }
                        probability = p.clamp(0.0, 1.0);
                    }
                } else if inner
                    .get(idx + 1)
                    .is_some_and(|t| t.token_type == TokenType::Ident)
                {
                    idx += 2;
                } else {
                    probability = DEFAULT_QUESTION_PROBABILITY;
                    idx += 1;
                }
            }
            TokenType::LParen => {
                let mut depth = 1usize;
                idx += 1;
                while let Some(tok) = inner.get(idx) {
                    if depth == 0 {
                        break;
                    }
                    if tok.token_type == TokenType::LParen {
                        depth += 1;
                    } else if tok.token_type == TokenType::RParen {
                        depth -= 1;
                    }
                    idx += 1;
                }
            }
            _ => break,
        }
    }

    (idx, state, velocity, subdivision, probability, repeat_steps)
}
