//! Inline Euclidean pattern expansion with trailing modifiers (`@vel`, `?prob`, `*ratchet`),
//! Roman numeral & chord cluster Euclidean targets, upward pitch bends (`D4^2`), cluster
//! inversions (`<C4 E4 G4>^1`), and 1-against-1 polyrhythm layer detection.

use super::{
    Box, Expression, HashMap, PARAM_CONDITION_KEY, PARAM_DUR_KEY, PARAM_DURATION_KEY,
    PARAM_STEP_SPAN, Parser, REST_GLYPH, String, ToString, TokenType, Vec, parse_note,
    pattern_glyph,
};

const PARAM_CHORD_CLUSTER: &str = "chord_cluster";
const PARAM_OFFSET: &str = "offset";
const PARAM_ARG1: &str = "arg1";
const PARAM_ARG2: &str = "arg2";
const PARAM_COND_SHORT: &str = "cond";
const PARAM_SWING_OVERRIDE: &str = "swing_override";
const MAX_EUCLID_STEPS: f64 = 64.0;
const MIN_EUCLID_STEPS: f64 = 1.0;
const MAX_RATCHET_COUNT: usize = 512;
const DEFAULT_PROBABILITY: f64 = 0.5;
const OCTAVE_SEMITONES: f64 = 12.0;

#[derive(Default)]
struct EuclideanWrappers {
    probability: Option<(f64, crate::types::SourceLocation)>,
    ratchet_count: Option<(usize, crate::types::SourceLocation)>,
    extra_locks: HashMap<String, Expression>,
}

#[must_use]
fn is_step_meta_lock_key(key: &str) -> bool {
    matches!(
        key,
        PARAM_STEP_SPAN
            | PARAM_DURATION_KEY
            | PARAM_DUR_KEY
            | PARAM_CONDITION_KEY
            | PARAM_COND_SHORT
            | PARAM_SWING_OVERRIDE
    )
}

#[must_use]
fn is_euclidean_callee(callee: &str) -> bool {
    (callee.len() == 1
        && callee
            .chars()
            .next()
            .is_some_and(crate::parser::is_hit_glyph))
        || crate::theory::is_valid_unquoted_note_ident(callee)
        || crate::theory::is_chord_symbol(callee)
        || crate::theory::drum_voice_note(callee).is_some()
}

#[must_use]
fn is_euclidean_param_lock_target(
    target: &Expression,
    params: &HashMap<String, Expression>,
) -> bool {
    match target {
        Expression::NoteLiteral { .. }
        | Expression::NumberLiteral { .. }
        | Expression::RomanNumeral { .. } => true,
        Expression::ArrayLiteral { .. } => params.contains_key(PARAM_CHORD_CLUSTER),
        Expression::Identifier { name, .. } => is_euclidean_callee(name),
        _ => false,
    }
}

#[must_use]
fn has_euclidean_param_args(params: &HashMap<String, Expression>) -> bool {
    matches!(
        params.get(PARAM_OFFSET),
        Some(Expression::NumberLiteral { unit: None, .. })
    ) && matches!(
        params.get(PARAM_ARG1),
        Some(Expression::NumberLiteral { unit: None, .. })
    )
}

fn extract_euclid_k_n_rot(
    k_val: f64,
    n_val: f64,
    rot_expr: Option<&Expression>,
) -> (usize, usize, usize) {
    let rot = match rot_expr {
        Some(Expression::NumberLiteral {
            value: r,
            unit: None,
            ..
        }) => (*r as isize).rem_euclid((n_val as isize).max(1)) as usize,
        _ => 0,
    };
    let hits = k_val.round().max(0.0) as usize;
    let steps = n_val.round().clamp(MIN_EUCLID_STEPS, MAX_EUCLID_STEPS) as usize;
    (hits, steps, rot)
}

fn expand_euclid_rhythm(
    hit_expr: Expression,
    hits: usize,
    steps: usize,
    rot: usize,
    loc: &crate::types::SourceLocation,
) -> Vec<Expression> {
    let mut rhythm = crate::theory::generate_euclidean_rhythm(hits, steps);
    if rot > 0 && !rhythm.is_empty() {
        let r = rot % rhythm.len();
        rhythm.rotate_right(r);
    }
    rhythm
        .into_iter()
        .map(|active| {
            if active {
                hit_expr.clone()
            } else {
                pattern_glyph(REST_GLYPH, loc.clone())
            }
        })
        .collect()
}

