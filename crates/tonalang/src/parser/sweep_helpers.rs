//! Sweep endpoint decibel resolution, `#section` non-`=` ramp disambiguation,
//! sweep tail parsing, and bare-assignment trailing pipe consumption (`R58-F02`).

use super::{
    Box, Expression, Parser, PipeHop, SourceLocation, Statement, String, SweepTail, ToString,
    TokenType, Vec,
};

const ZERO_PLACEHOLDER: f64 = 0.0;
const MIN_DIAG_POS: usize = 1;
const DOUBLE_GT_TOKEN_LEN: usize = 2;
const NEXT_OFFSET_ONE: usize = 1;
const NEXT_OFFSET_TWO: usize = 2;

#[must_use]
fn is_routing_or_control_port_property(prop: &str) -> bool {
    matches!(
        prop.to_ascii_lowercase().as_str(),
        "out"
            | "aux"
            | "stem"
            | "channel"
            | "ch"
            | "env"
            | "rms"
            | "flux"
            | "low"
            | "mid"
            | "high"
            | "sidechain"
            | "sc"
            | "carrier"
            | "modulator"
            | "in"
            | "input"
    )
}

#[must_use]
fn is_unit_member_property(prop: &str) -> bool {
    matches!(
        prop.to_ascii_lowercase().as_str(),
        "db" | "dbfs" | "hz" | "khz" | "ms" | "s" | "sec" | "bar" | "bars" | "beat" | "beats"
    )
}

#[must_use]
fn is_scalar_quantity_expr<F>(
    expr: &Expression,
    known_scalars: &hashbrown::HashSet<String>,
    is_shadowed: &F,
) -> bool
where
    F: Fn(&str) -> bool,
{
    match expr {
        Expression::NumberLiteral { .. } => true,
        Expression::Identifier { name, .. } => {
            !is_shadowed(name.as_str()) && known_scalars.contains(name.as_str())
        }
        Expression::MemberAccess {
            object, property, ..
        } => {
            is_unit_member_property(property)
                && is_scalar_quantity_expr(object, known_scalars, is_shadowed)
        }
        Expression::UnaryExpression {
            operator, argument, ..
        } => {
            matches!(operator.as_str(), "+" | "-")
                && is_scalar_quantity_expr(argument, known_scalars, is_shadowed)
        }
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => {
            matches!(operator.as_str(), "+" | "-" | "*" | "/")
                && is_scalar_quantity_expr(left, known_scalars, is_shadowed)
                && is_scalar_quantity_expr(right, known_scalars, is_shadowed)
        }
        _ => false,
    }
}

fn collect_expr_identifiers(expr: &Expression, out: &mut hashbrown::HashSet<String>) {
    match expr {
        Expression::Identifier { name, .. } => {
            out.insert(name.to_string());
        }
        Expression::UnaryExpression { argument, .. } => collect_expr_identifiers(argument, out),
        Expression::BinaryExpression { left, right, .. } => {
            collect_expr_identifiers(left, out);
            collect_expr_identifiers(right, out);
        }
        Expression::MemberAccess { object, .. } => collect_expr_identifiers(object, out),
        _ => {}
    }
}

impl Parser {
    pub(super) fn peel_signed_member_from_sweep_leaf(
        &mut self,
        expr: &mut Expression,
    ) -> Option<(Box<Expression>, String, SourceLocation)> {
        match expr {
            Expression::Sweep { from, .. } => self.peel_signed_member_from_sweep_leaf(from),
            Expression::BinaryExpression {
                operator,
                left,
                right,
                loc: bin_loc,
            } if matches!(operator.as_str(), "+" | "-")
                && matches!(
                    left.as_ref(),
                    Expression::MemberAccess { loc: m_loc, .. } if m_loc.line == bin_loc.line
                ) =>
            {
                let op = operator.clone();
                let op_loc = bin_loc.clone();
                let placeholder_a = Expression::NumberLiteral {
                    value: ZERO_PLACEHOLDER,
                    unit: None,
                    loc: op_loc.clone(),
                };
                let placeholder_b = placeholder_a.clone();
                let left_owned = core::mem::replace(left.as_mut(), placeholder_a);
                let right_owned = core::mem::replace(right.as_mut(), placeholder_b);
                let Expression::MemberAccess {
                    object,
                    property,
                    loc: m_loc,
                } = left_owned
                else {
                    return None;
                };
                let unary = Expression::UnaryExpression {
                    operator: op,
                    argument: Box::new(right_owned),
                    loc: op_loc,
                };
                *expr = self.resolve_sweep_db_endpoint(unary);
                Some((object, property, m_loc))
            }
            _ => None,
        }
    }

