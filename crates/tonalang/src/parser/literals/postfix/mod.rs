//! Postfix expression parsing: member calls, config blocks, step parameter locks, slice caret pitch, `:dur`, `@vel`, and `?prob`.

mod slice_and_index;

use super::{
    Box, Expression, HashMap, Parser, String, ToString, TokenType, Vec, parse_note,
    step_lock_db_literal, vec,
};

impl Parser {
    /// Returns the lock params when `name(args)` is a single hit glyph, note, or chord symbol with
    /// only named arguments (`X(pitch: 0.9)`, `Cm9(cutoff: 300hz)`, SPEC §3).
    fn glyph_param_lock_params(
        name: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
    ) -> Option<HashMap<String, Expression>> {
        let mut chars = name.chars();
        let is_single_hit_glyph = matches!(
            (chars.next(), chars.next()),
            (Some(c), None) if crate::parser::is_hit_glyph(c)
        );
        let is_lockable_step = is_single_hit_glyph
            || parse_note(name).is_some()
            || crate::theory::is_chord_symbol(name)
            || crate::theory::drum_voice_note(name).is_some();
        named_args
            .filter(|params| is_lockable_step && args.is_empty() && !params.is_empty())
            .cloned()
    }

    /// Returns true for a unit-qualified number (`4bars`, `220ms`): a value that never takes
    /// a `{ key: value }` config block, so `#intro 4bars { }` keeps its empty body (SPEC §12).
    #[must_use]
    const fn is_unit_literal(expr: &Expression) -> bool {
        match expr {
            Expression::NumberLiteral { unit: Some(_), .. } => true,
            Expression::MemberAccess { object, .. } | Expression::MethodCall { object, .. } => {
                matches!(**object, Expression::NumberLiteral { .. })
            }
            _ => false,
        }
    }

    pub(crate) fn parse_postfix(&mut self) -> Result<Expression, String> {
        let expr = self.parse_primary()?;
        self.parse_postfix_tail(expr)
    }

    fn parse_same_line_dot_postfix(&mut self, expr: Expression) -> Result<Expression, String> {
        let (property, loc, prop_end, prop_end_line) = if self.check(&TokenType::Number) {
            let num_tok = self.advance();
            let mut prop_str = num_tok.value.to_string();
            let (end, end_line) = if self.check(&TokenType::Ident) {
                let id_tok = self.advance();
                prop_str.push_str(id_tok.value.as_str());
                (id_tok.end.offset, id_tok.end.line)
            } else {
                (num_tok.end.offset, num_tok.end.line)
            };
            (prop_str, num_tok.start, end, end_line)
        } else {
            let prop_token =
                self.consume_identifier_like("Expected property or method name after '.'")?;
            let mut prop_val = prop_token.value.to_string();
            let mut end_off = prop_token.end.offset;
            let mut end_line = prop_token.end.line;
            if self.check(&TokenType::SymbolTag)
                && self.peek().start.offset == end_off
                && !self.peek().value.is_empty()
                && self.peek().value.chars().all(|c| c.is_ascii_digit())
            {
                let idx_tok = self.advance();
                prop_val.push('#');
                prop_val.push_str(idx_tok.value.as_str());
                end_off = idx_tok.end.offset;
                end_line = idx_tok.end.line;
            }
            (prop_val, prop_token.start, end_off, end_line)
        };

        if self.check(&TokenType::LParen) && self.peek().start.line == prop_end_line {
            let spaced = self.peek().start.offset > prop_end;
            if spaced && crate::parser::is_pattern_setter_method(&property) {
                let arg = self.parse_expression()?;
                return Ok(Expression::MethodCall {
                    object: Box::new(expr),
                    method: property,
                    args: vec![arg],
                    named_args: None,
                    loc,
                });
            }
            let (args, named_args) = self.parse_call_arguments()?;
            Ok(Expression::MethodCall {
                object: Box::new(expr),
                method: property,
                args,
                named_args,
                loc,
            })
        } else {
            self.check_removed_dot_unit(&expr, &property, &loc);
            Ok(Expression::MemberAccess {
                object: Box::new(expr),
                property,
                loc,
            })
        }
    }

