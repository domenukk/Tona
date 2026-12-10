//! Step parsing, surgical step updates, step appending, and sequence transposition for Piano Roll.

use super::{
    Lexer, PianoRollPitch, PianoRollStep, String, SurgicalEditResult, ToString, Token, TokenType,
    Vec, apply_surgical_replacement, extract_melodic_sequences, extract_ratchet_from_raw_token,
    extract_script_root_and_scale, extract_token_modifiers, format, format_midi_for_key,
    is_altered_degree_str, is_chord_symbol, is_ordinal_unit, merge_param_locks, midi_to_freq,
    parse_hat_suffix, parse_note,
    polyphony::{format_polyphonic_step_token, parse_nudge_beats_from_locks},
    resolve_chord_notes, vec,
};

const STEPS_PER_BAR: f64 = 16.0;
const STEPS_PER_BEAT: f64 = 4.0;
const MIN_DURATION_STEPS: f32 = 0.125;
const MAX_DURATION_STEPS: f32 = 128.0;

struct ParsedColonDuration {
    duration_steps: f32,
    next_idx: usize,
}

const fn duration_unit_multiplier(unit: &str) -> Option<f64> {
    if unit.eq_ignore_ascii_case("bar") || unit.eq_ignore_ascii_case("bars") {
        Some(STEPS_PER_BAR)
    } else if unit.eq_ignore_ascii_case("beat") || unit.eq_ignore_ascii_case("beats") {
        Some(STEPS_PER_BEAT)
    } else {
        None
    }
}

/// Parses `:n`, `:n/d`, `:nbar`, `:nbeat`, or `:n.bar` starting at `TokenType::Colon`.
fn parse_colon_duration_steps(tokens: &[Token], colon_idx: usize) -> Option<ParsedColonDuration> {
    let num_tok = tokens.get(colon_idx + 1)?;
    let val = num_tok.num_value?;
    let mut next_idx = colon_idx + 2;
    let raw_steps = if num_tok.unit.is_none()
        && tokens
            .get(next_idx)
            .is_some_and(|t| t.token_type == TokenType::Slash)
        && let Some(denom) = tokens.get(next_idx + 1).and_then(|t| t.num_value)
        && denom > 0.0
    {
        next_idx += 2;
        (val / denom) * STEPS_PER_BAR
    } else {
        let mut unit_mult = num_tok
            .unit
            .as_deref()
            .and_then(duration_unit_multiplier)
            .unwrap_or(1.0);
        if tokens
            .get(next_idx)
            .is_some_and(|t| t.token_type == TokenType::Dot)
            && let Some(u_tok) = tokens.get(next_idx + 1)
            && let Some(dot_mult) = duration_unit_multiplier(&u_tok.value)
        {
            unit_mult = dot_mult;
            next_idx += 2;
        }
        val * unit_mult
    };
    Some(ParsedColonDuration {
        duration_steps: (raw_steps as f32).clamp(MIN_DURATION_STEPS, MAX_DURATION_STEPS),
        next_idx,
    })
}

fn parse_cluster_pitch_modifiers(
    source: &str,
    inner_tokens: &[Token],
    mut idx: usize,
    pitch: &mut PianoRollPitch,
) -> usize {
    while idx < inner_tokens.len() && inner_tokens[idx].token_type != TokenType::Pipe {
        match inner_tokens[idx].token_type {
            TokenType::Hat => {
                if let Some((suffix, consumed)) = parse_hat_suffix(inner_tokens, idx) {
                    pitch.note_name.push_str(&suffix);
                    if let Some(info) = parse_note(&pitch.note_name) {
                        pitch.midi = info.midi.round().clamp(0.0, 127.0) as u8;
                        pitch.freq_hz = info.freq as f32;
                    }
                    idx += consumed;
                } else {
                    break;
                }
            }
            TokenType::Arrow => {
                if let Some(target) = inner_tokens.get(idx + 1) {
                    pitch.note_name = format!("{}->{}", pitch.note_name, target.value);
                    idx += 2;
                } else {
                    break;
                }
            }
            TokenType::Colon => {
                if let Some(parsed) = parse_colon_duration_steps(inner_tokens, idx) {
                    pitch.duration_steps = Some(parsed.duration_steps);
                    idx = parsed.next_idx;
                } else {
                    break;
                }
            }
            TokenType::At => {
                if let Some(num_tok) = inner_tokens.get(idx + 1)
                    && let Some(val) = num_tok.num_value
                {
                    let mut v = val as f32;
                    if inner_tokens
                        .get(idx + 2)
                        .is_some_and(|t| t.token_type == TokenType::Percent)
                    {
                        v /= 100.0;
                        idx += 3;
                    } else {
                        if v > 1.0 && v <= 10.0 {
                            v /= 10.0;
                        } else if v > 10.0 {
                            v /= 100.0;
                        }
                        idx += 2;
                    }
                    pitch.velocity = Some(v.clamp(0.01, 1.0));
                } else {
                    break;
                }
            }
            TokenType::Star => {
                if let Some(num_tok) = inner_tokens.get(idx + 1)
                    && let Some(val) = num_tok.num_value
                {
                    pitch.ratchet = Some((val.round() as u8).clamp(1, 8));
                    idx += 2;
                } else {
                    break;
                }
            }
            TokenType::LParen => {
                let start_offset = inner_tokens[idx].start.offset;
                let mut p_depth = 1usize;
                idx += 1;
                let mut end_offset = start_offset;
                while idx < inner_tokens.len() && p_depth > 0 {
                    if inner_tokens[idx].token_type == TokenType::LParen {
                        p_depth += 1;
                    } else if inner_tokens[idx].token_type == TokenType::RParen {
                        p_depth -= 1;
                        if p_depth == 0 {
                            end_offset = inner_tokens[idx].end.offset;
                        }
                    }
                    idx += 1;
                }
                if end_offset > start_offset
                    && end_offset <= source.len()
                    && let Some(slice) = source.get(start_offset..end_offset)
                {
                    pitch.param_locks = Some(match pitch.param_locks.take() {
                        Some(prev) => merge_param_locks(Some(&prev), slice),
                        None => slice.to_string(),
                    });
                    let nudge = parse_nudge_beats_from_locks(pitch.param_locks.as_deref(), 120.0);
                    if nudge.abs() >= 0.001 {
                        pitch.nudge_beats = Some(nudge);
                    }
                }
            }
            _ => break,
        }
    }
    idx
}

