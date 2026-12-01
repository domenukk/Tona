//! Primary literals, velocity/probability modifiers, dot-unit diagnostics, and script entry points.

mod cursor;
mod postfix;
#[cfg(test)]
mod unit_tests;

use super::{
    Box, CallArguments, Expression, HashMap, Parser, Program, String, ToString, TokenType, Vec,
    parse_note, vec,
};

#[must_use]
fn canonical_unit_for_removed_dot(property: &str) -> Option<&'static str> {
    match property.to_ascii_lowercase().as_str() {
        "hz" => Some("hz"),
        "khz" => Some("khz"),
        "ms" => Some("ms"),
        "s" | "sec" | "secs" => Some("s"),
        "db" | "dbfs" => Some("db"),
        "bar" | "bars" => Some("bars"),
        "beat" | "beats" | "bt" => Some("beats"),
        "st" | "semitone" | "semitones" => Some("semitones"),
        "cent" | "cents" => Some("cents"),
        "oct" | "octave" | "octaves" => Some("octaves"),
        _ => None,
    }
}

impl Parser {
    pub(crate) fn push_removed_literal_diag(
        &mut self,
        msg: String,
        line: usize,
        col: usize,
        sug: String,
    ) {
        let mut diag = crate::types::Diagnostic::new(
            msg,
            line.max(1),
            col.max(1),
            crate::types::constants::SEVERITY_ERROR,
        )
        .with_code(crate::types::DiagnosticCode::RemovedSpelling);
        diag.help = Some(alloc::format!("use '{sug}'").into());
        diag.suggestion = Some(sug.into());
        self.diagnostics.push(diag);
    }

