//! Top-level pattern variable (`ident = [...]`) resolution for `TonaDocumentLens`
//! (`piano_roll` and `drums`).

use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
};

use super::piano_roll::{PianoRollStep, format_midi_for_key};
use crate::{
    theory::midi_to_freq,
    types::{Token, TokenType},
};

/// Collects top-level `<ident> = [ ... ]` pattern definitions mapping `ident -> (lbracket_idx, rbracket_idx)`.
#[must_use]
pub fn collect_pattern_var_ranges(tokens: &[Token]) -> BTreeMap<String, (usize, usize)> {
    let mut map = BTreeMap::new();
    let mut i = 0usize;
    let mut brace_depth = 0usize;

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

        if brace_depth == 0
            && tok.token_type == TokenType::Ident
            && tokens
                .get(i + 1)
                .is_some_and(|t| t.token_type == TokenType::Assign)
            && tokens
                .get(i + 2)
                .is_some_and(|t| t.token_type == TokenType::LBracket)
        {
            let lbracket = i + 2;
            let mut depth = 1usize;
            let mut rbracket = lbracket + 1;
            while rbracket < tokens.len() {
                match tokens[rbracket].token_type {
                    TokenType::LBracket => depth += 1,
                    TokenType::RBracket => {
                        depth -= 1;
                        if depth == 0 {
                            map.insert(tok.value.to_string(), (lbracket, rbracket));
                            break;
                        }
                    }
                    TokenType::Eof => break,
                    _ => {}
                }
                rbracket += 1;
            }
            i = rbracket + 1;
            continue;
        }

        i += 1;
    }

    map
}

/// Maximum recursion depth when expanding nested pattern variable definitions.
const MAX_PATTERN_VAR_DEPTH: usize = 8;
/// Semitones per octave.
const SEMITONES_PER_OCTAVE: i32 = 12;

fn parse_optional_transpose_tokens(slice: &[Token]) -> (usize, i32) {
    if slice.len() >= 2
        && matches!(slice[0].token_type, TokenType::Plus | TokenType::Minus)
        && let Some(num) = slice[1].num_value
    {
        let sign = if slice[0].token_type == TokenType::Minus {
            -1
        } else {
            1
        };
        let is_octave = slice.get(2).is_some_and(|t| t.token_type == TokenType::Dot)
            && slice
                .get(3)
                .is_some_and(|u| u.value.to_ascii_lowercase().starts_with("octave"));
        let consumed = if slice.get(2).is_some_and(|t| t.token_type == TokenType::Dot)
            && slice.get(3).is_some()
        {
            4
        } else {
            2
        };
        let semitones = if is_octave {
            (num.round() as i32) * SEMITONES_PER_OCTAVE * sign
        } else {
            (num.round() as i32) * sign
        };
        (consumed, semitones)
    } else {
        (0, 0)
    }
}

/// Resolves `inner_tokens` inside `[...]` if it references a top-level pattern variable.
///
/// Handles (`[arp_line]`, `[sub_line + 1.octave]`, `[(sub_line + 1.octave)@0.8]`, `[kick_two_step]`),
/// returning `(resolved_tokens, semitone_offset)`.
#[must_use]
pub fn resolve_pattern_var_tokens<'a>(
    tokens: &'a [Token],
    inner_tokens: &'a [Token],
    pattern_vars: &BTreeMap<String, (usize, usize)>,
) -> (&'a [Token], i32) {
    let trimmed = if inner_tokens
        .first()
        .is_some_and(|t| t.token_type == TokenType::LParen)
        && inner_tokens.len() >= 2
    {
        &inner_tokens[1..]
    } else {
        inner_tokens
    };
    let Some(first) = trimmed.first() else {
        return (inner_tokens, 0);
    };
    if first.token_type != TokenType::Ident {
        return (inner_tokens, 0);
    }
    let Some(&(def_l, def_r)) = pattern_vars.get(first.value.as_str()) else {
        return (inner_tokens, 0);
    };
    if def_l + 1 > def_r || def_r > tokens.len() {
        return (inner_tokens, 0);
    }

    let resolved_slice = &tokens[def_l + 1..def_r];
    if resolved_slice
        .iter()
        .any(|t| t.token_type == TokenType::Ident && pattern_vars.contains_key(t.value.as_str()))
    {
        return (inner_tokens, 0);
    }

    if trimmed.len() == 1
        || trimmed
            .get(1)
            .is_some_and(|t| matches!(t.token_type, TokenType::At | TokenType::RParen))
    {
        return (resolved_slice, 0);
    }

    let (consumed, semitones) = parse_optional_transpose_tokens(&trimmed[1..]);
    if consumed > 0 {
        return (resolved_slice, semitones);
    }

    (inner_tokens, 0)
}