#[must_use]
pub fn parse_melodic_steps(
    source: &str,
    inner_tokens: &[Token],
    root: &str,
    scale: &str,
    default_vel: f32,
) -> Vec<PianoRollStep> {
    let (mut steps, mut idx) = (Vec::new(), 0usize);

    while idx < inner_tokens.len() {
        let tok = &inner_tokens[idx];
        if matches!(
            tok.token_type,
            TokenType::Comma | TokenType::BarLine | TokenType::PipeChar
        ) {
            idx += 1;
            continue;
        }

        let mut prefix_vel: Option<f32> = None;
        if tok.token_type == TokenType::Exclamation && idx + 1 < inner_tokens.len() {
            prefix_vel = Some(1.0);
            idx += 1;
        } else if tok.token_type == TokenType::Tilde
            && idx + 1 < inner_tokens.len()
            && tok.end.offset == inner_tokens[idx + 1].start.offset
            && matches!(
                inner_tokens[idx + 1].token_type,
                TokenType::Note | TokenType::Ident
            )
        {
            prefix_vel = Some(0.35);
            idx += 1;
        }
        let tok = &inner_tokens[idx];
        let (mut pitches, mut chord_symbol, mut is_rest, mut is_tie) =
            (Vec::new(), None, false, false);

        match tok.token_type {
            TokenType::Dot => {
                is_rest = true;
                idx += 1;
            }
            TokenType::Tilde | TokenType::Minus => {
                is_tie = true;
                idx += 1;
            }
            TokenType::Ident if tok.value.as_str() == "~" => {
                is_tie = true;
                idx += 1;
            }
            TokenType::Ident if matches!(tok.value.as_str(), "_" | "rest") => {
                is_rest = true;
                idx += 1;
            }
            TokenType::Ident
                if tok.value.starts_with('_')
                    && tok.value.len() > 1
                    && tok.value[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                let count = tok.value[1..].parse::<usize>().unwrap_or(1).clamp(1, 32);
                for _ in 0..count {
                    let step_index = steps.len();
                    steps.push(PianoRollStep::rest(step_index, default_vel));
                }
                idx += 1;
                continue;
            }
            TokenType::PipeRev => {
                // Polyphonic chord cluster `<D3:4@0.9 F3:2@0.6 A3>`
                idx += 1;
                while idx < inner_tokens.len() && inner_tokens[idx].token_type != TokenType::Pipe {
                    let sub = &inner_tokens[idx];
                    if let Some(info) = parse_note(&sub.value) {
                        let mut p = PianoRollPitch::simple(
                            info.name,
                            info.midi.round().clamp(0.0, 127.0) as u8,
                            info.freq as f32,
                        );
                        idx = parse_cluster_pitch_modifiers(source, inner_tokens, idx + 1, &mut p);
                        pitches.push(p);
                    } else {
                        idx += 1;
                    }
                }
                if idx < inner_tokens.len() && inner_tokens[idx].token_type == TokenType::Pipe {
                    idx += 1;
                }
            }
            TokenType::Number => {
                if let Some(val) = tok.num_value
                    && (1.0..=14.0).contains(&val)
                    && let Some(midi) =
                        crate::evaluator::theory_melody::melody_scheduler::resolve_degree_to_midi(
                            &tok.value, root, scale,
                        )
                {
                    let midi_u8 = midi.round().clamp(0.0, 127.0) as u8;
                    pitches.push(PianoRollPitch::simple(
                        format_midi_for_key(midi_u8, root, scale),
                        midi_u8,
                        midi_to_freq(midi) as f32,
                    ));
                    idx += 1;
                } else {
                    idx += 1;
                    continue;
                }
            }
            TokenType::Note | TokenType::RomanNum | TokenType::Ident => {
                if let Some(info) = parse_note(&tok.value)
                    && (info.midi < 108.0 || !is_chord_symbol(&tok.value))
                {
                    pitches.push(PianoRollPitch::simple(
                        info.name,
                        info.midi.round().clamp(0.0, 127.0) as u8,
                        info.freq as f32,
                    ));
                } else if is_altered_degree_str(&tok.value)
                    && let Some(midi) =
                        crate::evaluator::theory_melody::melody_scheduler::resolve_degree_to_midi(
                            &tok.value, root, scale,
                        )
                {
                    let midi_u8 = midi.round().clamp(0.0, 127.0) as u8;
                    pitches.push(PianoRollPitch::simple(
                        format_midi_for_key(midi_u8, root, scale),
                        midi_u8,
                        midi_to_freq(midi) as f32,
                    ));
                } else if is_chord_symbol(&tok.value) || tok.token_type == TokenType::RomanNum {
                    chord_symbol = Some(tok.value.to_string());
                    for m in resolve_chord_notes(&tok.value, root, scale) {
                        let midi_u8 = m.round().clamp(0.0, 127.0) as u8;
                        pitches.push(PianoRollPitch::simple(
                            format_midi_for_key(midi_u8, root, scale),
                            midi_u8,
                            midi_to_freq(m) as f32,
                        ));
                    }
                } else {
                    idx += 1;
                    continue;
                }
                idx += 1;
            }
            _ => {
                idx += 1;
                continue;
            }
        }

        // Parse optional trailing step modifiers (`:dur`, `@vel`, `?prob`, `*ratchet`, `->Glide`, `(...)` p-locks)
        let mut velocity = prefix_vel.unwrap_or(default_vel);
        let mut duration_steps = 1.0f32;
        let mut probability = 1.0f32;
        let mut ratchet = 1u8;
        let mut param_locks: Option<String> = None;

        while idx < inner_tokens.len() {
            match inner_tokens[idx].token_type {
                TokenType::Hat => {
                    if let Some((suffix, consumed)) = parse_hat_suffix(inner_tokens, idx) {
                        if let Some(ref mut sym) = chord_symbol {
                            sym.push_str(&suffix);
                            pitches.clear();
                            for m in resolve_chord_notes(sym, root, scale) {
                                let midi_u8 = m.round().clamp(0.0, 127.0) as u8;
                                pitches.push(PianoRollPitch::simple(
                                    format_midi_for_key(midi_u8, root, scale),
                                    midi_u8,
                                    midi_to_freq(m) as f32,
                                ));
                            }
                        } else if pitches.len() == 1 {
                            pitches[0].note_name.push_str(&suffix);
                            if let Some(info) = parse_note(&pitches[0].note_name) {
                                pitches[0].midi = info.midi.round().clamp(0.0, 127.0) as u8;
                                pitches[0].freq_hz = info.freq as f32;
                            }
                        } else if pitches.len() > 1 {
                            let names: Vec<&str> =
                                pitches.iter().map(|p| p.note_name.as_str()).collect();
                            chord_symbol = Some(format!("<{}>{suffix}", names.join(" ")));
                        }
                        idx += consumed;
                    } else {
                        break;
                    }
                }
                TokenType::Arrow => {
                    if let Some(target) = inner_tokens.get(idx + 1) {
                        if let Some(p) = pitches.last_mut() {
                            p.note_name = format!("{}->{}", p.note_name, target.value);
                        }
                        idx += 2;
                    } else {
                        break;
                    }
                }
                TokenType::Colon => {
                    if let Some(parsed) = parse_colon_duration_steps(inner_tokens, idx) {
                        duration_steps = parsed.duration_steps;
                        idx = parsed.next_idx;
                    } else {
                        break;
                    }
                }
                TokenType::Star => {
                    if let Some(num_tok) = inner_tokens.get(idx + 1)
                        && let Some(val) = num_tok.num_value
                    {
                        ratchet = (val.round() as u8).clamp(1, 8);
                        idx += 2;
                    } else {
                        break;
                    }
                }
                TokenType::At => {
                    if let Some(num_tok) = inner_tokens.get(idx + 1)
                        && let Some(val) = num_tok.num_value
                    {
                        let mut v = val as f32;
                        if inner_tokens
                            .get(idx + 2)
                            .is_some_and(|t| t.token_type == TokenType::Percent)
                        {
                            v /= 100.0;
                            idx += 3;
                        } else {
                            if v > 1.0 && v <= 10.0 {
                                v /= 10.0;
                            } else if v > 10.0 {
                                v /= 100.0;
                            }
                            idx += 2;
                        }
                        velocity = v.clamp(0.01, 1.0);
                    } else {
                        break;
                    }
                }
                TokenType::Question => {
                    if inner_tokens
                        .get(idx + 1)
                        .is_some_and(|t| t.token_type == TokenType::Exclamation)
                    {
                        idx += 2;
                        if inner_tokens.get(idx).is_some_and(|t| {
                            matches!(t.token_type, TokenType::Ident | TokenType::Number)
                        }) {
                            idx += 1;
                        }
                    } else if let Some(num_tok) = inner_tokens.get(idx + 1)
                        && let Some(val) = num_tok.num_value
                    {
                        if num_tok.unit.as_deref().is_some_and(is_ordinal_unit) {
                            // Ordinal condition (`?1st`, `?2nd`, `?3rd`, `?4th`) — preserve probability = 1.0
                            idx += 2;
                        } else if inner_tokens
                            .get(idx + 2)
                            .is_some_and(|t| t.token_type == TokenType::Slash)
                            && inner_tokens
                                .get(idx + 3)
                                .is_some_and(|t| t.token_type == TokenType::Number)
                        {
                            // Cycle condition `?1/4`, `?2/4` — preserve probability = 1.0
                            idx += 4;
                        } else {
                            let mut p = val as f32;
                            if inner_tokens
                                .get(idx + 2)
                                .is_some_and(|t| t.token_type == TokenType::Percent)
                            {
                                p /= 100.0;
                                idx += 3;
                            } else {
                                if p > 1.0 {
                                    p /= 100.0;
                                }
                                idx += 2;
                            }
                            probability = p.clamp(0.0, 1.0);
                        }
                    } else if inner_tokens
                        .get(idx + 1)
                        .is_some_and(|t| t.token_type == TokenType::Ident)
                    {
                        // Conditional trig (`?fill`, `?odd`, `?even`, `?1st`, `?not_1st`)
                        idx += 2;
                    } else {
                        probability = 0.5;
                        idx += 1;
                    }
                }
                TokenType::LParen => {
                    let start_offset = inner_tokens[idx].start.offset;
                    let mut p_depth = 1usize;
                    idx += 1;
                    let mut end_offset = start_offset;
                    while idx < inner_tokens.len() && p_depth > 0 {
                        if inner_tokens[idx].token_type == TokenType::LParen {
                            p_depth += 1;
                        } else if inner_tokens[idx].token_type == TokenType::RParen {
                            p_depth -= 1;
                            if p_depth == 0 {
                                end_offset = inner_tokens[idx].end.offset;
                            }
                        }
                        idx += 1;
                    }
                    if end_offset > start_offset
                        && end_offset <= source.len()
                        && let Some(slice) = source.get(start_offset..end_offset)
                    {
                        param_locks = Some(match param_locks {
                            Some(prev) => merge_param_locks(Some(&prev), slice),
                            None => slice.to_string(),
                        });
                    }
                }
                TokenType::Number
                    if inner_tokens[idx].num_value.is_some_and(|v| {
                        (v > 0.0 && v < 1.0)
                            || (v == 1.0
                                && inner_tokens
                                    .get(idx + 1)
                                    .is_some_and(|t| t.token_type == TokenType::RBracket))
                    }) =>
                {
                    velocity = (inner_tokens[idx].num_value.unwrap_or(0.8) as f32).clamp(0.01, 1.0);
                    idx += 1;
                }
                TokenType::RBracket => {
                    idx += 1;
                    break;
                }
                _ => break,
            }
        }

        let nudge_beats = parse_nudge_beats_from_locks(param_locks.as_deref(), 120.0);
        if pitches.len() == 1 {
            let p0 = &mut pitches[0];
            if p0.velocity.is_none() {
                p0.velocity = Some(velocity);
            }
            if p0.duration_steps.is_none() {
                p0.duration_steps = Some(duration_steps);
            }
            if p0.ratchet.is_none() && ratchet > 1 {
                p0.ratchet = Some(ratchet);
            }
            if p0.nudge_beats.is_none() && nudge_beats.abs() >= 0.001 {
                p0.nudge_beats = Some(nudge_beats);
            }
            if p0.param_locks.is_none() && param_locks.is_some() {
                p0.param_locks.clone_from(&param_locks);
            }
        }

        let step_index = steps.len();
        steps.push(PianoRollStep {
            step_index,
            is_rest,
            is_tie,
            pitches,
            chord_symbol,
            velocity,
            duration_steps,
            probability,
            ratchet,
            nudge_beats,
            param_locks,
        });
    }

    steps
}