fn rewrap_euclidean_hit(
    base_hit: Expression,
    wrappers: EuclideanWrappers,
    loc: &crate::types::SourceLocation,
) -> Expression {
    let mut hit = base_hit;
    if let Some((count, r_loc)) = wrappers.ratchet_count {
        let mut meta_locks = HashMap::new();
        let mut hit_locks = HashMap::new();
        for (k, v) in wrappers.extra_locks {
            if is_step_meta_lock_key(&k) {
                meta_locks.insert(k, v);
            } else {
                hit_locks.insert(k, v);
            }
        }
        if !hit_locks.is_empty() {
            hit = merge_locks_onto_expr(hit, hit_locks, loc);
        }
        hit = Expression::ArrayLiteral {
            elements: alloc::vec![hit; count],
            loc: r_loc,
        };
        if !meta_locks.is_empty() {
            hit = Expression::ParamLock {
                target: Box::new(hit),
                params: meta_locks,
                loc: loc.clone(),
            };
        }
    } else if !wrappers.extra_locks.is_empty() {
        hit = merge_locks_onto_expr(hit, wrappers.extra_locks, loc);
    }
    if let Some((probability, p_loc)) = wrappers.probability {
        hit = Expression::Probabilistic {
            expr: Box::new(hit),
            probability,
            loc: p_loc,
        };
    }
    hit
}

fn merge_locks_onto_expr(
    expr: Expression,
    extra: HashMap<String, Expression>,
    loc: &crate::types::SourceLocation,
) -> Expression {
    if extra.is_empty() {
        return expr;
    }
    match expr {
        Expression::ParamLock {
            target,
            mut params,
            loc: p_loc,
        } => {
            params.extend(extra);
            Expression::ParamLock {
                target,
                params,
                loc: p_loc,
            }
        }
        other => Expression::ParamLock {
            target: Box::new(other),
            params: extra,
            loc: loc.clone(),
        },
    }
}

