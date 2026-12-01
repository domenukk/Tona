//! Pattern step mini-notation, inline Euclidean expansion, rest/tie disambiguation, and `:dur` colon notation.

mod euclidean_and_bends;

use super::{
    Box, CompactIdent, Expression, HashMap, Parser, REST_GLYPH, String, TIE_GLYPH, ToString,
    TokenType, Vec, is_glyph_run_char, parse_note, pattern_glyph,
};

/// Canonical quarter-note beat duration of one default 16th-note grid step (`1/16` = `0.25` beats).
pub const DEFAULT_SIXTEENTH_STEP_BEATS: f64 = 0.25;
/// Canonical quarter-note beats per 4/4 bar for bar-relative step modifiers.
pub const DEFAULT_PATTERN_BAR_BEATS: f64 = 4.0;
/// Parameter-lock key recording an explicit unitless `:n` step-count modifier (`SPEC.md` §5.2).
pub const PARAM_STEP_SPAN: &str = "step_span";
/// Unit tag marking `:Nbar` / `:Nbars` step durations pre-scaled by `DEFAULT_PATTERN_BAR_BEATS`
/// so meter-aware consumers can rescale by `beats_per_bar` while `:Nbeat` stays fixed at 1 beat.
pub const UNIT_BAR_SCALED_BEATS: &str = "bar_beats";
/// Parameter-lock key recording a signed relative-walk step delta when `:dur`/`@vel` modifiers wrap `+n`/`-n`.
pub const PARAM_RELATIVE_STEP: &str = "relative_step";
/// Parameter-lock key recording chromatic (`1.0`) vs diatonic (`0.0`) mode on a modified relative-walk step.
pub const PARAM_RELATIVE_CHROMATIC: &str = "relative_chromatic";
/// Minimum resolved step duration in beats to prevent zero or negative step lengths.
pub(super) const MIN_STEP_DURATION_BEATS: f64 = 0.001;

const PARAM_DURATION_KEY: &str = "duration";
const PARAM_DUR_KEY: &str = "dur";
const PARAM_VELOCITY_KEY: &str = "velocity";
const PARAM_CONDITION_KEY: &str = "condition";
const PARAM_POLYRHYTHM_LAYERS_KEY: &str = "polyrhythm_layers";
const UNIT_BEATS_CANONICAL: &str = "beats";
const UNIT_SECONDS_CANONICAL: &str = "s";
const UNIT_MS: &str = "ms";
const MS_PER_SECOND: f64 = 1000.0;
const SIXTEENTHS_PER_BAR: f64 = 16.0;
const MIN_SCALE_FACTOR: f64 = 1e-9;

/// Canonical step-length specification shared between parser bar-line validation
/// ([`Parser::expr_step_beats`]) and evaluator step scheduling
/// ([`crate::evaluator::Evaluator::compute_step_durs`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StepLengthSpec {
    /// Relative length in grid steps (`:n` in `SPEC.md` §5.2; `1.0` for plain steps).
    Steps(f64),
    /// Explicit musical duration in quarter-note beats (`:1bar`, `:2beats`, `:1/2`, etc.).
    Beats(f64),
}

impl StepLengthSpec {
    /// Resolves this step length to beats given `grid_step_dur` (already scaled by `time_scale`)
    /// and `time_scale`.
    #[must_use]
    pub const fn to_beats(self, grid_step_dur: f64, time_scale: f64) -> f64 {
        match self {
            Self::Steps(steps) => (steps * grid_step_dur).max(MIN_STEP_DURATION_BEATS),
            Self::Beats(beats) => {
                (beats / time_scale.max(MIN_SCALE_FACTOR)).max(MIN_STEP_DURATION_BEATS)
            }
        }
    }

    #[must_use]
    const fn scaled_by(self, factor: f64) -> Self {
        match self {
            Self::Steps(s) => Self::Steps(s * factor),
            Self::Beats(b) => Self::Beats(b * factor),
        }
    }
}