pub(super) fn extract_post_span_default_vel(source: &str, end_byte: usize) -> f32 {
    let tail = source.get(end_byte..).unwrap_or("");
    let line_tail = tail.lines().next().unwrap_or("").trim_start();
    if let Some(after_at) = line_tail.strip_prefix('@') {
        let num_str: String = after_at
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        match num_str.parse::<f32>() {
            Ok(mut v) if v.is_finite() => {
                if v > 1.0 && v <= 10.0 {
                    v /= 10.0;
                } else if v > 10.0 {
                    v /= 100.0;
                }
                return v.clamp(0.05, 1.0);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::trace!(num_str = %num_str, error = %err, "Ignoring non-numeric post-span velocity");
            }
        }
    }
    0.8
}

pub(super) fn format_piano_roll_steps(steps: &[PianoRollStep], baseline_vel: f32) -> String {
    let mut rendered = Vec::with_capacity(steps.len());
    for step in steps {
        rendered.push(format_polyphonic_step_token(step, baseline_vel));
    }
    let mut joined = String::new();
    for (i, tok) in rendered.iter().enumerate() {
        if i > 0 {
            joined.push_str(if i % 4 == 0 { "  " } else { " " });
        }
        joined.push_str(tok);
    }
    format!("[{joined}]")
}