fn peel_and_expand_euclidean(
    step: &Expression,
    wrappers: &mut EuclideanWrappers,
) -> Option<Vec<Expression>> {
    match step {
        Expression::Probabilistic {
            expr,
            probability,
            loc,
        } => {
            if wrappers.probability.is_none() {
                wrappers.probability = Some((*probability, loc.clone()));
            }
            peel_and_expand_euclidean(expr, wrappers)
        }
        Expression::ArrayLiteral { elements, loc }
            if elements.len() >= 2 && elements.iter().all(|el| el == &elements[0]) =>
        {
            if wrappers.ratchet_count.is_none() {
                wrappers.ratchet_count = Some((elements.len(), loc.clone()));
            }
            peel_and_expand_euclidean(&elements[0], wrappers)
        }
        Expression::FunctionCall {
            callee,
            args,
            named_args: None,
            loc,
        } if args.len() >= 2 && is_euclidean_callee(callee) => {
            let Expression::NumberLiteral {
                value: k_val,
                unit: None,
                ..
            } = &args[0]
            else {
                return None;
            };
            let Expression::NumberLiteral {
                value: n_val,
                unit: None,
                ..
            } = &args[1]
            else {
                return None;
            };
            let (hits, steps, rot) = extract_euclid_k_n_rot(*k_val, *n_val, args.get(2));
            let base_hit = Expression::Identifier {
                name: callee.clone().into(),
                loc: loc.clone(),
            };
            let taken = core::mem::take(wrappers);
            let final_hit = rewrap_euclidean_hit(base_hit, taken, loc);
            Some(expand_euclid_rhythm(final_hit, hits, steps, rot, loc))
        }
        Expression::ParamLock {
            target,
            params,
            loc,
        } => {
            if has_euclidean_param_args(params) && is_euclidean_param_lock_target(target, params) {
                let Some(Expression::NumberLiteral {
                    value: k_val,
                    unit: None,
                    ..
                }) = params.get(PARAM_OFFSET)
                else {
                    return None;
                };
                let Some(Expression::NumberLiteral {
                    value: n_val,
                    unit: None,
                    ..
                }) = params.get(PARAM_ARG1)
                else {
                    return None;
                };
                let (hits, steps, rot) =
                    extract_euclid_k_n_rot(*k_val, *n_val, params.get(PARAM_ARG2));
                let mut combined = HashMap::new();
                for (k, v) in params {
                    if !matches!(k.as_str(), PARAM_OFFSET | PARAM_ARG1 | PARAM_ARG2) {
                        combined.insert(k.clone(), v.clone());
                    }
                }
                let mut taken = core::mem::take(wrappers);
                for (k, v) in taken.extra_locks.drain() {
                    combined.insert(k, v);
                }
                taken.extra_locks = combined;
                let final_hit = rewrap_euclidean_hit((**target).clone(), taken, loc);
                return Some(expand_euclid_rhythm(final_hit, hits, steps, rot, loc));
            }
            for (k, v) in params {
                wrappers
                    .extra_locks
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
            peel_and_expand_euclidean(target, wrappers)
        }
        _ => None,
    }
}

fn extract_cluster_elem_midi(expr: &Expression) -> Option<f64> {
    match expr {
        Expression::NoteLiteral { midi, .. } => Some(*midi),
        Expression::ParamLock { target, .. } => extract_cluster_elem_midi(target),
        _ => None,
    }
}

fn shift_cluster_elem_octave_up(expr: &mut Expression) {
    match expr {
        Expression::NoteLiteral {
            note, midi, freq, ..
        } => {
            *midi += OCTAVE_SEMITONES;
            *freq = crate::theory::midi_to_freq(*midi);
            *note = crate::theory::midi_to_note_name(*midi);
        }
        Expression::ParamLock { target, .. } => shift_cluster_elem_octave_up(target),
        _ => {}
    }
}

fn invert_chord_cluster_elements(elements: &mut [Expression], inv_count: usize) {
    if inv_count == 0 || elements.is_empty() {
        return;
    }
    if !elements
        .iter()
        .all(|el| extract_cluster_elem_midi(el).is_some())
    {
        return;
    }
    for _ in 0..inv_count {
        let mut lowest_idx = 0usize;
        let mut lowest_midi = f64::MAX;
        for (idx, el) in elements.iter().enumerate() {
            if let Some(m) = extract_cluster_elem_midi(el)
                && m < lowest_midi
            {
                lowest_midi = m;
                lowest_idx = idx;
            }
        }
        shift_cluster_elem_octave_up(&mut elements[lowest_idx]);
    }
    elements.sort_by(|a, b| {
        let ma = extract_cluster_elem_midi(a).unwrap_or(0.0);
        let mb = extract_cluster_elem_midi(b).unwrap_or(0.0);
        ma.partial_cmp(&mb).unwrap_or(core::cmp::Ordering::Equal)
    });
}

impl Parser {
    /// Returns `true` when `seg` is a 1-element musical step layer suitable for a 1-against-1
    /// polyrhythm subdivision (e.g. `[[C4, G4]:4]`), while excluding numeric matrices (`[[0, 1], [2, 3]]`)
    /// and legacy `[note, velocity]` tuples (`[[C3, 0.8]]`).
    #[must_use]
    pub(super) fn is_single_musical_step_layer(seg: &[Expression]) -> bool {
        if seg.len() != 1 {
            return false;
        }
        match &seg[0] {
            Expression::NoteLiteral { .. }
            | Expression::RomanNumeral { .. }
            | Expression::ParamLock { .. }
            | Expression::Probabilistic { .. } => true,
            Expression::Identifier { name, .. } => {
                let s = name.as_str();
                matches!(s, "_" | "~" | "rest")
                    || (s.chars().all(crate::parser::is_glyph_run_char)
                        && s.chars().any(crate::parser::is_hit_glyph))
                    || crate::theory::drum_voice_note(s).is_some()
                    || crate::theory::is_chord_symbol(s)
            }
            _ => false,
        }
    }

    /// Returns `true` when `step` is an inline Euclidean form (`x(5, 8, 2)`, `C3(5, 8, 2)`,
    /// `i(3, 8)`, `<C3 E3 G3>(3, 8)`, or wrapped with `@vel`/`?prob`/`*ratchet`).
    #[must_use]
    pub(super) fn is_inline_euclidean_expr(step: &Expression) -> bool {
        let mut wrappers = EuclideanWrappers::default();
        peel_and_expand_euclidean(step, &mut wrappers).is_some()
    }

    /// Expands inline Euclidean mini-notation (`x(5, 8, 2)@0.7?0.5`, `x(3, 8)*2`, `C3(5, 8, 2)@0.7?0.5`,
    /// `i(3, 8)`, `<C3 E3 G3>(3, 8)`) into `n` step expressions.
    #[must_use]
    pub(crate) fn try_expand_inline_euclidean(step: &Expression) -> Option<Vec<Expression>> {
        let mut wrappers = EuclideanWrappers::default();
        peel_and_expand_euclidean(step, &mut wrappers)
    }

    /// Consumes glued `^N` upward pitch bends on notes (`D4^2`) and chord-cluster inversions
    /// (`<C4 E4 G4>^1`) inside patterns, followed by any glued trailing step modifiers.
    pub(super) fn consume_glued_hat_bend_or_inversion(
        &mut self,
        mut step: Expression,
    ) -> Result<Expression, String> {
        if !self.check(&TokenType::Hat) || self.peek().start.offset != self.previous().end.offset {
            return Ok(step);
        }
        match step {
            Expression::NoteLiteral { note, loc, .. } => {
                self.advance();
                self.match_token(&[TokenType::Plus]);
                let bend_tok =
                    self.consume(&TokenType::Number, "Expected bend semitones after '^'")?;
                let bent_name = alloc::format!("{note}^{}", bend_tok.value);
                let info = parse_note(&bent_name)
                    .ok_or_else(|| alloc::format!("Invalid note pitch bend '{bent_name}'"))?;
                step = Expression::NoteLiteral {
                    note: bent_name,
                    midi: info.midi,
                    freq: info.freq,
                    loc,
                };
                self.consume_glued_step_modifiers(step)
            }
            Expression::ParamLock {
                mut target,
                params,
                loc,
            } if params.contains_key(PARAM_CHORD_CLUSTER)
                && matches!(target.as_ref(), Expression::ArrayLiteral { .. }) =>
            {
                self.advance();
                let inv_tok =
                    self.consume(&TokenType::Number, "Expected inversion number after '^'")?;
                let inv_count = inv_tok.num_value.map_or(0, |v| v.round().max(0.0) as usize);
                if let Expression::ArrayLiteral {
                    ref mut elements, ..
                } = *target
                {
                    invert_chord_cluster_elements(elements, inv_count);
                }
                step = Expression::ParamLock {
                    target,
                    params,
                    loc,
                };
                self.consume_glued_step_modifiers(step)
            }
            other => Ok(other),
        }
    }

    /// Consumes glued trailing step modifiers (`@vel`, `?prob`/`?cond`, `*ratchet`, `:dur`,
    /// `(args)`, `->glide`) left unconsumed on `FunctionCall` Euclidean steps or bent/inverted steps.
    pub(super) fn consume_glued_step_modifiers(
        &mut self,
        mut step: Expression,
    ) -> Result<Expression, String> {
        while !self.is_at_end() && self.peek().start.offset == self.previous().end.offset {
            if self.match_token(&[TokenType::At]) {
                step = match step {
                    Expression::Probabilistic {
                        expr: inner,
                        probability,
                        loc,
                    } => Expression::Probabilistic {
                        expr: Box::new(self.parse_at_velocity(*inner)?),
                        probability,
                        loc,
                    },
                    other => self.parse_at_velocity(other)?,
                };
            } else if self.match_token(&[TokenType::Colon]) {
                step = self.parse_colon_postfix_expr(step)?;
            } else if self.match_token(&[TokenType::Question]) {
                step = self.parse_glued_question_modifier(step);
            } else if self.check(&TokenType::Star)
                && self.peek_ahead(1).token_type == TokenType::Number
                && self.peek_ahead(1).start.offset == self.peek().end.offset
                && self.peek_ahead(1).value.chars().all(|c| c.is_ascii_digit())
            {
                self.advance();
                let count_tok = self.advance();
                let raw_count = match count_tok.value.parse::<usize>() {
                    Ok(c) => c,
                    Err(err) => {
                        tracing::debug!(token = %count_tok.value, error = %err, "Failed to parse glued ratchet count");
                        1
                    }
                };
                let count = raw_count.clamp(1, MAX_RATCHET_COUNT);
                if count >= 2 {
                    let loc = step.location().clone();
                    step = Expression::ArrayLiteral {
                        elements: alloc::vec![step; count],
                        loc,
                    };
                }
            } else if self.check(&TokenType::LParen) {
                let (args, named_args) = self.parse_call_arguments()?;
                let mut params = named_args.unwrap_or_else(HashMap::new);
                for (i, arg) in args.into_iter().enumerate() {
                    let key = if i == 0 {
                        PARAM_OFFSET.to_string()
                    } else {
                        alloc::format!("arg{i}")
                    };
                    params.insert(key, arg);
                }
                Self::normalize_step_lock_gain_db(&mut params);
                let loc = step.location().clone();
                step = merge_locks_onto_expr(step, params, &loc);
            } else if self.check(&TokenType::Arrow)
                && matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::Note | TokenType::Ident
                )
            {
                self.advance();
                let target_note = self.parse_primary()?;
                let loc = step.location().clone();
                step = Expression::BinaryExpression {
                    operator: "->".to_string(),
                    left: Box::new(step),
                    right: Box::new(target_note),
                    loc,
                };
            } else {
                break;
            }
        }
        Ok(step)
    }

    fn parse_glued_question_modifier(&mut self, expr: Expression) -> Expression {
        if self.peek().start.offset == self.previous().end.offset
            && self.is_identifier_like()
            && matches!(
                self.peek().value.to_ascii_lowercase().as_str(),
                "fill"
                    | "last"
                    | "not_1st"
                    | "not_first"
                    | "odd"
                    | "even"
                    | "1st"
                    | "2nd"
                    | "3rd"
                    | "4th"
                    | "first"
            )
        {
            let cond_tok = self.advance();
            let loc = expr.location().clone();
            let mut params = HashMap::new();
            params.insert(
                PARAM_CONDITION_KEY.to_string(),
                Expression::StringLiteral {
                    value: cond_tok.value.to_ascii_lowercase(),
                    loc: loc.clone(),
                },
            );
            return merge_locks_onto_expr(expr, params, &loc);
        }
        let prob = if self.check(&TokenType::Number)
            && self.peek().start.offset == self.previous().end.offset
        {
            let tok = self.advance();
            self.normalize_probability(tok.num_value.unwrap_or(DEFAULT_PROBABILITY))
        } else {
            DEFAULT_PROBABILITY
        };
        let loc = expr.location().clone();
        Expression::Probabilistic {
            expr: Box::new(expr),
            probability: prob,
            loc,
        }
    }

    /// Returns `true` when any step across `completed_bars` carries a physical-seconds unit
    /// (`ms` / `s` / `sec` / `secs` / `second` / `seconds`).
    pub(super) fn completed_bars_have_physical_seconds(
        completed_bars: &[(Vec<Expression>, crate::types::SourceLocation)],
    ) -> bool {
        completed_bars
            .iter()
            .any(|(steps, _)| steps.iter().any(expr_has_physical_seconds_step_dur))
    }

    /// Validates `|` bar lines when steps carry physical-seconds durations (`:1000ms`, `:2s`)
    /// by converting seconds into beats against the active script `bpm:` (default `120.0`).
    pub(super) fn validate_physical_seconds_bar_lines(
        &mut self,
        completed_bars: &[(Vec<Expression>, crate::types::SourceLocation)],
    ) {
        const DEFAULT_BPM: f64 = 120.0;
        const SECONDS_PER_MINUTE: f64 = 60.0;
        const BAR_LINE_TOLERANCE: f64 = 0.01;
        const DEFAULT_GRID_STEP_BEATS: f64 = 0.25;

        let active_bpm = self.effective_bpm_before_current().unwrap_or(DEFAULT_BPM);
        let bpb = self.effective_beats_per_bar();
        for (idx, (bar_steps, loc)) in completed_bars.iter().enumerate() {
            let bar_beats: f64 = bar_steps
                .iter()
                .map(|step| {
                    step_beats_with_bpm(
                        step,
                        DEFAULT_GRID_STEP_BEATS,
                        bpb,
                        active_bpm / SECONDS_PER_MINUTE,
                    )
                })
                .sum();
            let nearest_bars = (bar_beats / bpb).round();
            if nearest_bars < 1.0 || (bar_beats - nearest_bars * bpb).abs() > BAR_LINE_TOLERANCE {
                let bar_idx = idx + 1;
                let mut diag = crate::types::Diagnostic::new(
                    alloc::format!(
                        "BarLineMisplaced: bar {bar_idx} before '|' has {bar_beats} beats (expected whole bar)"
                    ),
                    loc.line,
                    loc.column,
                    crate::types::constants::SEVERITY_ERROR,
                );
                diag.code = Some(crate::types::DiagnosticCode::BarLineMisplaced);
                diag.help = Some(crate::types::CompactIdent::new("BarLineMisplaced"));
                self.diagnostics.push(diag);
            }
        }
    }

    fn effective_bpm_before_current(&self) -> Option<f64> {
        let end = self.current.min(self.tokens.len());
        let mut found: Option<f64> = None;
        let mut idx = 0usize;
        while idx + 2 < end {
            let tok = &self.tokens[idx];
            if (tok.token_type == TokenType::Bpm
                || (tok.token_type == TokenType::Ident && tok.value.eq_ignore_ascii_case("tempo")))
                && self.tokens[idx + 1].token_type == TokenType::Colon
                && let Some(val) = self.tokens[idx + 2].num_value
                && val.is_finite()
                && val > 0.0
            {
                found = Some(val);
            }
            idx += 1;
        }
        found
    }
}