    pub(super) fn peel_single_arg_method_from_sweep_leaf(
        &mut self,
        expr: &mut Expression,
    ) -> Option<(Box<Expression>, String, SourceLocation)> {
        if self.section_depth == 0 {
            return None;
        }
        match expr {
            Expression::Sweep { from, .. } => self.peel_single_arg_method_from_sweep_leaf(from),
            Expression::MethodCall {
                object,
                method,
                args,
                named_args: None,
                loc: m_loc,
            } if args.len() == 1
                && !matches!(args[0], Expression::Sweep { .. })
                && method != super::CALL_INVOKE_METHOD
                && method != super::ARRAY_INDEX_METHOD
                && !is_routing_or_control_port_property(method)
                && !crate::audio_engine_bridge::drum_params::is_known_drum_voice(method)
                && matches!(
                    object.as_ref(),
                    Expression::Identifier { .. } | Expression::MemberAccess { .. }
                ) =>
            {
                let placeholder = Expression::NumberLiteral {
                    value: ZERO_PLACEHOLDER,
                    unit: None,
                    loc: m_loc.clone(),
                };
                let obj_owned = core::mem::replace(object.as_mut(), placeholder);
                let method_owned = method.clone();
                let loc_owned = m_loc.clone();
                let arg0 = args.remove(0);
                *expr = self.resolve_sweep_db_endpoint(arg0);
                Some((Box::new(obj_owned), method_owned, loc_owned))
            }
            _ => None,
        }
    }