#[derive(Debug, Clone, Copy)]
struct MelodicStepSpan {
    start_byte: usize,
    end_byte: usize,
    step_count: usize,
}

#[must_use]
fn consume_melodic_balanced_parens(tokens: &[Token], mut idx: usize) -> usize {
    let mut depth = 1usize;
    idx += 1;
    while idx < tokens.len() && depth > 0 {
        if tokens[idx].token_type == TokenType::LParen {
            depth += 1;
        } else if tokens[idx].token_type == TokenType::RParen {
            depth -= 1;
        }
        idx += 1;
    }
    idx
}

#[must_use]
fn consume_melodic_question_tail(tokens: &[Token], idx: usize) -> usize {
    let mut cur = idx + 1;
    if tokens
        .get(cur)
        .is_some_and(|t| t.token_type == TokenType::Exclamation)
    {
        cur += 1;
    }
    if let Some(arg) = tokens.get(cur) {
        if arg.token_type == TokenType::Number {
            cur += 1;
            if tokens
                .get(cur)
                .is_some_and(|t| t.token_type == TokenType::Percent)
            {
                cur += 1;
            } else if tokens
                .get(cur)
                .is_some_and(|t| t.token_type == TokenType::Slash)
                && tokens
                    .get(cur + 1)
                    .is_some_and(|t| t.token_type == TokenType::Number)
            {
                cur += 2;
            }
        } else if arg.token_type == TokenType::Ident {
            cur += 1;
        }
    }
    cur
}