#[must_use]
fn is_physical_seconds_unit_tag(u: &str) -> bool {
    matches!(
        u.to_ascii_lowercase().as_str(),
        "ms" | "s" | "sec" | "secs" | "second" | "seconds"
    )
}

#[must_use]
fn expr_has_physical_seconds_step_dur(expr: &Expression) -> bool {
    match expr {
        Expression::ParamLock { target, params, .. } if !params.contains_key(PARAM_STEP_SPAN) => {
            let dur_is_phys = params
                .get(PARAM_DURATION_KEY)
                .or_else(|| params.get(PARAM_DUR_KEY))
                .is_some_and(|e| match e {
                    Expression::NumberLiteral { unit: Some(u), .. } => {
                        is_physical_seconds_unit_tag(u)
                    }
                    Expression::MemberAccess { property, .. } => {
                        is_physical_seconds_unit_tag(property)
                    }
                    _ => false,
                });
            dur_is_phys || expr_has_physical_seconds_step_dur(target)
        }
        Expression::BinaryExpression { left, right, .. } => {
            expr_has_physical_seconds_step_dur(left) || expr_has_physical_seconds_step_dur(right)
        }
        Expression::Probabilistic { expr: inner, .. } => expr_has_physical_seconds_step_dur(inner),
        _ => false,
    }
}