/// Resolves the [`StepLengthSpec`] of a parsed AST step expression (`SPEC.md` §5.2–§5.3).
#[must_use]
pub fn ast_step_length_spec(expr: &Expression) -> StepLengthSpec {
    match expr {
        Expression::Identifier { name, .. } => {
            if let Some(rest_tail) = name.strip_prefix('_')
                && !rest_tail.is_empty()
                && let Ok(steps) = rest_tail.parse::<f64>()
            {
                return StepLengthSpec::Steps(steps);
            }
            StepLengthSpec::Steps(1.0)
        }
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } if matches!(operator.as_str(), "*" | "/") => {
            let factor = match right.as_ref() {
                Expression::NumberLiteral { value, .. } if *value > 0.0 => {
                    if operator == "/" {
                        1.0 / *value
                    } else {
                        *value
                    }
                }
                _ => 1.0,
            };
            ast_step_length_spec(left).scaled_by(factor)
        }
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } if operator == "->" => match (ast_step_length_spec(left), ast_step_length_spec(right)) {
            (StepLengthSpec::Steps(l), StepLengthSpec::Steps(r)) => StepLengthSpec::Steps(l.max(r)),
            (l_spec, r_spec) => StepLengthSpec::Beats(
                l_spec
                    .to_beats(DEFAULT_SIXTEENTH_STEP_BEATS, 1.0)
                    .max(r_spec.to_beats(DEFAULT_SIXTEENTH_STEP_BEATS, 1.0)),
            ),
        },
        Expression::ParamLock { target, params, .. } => {
            if let Some(Expression::NumberLiteral { value, .. }) = params.get(PARAM_STEP_SPAN) {
                return StepLengthSpec::Steps(*value);
            }
            if let Some(Expression::NumberLiteral { value, unit, .. }) = params
                .get(PARAM_DURATION_KEY)
                .or_else(|| params.get(PARAM_DUR_KEY))
            {
                return match unit.as_deref() {
                    Some("bar" | "bars") => {
                        StepLengthSpec::Beats(*value * DEFAULT_PATTERN_BAR_BEATS)
                    }
                    Some(u) if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") => {
                        StepLengthSpec::Steps(1.0)
                    }
                    Some(_) | None => StepLengthSpec::Beats(*value),
                };
            }
            if let Some(Expression::StringLiteral { value, .. }) = params.get(PARAM_CONDITION_KEY)
                && let Some((num_s, den_s)) = value.split_once('/')
                && let (Ok(num), Ok(den)) = (num_s.parse::<f64>(), den_s.parse::<f64>())
                && den > 0.0
            {
                return StepLengthSpec::Beats(DEFAULT_PATTERN_BAR_BEATS * (num / den));
            }
            ast_step_length_spec(target)
        }
        Expression::SliceTransform {
            duration: Some(d), ..
        } => StepLengthSpec::Steps(*d),
        Expression::Probabilistic { expr: inner, .. } => ast_step_length_spec(inner),
        _ => StepLengthSpec::Steps(1.0),
    }
}

/// Resolves the [`StepLengthSpec`] of an evaluated runtime pattern element (`SPEC.md` §5.2–§5.3).
#[must_use]
pub fn runtime_step_length_spec(val: &crate::evaluator::values::RuntimeValue) -> StepLengthSpec {
    use crate::evaluator::values::RuntimeValue;
    match val {
        RuntimeValue::ParamLocked { base, params } => {
            if let Some(span) = params.get(PARAM_STEP_SPAN) {
                return StepLengthSpec::Steps(span.as_f64());
            }
            if !params.contains_key("step_dur")
                && let Some(d_lock) = params
                    .get(PARAM_DURATION_KEY)
                    .or_else(|| params.get(PARAM_DUR_KEY))
            {
                return StepLengthSpec::Beats(d_lock.as_f64());
            }
            runtime_step_length_spec(base)
        }
        RuntimeValue::SliceTransform {
            duration: Some(d), ..
        } => StepLengthSpec::Steps(*d),
        RuntimeValue::Stochastic { options, .. } => options
            .first()
            .map_or(StepLengthSpec::Steps(1.0), runtime_step_length_spec),
        _ => StepLengthSpec::Steps(1.0),
    }
}

impl Parser {
    /// Parses a `[...]` bracket pattern or array literal, including `|` bar-boundary markers
    /// and polyrhythm / hold param locks.
    #[inline(never)]
    pub(crate) fn parse_bracket_pattern(&mut self) -> Result<Expression, String> {
        let start_loc = self.previous().start;
        let mut segments: Vec<Vec<Expression>> = vec![Vec::new()];
        let mut completed_bars: Vec<(Vec<Expression>, crate::types::SourceLocation)> = Vec::new();
        let mut current_bar_steps: Vec<Expression> = Vec::new();

        while !self.check(&TokenType::RBracket) && !self.is_at_end() {
            if self.check(&TokenType::BarLine)
                || self.check(&TokenType::PipeChar)
                || self.check(&TokenType::SumPipe)
                || (self.check(&TokenType::Pipe) && self.peek().value.as_str() == "|")
            {
                let pipe_tok = self.advance();
                completed_bars.push((core::mem::take(&mut current_bar_steps), pipe_tok.start));
                continue;
            }
            if let Some(current_seg) = segments.last_mut() {
                let before_len = current_seg.len();
                self.parse_pattern_step_into(current_seg)?;
                current_bar_steps.extend_from_slice(&current_seg[before_len..]);
            }
            if self.match_token(&[TokenType::Comma]) && !self.check(&TokenType::RBracket) {
                if segments.len() == 1
                    && segments[0].len() == 1
                    && self.is_identifier_like()
                    && matches!(
                        self.peek().value.as_str(),
                        "hold" | PARAM_DUR_KEY | PARAM_DURATION_KEY
                    )
                    && self.peek_ahead(1).token_type == TokenType::Colon
                {
                    let key_tok = self.advance();
                    self.push_removed_literal_diag(
                        alloc::format!(
                            "RemovedSpelling: '[..., {}: ...]' tuple hold syntax is removed per SPEC.md Appendix B; use 'pat * n' or 'F4:3' instead.",
                            key_tok.value
                        ),
                        key_tok.start.line,
                        key_tok.start.column,
                        ":".to_string(),
                    );
                    self.consume(&TokenType::Colon, "Expected ':' after hold key")?;
                    let hold_expr = self.parse_expression()?;
                    self.match_token(&[TokenType::Comma]);
                    self.consume(&TokenType::RBracket, "Expected ']' after hold expression")?;
                    let target_expr = segments.remove(0).remove(0);
                    let mut params = HashMap::new();
                    params.insert(key_tok.value.to_string(), hold_expr);
                    return Ok(Expression::ParamLock {
                        target: Box::new(target_expr),
                        params,
                        loc: start_loc,
                    });
                }
                segments.push(Vec::new());
            }
        }
        let close_tok =
            self.consume(&TokenType::RBracket, "Expected ']' at end of array literal")?;

        if !completed_bars.is_empty() {
            completed_bars.push((current_bar_steps, close_tok.start));
            if Self::completed_bars_have_physical_seconds(&completed_bars) {
                self.validate_physical_seconds_bar_lines(&completed_bars);
            } else {
                self.validate_pattern_bar_lines(&completed_bars);
            }
        }

        let is_single_step_polyrhythm = self.in_pattern
            && self.paren_depth == 0
            && (self.call_depth == 0 || self.check(&TokenType::Colon))
            && segments.len() >= 2
            && segments
                .iter()
                .all(|seg| Self::is_single_musical_step_layer(seg));
        let is_polyrhythm_subdivision = segments.len() >= 2
            && (segments.iter().any(|seg| seg.len() >= 2) || is_single_step_polyrhythm);
        if is_polyrhythm_subdivision {
            let layer_arrays: Vec<Expression> = segments
                .into_iter()
                .filter(|seg| !seg.is_empty())
                .map(|seg| Expression::ArrayLiteral {
                    elements: seg,
                    loc: start_loc.clone(),
                })
                .collect();
            let mut params = HashMap::new();
            params.insert(
                PARAM_POLYRHYTHM_LAYERS_KEY.to_string(),
                Expression::NumberLiteral {
                    value: 1.0,
                    unit: None,
                    loc: start_loc.clone(),
                },
            );
            return Ok(Expression::ArrayLiteral {
                elements: vec![Expression::ParamLock {
                    target: Box::new(Expression::ArrayLiteral {
                        elements: layer_arrays,
                        loc: start_loc.clone(),
                    }),
                    params,
                    loc: start_loc.clone(),
                }],
                loc: start_loc,
            });
        }

        let elements: Vec<Expression> = segments.into_iter().flatten().collect();
        Ok(Expression::ArrayLiteral {
            elements,
            loc: start_loc,
        })
    }