    pub(crate) fn check_removed_dot_unit(
        &mut self,
        expr: &Expression,
        property: &str,
        loc: &crate::types::SourceLocation,
    ) {
        let Expression::NumberLiteral { value, .. } = expr else {
            return;
        };
        if let Some(unit) = canonical_unit_for_removed_dot(property) {
            let effective_unit = if (value.abs() - 1.0).abs() < 1e-9 {
                match unit {
                    "bars" => "bar",
                    "beats" => "beat",
                    "semitones" => "semitone",
                    "cents" => "cent",
                    "octaves" => "octave",
                    other => other,
                }
            } else {
                unit
            };
            let sug = alloc::format!("{value}{effective_unit}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: dot-qualified unit '.{property}' is removed per SPEC.md Appendix B; write '{sug}' without '.' instead."
                ),
                loc.line,
                loc.column,
                sug,
            );
        }
    }

    /// Emits `RemovedSpelling` when a dot-qualified unit token (e.g. `2.bars`, `-2.db`, `1.bar`)
    /// is consumed inside `song`, `mix`, `live`, or `:dur` blocks.
    pub(crate) fn emit_removed_dot_unit_tok(
        &mut self,
        base_num: f64,
        unit_tok: &crate::types::Token,
    ) {
        let prop = unit_tok.value.as_str();
        if let Some(unit) = canonical_unit_for_removed_dot(prop) {
            let effective_unit = if (base_num.abs() - 1.0).abs() < 1e-9 {
                match unit {
                    "bars" => "bar",
                    "beats" => "beat",
                    "semitones" => "semitone",
                    "cents" => "cent",
                    "octaves" => "octave",
                    other => other,
                }
            } else {
                unit
            };
            let sug = alloc::format!("{base_num}{effective_unit}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: dot-qualified unit '.{prop}' is removed per SPEC.md Appendix B; write '{sug}' without '.' instead."
                ),
                unit_tok.start.line,
                unit_tok.start.column,
                sug,
            );
        }
    }

    pub(crate) fn normalize_velocity(&mut self, value: f64) -> f64 {
        const INT_EPSILON: f64 = 1.0e-9;
        let is_exact_int = value.is_finite() && (value - value.round()).abs() < INT_EPSILON;
        if self.match_token(&[TokenType::Percent]) {
            let pct_loc = self.previous().start;
            let norm = (value / 100.0).clamp(0.0, 1.0);
            let sug = alloc::format!("@{norm}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: '@{value}%' percentage velocity is removed per SPEC.md Appendix B; use '{sug}' instead."
                ),
                pct_loc.line,
                pct_loc.column,
                sug,
            );
            norm
        } else if !value.is_finite()
            || value < 0.0
            || (value > 1.0 && !is_exact_int)
            || value > 127.0
        {
            let v_loc = self.previous().start;
            self.diagnostics.push(crate::types::Diagnostic::new(
                alloc::format!(
                    "Step velocity '@{value}' is out of range; expected a normalized value in 0.0..=1.0 (SPEC.md §5.2)."
                ),
                v_loc.line.max(1),
                v_loc.column.max(1),
                crate::types::constants::SEVERITY_ERROR,
            ));
            value.clamp(0.0, 1.0)
        } else if (2.0..=10.0).contains(&value) {
            let v_loc = self.previous().start;
            let norm = value / 10.0;
            let sug = alloc::format!("@{norm}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: '@{value}' tenths velocity shorthand is removed per SPEC.md Appendix B; use normalized '{sug}' (0.0..1.0) instead."
                ),
                v_loc.line,
                v_loc.column,
                sug,
            );
            norm
        } else if value > 10.0 {
            let v_loc = self.previous().start;
            let norm = (value / 100.0).clamp(0.0, 1.0);
            let sug = alloc::format!("@{norm}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: '@{value}' velocity shorthand (> 1.0) is removed per SPEC.md Appendix B; use normalized '{sug}' (0.0..1.0) instead."
                ),
                v_loc.line,
                v_loc.column,
                sug,
            );
            norm
        } else {
            value
        }
    }

    pub(crate) fn normalize_probability(&mut self, value: f64) -> f64 {
        let p = if self.match_token(&[TokenType::Percent]) {
            let pct_loc = self.previous().start;
            let norm = (value / 100.0).clamp(0.0, 1.0);
            let sug = alloc::format!("?{norm}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: '?{value}%' percentage probability is removed per SPEC.md Appendix B; use '{sug}' instead."
                ),
                pct_loc.line,
                pct_loc.column,
                sug,
            );
            norm
        } else if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            let p_loc = self.previous().start;
            self.diagnostics.push(crate::types::Diagnostic::new(
                alloc::format!(
                    "Step probability '?{value}' is out of range; expected 0.0..=1.0 (SPEC.md §5.2)."
                ),
                p_loc.line.max(1),
                p_loc.column.max(1),
                crate::types::constants::SEVERITY_ERROR,
            ));
            value.clamp(0.0, 1.0)
        } else {
            value
        };
        p.clamp(0.0, 1.0)
    }

    fn is_ordinal_or_of_unit(u: &str) -> bool {
        let lower = u.to_ascii_lowercase();
        matches!(lower.as_str(), "st" | "nd" | "rd" | "th")
            || lower
                .strip_prefix("of")
                .is_some_and(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_digit()))
    }

    fn is_step_condition_ident(s: &str) -> bool {
        let lower = s.to_ascii_lowercase();
        matches!(
            lower.as_str(),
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
        ) || lower.split_once("of").is_some_and(|(n, m)| {
            !n.is_empty()
                && !m.is_empty()
                && n.chars().all(|c| c.is_ascii_digit())
                && m.chars().all(|c| c.is_ascii_digit())
        })
    }

    pub(super) fn try_parse_question_step_condition(&mut self) -> Option<String> {
        if self.peek().start.offset != self.previous().end.offset {
            return None;
        }
        if self.check(&TokenType::Number) {
            if let Some(ref u) = self.peek().unit
                && Self::is_ordinal_or_of_unit(u)
            {
                let tok = self.advance();
                let unit_lower = tok.unit.as_deref().unwrap_or("").to_ascii_lowercase();
                return Some(alloc::format!("{}{unit_lower}", tok.value));
            }
            if self.peek().unit.is_none()
                && self.peek_ahead(1).start.offset == self.peek().end.offset
            {
                if self.peek_ahead(1).token_type == TokenType::Ident
                    && Self::is_ordinal_or_of_unit(&self.peek_ahead(1).value)
                {
                    let num_tok = self.advance();
                    let suf_tok = self.advance();
                    return Some(alloc::format!(
                        "{}{}",
                        num_tok.value,
                        suf_tok.value.to_ascii_lowercase()
                    ));
                }
                if self.peek_ahead(1).token_type == TokenType::Slash
                    && self.peek_ahead(2).token_type == TokenType::Number
                    && self.peek_ahead(2).start.offset == self.peek_ahead(1).end.offset
                {
                    let num1 = self.advance();
                    let _slash = self.advance();
                    let num2 = self.advance();
                    return Some(alloc::format!("{}/{}", num1.value, num2.value));
                }
            }
        }
        if self.is_identifier_like() && Self::is_step_condition_ident(&self.peek().value) {
            let tok = self.advance();
            return Some(tok.value.to_ascii_lowercase());
        }
        None
    }

    pub(crate) fn parse_at_velocity(&mut self, expr: Expression) -> Result<Expression, String> {
        let vel_expr = self.parse_primary()?;
        let vel_val = match vel_expr {
            Expression::NumberLiteral { value, .. } => Some(self.normalize_velocity(value)),
            _ => None,
        };
        let loc = expr.location().clone();
        match expr {
            Expression::NumberLiteral { value, .. } => Ok(Expression::SliceTransform {
                index: value as usize,
                pitch_shift: None,
                reverse: false,
                duration: None,
                velocity: vel_val,
                loc,
            }),
            Expression::ParamLock {
                target,
                mut params,
                loc: p_loc,
            } => {
                if let Some(v) = vel_val {
                    params.insert(
                        "velocity".to_string(),
                        Expression::NumberLiteral {
                            value: v,
                            unit: None,
                            loc,
                        },
                    );
                }
                Ok(Expression::ParamLock {
                    target,
                    params,
                    loc: p_loc,
                })
            }
            other => {
                let mut params = HashMap::new();
                if let Some(v) = vel_val {
                    params.insert(
                        "velocity".to_string(),
                        Expression::NumberLiteral {
                            value: v,
                            unit: None,
                            loc: loc.clone(),
                        },
                    );
                }
                Ok(Expression::ParamLock {
                    target: Box::new(other),
                    params,
                    loc,
                })
            }
        }
    }

    fn try_consume_dotted_named_arg_key(&mut self) -> Result<Option<String>, String> {
        const DOT_SEGMENT_STRIDE: usize = 2;
        const MIN_DOTTED_COLON_LOOKAHEAD: usize = 3;
        if !self.is_identifier_like() || self.peek_ahead(1).token_type != TokenType::Dot {
            return Ok(None);
        }
        let mut look = 1usize;
        while self.peek_ahead(look).token_type == TokenType::Dot
            && Self::is_identifier_like_token(&self.peek_ahead(look + 1).token_type)
        {
            look += DOT_SEGMENT_STRIDE;
        }
        if look < MIN_DOTTED_COLON_LOOKAHEAD || self.peek_ahead(look).token_type != TokenType::Colon
        {
            return Ok(None);
        }
        let seg_count = (look - 1) / DOT_SEGMENT_STRIDE;
        let first = self.advance();
        let mut key = first.value.to_string();
        for _ in 0..seg_count {
            self.consume(&TokenType::Dot, "Expected '.' in dotted named argument")?;
            let seg = self.advance();
            key.push('.');
            key.push_str(&seg.value);
        }
        self.consume(
            &TokenType::Colon,
            "Expected ':' after dotted named argument",
        )?;
        Ok(Some(key))
    }

    pub(crate) fn parse_call_arguments(&mut self) -> Result<CallArguments, String> {
        self.consume(&TokenType::LParen, "Expected '(' for arguments")?;
        self.call_depth += 1;
        let res = (|| -> Result<CallArguments, String> {
            let mut args = Vec::new();
            let mut named_args = HashMap::new();
            let mut seen_named = false;

            if !self.check(&TokenType::RParen) {
                loop {
                    if self.is_identifier_like()
                        && self.peek_ahead(1).token_type == TokenType::Colon
                    {
                        let key_tok = self.advance();
                        let key_name = key_tok.value.to_string();
                        self.consume(&TokenType::Colon, "Expected ':' after named argument key")?;
                        let val = self.parse_expression()?;
                        if named_args.contains_key(&key_name) {
                            self.diagnostics.push(crate::types::Diagnostic::new(
                                alloc::format!(
                                    "Duplicate named argument '{key_name}:' in call (SPEC.md §8.2)."
                                ),
                                key_tok.start.line.max(1),
                                key_tok.start.column.max(1),
                                crate::types::constants::SEVERITY_ERROR,
                            ));
                        }
                        named_args.insert(key_name, val);
                        seen_named = true;
                    } else {
                        let key_start = self.peek().start.clone();
                        if let Some(dotted_key) = self.try_consume_dotted_named_arg_key()? {
                            let val = self.parse_expression()?;
                            if named_args.contains_key(&dotted_key) {
                                self.diagnostics.push(crate::types::Diagnostic::new(
                                    alloc::format!(
                                        "Duplicate named argument '{dotted_key}:' in call (SPEC.md §8.2)."
                                    ),
                                    key_start.line.max(1),
                                    key_start.column.max(1),
                                    crate::types::constants::SEVERITY_ERROR,
                                ));
                            }
                            named_args.insert(dotted_key, val);
                            seen_named = true;
                        } else {
                            let pos_expr = self.parse_expression()?;
                            let is_legacy_sweep_curve_tag =
                                matches!(pos_expr, Expression::SymbolTag { .. })
                                    && named_args.contains_key("from")
                                    && named_args.contains_key("to");
                            if seen_named && !is_legacy_sweep_curve_tag {
                                let pl = pos_expr.location();
                                self.diagnostics.push(crate::types::Diagnostic::new(
                                    String::from(
                                        "Positional argument cannot follow a named argument (SPEC.md §8.2).",
                                    ),
                                    pl.line.max(1),
                                    pl.column.max(1),
                                    crate::types::constants::SEVERITY_ERROR,
                                ));
                            }
                            args.push(pos_expr);
                        }
                    }

                    if !self.match_token(&[TokenType::Comma]) || self.check(&TokenType::RParen) {
                        break;
                    }
                }
            }

            self.consume(&TokenType::RParen, "Expected ')' after arguments")?;
            let named_opt = if named_args.is_empty() {
                None
            } else {
                Some(named_args)
            };
            Ok((args, named_opt))
        })();
        self.call_depth -= 1;
        res
    }

    pub(crate) fn parse_primary(&mut self) -> Result<Expression, String> {
        if self.match_token(&[TokenType::Number]) {
            let prev = self.previous();
            return Ok(Expression::NumberLiteral {
                value: prev
                    .num_value
                    .unwrap_or_else(|| prev.value.parse::<f64>().unwrap_or(0.0)),
                unit: prev.unit.map(|u| u.to_string()),
                loc: prev.start,
            });
        }

        if self.match_token(&[TokenType::String]) {
            let prev = self.previous();
            return Ok(Expression::StringLiteral {
                value: prev.value.to_string(),
                loc: prev.start,
            });
        }

        if self.match_token(&[TokenType::LogicalOr]) {
            let loc = self.previous().start;
            self.lambda_params.push(Vec::new());
            let body = self.parse_lambda_body();
            self.lambda_params.pop();
            let body = body?;
            return Ok(Expression::Lambda {
                params: Vec::new(),
                body: Box::new(body),
                loc,
            });
        }

        if self.match_token(&[TokenType::PipeChar]) {
            let loc = self.previous().start;
            let mut params = Vec::new();
            if !self.check(&TokenType::PipeChar) {
                loop {
                    let tok = self.advance();
                    if matches!(
                        tok.token_type,
                        TokenType::Ident | TokenType::RomanNum | TokenType::Note
                    ) && crate::parser::expressions::is_plain_name(&tok.value)
                    {
                        params.push(tok.value.to_string());
                    } else {
                        return Err(alloc::format!(
                            "Expected parameter name in lambda at line {}, column {}, found {:?}",
                            tok.start.line,
                            tok.start.column,
                            tok.value
                        ));
                    }
                    if self.match_token(&[TokenType::Comma]) {
                        continue;
                    }
                    break;
                }
            }
            self.consume(&TokenType::PipeChar, "Expected '|' after lambda parameters")?;
            self.lambda_params.push(params.clone());
            let body = self.parse_lambda_body();
            self.lambda_params.pop();
            let body = body?;
            return Ok(Expression::Lambda {
                params,
                body: Box::new(body),
                loc,
            });
        }

        if self.match_token(&[TokenType::Note]) {
            let prev = self.previous();
            if self.is_lambda_param(&prev.value) {
                return Ok(Expression::Identifier {
                    name: prev.value.clone(),
                    loc: prev.start,
                });
            }
            let note = parse_note(&prev.value)
                .ok_or_else(|| alloc::format!("Invalid note literal '{}'", prev.value))?;
            return Ok(Expression::NoteLiteral {
                note: prev.value.to_string(),
                midi: note.midi,
                freq: note.freq,
                loc: prev.start,
            });
        }

        if self.match_token(&[TokenType::RomanNum]) {
            let prev = self.previous();
            if self.is_lambda_param(&prev.value) {
                return Ok(Expression::Identifier {
                    name: prev.value.clone(),
                    loc: prev.start,
                });
            }
            let quality = if prev.value.chars().any(|c| c.is_ascii_lowercase()) {
                "minor"
            } else {
                "major"
            };

            return Ok(Expression::RomanNumeral {
                numeral: prev.value.to_string(),
                degree: 0,
                quality: quality.to_string(),
                loc: prev.start,
            });
        }

        if self.match_token(&[TokenType::SymbolTag]) {
            let prev = self.previous();
            return Ok(Expression::SymbolTag {
                tag: prev.value.to_string(),
                loc: prev.start,
            });
        }

        if self.match_token(&[TokenType::LBracket]) {
            return self.parse_bracket_primary();
        }

        if self.match_token(&[TokenType::PipeRev]) {
            return self.parse_chord_cluster_primary();
        }

        if self.match_token(&[TokenType::LBrace]) {
            return self.parse_brace_primary();
        }

        if self.match_token(&[TokenType::LParen]) {
            return self.parse_paren_group();
        }

        if self.is_identifier_like() {
            let prev = self.advance();
            return Ok(Expression::Identifier {
                name: prev.value,
                loc: prev.start,
            });
        }

        let peek_tok = self.peek();
        Err(alloc::format!(
            "Unexpected token '{}' at line {}, column {}",
            peek_tok.value,
            peek_tok.start.line,
            peek_tok.start.column
        ))
    }

    #[inline(never)]
    fn parse_bracket_primary(&mut self) -> Result<Expression, String> {
        self.parse_bracket_pattern()
    }

    /// Converts `gain` / `vol` / `volume` / `level` / `amp` step locks written with `db` units into linear gain ratios.
    pub(crate) fn normalize_step_lock_gain_db(params: &mut HashMap<String, Expression>) {
        let mut normalized_gain = None;
        for (key, expr) in params.iter() {
            if matches!(
                key.trim().to_ascii_lowercase().as_str(),
                "gain" | "vol" | "volume" | "level" | "amp"
            ) && let Some(rewritten) = normalize_step_lock_gain_expr(expr)
            {
                normalized_gain = Some((key.clone(), rewritten));
                break;
            }
        }
        if let Some((orig_key, lin_expr)) = normalized_gain {
            params.remove(&orig_key);
            params.insert(crate::types::constants::PARAM_GAIN.to_string(), lin_expr);
        }
    }

    pub(super) fn parse_colon_postfix_expr(
        &mut self,
        expr: Expression,
    ) -> Result<Expression, String> {
        match expr {
            Expression::Probabilistic {
                expr: inner,
                probability,
                loc,
            } => Ok(Expression::Probabilistic {
                expr: Box::new(self.parse_colon_postfix_expr(*inner)?),
                probability,
                loc,
            }),
            Expression::NumberLiteral {
                value,
                ref unit,
                ref loc,
            } if unit.is_some() || value < 0.0 || (value - value.round()).abs() > 1.0e-9 => {
                let placeholder = Expression::Identifier {
                    name: crate::types::CompactIdent::new("__num_span__"),
                    loc: loc.clone(),
                };
                match self.parse_colon_notation(placeholder)? {
                    Expression::ParamLock {
                        params, loc: p_loc, ..
                    } => Ok(Expression::ParamLock {
                        target: Box::new(expr),
                        params,
                        loc: p_loc,
                    }),
                    other => Ok(other),
                }
            }
            other => self.parse_colon_notation(other),
        }
    }
}