#[must_use]
fn scan_melodic_bracket_step_spans(
    source: &str,
    array_start: usize,
    array_end: usize,
) -> Option<Vec<MelodicStepSpan>> {
    let slice = source.get(array_start..array_end)?;
    let open_rel = slice.find('[')?;
    let close_rel = slice.rfind(']')?;
    if close_rel <= open_rel {
        return None;
    }
    let abs_inner_start = array_start + open_rel + 1;
    let inner_src = source.get(abs_inner_start..array_start + close_rel)?;
    let tokens = match Lexer::new(inner_src).tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Failed tokenizing melodic array for surgical step edit");
            return None;
        }
    };
    let has_legacy_dot_rest = tokens.iter().any(|t| t.token_type == TokenType::Dot);
    let has_rich_syntax = tokens.iter().any(|t| {
        matches!(
            t.token_type,
            TokenType::BarLine
                | TokenType::PipeChar
                | TokenType::LParen
                | TokenType::Question
                | TokenType::Hat
        )
    });
    if has_legacy_dot_rest && !has_rich_syntax {
        return None;
    }
    let mut spans = Vec::new();
    let mut idx = 0usize;
    while idx < tokens.len() {
        if tokens[idx].token_type == TokenType::Eof {
            break;
        }
        if matches!(
            tokens[idx].token_type,
            TokenType::Comma | TokenType::BarLine | TokenType::PipeChar
        ) {
            idx += 1;
            continue;
        }
        let step_start = abs_inner_start + tokens[idx].start.offset;
        let has_glued_prefix = (tokens[idx].token_type == TokenType::Exclamation
            && idx + 1 < tokens.len())
            || (tokens[idx].token_type == TokenType::Tilde
                && idx + 1 < tokens.len()
                && tokens[idx].end.offset == tokens[idx + 1].start.offset
                && matches!(
                    tokens[idx + 1].token_type,
                    TokenType::Note | TokenType::Ident
                ));
        if has_glued_prefix {
            idx += 1;
        }
        let tok = &tokens[idx];
        let mut step_count = 1usize;
        if tok.token_type == TokenType::Ident
            && tok.value.starts_with('_')
            && tok.value.len() > 1
            && tok.value[1..].chars().all(|c| c.is_ascii_digit())
        {
            step_count = match tok.value[1..].parse::<usize>() {
                Ok(n) => n.clamp(1, 32),
                Err(err) => {
                    tracing::debug!(
                        token = tok.value.as_str(),
                        error = %err,
                        "Invalid melodic multi-rest"
                    );
                    1
                }
            };
            let step_end = abs_inner_start + tok.end.offset;
            spans.push(MelodicStepSpan {
                start_byte: step_start,
                end_byte: step_end,
                step_count,
            });
            idx += 1;
            continue;
        }
        idx += 1;
        if tok.token_type == TokenType::PipeRev {
            while idx < tokens.len() && tokens[idx].token_type != TokenType::Pipe {
                if tokens[idx].token_type == TokenType::LParen {
                    idx = consume_melodic_balanced_parens(&tokens, idx);
                } else {
                    idx += 1;
                }
            }
            if idx < tokens.len() && tokens[idx].token_type == TokenType::Pipe {
                idx += 1;
            }
        } else if !matches!(
            tok.token_type,
            TokenType::Dot
                | TokenType::Tilde
                | TokenType::Minus
                | TokenType::Number
                | TokenType::Note
                | TokenType::RomanNum
                | TokenType::Ident
        ) {
            continue;
        }
        while idx < tokens.len() {
            match tokens[idx].token_type {
                TokenType::Hat => {
                    if let Some((_, consumed)) = parse_hat_suffix(&tokens, idx) {
                        idx += consumed;
                    } else {
                        break;
                    }
                }
                TokenType::Arrow => {
                    if idx + 1 < tokens.len() {
                        idx += 2;
                    } else {
                        break;
                    }
                }
                TokenType::Colon => {
                    if let Some(parsed) = parse_colon_duration_steps(&tokens, idx) {
                        idx = parsed.next_idx;
                    } else {
                        break;
                    }
                }
                TokenType::Star => {
                    if tokens.get(idx + 1).is_some_and(|t| t.num_value.is_some()) {
                        idx += 2;
                    } else {
                        break;
                    }
                }
                TokenType::At => {
                    if tokens.get(idx + 1).is_some_and(|t| t.num_value.is_some()) {
                        idx += 2;
                        if tokens
                            .get(idx)
                            .is_some_and(|t| t.token_type == TokenType::Percent)
                        {
                            idx += 1;
                        }
                    } else {
                        break;
                    }
                }
                TokenType::Question => {
                    idx = consume_melodic_question_tail(&tokens, idx);
                }
                TokenType::LParen => {
                    idx = consume_melodic_balanced_parens(&tokens, idx);
                }
                _ => break,
            }
        }
        let step_end = abs_inner_start + tokens[idx - 1].end.offset;
        spans.push(MelodicStepSpan {
            start_byte: step_start,
            end_byte: step_end,
            step_count,
        });
    }
    (!spans.is_empty()).then_some(spans)
}