    /// Parses a single pattern step inside `[ ]`, expanding SPEC §0.2 space-optional glyph runs,
    /// inline Euclidean mini-notation (`x(3, 8)`), pitch bends (`D4^2`), cluster inversions
    /// (`<C4 E4 G4>^1`), and rest durations (`_:4`, `_:1bar`, `_:1beat`).
    ///
    /// A step may push more than one element (a compact glyph run like `xoxo`, or a `..`
    /// double-rest), so results are appended to `out` rather than returned.
    pub(crate) fn parse_pattern_step_into(
        &mut self,
        out: &mut Vec<Expression>,
    ) -> Result<(), String> {
        // Compact-grid rests: `.` = one rest step (or `.:4` / `.:2.bars` multi-step rest), `..` = two rest steps.
        if self.check(&TokenType::Dot) {
            let loc = self.advance().start;
            self.push_removed_literal_diag(
                "RemovedSpelling: '.' rest is removed per SPEC.md Appendix B; use '_' for rests instead.".to_string(),
                loc.line,
                loc.column,
                "_".to_string(),
            );
            if self.match_token(&[TokenType::Colon]) {
                let locked = self.parse_colon_notation(pattern_glyph(REST_GLYPH, loc))?;
                out.push(locked);
            } else {
                out.push(pattern_glyph(REST_GLYPH, loc));
            }
            return Ok(());
        }
        if self.check(&TokenType::DotDot) {
            let loc = self.advance().start;
            self.push_removed_literal_diag(
                "RemovedSpelling: '..' rest is removed per SPEC.md Appendix B; use '_ _' for rests instead.".to_string(),
                loc.line,
                loc.column,
                "_".to_string(),
            );
            out.push(pattern_glyph(REST_GLYPH, loc.clone()));
            out.push(pattern_glyph(REST_GLYPH, loc));
            return Ok(());
        }
        // Standalone `~` = tie / hold-previous. Only a `-` glued to a following number is a
        // relative-walk interval (`-1`), handled by the normal expression path below.
        if self.at_pattern_tie() {
            let loc = self.advance().start;
            let tie = pattern_glyph(TIE_GLYPH, loc.clone());
            // `~ * 3` / `~*3` repeats the tie; `~/2` divides step span; `~:2` / `~:1bar` spans steps.
            let mut tie_expr =
                if matches!(self.peek().token_type, TokenType::Star | TokenType::Slash)
                    && self.peek_ahead(1).token_type == TokenType::Number
                {
                    let op = self.advance().value.to_string();
                    let count = self.parse_primary()?;
                    Expression::BinaryExpression {
                        operator: op,
                        left: Box::new(tie),
                        right: Box::new(count),
                        loc,
                    }
                } else {
                    tie
                };
            if self.match_token(&[TokenType::Colon]) {
                tie_expr = self.parse_colon_notation(tie_expr)?;
            }
            out.push(tie_expr);
            return Ok(());
        }
        if self.at_legacy_dash_tie() {
            let dash = self.peek();
            return Err(alloc::format!(
                "Standalone '-' is no longer a pattern tie at line {}, col {}: use '{TIE_GLYPH}' to \
                 hold the previous step (SPEC §5.1); '-' only starts a glued relative step like '-1'",
                dash.start.line,
                dash.start.column
            ));
        }
        // Space-optional glyph run: an identifier of only hit glyphs (`x`, `X`, `o`) and `_` rests
        // with length > 1 expands to one step per glyph (`xo_o` ≡ `x o _ o`).
        if self.check(&TokenType::Ident) {
            let is_glyph_run = {
                let val = &self.peek().value;
                val.len() > 1 && val.chars().all(is_glyph_run_char)
            };
            if is_glyph_run {
                let tok = self.advance();
                for ch in tok.value.chars() {
                    let mut buf = [0u8; 4];
                    out.push(pattern_glyph(ch.encode_utf8(&mut buf), tok.start.clone()));
                }
                return Ok(());
            }
        }
        // Richer step: pitch, chord, sub-group, `:dur`, `@vel`, `*n`, `?prob`, `#sym`, layering …
        // Parse in pattern context so a following `+2`/`-1` sign is recognized as the start of the
        // NEXT (relative-walk) step rather than being consumed as binary arithmetic (SPEC §0.6).
        let prev_in_pattern = self.in_pattern;
        self.in_pattern = true;
        let step_res = (|| -> Result<Expression, String> {
            let mut expr = self.parse_relational()?;
            expr = self.consume_glued_hat_bend_or_inversion(expr)?;
            if Self::is_inline_euclidean_expr(&expr) {
                expr = self.consume_glued_step_modifiers(expr)?;
            }
            if self.match_token(&[TokenType::Arrow]) {
                let loc = expr.location().clone();
                let right = self.parse_relational()?;
                expr = match right {
                    Expression::ParamLock { target, params, .. } => Expression::ParamLock {
                        target: Box::new(Expression::BinaryExpression {
                            operator: "->".to_string(),
                            left: Box::new(expr),
                            right: target,
                            loc: loc.clone(),
                        }),
                        params,
                        loc,
                    },
                    other => Expression::BinaryExpression {
                        operator: "->".to_string(),
                        left: Box::new(expr),
                        right: Box::new(other),
                        loc,
                    },
                };
            }
            Ok(expr)
        })();
        self.in_pattern = prev_in_pattern;
        let step = Self::normalize_modified_relative_step(step_res?);

        // Track N.2: Inline Euclidean mini-notation `x(3, 8)` / `C3(5, 8, 2)@0.7?0.5` / `i(3, 8)` / `<C3 E3 G3>(3, 8)`
        if let Some(expanded) = Self::try_expand_inline_euclidean(&step) {
            out.extend(expanded);
            return Ok(());
        }

        out.push(step);
        Ok(())
    }