/// Expands single or concatenated pattern variable references inside `inner_tokens`.
///
/// Expands e.g. `[a1  a1  a3  a4a]` or `[theme_a_lo  (theme_a_lo + 1.octave)]` into a flat
/// sequence of `(Token, semitone_offset)` pairs.
#[must_use]
pub fn expand_pattern_var_tokens(
    tokens: &[Token],
    inner_tokens: &[Token],
    pattern_vars: &BTreeMap<String, (usize, usize)>,
) -> alloc::vec::Vec<(Token, i32)> {
    let (single_resolved, single_semitones) =
        resolve_pattern_var_tokens(tokens, inner_tokens, pattern_vars);
    if !core::ptr::eq(single_resolved.as_ptr(), inner_tokens.as_ptr())
        || single_resolved.len() != inner_tokens.len()
    {
        return single_resolved
            .iter()
            .map(|tok| (tok.clone(), single_semitones))
            .collect();
    }
    let mut out = alloc::vec::Vec::new();
    expand_pattern_var_tokens_recursive(tokens, inner_tokens, pattern_vars, 0, 0, &mut out);
    out
}

/// Extracts a flat `Vec<Token>` from expanded `(Token, semitone_offset)` pairs.
#[must_use]
pub fn flatten_expanded_tokens(expanded: &[(Token, i32)]) -> alloc::vec::Vec<Token> {
    expanded.iter().map(|(tok, _)| tok.clone()).collect()
}

/// Parses contiguous segments of `expanded` tokens into `PianoRollStep`s and applies each
/// segment's `semitone_offset`.
#[must_use]
pub fn parse_expanded_melodic_steps(
    source: &str,
    expanded: &[(Token, i32)],
    root: &str,
    scale: &str,
    default_vel: f32,
) -> alloc::vec::Vec<PianoRollStep> {
    let mut steps = alloc::vec::Vec::new();
    let mut seg_start = 0usize;
    while seg_start < expanded.len() {
        let semitone_offset = expanded[seg_start].1;
        let mut seg_end = seg_start + 1;
        while seg_end < expanded.len() && expanded[seg_end].1 == semitone_offset {
            seg_end += 1;
        }
        let seg_tokens: alloc::vec::Vec<Token> = expanded[seg_start..seg_end]
            .iter()
            .map(|(tok, _)| tok.clone())
            .collect();
        let mut seg_steps =
            super::piano_roll::parse_melodic_steps(source, &seg_tokens, root, scale, default_vel);
        apply_semitone_offset_to_steps(&mut seg_steps, semitone_offset, root, scale);
        for mut step in seg_steps {
            step.step_index = steps.len();
            steps.push(step);
        }
        seg_start = seg_end;
    }
    steps
}

fn expand_pattern_var_tokens_recursive(
    tokens: &[Token],
    slice: &[Token],
    pattern_vars: &BTreeMap<String, (usize, usize)>,
    accumulated_semitones: i32,
    depth: usize,
    out: &mut alloc::vec::Vec<(Token, i32)>,
) {
    if depth >= MAX_PATTERN_VAR_DEPTH {
        for tok in slice {
            out.push((tok.clone(), accumulated_semitones));
        }
        return;
    }

    let mut i = 0usize;
    while i < slice.len() {
        let has_leading_paren = slice[i].token_type == TokenType::LParen;
        let ident_idx = if has_leading_paren { i + 1 } else { i };
        if let Some(ident_tok) = slice.get(ident_idx)
            && ident_tok.token_type == TokenType::Ident
            && let Some(&(def_l, def_r)) = pattern_vars.get(ident_tok.value.as_str())
            && def_l < def_r
            && def_r <= tokens.len()
        {
            let (consumed_trans, delta_semitones) =
                parse_optional_transpose_tokens(&slice[ident_idx + 1..]);
            let mut next_i = ident_idx + 1 + consumed_trans;
            if has_leading_paren
                && slice
                    .get(next_i)
                    .is_some_and(|t| t.token_type == TokenType::RParen)
            {
                next_i += 1;
            }
            if slice
                .get(next_i)
                .is_some_and(|t| t.token_type == TokenType::At)
                && slice
                    .get(next_i + 1)
                    .is_some_and(|t| t.token_type == TokenType::Number)
            {
                next_i += 2;
            }
            expand_pattern_var_tokens_recursive(
                tokens,
                &tokens[def_l + 1..def_r],
                pattern_vars,
                accumulated_semitones + delta_semitones,
                depth + 1,
                out,
            );
            i = next_i;
            continue;
        }
        out.push((slice[i].clone(), accumulated_semitones));
        i += 1;
    }
}

/// Transposes resolved `PianoRollStep` pitches by `semitone_offset` semitones.
pub fn apply_semitone_offset_to_steps(
    steps: &mut [PianoRollStep],
    semitone_offset: i32,
    root: &str,
    scale: &str,
) {
    if semitone_offset == 0 {
        return;
    }
    for step in steps {
        for pitch in &mut step.pitches {
            let shifted = (i32::from(pitch.midi) + semitone_offset).clamp(12, 108) as u8;
            pitch.midi = shifted;
            pitch.freq_hz = midi_to_freq(f64::from(shifted)) as f32;
            pitch.note_name = format_midi_for_key(shifted, root, scale);
        }
    }
}