#[must_use]
fn extract_preserved_melodic_cond_suffix(raw_step: &str) -> Option<String> {
    let q_pos = raw_step.find('?')?;
    let tail = &raw_step[q_pos + 1..];
    let cond_end = tail.find(['(', '@', '*', ':']).unwrap_or(tail.len());
    let cond_tok = tail[..cond_end].trim();
    let is_plain_num = !cond_tok.is_empty()
        && cond_tok
            .trim_end_matches('%')
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.');
    if cond_tok.is_empty() || is_plain_num {
        None
    } else {
        Some(format!("?{cond_tok}"))
    }
}

fn try_surgical_melodic_step_edit(
    source: &str,
    array_start: usize,
    array_end: usize,
    step_index: usize,
    step: &PianoRollStep,
    baseline_vel: f32,
) -> Option<Result<SurgicalEditResult, String>> {
    let spans = scan_melodic_bracket_step_spans(source, array_start, array_end)?;
    let mut cursor = 0usize;
    for sp in spans {
        if step_index >= cursor && step_index < cursor + sp.step_count {
            let raw_existing = source.get(sp.start_byte..sp.end_byte)?;
            let mut rendered = format_polyphonic_step_token(step, baseline_vel);
            if !step.is_rest
                && !step.is_tie
                && sp.step_count == 1
                && (step.probability - 1.0).abs() <= 0.01
                && let Some(cond_suffix) = extract_preserved_melodic_cond_suffix(raw_existing)
            {
                if let Some(lp) = rendered.find('(') {
                    rendered.insert_str(lp, &cond_suffix);
                } else {
                    rendered.push_str(&cond_suffix);
                }
            }
            if sp.step_count == 1 {
                return Some(apply_surgical_replacement(
                    source,
                    sp.start_byte,
                    sp.end_byte,
                    rendered,
                ));
            }
            let local_idx = step_index - cursor;
            let mut expanded = Vec::with_capacity(sp.step_count);
            for k in 0..sp.step_count {
                if k == local_idx {
                    expanded.push(rendered.clone());
                } else {
                    expanded.push("_".to_string());
                }
            }
            return Some(apply_surgical_replacement(
                source,
                sp.start_byte,
                sp.end_byte,
                expanded.join(" "),
            ));
        }
        cursor += sp.step_count;
    }
    None
}