    /// Rewrites `UnaryExpression { operator: "+" | "-", argument: SliceTransform | ParamLock }`
    /// (produced when step modifiers like `:2` or `@0.8` bind tighter than unary `+`/`-` in `+2:2`)
    /// into a `ParamLock` carrying [`PARAM_RELATIVE_STEP`] and [`PARAM_STEP_SPAN`].
    fn normalize_modified_relative_step(step: Expression) -> Expression {
        fn extract_num_unit(expr: &Expression) -> Option<(f64, Option<&str>)> {
            match expr {
                Expression::NumberLiteral { value, unit, .. } => Some((*value, unit.as_deref())),
                Expression::MemberAccess {
                    object, property, ..
                } => match object.as_ref() {
                    Expression::NumberLiteral { value, .. } => {
                        Some((*value, Some(property.as_str())))
                    }
                    _ => None,
                },
                _ => None,
            }
        }
        fn num_lit(value: f64, loc: &crate::types::SourceLocation) -> Expression {
            Expression::NumberLiteral {
                value,
                unit: None,
                loc: loc.clone(),
            }
        }

        let Expression::UnaryExpression {
            ref operator,
            ref argument,
            ref loc,
        } = step
        else {
            return step;
        };
        let sign = match operator.as_str() {
            "+" => 1.0,
            "-" => -1.0,
            _ => return step,
        };
        let resolve_delta = |value: f64, unit: Option<&str>| -> Option<(bool, f64)> {
            match unit {
                Some("semitones" | "semitone" | "st") => Some((true, sign * value)),
                Some("cents" | "cent") => Some((true, sign * value / 100.0)),
                Some("octave" | "octaves" | "oct") => Some((true, sign * value * 12.0)),
                None => Some((false, sign * value)),
                Some(_) => None,
            }
        };
        match argument.as_ref() {
            Expression::SliceTransform {
                index,
                duration,
                velocity,
                ..
            } => {
                let signed_delta = sign * (*index as f64);
                let mut params = HashMap::new();
                params.insert(PARAM_RELATIVE_STEP.to_string(), num_lit(signed_delta, loc));
                if let Some(d) = duration {
                    params.insert(PARAM_DURATION_KEY.to_string(), num_lit(*d, loc));
                    params.insert(PARAM_STEP_SPAN.to_string(), num_lit(*d, loc));
                }
                if let Some(v) = velocity {
                    params.insert(PARAM_VELOCITY_KEY.to_string(), num_lit(*v, loc));
                }
                Expression::ParamLock {
                    target: Box::new(num_lit(signed_delta, loc)),
                    params,
                    loc: loc.clone(),
                }
            }
            Expression::ParamLock {
                target: inner_target,
                params: inner_params,
                ..
            } => {
                let resolved = if let Expression::SliceTransform {
                    index,
                    duration,
                    velocity,
                    ..
                } = inner_target.as_ref()
                {
                    Some((false, sign * (*index as f64), *duration, *velocity))
                } else if let Some((val, unit)) = extract_num_unit(inner_target) {
                    resolve_delta(val, unit).map(|(ch, d)| (ch, d, None, None))
                } else {
                    None
                };
                let Some((chromatic, signed_delta, extra_dur, extra_vel)) = resolved else {
                    return step;
                };
                let mut params = inner_params.clone();
                params.insert(PARAM_RELATIVE_STEP.to_string(), num_lit(signed_delta, loc));
                if chromatic {
                    params.insert(PARAM_RELATIVE_CHROMATIC.to_string(), num_lit(1.0, loc));
                }
                if let Some(d) = extra_dur {
                    params
                        .entry(PARAM_DURATION_KEY.to_string())
                        .or_insert_with(|| num_lit(d, loc));
                    params
                        .entry(PARAM_STEP_SPAN.to_string())
                        .or_insert_with(|| num_lit(d, loc));
                } else if let Some(Expression::NumberLiteral {
                    value: d,
                    unit: None,
                    ..
                }) = params.get(PARAM_DURATION_KEY)
                {
                    let span = *d;
                    params
                        .entry(PARAM_STEP_SPAN.to_string())
                        .or_insert_with(|| num_lit(span, loc));
                }
                if let Some(v) = extra_vel {
                    params
                        .entry(PARAM_VELOCITY_KEY.to_string())
                        .or_insert_with(|| num_lit(v, loc));
                }
                Expression::ParamLock {
                    target: Box::new(num_lit(signed_delta, loc)),
                    params,
                    loc: loc.clone(),
                }
            }
            _ => step,
        }
    }