    #[inline(never)]
    pub(crate) fn parse_postfix_tail(
        &mut self,
        mut expr: Expression,
    ) -> Result<Expression, String> {
        loop {
            if self.check(&TokenType::Dot) && !self.at_pattern_dot_rest(&expr) {
                self.advance();
                expr = self.parse_same_line_dot_postfix(expr)?;
                expr = Self::normalize_pattern_slice_rev_call(self.in_pattern, expr);
            } else if self.check(&TokenType::LBracket) && self.looks_like_slice_range() {
                expr = self.parse_slice_range_postfix(expr)?;
            } else if !self.in_pattern
                && self.check(&TokenType::LBracket)
                && self.looks_like_postfix_array_index()
            {
                expr = self.parse_array_index_postfix(expr)?;
            } else if self.can_parse_ident_or_member_call(&expr) {
                expr = self.parse_ident_or_member_call_postfix(expr)?;
            } else if self.can_invoke_as_callable_postfix(&expr) {
                let loc = expr.location().clone();
                let (args, named_args) = self.parse_call_arguments()?;
                expr = Expression::MethodCall {
                    object: Box::new(expr),
                    method: crate::parser::CALL_INVOKE_METHOD.to_string(),
                    args,
                    named_args,
                    loc,
                };
            } else if self.check(&TokenType::LBrace)
                && matches!(
                    expr,
                    Expression::Identifier { .. }
                        | Expression::MemberAccess { .. }
                        | Expression::FunctionCall { .. }
                        | Expression::MethodCall { .. }
                )
                && !Self::is_unit_literal(&expr)
                && self.is_brace_config_lookahead()
            {
                expr = self.parse_brace_config_postfix(expr)?;
            } else if self.can_attach_step_param_lock_postfix(&expr) {
                expr = self.parse_step_param_lock_postfix(expr)?;
            } else if matches!(expr, Expression::NumberLiteral { unit: None, .. })
                && self.check(&TokenType::Percent)
                && self.peek().start.offset == self.previous().end.offset
                && !(self.peek_ahead(1).start.offset == self.peek().end.offset
                    && matches!(
                        self.peek_ahead(1).token_type,
                        TokenType::Number | TokenType::Ident | TokenType::LParen
                    ))
            {
                let pct_loc = self.advance().start;
                if let Expression::NumberLiteral {
                    value: num_val,
                    ref mut unit,
                    ..
                } = expr
                {
                    *unit = Some("%".to_string());
                    let sug = alloc::format!("{}", num_val / 100.0);
                    self.push_removed_literal_diag(
                        alloc::format!(
                            "RemovedSpelling: '{num_val}%' percentage literal is removed per SPEC.md Appendix B; use normalized '{sug}' instead."
                        ),
                        pct_loc.line,
                        pct_loc.column,
                        sug,
                    );
                }
            } else if matches!(expr, Expression::Identifier { ref name, .. } if crate::theory::is_chord_symbol(name))
                && self.check(&TokenType::Slash)
                && self.peek().start.offset == self.previous().end.offset
                && matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::Ident | TokenType::Note
                )
            {
                self.advance();
                let bass_tok = self.advance();
                if let Expression::Identifier { ref mut name, .. } = expr {
                    name.push('/');
                    name.push_str(&bass_tok.value);
                }
            } else if matches!(expr, Expression::Identifier { ref name, .. } if crate::theory::is_chord_symbol(name))
                && self.match_token(&[TokenType::Hat])
            {
                let inv_expr = self.parse_primary()?;
                let loc = expr.location().clone();
                expr = Expression::MethodCall {
                    object: Box::new(expr),
                    method: "inv".to_string(),
                    args: vec![inv_expr],
                    named_args: None,
                    loc,
                };
            } else if (matches!(
                expr,
                Expression::NumberLiteral { .. } | Expression::SliceTransform { .. }
            ) || matches!(
                &expr,
                Expression::MemberAccess { object, property, .. }
                    if (property.eq_ignore_ascii_case("rev")
                        || property.eq_ignore_ascii_case("reverse"))
                        && matches!(object.as_ref(), Expression::NumberLiteral { .. })
            )) && self.match_token(&[TokenType::Hat])
            {
                expr = self.parse_removed_slice_caret_pitch(expr)?;
            } else if Self::supports_colon_or_at_postfix(&expr)
                && self.match_token(&[TokenType::Colon])
            {
                expr = self.parse_colon_postfix_expr(expr)?;
            } else if Self::supports_colon_or_at_postfix(&expr)
                && self.match_token(&[TokenType::At])
            {
                expr = match expr {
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
            } else if self.match_token(&[TokenType::Question]) {
                expr = self.parse_question_postfix(expr);
            } else if self.in_pattern
                && self.paren_depth == 0
                && self.check(&TokenType::Star)
                && self.peek().start.offset == self.previous().end.offset
                && self.peek_ahead(1).token_type == TokenType::Number
                && self.peek_ahead(1).start.offset == self.peek().end.offset
                && self.peek_ahead(1).value.chars().all(|c| c.is_ascii_digit())
                && !Self::is_rest_or_tie_step_expr(&expr)
            {
                expr = self.parse_glued_step_ratchet_postfix(expr);
            } else if self.in_pattern
                && self.paren_depth == 0
                && self.check(&TokenType::Arrow)
                && self.peek().start.offset == self.previous().end.offset
                && matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::Note | TokenType::Ident
                )
            {
                expr = self.parse_step_glide_postfix(expr)?;
            } else if self.in_pattern
                && (self.check(&TokenType::Exclamation) || self.check(&TokenType::Tilde))
                && self.peek().start.offset == self.previous().end.offset
            {
                let op_tok = self.advance();
                let loc = expr.location().clone();
                expr = Expression::UnaryExpression {
                    operator: op_tok.value.to_string(),
                    argument: Box::new(expr),
                    loc,
                };
            } else {
                break;
            }
        }