    #[must_use]
    fn is_non_eq_section_sweep_rhs_next(&self) -> bool {
        let next_tok = self.peek_ahead(NEXT_OFFSET_ONE);
        match next_tok.token_type {
            TokenType::LParen => self.section_depth > 0,
            TokenType::Ident => {
                let ident_str = next_tok.value.as_str();
                let is_known_const = !self.is_lambda_param(ident_str)
                    && self.const_value_bindings.contains(ident_str);
                let is_unknown_uppercase_ctor = !is_known_const
                    && ident_str
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_uppercase());
                !matches!(
                    self.peek_ahead(NEXT_OFFSET_TWO).token_type,
                    TokenType::Dot | TokenType::LParen | TokenType::LBrace
                ) && !matches!(ident_str.to_ascii_lowercase().as_str(), "out" | "master")
                    && !is_unknown_uppercase_ctor
                    && !self.non_scalar_bindings.contains(ident_str)
                    && (is_known_const || self.section_depth > 0)
            }
            _ => false,
        }
    }

    #[must_use]
    pub(super) fn is_sweep_arrow_start(&self, expr: &Expression) -> bool {
        let next_tt = &self.peek_ahead(NEXT_OFFSET_ONE).token_type;
        if matches!(next_tt, TokenType::LBrace) {
            return false;
        }
        let is_signed_member_start = matches!(
            expr,
            Expression::BinaryExpression { operator, left, loc: bin_loc, .. }
                if matches!(operator.as_str(), "+" | "-")
                    && matches!(left.as_ref(), Expression::MemberAccess { loc: m_loc, .. } if m_loc.line == bin_loc.line)
        );
        let is_single_arg_section_method_start = self.section_depth > 0
            && matches!(
                expr,
                Expression::MethodCall {
                    object,
                    method,
                    args,
                    named_args: None,
                    ..
                } if args.len() == 1
                    && !matches!(args[0], Expression::Sweep { .. })
                    && method != super::CALL_INVOKE_METHOD
                    && method != super::ARRAY_INDEX_METHOD
                    && !is_routing_or_control_port_property(method)
                    && !crate::audio_engine_bridge::drum_params::is_known_drum_voice(method)
                    && matches!(
                        object.as_ref(),
                        Expression::Identifier { .. } | Expression::MemberAccess { .. }
                    )
            );
        let is_numeric_or_signed_next = matches!(
            next_tt,
            TokenType::Number | TokenType::Minus | TokenType::Plus
        );
        let is_member_rhs_sweep_next = self.assign_member_rhs_depth > 0
            && (is_numeric_or_signed_next
                || matches!(
                    next_tt,
                    TokenType::SymbolTag | TokenType::Ident | TokenType::LParen
                ));
        let is_member_param_lhs = matches!(
            expr,
            Expression::MemberAccess { property, .. }
                if !is_routing_or_control_port_property(property)
                    && !crate::audio_engine_bridge::drum_params::is_known_drum_voice(property)
        );
        let is_non_eq_rhs = self.is_non_eq_section_sweep_rhs_next();
        let is_member_target_sweep = (matches!(expr, Expression::MemberAccess { .. })
            && (is_numeric_or_signed_next || matches!(next_tt, TokenType::SymbolTag)))
            || (is_member_param_lhs && is_non_eq_rhs)
            || (matches!(expr, Expression::Identifier { .. }) && is_numeric_or_signed_next)
            || (is_signed_member_start && (is_numeric_or_signed_next || is_non_eq_rhs))
            || (is_single_arg_section_method_start
                && (is_numeric_or_signed_next
                    || matches!(next_tt, TokenType::SymbolTag)
                    || is_non_eq_rhs));
        let is_paren_value_sweep = (self.in_parentheses()
            && (is_numeric_or_signed_next || matches!(next_tt, TokenType::SymbolTag)))
            || is_member_rhs_sweep_next;
        self.in_call_arguments()
            || self.in_config_block()
            || self.has_sweep_tail_ahead()
            || is_member_target_sweep
            || is_paren_value_sweep
    }

    #[must_use]
    pub(super) fn is_sweep_arrow_continuation(&self) -> bool {
        if !self.check(&TokenType::Arrow) {
            return false;
        }
        let next_tt = &self.peek_ahead(NEXT_OFFSET_ONE).token_type;
        !matches!(next_tt, TokenType::LBrace)
            && (self.in_call_arguments()
                || self.in_config_block()
                || self.has_sweep_tail_ahead()
                || matches!(
                    next_tt,
                    TokenType::Number | TokenType::Minus | TokenType::Plus | TokenType::SymbolTag
                )
                || (self.assign_member_rhs_depth > 0
                    && matches!(next_tt, TokenType::Ident | TokenType::LParen))
                || self.is_non_eq_section_sweep_rhs_next())
    }

    pub(super) fn record_binding_rhs_metadata(&mut self, name: &str, value: &Expression) {
        if self.is_voice_track_expr(value) {
            self.voice_tracks.insert(name.to_string());
        }
        let db_opt = crate::evaluator::decibels::decibel_const_expr(value, &|ident| {
            (!self.is_lambda_param(ident))
                .then(|| self.db_const_bindings.get(ident).copied())
                .flatten()
        });
        if let Some(db_val) = db_opt {
            self.db_const_bindings.insert(name.to_string(), db_val);
            self.const_value_bindings.insert(name.to_string());
            self.non_scalar_bindings.remove(name);
        } else {
            self.db_const_bindings.remove(name);
            let is_shadowed = |ident: &str| self.is_lambda_param(ident);
            if is_scalar_quantity_expr(value, &self.const_value_bindings, &is_shadowed) {
                self.const_value_bindings.insert(name.to_string());
                self.non_scalar_bindings.remove(name);
            } else {
                self.const_value_bindings.remove(name);
                if matches!(
                    value,
                    Expression::FunctionCall { .. }
                        | Expression::MethodCall { .. }
                        | Expression::ObjectLiteral { .. }
                        | Expression::ArrayLiteral { .. }
                ) {
                    self.non_scalar_bindings.insert(name.to_string());
                } else {
                    self.non_scalar_bindings.remove(name);
                }
            }
        }
    }

    pub(super) fn record_assignment_rhs_metadata(
        &mut self,
        target: &Expression,
        value: &Expression,
    ) {
        if let Expression::Identifier { name, .. } = target {
            self.record_binding_rhs_metadata(name.as_str(), value);
        }
    }

    pub(super) fn record_declaration_metadata(&mut self, stmts: &[Statement]) {
        for stmt in stmts {
            if let Statement::Declaration {
                name,
                init: Some(val),
                ..
            } = stmt
            {
                self.record_binding_rhs_metadata(name.as_str(), val);
            } else if let Statement::Declaration {
                name,
                module_type: Some(_),
                ..
            } = stmt
            {
                self.db_const_bindings.remove(name.as_str());
                self.const_value_bindings.remove(name.as_str());
                self.non_scalar_bindings.insert(name.clone());
            }
        }
    }

    pub(super) fn resolve_sweep_db_endpoint(&mut self, expr: Expression) -> Expression {
        if matches!(
            &expr,
            Expression::NumberLiteral {
                unit: Some(u),
                ..
            } if u.eq_ignore_ascii_case("db") || u.eq_ignore_ascii_case("dbfs")
        ) {
            return expr;
        }
        let db_opt = crate::evaluator::decibels::decibel_const_expr(&expr, &|ident| {
            (!self.is_lambda_param(ident))
                .then(|| self.db_const_bindings.get(ident).copied())
                .flatten()
        });
        if let Some(db_val) = db_opt {
            collect_expr_identifiers(&expr, &mut self.rewritten_sweep_idents);
            let loc = expr.location().clone();
            return Expression::NumberLiteral {
                value: db_val,
                unit: Some(String::from("db")),
                loc,
            };
        }
        expr
    }

    pub(super) fn mark_rewritten_sweep_declarations(&self, stmts: &mut [Statement]) {
        if self.rewritten_sweep_idents.is_empty() {
            return;
        }
        for stmt in stmts {
            match stmt {
                Statement::Declaration { kind, name, .. }
                    if !kind.starts_with("allow_unused:")
                        && self.rewritten_sweep_idents.contains(name.as_str()) =>
                {
                    *kind = alloc::format!("allow_unused:{kind}");
                }
                Statement::ModuleDef { body, .. }
                | Statement::LoopStatement { body, .. }
                | Statement::FunctionDef { body, .. }
                | Statement::TestBlock { body, .. } => {
                    self.mark_rewritten_sweep_declarations(body);
                }
                _ => {}
            }
        }
    }

    pub(super) fn try_parse_assignment_trailing_pipe(
        &mut self,
        target_ident: &Expression,
    ) -> Result<Option<Statement>, String> {
        let prev_end_line = self.previous().end.line;
        let has_start_pipe = self.peek().start.line == prev_end_line
            && (self.check(&TokenType::Pipe)
                || self.check(&TokenType::PipeRev)
                || self.check(&TokenType::SumPipe)
                || self.check(&TokenType::Arrow));
        if !has_start_pipe {
            return Ok(None);
        }
        let mut hops = Vec::new();
        let mut current_source = target_ident.clone();
        let mut first_op = String::from(">");
        while self.check(&TokenType::Pipe)
            || (self.check(&TokenType::PipeRev)
                && self.peek().start.line == self.previous().end.line)
            || self.check(&TokenType::SumPipe)
            || self.check(&TokenType::Arrow)
        {
            let op_token = self.advance();
            let is_double_gt = op_token.token_type == TokenType::Pipe
                && op_token.end.offset.saturating_sub(op_token.start.offset) == DOUBLE_GT_TOKEN_LEN
                && op_token.value.as_str() == ">";
            let op = if is_double_gt {
                String::from(">>")
            } else {
                op_token.value.to_string()
            };
            if hops.is_empty() {
                first_op.clone_from(&op);
            }
            let dest = self.parse_expression()?;
            hops.push(PipeHop {
                source: current_source,
                operator: op,
                destination: dest.clone(),
            });
            current_source = dest;
        }
        let last_dest = hops
            .last()
            .map_or_else(|| target_ident.clone(), |h| h.destination.clone());
        Ok(Some(Statement::PipeStatement {
            source: target_ident.clone(),
            operator: first_op,
            destination: last_dest,
            chain: hops,
            loc: target_ident.location().clone(),
        }))
    }

    pub(crate) fn unwrap_legacy_sweep_param_lock(
        &mut self,
        raw_to: Expression,
        dur: &mut Option<Box<Expression>>,
        curve: &mut Option<Box<Expression>>,
        emit_diag: bool,
    ) -> Expression {
        match raw_to {
            Expression::ParamLock {
                target,
                mut params,
                loc: p_loc,
            } if params.contains_key("curve")
                || params.contains_key("dur")
                || params.contains_key("duration")
                || params.contains_key("over") =>
            {
                if emit_diag {
                    self.push_removed_sweep_diagnostic(
                        "RemovedSpelling: ramp modifiers inside target parentheses ('-> v(dur:, curve:)') are removed per SPEC.md Appendix B; write 'over <dur> #curve' instead.".to_string(),
                        p_loc.line,
                        p_loc.column,
                        "over 2bars #exp".to_string(),
                    );
                }
                if curve.is_none() {
                    *curve = params.remove("curve").map(Box::new);
                }
                if dur.is_none() {
                    *dur = params
                        .remove("dur")
                        .or_else(|| params.remove("duration"))
                        .or_else(|| params.remove("over"))
                        .map(Box::new);
                }
                if params.is_empty() {
                    *target
                } else {
                    Expression::ParamLock {
                        target,
                        params,
                        loc: p_loc,
                    }
                }
            }
            other => other,
        }
    }

    pub(crate) fn push_removed_sweep_diagnostic(
        &mut self,
        msg: String,
        line: usize,
        col: usize,
        suggestion: String,
    ) {
        let mut diag = crate::types::Diagnostic::new(
            msg,
            line.max(MIN_DIAG_POS),
            col.max(MIN_DIAG_POS),
            crate::types::constants::SEVERITY_ERROR,
        )
        .with_code(crate::types::DiagnosticCode::RemovedSpelling);
        diag.help = Some(alloc::format!("use '{suggestion}'").into());
        diag.suggestion = Some(suggestion.into());
        self.diagnostics.push(diag);
    }

    pub(crate) fn validate_sweep_curve_tag(&mut self, tag: &str, line: usize, col: usize) {
        let clean = tag.trim().trim_start_matches('#').to_ascii_lowercase();
        if !matches!(
            clean.as_str(),
            "smooth"
                | "ease"
                | "lin"
                | "linear"
                | "exp"
                | "exponential"
                | "log"
                | "logarithmic"
                | "step"
                | "hold"
                | "instant"
                | "sine"
                | "s_curve"
                | "equal_power"
                | "equalpower"
        ) {
            let mut diag = crate::types::Diagnostic::new(
                alloc::format!(
                    "Unknown ramp curve tag '#{clean}'; valid curve tags are #smooth, #lin, #exp, #log, #sine, #equal_power, #step."
                ),
                line.max(MIN_DIAG_POS),
                col.max(MIN_DIAG_POS),
                crate::types::constants::SEVERITY_ERROR,
            );
            diag.suggestion = Some("#exp".into());
            diag.help = Some(
                "valid curve tags: #smooth, #lin, #exp, #log, #sine, #equal_power, #step".into(),
            );
            self.diagnostics.push(diag);
        }
    }

    /// Parses the optional `over`/`in <dur>` and `curve: <curve>` tail of an arrow sweep.
    pub(crate) fn parse_sweep_tail(&mut self) -> Result<SweepTail, String> {
        let mut dur = None;
        let mut curve = None;
        loop {
            if self.is_at_end() || self.peek().start.line != self.previous().end.line {
                break;
            }
            if dur.is_none()
                && self.is_identifier_like()
                && (self.peek().value.eq_ignore_ascii_case("over")
                    || self.peek().value.eq_ignore_ascii_case("in"))
            {
                let kw = self.advance();
                if kw.value.eq_ignore_ascii_case("in") {
                    self.push_removed_sweep_diagnostic(
                        "RemovedSpelling: ramp keyword 'in' is removed per SPEC.md Appendix B; use 'over' instead.".to_string(),
                        kw.start.line,
                        kw.start.column,
                        "over".to_string(),
                    );
                }
                dur = Some(Box::new(self.parse_relational()?));
            } else if curve.is_none()
                && self.is_identifier_like()
                && self.peek().value.eq_ignore_ascii_case("curve")
                && self.peek_ahead(NEXT_OFFSET_ONE).token_type == TokenType::Colon
            {
                let curve_tok = self.advance();
                self.advance();
                let c_expr = self.parse_relational()?;
                let tag_str = match &c_expr {
                    Expression::SymbolTag { tag, loc } => {
                        self.validate_sweep_curve_tag(tag, loc.line, loc.column);
                        alloc::format!("#{}", tag.trim_start_matches('#'))
                    }
                    Expression::Identifier { name, loc } => {
                        self.validate_sweep_curve_tag(name, loc.line, loc.column);
                        alloc::format!("#{name}")
                    }
                    _ => "#exp".to_string(),
                };
                self.push_removed_sweep_diagnostic(
                    alloc::format!(
                        "RemovedSpelling: 'curve:' keyword on ramp is removed per SPEC.md Appendix B; write 'over 2bars {tag_str}' instead."
                    ),
                    curve_tok.start.line,
                    curve_tok.start.column,
                    alloc::format!("over 2bars {tag_str}"),
                );
                curve = Some(Box::new(c_expr));
            } else if curve.is_none() && self.check(&TokenType::SymbolTag) {
                let tok = self.advance();
                let clean = tok.value.trim_start_matches('#').to_string();
                self.validate_sweep_curve_tag(&clean, tok.start.line, tok.start.column);
                curve = Some(Box::new(Expression::SymbolTag {
                    tag: clean,
                    loc: tok.start,
                }));
            } else {
                break;
            }
        }
        Ok((dur, curve))
    }
}