    /// True when the current `~` token is a SPEC §5.1 tie step. A `~` glued to a following
    /// operand (`~C3` legacy prefix) is handled by unary expression parsing; standalone `~` holds the previous step.
    pub(crate) fn at_pattern_tie(&self) -> bool {
        if !self.check(&TokenType::Tilde) {
            return false;
        }
        let next = self.peek_ahead(1);
        let glued_operand = next.start.offset == self.peek().end.offset
            && !matches!(
                next.token_type,
                TokenType::RBracket
                    | TokenType::Comma
                    | TokenType::Star
                    | TokenType::Slash
                    | TokenType::Colon
                    | TokenType::Pipe
                    | TokenType::RParen
                    | TokenType::Semicolon
                    | TokenType::RBrace
            );
        !glued_operand
    }

    /// True when the current `-` is a pre-SPEC-§5.1 tie: not glued to a following number, so it
    /// cannot be a relative-walk step (`-1`). Before the tie glyph became `~`, `[C4 - E4]` held C4;
    /// it now must be rejected instead of silently parsing as `C4 - (E4)` arithmetic.
    pub(crate) fn at_legacy_dash_tie(&self) -> bool {
        if !self.check(&TokenType::Minus) {
            return false;
        }
        let next = self.peek_ahead(1);
        let glued_number =
            next.start.offset == self.peek().end.offset && next.token_type == TokenType::Number;
        !glued_number
    }

    /// Lookahead for `[<number>..` — the start of a numeric slice range (`solo[0..8]`).
    ///
    /// Assumes the current token is `[`. Keeps slice parsing from swallowing terminal-setter
    /// patterns like `voice.play [x x]`, whose first inner token is a glyph identifier, not a
    /// number, and whose `..` (if any) belongs to a compact glyph grid.
    pub(crate) fn looks_like_slice_range(&self) -> bool {
        self.looks_like_postfix_slice_range()
    }

    /// In pattern context, detects a step boundary at a `+`/`-`/`~` token that is preceded by
    /// whitespace. Such an operator begins the NEXT pattern step — either a signed relative-walk
    /// step like `+2`/`-1` (SPEC §5.1) or a standalone `~` tie — and must not be consumed
    /// by the additive parser as binary arithmetic. A glued operator (`a+b`, no space) is still
    /// treated as arithmetic.
    pub(crate) fn at_pattern_step_boundary(&self) -> bool {
        if !self.in_pattern {
            return false;
        }
        let op = self.peek();
        if !matches!(
            op.token_type,
            TokenType::Plus | TokenType::Minus | TokenType::Tilde
        ) {
            return false;
        }
        if op.start.offset <= self.previous().end.offset {
            return false;
        }
        self.at_pattern_tie()
            || self.at_legacy_dash_tie()
            || (self.peek_ahead(1).start.offset == op.end.offset
                && self.peek_ahead(1).token_type == TokenType::Number)
    }