#[must_use]
fn db_literal_to_linear_expr(expr: &Expression) -> Option<Expression> {
    let db = step_lock_db_literal(expr)?;
    let lin = f64::from(audio_engine::fast_math::db_to_linear(db as f32));
    Some(Expression::NumberLiteral {
        value: lin,
        unit: None,
        loc: expr.location().clone(),
    })
}

#[must_use]
fn normalize_step_lock_gain_expr(expr: &Expression) -> Option<Expression> {
    if let Some(lin_expr) = db_literal_to_linear_expr(expr) {
        return Some(lin_expr);
    }
    match expr {
        Expression::Choose {
            choices,
            weights,
            loc,
        } => {
            let mut any_changed = false;
            let new_choices: Vec<Expression> = choices
                .iter()
                .map(|choice| match choice {
                    Expression::ArrayLiteral {
                        elements,
                        loc: arr_loc,
                    } => {
                        let new_elems: Vec<Expression> = elements
                            .iter()
                            .map(|el| {
                                if let Some(lin_el) = db_literal_to_linear_expr(el) {
                                    any_changed = true;
                                    lin_el
                                } else {
                                    el.clone()
                                }
                            })
                            .collect();
                        Expression::ArrayLiteral {
                            elements: new_elems,
                            loc: arr_loc.clone(),
                        }
                    }
                    other => {
                        if let Some(lin_c) = db_literal_to_linear_expr(other) {
                            any_changed = true;
                            lin_c
                        } else {
                            other.clone()
                        }
                    }
                })
                .collect();
            any_changed.then(|| Expression::Choose {
                choices: new_choices,
                weights: weights.clone(),
                loc: loc.clone(),
            })
        }
        Expression::Rand { min, max, .. }
            if step_lock_db_literal(min).is_some() || step_lock_db_literal(max).is_some() =>
        {
            Some(expr.clone())
        }
        _ => None,
    }
}