        Ok(expr)
    }

    #[must_use]
    fn can_parse_ident_or_member_call(&self, expr: &Expression) -> bool {
        self.check(&TokenType::LParen)
            && self.peek().start.line == self.previous().end.line
            && (!self.in_pattern || self.peek().start.offset == self.previous().end.offset)
            && matches!(
                expr,
                Expression::Identifier { .. } | Expression::MemberAccess { .. }
            )
            && !matches!(
                expr,
                Expression::Identifier { name, .. }
                    if self.paren_depth == 0
                        && !self.in_pattern
                        && self.peek().start.offset > self.previous().end.offset
                        && !matches!(
                            name.as_str(),
                            "at"
                                | "last"
                                | "every"
                                | "section"
                                | "sec"
                                | "loop"
                                | "if"
                                | "for"
                                | "while"
                                | "fn"
                                | "macro"
                        )
            )
    }

    #[must_use]
    fn can_invoke_as_callable_postfix(&self, expr: &Expression) -> bool {
        self.check(&TokenType::LParen)
            && !self.in_pattern
            && self.peek().start.line == self.previous().end.line
            && (matches!(
                expr,
                Expression::Lambda { .. }
                    | Expression::FunctionCall { .. }
                    | Expression::MethodCall { .. }
            ) || (self.peek().start.offset == self.previous().end.offset
                && (matches!(
                    expr,
                    Expression::NumberLiteral { .. }
                        | Expression::StringLiteral { .. }
                        | Expression::ObjectLiteral { .. }
                        | Expression::SymbolTag { .. }
                        | Expression::BinaryExpression { .. }
                        | Expression::UnaryExpression { .. }
                ) || (matches!(expr, Expression::ArrayLiteral { .. })
                    && self.peek_ahead(2).token_type != TokenType::Colon))))
    }

    #[must_use]
    fn can_attach_step_param_lock_postfix(&self, expr: &Expression) -> bool {
        self.check(&TokenType::LParen)
            && self.peek().start.line == self.previous().end.line
            && (!self.in_pattern || self.peek().start.offset == self.previous().end.offset)
            && (matches!(
                expr,
                Expression::NoteLiteral { .. } | Expression::RomanNumeral { .. }
            ) || (!self.in_pattern
                && matches!(expr, Expression::ArrayLiteral { .. })
                && self.peek().start.offset == self.previous().end.offset
                && self.peek_ahead(2).token_type == TokenType::Colon)
                || (self.in_pattern
                    && (matches!(
                        expr,
                        Expression::NumberLiteral { .. }
                            | Expression::ParamLock { .. }
                            | Expression::Probabilistic { .. }
                            | Expression::BinaryExpression { .. }
                            | Expression::SliceTransform { .. }
                            | Expression::ArrayLiteral { .. }
                    ) || (matches!(expr, Expression::MethodCall { .. })
                        && self.peek().start.offset == self.previous().end.offset
                        && self.peek_ahead(2).token_type == TokenType::Colon))))
    }

    #[must_use]
    const fn supports_colon_or_at_postfix(expr: &Expression) -> bool {
        matches!(
            expr,
            Expression::NoteLiteral { .. }
                | Expression::NumberLiteral { .. }
                | Expression::RomanNumeral { .. }
                | Expression::ArrayLiteral { .. }
                | Expression::Identifier { .. }
                | Expression::ParamLock { .. }
                | Expression::Probabilistic { .. }
                | Expression::SliceTransform { .. }
                | Expression::MethodCall { .. }
                | Expression::UnaryExpression { .. }
                | Expression::BinaryExpression { .. }
                | Expression::MemberAccess { .. }
        )
    }

    fn parse_ident_or_member_call_postfix(
        &mut self,
        expr: Expression,
    ) -> Result<Expression, String> {
        if let Expression::Identifier { name, loc } = expr {
            let (args, named_args) = self.parse_call_arguments()?;
            if self.in_pattern
                && let Some(mut params) =
                    Self::glyph_param_lock_params(&name, &args, named_args.as_ref())
            {
                Self::normalize_step_lock_gain_db(&mut params);
                Ok(Expression::ParamLock {
                    target: Box::new(Expression::Identifier {
                        name,
                        loc: loc.clone(),
                    }),
                    params,
                    loc,
                })
            } else if name == "choose" {
                let (choices, weights) = if args.len() == 2
                    && matches!(args[0], Expression::ArrayLiteral { .. })
                    && matches!(args[1], Expression::ArrayLiteral { .. })
                {
                    let elems = match &args[0] {
                        Expression::ArrayLiteral { elements, .. } => elements.clone(),
                        _ => Vec::new(),
                    };
                    let w_elems = match &args[1] {
                        Expression::ArrayLiteral { elements, .. } => Some(elements.clone()),
                        _ => None,
                    };
                    (elems, w_elems)
                } else if args.len() == 1 {
                    match &args[0] {
                        Expression::ArrayLiteral { elements, .. } => (elements.clone(), None),
                        other => (vec![other.clone()], None),
                    }
                } else {
                    (args, None)
                };
                Ok(Expression::Choose {
                    choices,
                    weights,
                    loc,
                })
            } else if name == "rand" {
                let min_expr = args.first().cloned().unwrap_or(Expression::NumberLiteral {
                    value: 0.0,
                    unit: None,
                    loc: loc.clone(),
                });
                let max_expr = args.get(1).cloned().unwrap_or(Expression::NumberLiteral {
                    value: 1.0,
                    unit: None,
                    loc: loc.clone(),
                });
                Ok(Expression::Rand {
                    min: Box::new(min_expr),
                    max: Box::new(max_expr),
                    loc,
                })
            } else {
                Ok(Expression::FunctionCall {
                    callee: name.to_string(),
                    args,
                    named_args,
                    loc,
                })
            }
        } else if let Expression::MemberAccess {
            object,
            property,
            loc,
        } = expr
        {
            let (args, named_args) = self.parse_call_arguments()?;
            if self.in_pattern
                && args.is_empty()
                && matches!(
                    object.as_ref(),
                    Expression::NumberLiteral { .. }
                        | Expression::SliceTransform { .. }
                        | Expression::ParamLock { .. }
                )
                && (property.eq_ignore_ascii_case("rev")
                    || property.eq_ignore_ascii_case("reverse"))
            {
                let rev_expr = Expression::MemberAccess {
                    object,
                    property,
                    loc: loc.clone(),
                };
                return Ok(match named_args.filter(|m| !m.is_empty()) {
                    Some(mut params) => {
                        Self::normalize_step_lock_gain_db(&mut params);
                        Expression::ParamLock {
                            target: Box::new(rev_expr),
                            params,
                            loc,
                        }
                    }
                    None => rev_expr,
                });
            }
            Ok(Expression::MethodCall {
                object,
                method: property,
                args,
                named_args,
                loc,
            })
        } else {
            Ok(expr)
        }
    }

    #[must_use]
    fn normalize_pattern_slice_rev_call(in_pattern: bool, expr: Expression) -> Expression {
        if !in_pattern {
            return expr;
        }
        if let Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            loc,
        } = expr
        {
            if args.is_empty()
                && matches!(
                    object.as_ref(),
                    Expression::NumberLiteral { .. }
                        | Expression::SliceTransform { .. }
                        | Expression::ParamLock { .. }
                )
                && (method.eq_ignore_ascii_case("rev") || method.eq_ignore_ascii_case("reverse"))
            {
                let rev_expr = Expression::MemberAccess {
                    object,
                    property: method,
                    loc: loc.clone(),
                };
                return match named_args.filter(|m| !m.is_empty()) {
                    Some(mut params) => {
                        Self::normalize_step_lock_gain_db(&mut params);
                        Expression::ParamLock {
                            target: Box::new(rev_expr),
                            params,
                            loc,
                        }
                    }
                    None => rev_expr,
                };
            }
            return Expression::MethodCall {
                object,
                method,
                args,
                named_args,
                loc,
            };
        }
        expr
    }

    #[must_use]
    fn is_brace_config_lookahead(&self) -> bool {
        if self.current + 1 >= self.tokens.len() {
            return false;
        }
        if self.peek_ahead(1).token_type == TokenType::RBrace {
            return true;
        }
        let is_key_seg = |tt: &TokenType| {
            matches!(tt, TokenType::String | TokenType::Note) || Self::is_identifier_like_token(tt)
        };
        let mut idx = 1usize;
        if !is_key_seg(&self.peek_ahead(idx).token_type) {
            return false;
        }
        idx += 1;
        while self.current + idx < self.tokens.len()
            && self.peek_ahead(idx).token_type == TokenType::Dot
        {
            idx += 1;
            if self.current + idx >= self.tokens.len()
                || !is_key_seg(&self.peek_ahead(idx).token_type)
            {
                return false;
            }
            idx += 1;
        }
        if self.current + idx >= self.tokens.len()
            || self.peek_ahead(idx).token_type != TokenType::Colon
        {
            return false;
        }
        idx += 1;
        let mut depth = 0usize;
        while self.current + idx < self.tokens.len() {
            let tt = &self.peek_ahead(idx).token_type;
            match tt {
                TokenType::Eof => break,
                TokenType::LParen | TokenType::LBracket | TokenType::LBrace => depth += 1,
                TokenType::RParen | TokenType::RBracket => depth = depth.saturating_sub(1),
                TokenType::RBrace if depth > 0 => depth -= 1,
                TokenType::RBrace | TokenType::Comma | TokenType::Semicolon if depth == 0 => break,
                TokenType::DotDot if depth == 0 => return false,
                _ => {}
            }
            idx += 1;
        }
        true
    }

    fn parse_brace_config_postfix(&mut self, expr: Expression) -> Result<Expression, String> {
        self.consume(&TokenType::LBrace, "Expected '{'")?;
        self.config_depth += 1;
        let mut named_args = HashMap::new();
        if !self.check(&TokenType::RBrace) {
            loop {
                let mut key_name = if self.check(&TokenType::String) || self.check(&TokenType::Note)
                {
                    self.advance().value.to_string()
                } else {
                    self.consume_identifier_like("Expected property name")?
                        .value
                        .to_string()
                };
                while self.match_token(&[TokenType::Dot]) {
                    let seg = if self.check(&TokenType::Note) {
                        self.advance().value.to_string()
                    } else {
                        self.consume_identifier_like("Expected property segment after '.'")?
                            .value
                            .to_string()
                    };
                    key_name.push('.');
                    key_name.push_str(&seg);
                }

                self.consume(&TokenType::Colon, "Expected ':' after property name")?;
                named_args.insert(key_name, self.parse_expression()?);

                self.match_token(&[TokenType::Comma, TokenType::Semicolon]);
                if self.check(&TokenType::RBrace) {
                    break;
                }
            }
        }
        self.consume(
            &TokenType::RBrace,
            "Expected '}' at end of struct instantiation",
        )?;
        self.config_depth -= 1;
        Ok(match expr {
            Expression::Identifier { name, loc } => Expression::FunctionCall {
                callee: name.to_string(),
                args: Vec::new(),
                named_args: Some(named_args),
                loc,
            },
            Expression::MemberAccess {
                object,
                property,
                loc,
            } => Expression::MethodCall {
                object,
                method: property,
                args: Vec::new(),
                named_args: Some(named_args),
                loc,
            },
            Expression::FunctionCall {
                callee,
                args,
                named_args: existing,
                loc,
            } => {
                let mut merged = existing.unwrap_or_else(hashbrown::HashMap::new);
                merged.extend(named_args);
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args: Some(merged),
                    loc,
                }
            }
            Expression::MethodCall {
                object,
                method,
                args,
                named_args: existing,
                loc,
            } => {
                let mut merged = existing.unwrap_or_else(hashbrown::HashMap::new);
                merged.extend(named_args);
                Expression::MethodCall {
                    object,
                    method,
                    args,
                    named_args: Some(merged),
                    loc,
                }
            }
            other => other,
        })
    }

    fn parse_step_param_lock_postfix(&mut self, expr: Expression) -> Result<Expression, String> {
        let (args, named_args) = self.parse_call_arguments()?;
        let mut params = named_args.unwrap_or_else(hashbrown::HashMap::new);
        for (i, arg) in args.into_iter().enumerate() {
            let key = if i == 0 {
                match &arg {
                    Expression::NumberLiteral { unit: Some(u), .. }
                        if matches!(u.as_str(), "ms" | "s" | "beats" | "beat") =>
                    {
                        "offset".to_string()
                    }
                    Expression::UnaryExpression { argument, .. }
                        if matches!(
                            **argument,
                            Expression::NumberLiteral {
                                unit: Some(ref u),
                                ..
                            } if matches!(u.as_str(), "ms" | "s" | "beats" | "beat")
                        ) =>
                    {
                        "offset".to_string()
                    }
                    Expression::NumberLiteral { unit: Some(u), .. }
                        if matches!(u.as_str(), "hz" | "khz") =>
                    {
                        crate::types::constants::PARAM_CUTOFF.to_string()
                    }
                    arg_expr if step_lock_db_literal(arg_expr).is_some() => {
                        crate::types::constants::PARAM_GAIN.to_string()
                    }
                    Expression::NumberLiteral { unit: Some(u), .. }
                        if matches!(u.as_str(), "st" | "semitones" | "cents" | "cent") =>
                    {
                        "pitch_shift".to_string()
                    }
                    _ => "offset".to_string(),
                }
            } else {
                alloc::format!("arg{i}")
            };
            params.insert(key, arg);
        }
        Self::normalize_step_lock_gain_db(&mut params);
        Ok(Self::apply_locks_to_step_expr(expr, params))
    }

    #[must_use]
    fn is_rest_or_tie_step_expr(expr: &Expression) -> bool {
        match expr {
            Expression::Identifier { name, .. } => {
                matches!(name.as_str(), "_" | "rest" | "~" | ".")
                    || (name.starts_with('_') && name[1..].chars().all(|c| c.is_ascii_digit()))
            }
            Expression::ParamLock { target, .. } => Self::is_rest_or_tie_step_expr(target),
            Expression::Probabilistic { expr: inner, .. } => Self::is_rest_or_tie_step_expr(inner),
            _ => false,
        }
    }

    #[must_use]
    fn is_step_meta_lock_key(key: &str) -> bool {
        matches!(
            key,
            "step_span" | "duration" | "dur" | "condition" | "cond" | "swing_override"
        )
    }

    fn parse_glued_step_ratchet_postfix(&mut self, expr: Expression) -> Expression {
        const MAX_RATCHET_HITS: usize = 512;
        self.advance();
        let count_tok = self.advance();
        let Ok(raw_count) = count_tok.value.parse::<usize>() else {
            return expr;
        };
        let count = raw_count.clamp(1, MAX_RATCHET_HITS);
        if count <= 1 {
            return expr;
        }
        let loc = expr.location().clone();
        let (unwrapped, prob_wrap) = match expr {
            Expression::Probabilistic {
                expr: inner,
                probability,
                loc: ploc,
            } => (*inner, Some((probability, ploc))),
            other => (other, None),
        };
        let (single_hit, meta_locks) = match unwrapped {
            Expression::ParamLock {
                target,
                params,
                loc: lloc,
            } => {
                let (meta, hit) = Self::split_step_meta_and_hit_locks(params);
                let hit_expr = if hit.is_empty() {
                    *target
                } else {
                    Expression::ParamLock {
                        target,
                        params: hit,
                        loc: lloc,
                    }
                };
                (hit_expr, meta)
            }
            other => (other, HashMap::new()),
        };
        let single_hit = if matches!(single_hit, Expression::NumberLiteral { .. }) {
            let mut sub_meta = HashMap::new();
            sub_meta.insert(
                "step_span".to_string(),
                Expression::NumberLiteral {
                    value: 1.0,
                    unit: None,
                    loc: loc.clone(),
                },
            );
            Expression::ParamLock {
                target: Box::new(single_hit),
                params: sub_meta,
                loc: loc.clone(),
            }
        } else {
            single_hit
        };
        let mut out = Expression::ArrayLiteral {
            elements: vec![single_hit; count],
            loc: loc.clone(),
        };
        if !meta_locks.is_empty() {
            out = Expression::ParamLock {
                target: Box::new(out),
                params: meta_locks,
                loc,
            };
        }
        if let Some((probability, ploc)) = prob_wrap {
            out = Expression::Probabilistic {
                expr: Box::new(out),
                probability,
                loc: ploc,
            };
        }
        out
    }

    #[must_use]
    fn split_step_meta_and_hit_locks(
        params: HashMap<String, Expression>,
    ) -> (HashMap<String, Expression>, HashMap<String, Expression>) {
        let mut meta = HashMap::new();
        let mut hit = HashMap::new();
        for (k, v) in params {
            if Self::is_step_meta_lock_key(&k) {
                meta.insert(k, v);
            } else {
                hit.insert(k, v);
            }
        }
        (meta, hit)
    }

    fn parse_step_glide_postfix(&mut self, expr: Expression) -> Result<Expression, String> {
        self.advance();
        let target_note = self.parse_primary()?;
        Ok(Self::attach_glide_target_to_step(expr, target_note))
    }

    #[must_use]
    fn attach_glide_target_to_step(expr: Expression, target_note: Expression) -> Expression {
        match expr {
            Expression::Probabilistic {
                expr: inner,
                probability,
                loc,
            } => Expression::Probabilistic {
                expr: Box::new(Self::attach_glide_target_to_step(*inner, target_note)),
                probability,
                loc,
            },
            Expression::ParamLock {
                target,
                params,
                loc,
            } => Expression::ParamLock {
                target: Box::new(Self::attach_glide_target_to_step(*target, target_note)),
                params,
                loc,
            },
            Expression::ArrayLiteral { mut elements, loc } => {
                if let Some(last) = elements.pop() {
                    elements.push(Self::attach_glide_target_to_step(last, target_note));
                }
                Expression::ArrayLiteral { elements, loc }
            }
            other => {
                let loc = other.location().clone();
                Expression::BinaryExpression {
                    operator: "->".to_string(),
                    left: Box::new(other),
                    right: Box::new(target_note),
                    loc,
                }
            }
        }
    }

    #[must_use]
    fn apply_locks_to_step_expr(
        expr: Expression,
        params: HashMap<String, Expression>,
    ) -> Expression {
        match expr {
            Expression::Probabilistic {
                expr: inner,
                probability,
                loc: prob_loc,
            } => Expression::Probabilistic {
                expr: Box::new(Self::apply_locks_to_step_expr(*inner, params)),
                probability,
                loc: prob_loc,
            },
            Expression::ArrayLiteral { elements, loc }
                if !params.contains_key("chord_cluster")
                    && !params.contains_key("polyrhythm_layers") =>
            {
                let (meta, hit) = Self::split_step_meta_and_hit_locks(params);
                let locked_elems = if hit.is_empty() {
                    elements
                } else {
                    elements
                        .into_iter()
                        .map(|el| Self::apply_locks_to_step_expr(el, hit.clone()))
                        .collect()
                };
                let arr_expr = Expression::ArrayLiteral {
                    elements: locked_elems,
                    loc: loc.clone(),
                };
                if meta.is_empty() {
                    arr_expr
                } else {
                    Expression::ParamLock {
                        target: Box::new(arr_expr),
                        params: meta,
                        loc,
                    }
                }
            }
            Expression::ParamLock {
                target,
                params: mut existing_params,
                loc,
            } => {
                if matches!(target.as_ref(), Expression::ArrayLiteral { .. })
                    && !existing_params.contains_key("chord_cluster")
                    && !existing_params.contains_key("polyrhythm_layers")
                {
                    let (meta, hit) = Self::split_step_meta_and_hit_locks(params);
                    existing_params.extend(meta);
                    let updated_target = if hit.is_empty() {
                        *target
                    } else {
                        Self::apply_locks_to_step_expr(*target, hit)
                    };
                    Expression::ParamLock {
                        target: Box::new(updated_target),
                        params: existing_params,
                        loc,
                    }
                } else {
                    existing_params.extend(params);
                    Expression::ParamLock {
                        target,
                        params: existing_params,
                        loc,
                    }
                }
            }
            other => {
                let loc = other.location().clone();
                Expression::ParamLock {
                    target: Box::new(other),
                    params,
                    loc,
                }
            }
        }
    }

    fn parse_removed_slice_caret_pitch(&mut self, expr: Expression) -> Result<Expression, String> {
        let hat_loc = self.previous().start;
        let (sign, sign_prefix) = if self.match_token(&[TokenType::Minus]) {
            (-1.0, "-")
        } else {
            self.match_token(&[TokenType::Plus]);
            (1.0, "+")
        };
        let num_expr = self.parse_primary()?;
        let raw_mag = match num_expr {
            Expression::NumberLiteral { value, .. } => value,
            _ => 1.0,
        };
        let semitones = sign * raw_mag;
        let slice_idx = match &expr {
            Expression::NumberLiteral { value, .. } => *value as usize,
            Expression::SliceTransform { index, .. } => *index,
            Expression::MemberAccess { object, .. } => match object.as_ref() {
                Expression::NumberLiteral { value, .. } => *value as usize,
                _ => 0,
            },
            _ => 0,
        };
        let unit_lbl = if (raw_mag.abs() - 1.0).abs() < 1e-9 {
            "semitone"
        } else {
            "semitones"
        };
        let sug = alloc::format!("{slice_idx}(pitch: {sign_prefix}{raw_mag}{unit_lbl})");
        self.push_removed_literal_diag(
            alloc::format!(
                "RemovedSpelling: '{slice_idx}^{sign_prefix}{raw_mag}' slice caret pitch is removed per SPEC.md Appendix B; use '{sug}' instead."
            ),
            hat_loc.line,
            hat_loc.column,
            sug,
        );

        Ok(match expr {
            Expression::NumberLiteral { value, loc, .. } => Expression::SliceTransform {
                index: value as usize,
                pitch_shift: Some(semitones),
                reverse: false,
                duration: None,
                velocity: None,
                loc,
            },
            Expression::SliceTransform {
                index,
                reverse,
                duration,
                velocity,
                loc,
                ..
            } => Expression::SliceTransform {
                index,
                pitch_shift: Some(semitones),
                reverse,
                duration,
                velocity,
                loc,
            },
            Expression::MemberAccess { object, loc, .. } => match object.as_ref() {
                Expression::NumberLiteral { value, .. } => Expression::SliceTransform {
                    index: *value as usize,
                    pitch_shift: Some(semitones),
                    reverse: true,
                    duration: None,
                    velocity: None,
                    loc,
                },
                _ => Expression::MemberAccess {
                    object,
                    property: "rev".to_string(),
                    loc,
                },
            },
            other => other,
        })
    }

    fn parse_question_postfix(&mut self, expr: Expression) -> Expression {
        if let Some(cond_str) = self.try_parse_question_step_condition() {
            let loc = expr.location().clone();
            let cond_expr = Expression::StringLiteral {
                value: cond_str,
                loc: loc.clone(),
            };
            match expr {
                Expression::ParamLock {
                    target,
                    mut params,
                    loc: p_loc,
                } => {
                    params.insert("condition".to_string(), cond_expr);
                    Expression::ParamLock {
                        target,
                        params,
                        loc: p_loc,
                    }
                }
                other => {
                    let mut params = HashMap::new();
                    params.insert("condition".to_string(), cond_expr);
                    Expression::ParamLock {
                        target: Box::new(other),
                        params,
                        loc,
                    }
                }
            }
        } else {
            let prob = if self.check(&TokenType::Number) {
                let tok = self.advance();
                self.normalize_probability(tok.num_value.unwrap_or(0.5))
            } else {
                0.5
            };
            if let Expression::Probabilistic {
                expr: inner,
                loc: p_loc,
                ..
            } = expr
            {
                Expression::Probabilistic {
                    expr: inner,
                    probability: prob,
                    loc: p_loc,
                }
            } else {
                let loc = expr.location().clone();
                Expression::Probabilistic {
                    expr: Box::new(expr),
                    probability: prob,
                    loc,
                }
            }
        }
    }
}