    /// In pattern context, detects a `.` that is a compact-grid **rest** step (SPEC §0.2:
    /// `[x.x.]` / `[x..x..x.]` ≡ `[x . . x . . x .]`) rather than a member-access operator.
    ///
    /// A `.` is treated as member/method access inside a pattern step when it is glued to the
    /// preceding expression (`prev.end == dot.start`) AND either:
    /// - `object` is a `NumberLiteral` or `SliceTransform` (`+7.semitones`, `2.octaves`, `6.rev`), or
    /// - `.` is immediately followed (`dot.end == next.start`) by a non-glyph-run identifier
    ///   (`Cmaj7.drop2()`, `G7.inv(2)`, `Cmaj7.spread()`, `Cmaj7.inv(1).drop2()`).
    ///
    /// Any other `.` — one that is whitespace-preceded, followed by `.`/`..`/`]`/whitespace, or
    /// followed by a drum glyph run (`[x.x.x.x.]`) — terminates the current step and is emitted as
    /// a rest by `parse_pattern_step_into`.
    pub(crate) fn at_pattern_dot_rest(&self, object: &Expression) -> bool {
        if !self.in_pattern || !self.check(&TokenType::Dot) {
            return false;
        }
        let dot = self.peek();
        let glued = dot.start.offset == self.previous().end.offset;
        if !glued {
            return true;
        }
        if matches!(
            object,
            Expression::NumberLiteral { .. } | Expression::SliceTransform { .. }
        ) {
            return false;
        }
        let next = self.peek_ahead(1);
        let next_glued = next.start.offset == dot.end.offset;
        let next_is_method_or_prop = next_glued
            && matches!(
                next.token_type,
                TokenType::Ident
                    | TokenType::Every
                    | TokenType::Filter
                    | TokenType::Scale
                    | TokenType::Mod
                    | TokenType::Loop
                    | TokenType::Sample
                    | TokenType::Seq
            )
            && !next.value.is_empty()
            && !next.value.chars().all(is_glyph_run_char);
        !next_is_method_or_prop
    }