/// Surgically updates a single step's notes, velocity, gate duration, and probability in a melodic sequence.
///
/// # Errors
///
/// Returns an error string if `seq_index` or `step_index` is out of range, or if a note name is invalid.
pub fn update_piano_roll_step(
    source: &str,
    seq_index: usize,
    step_index: usize,
    note_names: Vec<String>,
    velocity: f32,
    duration_steps: f32,
    probability: f32,
) -> Result<SurgicalEditResult, String> {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = extract_melodic_sequences(source, &tokens, &root, &scale);
    let sequences_len = sequences.len();
    let seq = sequences.get_mut(seq_index).ok_or_else(|| {
        format!("Melodic sequence index {seq_index} out of bounds (len {sequences_len})")
    })?;
    let baseline_vel = extract_post_span_default_vel(source, seq.array_span.end_byte);
    while seq.steps.len() <= step_index {
        let next_idx = seq.steps.len();
        seq.steps.push(PianoRollStep::rest(next_idx, baseline_vel));
    }
    let existing_step = seq.steps.get(step_index).cloned();
    let (mut final_vel, mut final_dur, mut final_prob) = (velocity, duration_steps, probability);
    let mut final_ratchet = existing_step.as_ref().map_or(1, |s| s.ratchet);
    let mut final_locks = existing_step.as_ref().and_then(|s| s.param_locks.clone());
    let (mut pitches, mut chord_symbol, mut is_tie) = (Vec::new(), None, false);
    for raw_name in &note_names {
        let (no_ratchet, tok_ratchet) = extract_ratchet_from_raw_token(raw_name);
        let (clean, tok_dur, tok_vel, tok_prob, tok_locks) = extract_token_modifiers(&no_ratchet);
        if let Some(r) = tok_ratchet {
            final_ratchet = r;
        }
        final_dur = tok_dur.unwrap_or(final_dur);
        final_vel = tok_vel.unwrap_or(final_vel);
        final_prob = tok_prob.unwrap_or(final_prob);
        if let Some(ref locks) = tok_locks {
            final_locks = Some(merge_param_locks(final_locks.as_deref(), locks));
        }
        if matches!(clean.as_str(), "~" | "-") {
            is_tie = true;
            continue;
        }
        if clean.is_empty() || clean == "." || clean == "_" {
            continue;
        }
        let pitch_nudge = tok_locks
            .as_deref()
            .map(|l| parse_nudge_beats_from_locks(Some(l), 120.0))
            .filter(|n| n.abs() >= 0.001);
        if let Some((from_s, to_s)) = clean.split_once("->") {
            let from_info = parse_note(from_s.trim())
                .ok_or_else(|| format!("Unrecognized glide source note in '{raw_name}'"))?;
            let to_info = parse_note(to_s.trim())
                .ok_or_else(|| format!("Unrecognized glide target note in '{raw_name}'"))?;
            pitches.push(PianoRollPitch {
                note_name: format!("{}->{}", from_info.name, to_info.name),
                midi: from_info.midi.round().clamp(0.0, 127.0) as u8,
                freq_hz: from_info.freq as f32,
                velocity: tok_vel,
                duration_steps: tok_dur,
                ratchet: tok_ratchet,
                nudge_beats: pitch_nudge,
                param_locks: tok_locks,
            });
        } else if let Some(info) = parse_note(&clean)
            && (info.midi < 108.0 || !is_chord_symbol(&clean))
        {
            pitches.push(PianoRollPitch {
                note_name: info.name,
                midi: info.midi.round().clamp(0.0, 127.0) as u8,
                freq_hz: info.freq as f32,
                velocity: tok_vel,
                duration_steps: tok_dur,
                ratchet: tok_ratchet,
                nudge_beats: pitch_nudge,
                param_locks: tok_locks,
            });
        } else if is_chord_symbol(&clean) {
            chord_symbol = Some(clean.clone());
            for m in resolve_chord_notes(&clean, &root, &scale) {
                let midi_u8 = m.round().clamp(0.0, 127.0) as u8;
                pitches.push(PianoRollPitch::simple(
                    format_midi_for_key(midi_u8, &root, &scale),
                    midi_u8,
                    midi_to_freq(m) as f32,
                ));
            }
        } else {
            return Err(format!("Unrecognized note or chord name '{raw_name}'"));
        }
    }
    let is_rest = !is_tie && pitches.is_empty() && chord_symbol.is_none();
    if is_rest || is_tie {
        final_locks = None;
        final_ratchet = 1;
    } else if pitches.len() == 1 {
        pitches[0].param_locks.clone_from(&final_locks);
    }
    let final_nudge = parse_nudge_beats_from_locks(final_locks.as_deref(), 120.0);
    seq.steps[step_index] = PianoRollStep {
        step_index,
        is_rest,
        is_tie,
        pitches,
        chord_symbol,
        velocity: final_vel.clamp(0.01, 1.0),
        duration_steps: final_dur.clamp(0.125, 128.0),
        probability: final_prob.clamp(0.0, 1.0),
        ratchet: final_ratchet.clamp(1, 8),
        nudge_beats: final_nudge,
        param_locks: final_locks,
    };
    let edit = if let Some(res) = try_surgical_melodic_step_edit(
        source,
        seq.array_span.start_byte,
        seq.array_span.end_byte,
        step_index,
        &seq.steps[step_index],
        baseline_vel,
    ) {
        res?
    } else {
        apply_surgical_replacement(
            source,
            seq.array_span.start_byte,
            seq.array_span.end_byte,
            format_piano_roll_steps(&seq.steps, baseline_vel),
        )?
    };
    if edit
        .diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
        && let Some(repeats) = super::grid_and_recording::resolve_section_loop_multiplier_if_needed(
            source,
            seq,
            seq.array_span.end_byte,
        )
    {
        let with_mult = format!(
            "{} * {repeats}",
            format_piano_roll_steps(&seq.steps, baseline_vel)
        );
        return apply_surgical_replacement(
            source,
            seq.array_span.start_byte,
            seq.array_span.end_byte,
            with_mult,
        );
    }
    Ok(edit)
}