/// Convenience function to tokenize and parse a script string into a [`Program`].
///
/// # Errors
/// Returns `Err` if tokenization fails or if any fatal parse errors occur.
pub fn parse_script(source: &str) -> Result<Program, String> {
    let mut lexer = crate::lexer::Lexer::new(source);
    let tokens = lexer.tokenize()?;
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    if let Some(err) = parser
        .diagnostics
        .iter()
        .find(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
    {
        Err(err.message.to_string())
    } else {
        Ok(program)
    }
}

/// Tokenizes and parses a script string into a [`Program`] leniently, returning partial ASTs even when syntax diagnostics exist.
#[must_use]
pub fn parse_script_lenient(source: &str) -> Program {
    let mut lexer = crate::lexer::Lexer::new(source);
    let Ok(tokens) = lexer.tokenize() else {
        return Program { body: Vec::new() };
    };
    let mut parser = Parser::new(tokens);
    parser.parse()
}

/// Extracts a signed decibel literal from `expr` when it carries a `db` / `dbfs` unit suffix.
#[must_use]
pub fn step_lock_db_literal(expr: &Expression) -> Option<f64> {
    match expr {
        Expression::NumberLiteral {
            value,
            unit: Some(u),
            ..
        } if u.eq_ignore_ascii_case("db") || u.eq_ignore_ascii_case("dbfs") => Some(*value),
        Expression::MemberAccess {
            object, property, ..
        } if property.eq_ignore_ascii_case("db") || property.eq_ignore_ascii_case("dbfs") => {
            match object.as_ref() {
                Expression::NumberLiteral {
                    value, unit: None, ..
                } => Some(*value),
                _ => None,
            }
        }
        Expression::UnaryExpression {
            operator, argument, ..
        } => {
            let mag = step_lock_db_literal(argument)?;
            match operator.as_str() {
                "-" => Some(-mag),
                "+" => Some(mag),
                _ => None,
            }
        }
        _ => None,
    }
}