    /// Parses `:dur` / `:condition` notation attached to a step item (`C3:4`, `C3:1bar`, `_:4`, `_:1bar`, `1:1beat`).
    pub(crate) fn parse_colon_notation(&mut self, expr: Expression) -> Result<Expression, String> {
        if let Expression::Identifier { ref name, ref loc } = expr
            && name.eq_ignore_ascii_case("chord")
        {
            self.push_removed_literal_diag(
                "RemovedSpelling: 'chord:...' step is removed per SPEC.md Appendix B; use a 'harmony [...]' timeline or write chord symbols directly.".to_string(),
                loc.line,
                loc.column,
                "harmony [Cm9]".to_string(),
            );
        }
        let mut dur_expr = if self.check(&TokenType::Exclamation) {
            let bang_loc = self.advance().start;
            let next_expr = self.parse_primary()?;
            if let Expression::NumberLiteral {
                value: 1.0,
                unit: Some(ref u),
                ..
            } = next_expr
                && u.eq_ignore_ascii_case("st")
            {
                Expression::Identifier {
                    name: CompactIdent::new("!1st"),
                    loc: bang_loc,
                }
            } else {
                next_expr
            }
        } else {
            self.parse_primary()?
        };
        if let Expression::NumberLiteral {
            value,
            unit: ref mut u_slot @ None,
            ..
        } = dur_expr
            && self.check(&TokenType::Dot)
            && self.peek().start.offset == self.previous().end.offset
            && matches!(
                self.peek_ahead(1).value.to_ascii_lowercase().as_str(),
                "bar" | "bars" | "beat" | "beats" | "ms" | "s" | "sec" | "secs"
            )
        {
            self.advance();
            let u_tok = self.advance();
            self.emit_removed_dot_unit_tok(value, &u_tok);
            *u_slot = Some(u_tok.value.to_ascii_lowercase());
        }

        // Unitless rest `:N` / `:num/den` sigils flatten to `_N`; unit-qualified `_:1bar` / `_:1beat`
        // preserve their explicit bar/beat unit in `ParamLock` so odd meters and grid divisors scale accurately.
        if let Expression::Identifier { ref name, ref loc } = expr
            && (name == "_" || name == "rest")
            && let Expression::NumberLiteral {
                value, unit: None, ..
            } = dur_expr
        {
            if self.match_token(&[TokenType::Slash]) {
                let denom_expr = self.parse_primary()?;
                let denom = match denom_expr {
                    Expression::NumberLiteral { value: d, .. } if d > 0.0 => d,
                    _ => 1.0,
                };
                let step_count = ((value / denom) * SIXTEENTHS_PER_BAR).round().max(1.0) as usize;
                return Ok(Expression::Identifier {
                    name: alloc::format!("_{step_count}").into(),
                    loc: loc.clone(),
                });
            }
            let step_count = value.round().max(1.0) as usize;
            return Ok(Expression::Identifier {
                name: alloc::format!("_{step_count}").into(),
                loc: loc.clone(),
            });
        }

        let mut condition_val: Option<String> = None;
        let mut dur_val: Option<f64> = None;
        let mut dur_unit: Option<String> = None;
        let mut step_span_val: Option<f64> = None;
        let mut vel_from_slice: Option<f64> = None;
        let mut extra_locks: HashMap<String, Expression> = HashMap::new();

        match dur_expr {
            Expression::NumberLiteral {
                value,
                unit: Some(ref u),
                ref loc,
            } if u == "st" || u == "nd" || u == "rd" || u == "th" => {
                let cond = alloc::format!("{}{}", value as usize, u);
                let sug = alloc::format!("?{cond}");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: ':{cond}' colon step condition is removed per SPEC.md Appendix B; use '{sug}' instead."
                    ),
                    loc.line,
                    loc.column,
                    sug,
                );
                condition_val = Some(cond);
            }
            Expression::Identifier { ref name, ref loc } if self.check(&TokenType::LParen) => {
                let (args, named_args) = self.parse_call_arguments()?;
                if let Some(arg) = args.first() {
                    let lower = name.to_ascii_lowercase();
                    match lower.as_str() {
                        "vel" | PARAM_VELOCITY_KEY | "vol" => {
                            extra_locks.insert(PARAM_VELOCITY_KEY.to_string(), arg.clone());
                        }
                        "pitch" | "pitch_shift" | "transpose" => {
                            extra_locks.insert("pitch".to_string(), arg.clone());
                            extra_locks.insert("pitch_shift".to_string(), arg.clone());
                        }
                        "prob" | "probability" | "chance" => {
                            extra_locks.insert("prob".to_string(), arg.clone());
                        }
                        PARAM_DUR_KEY | PARAM_DURATION_KEY => {
                            extra_locks.insert(PARAM_DURATION_KEY.to_string(), arg.clone());
                        }
                        _ => {
                            extra_locks.insert(lower, arg.clone());
                        }
                    }
                } else if name.eq_ignore_ascii_case("reverse") || name.eq_ignore_ascii_case("rev") {
                    extra_locks.insert(
                        "reverse".to_string(),
                        Expression::Identifier {
                            name: CompactIdent::new("true"),
                            loc: loc.clone(),
                        },
                    );
                }
                if let Some(na) = named_args {
                    extra_locks.extend(na);
                }
            }
            Expression::Identifier { ref name, ref loc }
                if name.eq_ignore_ascii_case("reverse") || name.eq_ignore_ascii_case("rev") =>
            {
                extra_locks.insert(
                    "reverse".to_string(),
                    Expression::Identifier {
                        name: CompactIdent::new("true"),
                        loc: loc.clone(),
                    },
                );
            }
            Expression::Identifier { ref name, ref loc }
                if name.eq_ignore_ascii_case("not_1st")
                    || name.eq_ignore_ascii_case("not_first")
                    || name.eq_ignore_ascii_case("!1st")
                    || name.eq_ignore_ascii_case("fill")
                    || name.eq_ignore_ascii_case("odd")
                    || name.eq_ignore_ascii_case("even")
                    || name.eq_ignore_ascii_case("1st")
                    || name.eq_ignore_ascii_case("2nd")
                    || name.eq_ignore_ascii_case("3rd")
                    || name.eq_ignore_ascii_case("4th")
                    || name.eq_ignore_ascii_case("first") =>
            {
                let sug = alloc::format!("?{name}");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: ':{name}' colon step condition is removed per SPEC.md Appendix B; use '{sug}' instead."
                    ),
                    loc.line,
                    loc.column,
                    sug,
                );
                condition_val = Some(name.to_string());
            }
            Expression::NumberLiteral {
                value: num1,
                unit: None,
                ..
            } if self.match_token(&[TokenType::Slash]) => {
                let denom_expr = self.parse_primary()?;
                if let Expression::NumberLiteral { value: num2, .. } = denom_expr {
                    condition_val = Some(alloc::format!("{}/{}", num1 as usize, num2 as usize));
                } else {
                    dur_val = Some(num1);
                    step_span_val = Some(num1);
                }
            }
            Expression::NumberLiteral { value, unit, loc } => {
                if let Some(u) = unit {
                    if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") {
                        self.push_removed_literal_diag(
                            alloc::format!(
                                "RemovedSpelling: ':{value}{u}' triplet step modifier is removed per SPEC.md Appendix B; use pattern division '/8t' or a sub-group ':length' instead."
                            ),
                            loc.line,
                            loc.column,
                            "/8t".to_string(),
                        );
                        step_span_val = Some(1.0);
                        dur_val = Some(1.0);
                    } else if u == UNIT_MS {
                        dur_val = Some(value / MS_PER_SECOND);
                        dur_unit = Some(UNIT_SECONDS_CANONICAL.to_string());
                    } else if u == "bars" || u == "bar" {
                        dur_val = Some(value * DEFAULT_PATTERN_BAR_BEATS);
                        dur_unit = Some(UNIT_BAR_SCALED_BEATS.to_string());
                    } else if u == UNIT_BEATS_CANONICAL || u == "beat" {
                        dur_val = Some(value);
                        dur_unit = Some(UNIT_BEATS_CANONICAL.to_string());
                    } else {
                        dur_val = Some(value);
                        dur_unit = Some(u);
                    }
                } else {
                    step_span_val = Some(value);
                    dur_val = Some(value);
                }
            }
            Expression::SliceTransform {
                index, velocity, ..
            } => {
                step_span_val = Some(index as f64);
                dur_val = Some(index as f64);
                vel_from_slice = velocity;
            }
            _ => {}
        }

        let vel_val = if self.match_token(&[TokenType::At]) {
            let vel_expr = self.parse_primary()?;
            match vel_expr {
                Expression::NumberLiteral { value, .. } => Some(self.normalize_velocity(value)),
                _ => vel_from_slice,
            }
        } else {
            vel_from_slice
        };
        let loc = expr.location().clone();
        let mut params = extra_locks;
        if let Some(c) = condition_val {
            params.insert(
                PARAM_CONDITION_KEY.to_string(),
                Expression::StringLiteral {
                    value: c,
                    loc: loc.clone(),
                },
            );
        }
        if let Some(d) = dur_val {
            params.insert(
                PARAM_DURATION_KEY.to_string(),
                Expression::NumberLiteral {
                    value: d,
                    unit: dur_unit,
                    loc: loc.clone(),
                },
            );
        }
        if let Some(span) = step_span_val
            && !matches!(expr, Expression::NumberLiteral { .. })
        {
            params.insert(
                PARAM_STEP_SPAN.to_string(),
                Expression::NumberLiteral {
                    value: span,
                    unit: None,
                    loc: loc.clone(),
                },
            );
        }
        if let Some(v) = vel_val {
            params.insert(
                PARAM_VELOCITY_KEY.to_string(),
                Expression::NumberLiteral {
                    value: v,
                    unit: None,
                    loc: loc.clone(),
                },
            );
        }
        Self::normalize_step_lock_gain_db(&mut params);

        match expr {
            Expression::NoteLiteral {
                note,
                midi,
                freq,
                loc: n_loc,
            } => Ok(Expression::ParamLock {
                target: Box::new(Expression::NoteLiteral {
                    note,
                    midi,
                    freq,
                    loc: n_loc,
                }),
                params,
                loc,
            }),
            Expression::Identifier { name, loc: i_loc } => Ok(Expression::ParamLock {
                target: Box::new(Expression::Identifier { name, loc: i_loc }),
                params,
                loc,
            }),
            Expression::ArrayLiteral {
                elements,
                loc: a_loc,
            } => Ok(Expression::ParamLock {
                target: Box::new(Expression::ArrayLiteral {
                    elements,
                    loc: a_loc,
                }),
                params,
                loc,
            }),
            Expression::NumberLiteral {
                value,
                unit,
                loc: num_loc,
            } => {
                let has_explicit_unit = params
                    .get(PARAM_DURATION_KEY)
                    .is_some_and(|e| matches!(e, Expression::NumberLiteral { unit: Some(_), .. }));
                if has_explicit_unit
                    || params
                        .keys()
                        .any(|k| k != PARAM_DURATION_KEY && k != PARAM_VELOCITY_KEY)
                {
                    if let Some(span) = step_span_val {
                        params.insert(
                            PARAM_STEP_SPAN.to_string(),
                            Expression::NumberLiteral {
                                value: span,
                                unit: None,
                                loc: loc.clone(),
                            },
                        );
                    }
                    Ok(Expression::ParamLock {
                        target: Box::new(Expression::NumberLiteral {
                            value,
                            unit,
                            loc: num_loc,
                        }),
                        params,
                        loc,
                    })
                } else {
                    Ok(Expression::SliceTransform {
                        index: value as usize,
                        pitch_shift: None,
                        reverse: false,
                        duration: dur_val,
                        velocity: vel_val,
                        loc,
                    })
                }
            }
            Expression::SliceTransform { .. } => Ok(Expression::ParamLock {
                target: Box::new(expr),
                params,
                loc,
            }),
            Expression::ParamLock {
                target,
                params: mut prev_params,
                loc: p_loc,
            } => {
                prev_params.extend(params);
                Ok(Expression::ParamLock {
                    target,
                    params: prev_params,
                    loc: p_loc,
                })
            }
            other => {
                if params.is_empty() {
                    Ok(other)
                } else {
                    Ok(Expression::ParamLock {
                        target: Box::new(other),
                        params,
                        loc,
                    })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::compile;

    #[test]
    fn bar_pipes_inside_pattern_brackets_accept_whole_bars_and_flag_misplaced() {
        let valid = compile(
            "bpm: 120\ndrums = Drum(kit: #punchy_dance)\ndrums.kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _ | x _ _ _ x _ _ _ x _ _ _ x _ _ _]\n",
        );
        assert!(
            valid.diagnostics.is_empty(),
            "valid 16-step bars separated by | should emit zero diagnostics: {:?}",
            valid.diagnostics
        );

        let valid_colon = compile(
            "bpm: 120\nlead = PolySynth()\nlead [C4:1bar | D4:2beats E4:2beats | F4:8 G4:8]\n",
        );
        assert!(
            valid_colon.diagnostics.is_empty(),
            "valid colon-duration bars separated by | should emit zero diagnostics: {:?}",
            valid_colon.diagnostics
        );

        let invalid = compile(
            "bpm: 120\ndrums = Drum(kit: #punchy_dance)\ndrums.kick [x _ _ _ x _ _ _ | x _ _ _ x _ _ _ x _ _ _ x _ _ _]\n",
        );
        assert!(
            invalid
                .diagnostics
                .iter()
                .any(|d| d.message.contains("BarLineMisplaced")),
            "expected BarLineMisplaced diagnostic for 2-beat bar before '|', got: {:?}",
            invalid.diagnostics
        );
    }
}