/// Appends a new note or rest step to the end of a melodic sequence.
///
/// # Errors
/// Returns an error if the sequence index is out of bounds.
pub fn append_piano_roll_step(
    source: &str,
    seq_index: usize,
    note_name: &str,
    velocity: f32,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let sequences = extract_melodic_sequences(source, &tokens, &root, &scale);
    let seq = sequences
        .get(seq_index)
        .ok_or_else(|| format!("Melodic sequence index {seq_index} out of bounds"))?;
    let trimmed = note_name.trim();
    let notes = if trimmed.is_empty() || trimmed == "." || trimmed == "_" {
        Vec::new()
    } else {
        vec![trimmed.to_string()]
    };
    update_piano_roll_step(
        source,
        seq_index,
        seq.steps.len(),
        notes,
        velocity,
        1.0,
        1.0,
    )
}

pub(super) fn transpose_pitch_or_slide(
    raw_name: &str,
    fallback_midi: u8,
    semitones: i32,
    root: &str,
    scale: &str,
) -> (String, u8) {
    if raw_name.contains("->") {
        let mut endpoints = Vec::new();
        let mut lead_midi: Option<u8> = None;
        let mut all_valid = true;
        for segment in raw_name.split("->") {
            let trimmed = segment.trim();
            if let Some(info) = parse_note(trimmed) {
                let base = info.midi.round().clamp(0.0, 127.0) as i32;
                let shifted = (base + semitones).clamp(12, 108) as u8;
                if lead_midi.is_none() {
                    lead_midi = Some(shifted);
                }
                endpoints.push(format_midi_for_key(shifted, root, scale));
            } else {
                all_valid = false;
                break;
            }
        }
        if all_valid
            && endpoints.len() >= 2
            && let Some(first) = lead_midi
        {
            return (endpoints.join("->"), first);
        }
    }
    if let Some((base_part, bend_part)) = raw_name.split_once('^')
        && let Some(base_info) = parse_note(base_part.trim())
    {
        let shifted_base =
            (base_info.midi.round().clamp(0.0, 127.0) as i32 + semitones).clamp(12, 108) as u8;
        let new_name = format!(
            "{}^{}",
            format_midi_for_key(shifted_base, root, scale),
            bend_part.trim()
        );
        let eff_midi =
            parse_note(&new_name).map_or(shifted_base, |n| n.midi.round().clamp(0.0, 127.0) as u8);
        return (new_name, eff_midi);
    }
    let shifted = (i32::from(fallback_midi) + semitones).clamp(12, 108) as u8;
    (format_midi_for_key(shifted, root, scale), shifted)
}

/// Transposes all pitched steps in a melodic sequence by `semitones`, including both endpoints of
/// `src->target` pitch glides.
///
/// # Errors
/// Returns an error if the sequence index is out of bounds.
pub fn transpose_melodic_sequence(
    source: &str,
    seq_index: usize,
    semitones: i32,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = super::extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let (seq, site) = sequences
        .get_mut(seq_index)
        .ok_or_else(|| format!("Melodic sequence index {seq_index} out of bounds"))?;
    let baseline_vel = extract_post_span_default_vel(source, site.post_call_byte);
    for step in &mut seq.steps {
        if step.is_rest || step.is_tie {
            continue;
        }
        step.chord_symbol = None;
        for pitch in &mut step.pitches {
            let (new_name, shifted) =
                transpose_pitch_or_slide(&pitch.note_name, pitch.midi, semitones, &root, &scale);
            pitch.midi = shifted;
            pitch.note_name = new_name;
            pitch.freq_hz = midi_to_freq(f64::from(shifted)) as f32;
        }
    }
    let replacement = format_piano_roll_steps(&seq.steps, baseline_vel);
    let edit = super::grid_and_recording::apply_canonical_preserving_edit(
        source,
        seq.array_span.start_byte,
        seq.array_span.end_byte,
        replacement,
    )?;
    if edit
        .diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
    {
        return super::grid_and_recording::fix_progression_loops_in_source(&edit.new_source);
    }
    Ok(edit)
}