#[must_use]
fn step_beats_with_bpm(
    expr: &Expression,
    grid_step_beats: f64,
    beats_per_bar: f64,
    beats_per_second: f64,
) -> f64 {
    const MS_PER_SECOND: f64 = 1000.0;
    match expr {
        Expression::ParamLock { target, params, .. } if !params.contains_key(PARAM_STEP_SPAN) => {
            if let Some(dur_expr) = params
                .get(PARAM_DURATION_KEY)
                .or_else(|| params.get(PARAM_DUR_KEY))
            {
                match dur_expr {
                    Expression::NumberLiteral {
                        value,
                        unit: Some(u),
                        ..
                    } if is_physical_seconds_unit_tag(u) => {
                        let secs = if u.eq_ignore_ascii_case("ms") {
                            *value / MS_PER_SECOND
                        } else {
                            *value
                        };
                        return (secs * beats_per_second).max(super::MIN_STEP_DURATION_BEATS);
                    }
                    Expression::MemberAccess {
                        object, property, ..
                    } if is_physical_seconds_unit_tag(property) => {
                        if let Expression::NumberLiteral { value, .. } = object.as_ref() {
                            let secs = if property.eq_ignore_ascii_case("ms") {
                                *value / MS_PER_SECOND
                            } else {
                                *value
                            };
                            return (secs * beats_per_second).max(super::MIN_STEP_DURATION_BEATS);
                        }
                    }
                    _ => {}
                }
            }
            if expr_has_physical_seconds_step_dur(target) {
                return step_beats_with_bpm(
                    target,
                    grid_step_beats,
                    beats_per_bar,
                    beats_per_second,
                );
            }
            Parser::expr_step_beats(expr, grid_step_beats, beats_per_bar)
        }
        Expression::Probabilistic { expr: inner, .. } => {
            step_beats_with_bpm(inner, grid_step_beats, beats_per_bar, beats_per_second)
        }
        _ => Parser::expr_step_beats(expr, grid_step_beats, beats_per_bar),
    }
}
