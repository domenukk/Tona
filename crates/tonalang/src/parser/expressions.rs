use super::{
    Box, Expression, HashMap, KW_EVERY, Parser, Statement, String, ToString, TokenType, Vec,
    is_pattern_setter_method, parse_note, vec,
};

impl Parser {
    /// Parse a `drums { ... }` block that declares multiple `DrumMachine` voices compactly.
    ///
    /// Syntax:
    /// ```text
    /// drums {
    ///     kick    punch: 0.99, decay: 420.ms
    ///     hat_c   #hat_closed, brightness: 10500.hz
    ///     ride
    /// }
    /// ```
    ///
    /// Each line inside the block creates a `let <name> = DrumMachine { type: #<type>, ... }`
    /// declaration. The variable name doubles as the drum type unless a `#tag` overrides it.
    pub(crate) fn parse_drums_block(&mut self) -> Result<Vec<Statement>, String> {
        let kw_tok = self.advance(); // consume 'drums' / 'drumkit'
        let kw_name = kw_tok.value.to_string();
        let kw_loc = kw_tok.start;

        // Optional preset tag: `drums #909 { ... }`
        // (reserved for future kit-override support; currently ignored)
        if self.check(&TokenType::SymbolTag) {
            self.advance(); // consume the SymbolTag token
        }

        self.consume(&TokenType::LBrace, "Expected '{' after 'drums'")?;

        let mut stmts = Vec::new();
        let mut emitted_header_tag = false;

        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            // Skip semicolons between entries
            while self.match_token(&[TokenType::Semicolon]) {}
            if self.check(&TokenType::RBrace) {
                break;
            }

            // Parse voice name (e.g. `kick`, `hat_c`, `snare`)
            let name_tok =
                self.consume_identifier_like("Expected drum voice name inside 'drums' block")?;
            Self::reject_musical_binding_name(&name_tok, "drum voice")?;
            let voice_name = name_tok.value;
            let voice_loc = name_tok.start;

            // Optional explicit type tag: `hat_c #hat_closed, ...`
            // SymbolTag is a single token with value like "#hat_closed"
            let drum_type_tag = if self.check(&TokenType::SymbolTag) {
                let sym = self.advance();
                sym.value.to_string()
            } else {
                // Default: use the voice name prefixed with '#'
                alloc::format!("#{voice_name}")
            };

            // Build config map with type and any optional parameters
            let mut config = HashMap::new();
            config.insert(
                "type".to_string(),
                Expression::SymbolTag {
                    tag: drum_type_tag,
                    loc: voice_loc.clone(),
                },
            );

            // If there's a comma after the #tag, consume it before params
            if self.check(&TokenType::Comma) {
                self.advance();
            }

            // Parse optional key: value parameters until next voice / }
            while self.is_identifier_like() && self.peek_ahead(1).token_type == TokenType::Colon {
                let key = self.advance().value.to_string();
                self.consume(&TokenType::Colon, "Expected ':' after parameter name")?;
                let value = self.parse_expression()?;
                config.insert(key, value);
                // Consume optional trailing comma
                self.match_token(&[TokenType::Comma]);
            }

            let decl_kind = if emitted_header_tag {
                String::from("kit_voice")
            } else {
                emitted_header_tag = true;
                alloc::format!("drums_block:{kw_name}")
            };
            stmts.push(Statement::Declaration {
                kind: decl_kind,
                name: voice_name.to_string(),
                module_type: Some("DrumMachine".to_string()),
                init: None,
                config: Some(config),
                loc: voice_loc,
            });

            // Consume optional semicolons between voices
            self.match_semicolon();
        }

        self.consume(&TokenType::RBrace, "Expected '}' at end of 'drums' block")?;
        self.match_semicolon();
        if stmts.is_empty() {
            stmts.push(Statement::ExpressionStatement {
                expression: Expression::FunctionCall {
                    callee: kw_name,
                    args: Vec::new(),
                    named_args: None,
                    loc: kw_loc.clone(),
                },
                loc: kw_loc,
            });
        }

        Ok(stmts)
    }

    pub(crate) fn parse_function_def(&mut self) -> Result<Statement, String> {
        let fn_tok = self.advance();
        let name_tok = self.consume_identifier_like("Expected function name after 'fn'")?;
        Self::reject_musical_binding_name(&name_tok, "function")?;
        self.consume(&TokenType::LParen, "Expected '(' after function name")?;
        self.paren_depth += 1;
        let p_res = (|| -> Result<Vec<String>, String> {
            let mut params = Vec::new();
            if !self.check(&TokenType::RParen) {
                loop {
                    let p = self.consume_identifier_like(
                        "Expected parameter name in function definition",
                    )?;
                    if p.token_type == TokenType::Note || !is_plain_name(&p.value) {
                        Self::reject_musical_binding_name(&p, "function parameter")?;
                    }
                    params.push(p.value.to_string());
                    if self.match_token(&[TokenType::Comma]) {
                        continue;
                    }
                    break;
                }
            }
            self.consume(&TokenType::RParen, "Expected ')' after parameter list")?;
            Ok(params)
        })();
        self.paren_depth -= 1;
        let params = p_res?;
        self.consume(&TokenType::LBrace, "Expected '{' before function body")?;
        self.lambda_params.push(params.clone());
        let body_res = (|| -> Result<Vec<Statement>, String> {
            let mut body = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                body.extend(self.parse_statement_group()?);
            }
            self.consume(&TokenType::RBrace, "Expected '}' after function body")?;
            Ok(body)
        })();
        self.lambda_params.pop();
        let body = body_res?;
        self.match_semicolon();

        Ok(Statement::FunctionDef {
            name: name_tok.value.to_string(),
            params,
            body,
            loc: fn_tok.start,
        })
    }

    pub(crate) fn parse_config_block(&mut self) -> Result<HashMap<String, Expression>, String> {
        self.consume(&TokenType::LBrace, "Expected '{' to start config block")?;
        self.config_depth += 1;
        let res = (|| -> Result<HashMap<String, Expression>, String> {
            let mut config = HashMap::new();

            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                let key_tok =
                    self.consume_identifier_like("Expected property name in config block")?;
                let key_name = key_tok.value.to_string();

                self.consume(&TokenType::Colon, "Expected ':' after parameter name")?;
                let val = self.parse_expression()?;
                config.insert(key_name, val);

                if !self.check(&TokenType::RBrace) {
                    self.match_token(&[TokenType::Comma, TokenType::Semicolon]);
                }
            }

            self.consume(&TokenType::RBrace, "Expected '}' to close config block")?;
            Ok(config)
        })();
        self.config_depth -= 1;
        res
    }

    pub(crate) fn parse_loop_statement(&mut self) -> Result<Statement, String> {
        let loop_token = self.advance();
        self.consume(&TokenType::LParen, "Expected '(' after loop")?;
        let duration = self.parse_expression()?;
        self.consume(&TokenType::RParen, "Expected ')' after loop duration")?;

        self.consume(&TokenType::LBrace, "Expected '{' to start loop body")?;
        let mut body = Vec::new();

        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            body.extend(self.parse_statement_group()?);
        }

        self.consume(&TokenType::RBrace, "Expected '}' to close loop body")?;
        self.match_semicolon();

        Ok(Statement::LoopStatement {
            duration,
            body,
            loc: loop_token.start,
        })
    }

    pub(crate) fn parse_every_statement(&mut self) -> Result<Statement, String> {
        let every_token = self.advance();
        let (mut args, named_args) = self.parse_call_arguments()?;

        let action = if self.match_token(&[TokenType::Arrow]) {
            self.parse_expression()?
        } else if self.check(&TokenType::LBrace) {
            self.advance();
            let mut body = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                body.extend(self.parse_statement_group()?);
            }
            self.consume(&TokenType::RBrace, "Expected '}' after block")?;
            Expression::Block {
                statements: body,
                loc: every_token.start.clone(),
            }
        } else {
            return Err(alloc::format!(
                "Expected '->' or '{{' after every(...) at line {}, col {}",
                self.peek().start.line,
                self.peek().start.column
            ));
        };
        self.match_semicolon();
        args.push(action);

        Ok(Statement::ExpressionStatement {
            expression: Expression::FunctionCall {
                callee: KW_EVERY.to_string(),
                args,
                named_args,
                loc: every_token.start.clone(),
            },
            loc: every_token.start,
        })
    }

    /// Parses a single expression from the current position.
    ///
    /// Entry point for the expression parser hierarchy:
    /// pipe → relational → additive → multiplicative → unary → postfix → primary.
    ///
    /// # Errors
    ///
    /// Returns an error message if the token stream does not form a valid expression.
    pub fn parse_expression(&mut self) -> Result<Expression, String> {
        if self.recursion_depth >= super::MAX_EXPRESSION_NESTING_DEPTH {
            return Err(super::NESTING_LIMIT_DIAGNOSTIC.to_string());
        }
        self.recursion_depth += 1;
        let result = self.parse_expression_inner();
        self.recursion_depth -= 1;
        result
    }

    /// Lookahead to detect if `->` is followed by a sweep tail (`over <dur>`, `in <dur>`, or `curve: <curve>`)
    /// on the current line / within the current expression before a statement terminator.
    pub(crate) fn has_sweep_tail_ahead(&self) -> bool {
        let mut idx = 1;
        let start_line = self.peek().start.line;
        let mut nest_depth: usize = 0;

        while let Some(tok) = self.tokens.get(self.current + idx) {
            if tok.start.line != start_line {
                break;
            }
            match tok.token_type {
                TokenType::LParen | TokenType::LBracket => {
                    nest_depth += 1;
                }
                TokenType::RParen | TokenType::RBracket => {
                    if nest_depth == 0 {
                        break;
                    }
                    nest_depth -= 1;
                }
                TokenType::LBrace | TokenType::RBrace | TokenType::Semicolon | TokenType::Eof => {
                    if nest_depth == 0 {
                        break;
                    }
                }
                TokenType::Ident
                | TokenType::Mod
                | TokenType::Every
                | TokenType::Loop
                | TokenType::Section
                | TokenType::Let
                | TokenType::Const
                | TokenType::Synth
                | TokenType::Filter
                | TokenType::Effect
                | TokenType::Sample
                | TokenType::Seq
                | TokenType::Fn
                | TokenType::Return
                | TokenType::Bpm
                | TokenType::Root
                | TokenType::Scale
                    if nest_depth == 0 =>
                {
                    if tok.value.eq_ignore_ascii_case("over")
                        || tok.value.eq_ignore_ascii_case("in")
                    {
                        return true;
                    }
                    if tok.value.eq_ignore_ascii_case("curve")
                        && self
                            .tokens
                            .get(self.current + idx + 1)
                            .is_some_and(|t| t.token_type == TokenType::Colon)
                    {
                        return true;
                    }
                }
                TokenType::SymbolTag if nest_depth == 0 => {
                    return true;
                }
                _ => {}
            }
            idx += 1;
        }
        false
    }

    pub(crate) fn parse_expression_inner(&mut self) -> Result<Expression, String> {
        let expr = self.parse_logical_or()?;
        if self.check(&TokenType::FatArrow) {
            return self.parse_lambda_tail(expr);
        }
        if self.check(&TokenType::Arrow) {
            return self.parse_arrow_tail(expr);
        }
        Ok(expr)
    }

    #[inline(never)]
    pub(crate) fn parse_lambda_tail(&mut self, expr: Expression) -> Result<Expression, String> {
        let loc = expr.location().clone();
        if let Expression::ArrayLiteral { elements, .. } = &expr
            && let Some(params) = lambda_param_list(elements)?
        {
            self.advance();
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
        let single_param = match &expr {
            Expression::Identifier { name, .. } => Some(name.as_str()),
            Expression::NoteLiteral { note, .. } => Some(note.as_str()),
            Expression::RomanNumeral { numeral, .. } => Some(numeral.as_str()),
            _ => None,
        };
        if let Some(param) = single_param
            && is_plain_name(param)
        {
            let param_name = param.to_string();
            self.advance();
            self.lambda_params.push(alloc::vec![param_name.clone()]);
            let body = self.parse_lambda_body();
            self.lambda_params.pop();
            let body = body?;
            return Ok(Expression::Lambda {
                params: vec![param_name],
                body: Box::new(body),
                loc,
            });
        }
        let tok = self.peek();
        Err(alloc::format!(
            "Invalid lambda parameter list before '=>' at line {}, column {}",
            tok.start.line,
            tok.start.column
        ))
    }

    #[must_use]
    fn is_arrow_note_glide_lhs(&self, expr: &Expression) -> bool {
        match expr {
            Expression::NoteLiteral { .. } => true,
            Expression::Identifier { name, .. } if self.in_pattern => parse_note(name).is_some(),
            Expression::ParamLock { target, .. } => match target.as_ref() {
                Expression::NoteLiteral { .. } => true,
                Expression::Identifier { name, .. } if self.in_pattern => {
                    parse_note(name).is_some()
                }
                _ => false,
            },
            Expression::UnaryExpression { argument, .. } => match argument.as_ref() {
                Expression::NoteLiteral { .. } => true,
                Expression::Identifier { name, .. } if self.in_pattern => {
                    parse_note(name).is_some()
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn emit_removed_arrow_lambda(
        &mut self,
        name: &str,
        id_loc: &crate::types::SourceLocation,
        raw_to: Expression,
    ) -> Expression {
        let mut diag = crate::types::Diagnostic::new(
            alloc::format!(
                "RemovedSpelling: '->' lambda syntax ('{name} -> ...') is removed per SPEC.md Appendix B; use '=>' for lambdas."
            ),
            id_loc.line.max(1),
            id_loc.column.max(1),
            crate::types::constants::SEVERITY_ERROR,
        )
        .with_code(crate::types::DiagnosticCode::RemovedSpelling);
        diag.suggestion = Some("=>".into());
        diag.help = Some("use '=>' for lambdas".into());
        self.diagnostics.push(diag);
        Expression::Lambda {
            params: vec![name.to_string()],
            body: Box::new(raw_to),
            loc: id_loc.clone(),
        }
    }

    #[inline(never)]
    pub(crate) fn parse_arrow_tail(&mut self, expr: Expression) -> Result<Expression, String> {
        let loc = expr.location().clone();
        if self.is_arrow_note_glide_lhs(&expr) {
            self.advance();
            let right = self.parse_layer()?;
            return Ok(Expression::BinaryExpression {
                operator: "->".to_string(),
                left: Box::new(expr),
                right: Box::new(right),
                loc,
            });
        }
        if self.is_sweep_arrow_start(&expr) {
            self.advance();
            let raw_to = self.parse_layer()?;
            if self.in_call_arguments()
                && let Expression::Identifier {
                    ref name,
                    loc: ref id_loc,
                } = expr
                && parse_note(name).is_none()
                && expr_mentions_ident(&raw_to, name)
            {
                return Ok(self.emit_removed_arrow_lambda(name, id_loc, raw_to));
            }
            let (mut dur, mut curve) = self.parse_sweep_tail()?;
            let unwrapped = self.unwrap_legacy_sweep_param_lock(raw_to, &mut dur, &mut curve, true);
            let to = self.resolve_sweep_db_endpoint(unwrapped);
            let from = self.resolve_sweep_db_endpoint(expr);
            let mut current_sweep = Expression::Sweep {
                from: Box::new(from),
                to: Box::new(to),
                dur,
                curve,
                loc,
            };
            while self.is_sweep_arrow_continuation() {
                let next_loc = self.peek().start.clone();
                self.advance();
                let raw_to = self.parse_layer()?;
                let (mut dur, mut curve) = self.parse_sweep_tail()?;
                let unwrapped =
                    self.unwrap_legacy_sweep_param_lock(raw_to, &mut dur, &mut curve, false);
                let to = self.resolve_sweep_db_endpoint(unwrapped);
                current_sweep = Expression::Sweep {
                    from: Box::new(current_sweep),
                    to: Box::new(to),
                    dur,
                    curve,
                    loc: next_loc,
                };
            }
            return Ok(current_sweep);
        }

        Ok(expr)
    }

    /// Parses `|` layering (`a | b` ≡ `stack(a, b)`), looser than `+`/method chains so that
    /// `riff.fast(2) | riff.rotate(2)` groups correctly (SPEC §0.2/§4).
    pub(crate) fn parse_layer(&mut self) -> Result<Expression, String> {
        let mut expr = self.parse_relational()?;
        while self.check(&TokenType::PipeChar) {
            self.advance();
            let right = self.parse_relational()?;
            let loc = expr.location().clone();
            expr = Expression::FunctionCall {
                callee: "stack".to_string(),
                args: vec![expr, right],
                named_args: None,
                loc,
            };
        }
        Ok(expr)
    }

    /// Parses a lambda body: an expression, or a `{ stmts }` block whose final expression is
    /// the result. `{}` and `{ key: value }` stay object literals.
    pub(crate) fn parse_lambda_body(&mut self) -> Result<Expression, String> {
        if !self.check(&TokenType::LBrace) || self.brace_opens_object_literal() {
            return self.parse_expression();
        }
        let open = self.advance();
        let saved_depths = (
            self.call_depth,
            self.paren_depth,
            self.config_depth,
            self.assign_member_rhs_depth,
        );
        (
            self.call_depth,
            self.paren_depth,
            self.config_depth,
            self.assign_member_rhs_depth,
        ) = (0, 0, 0, 0);
        let statements = self.parse_braced_statements();
        (
            self.call_depth,
            self.paren_depth,
            self.config_depth,
            self.assign_member_rhs_depth,
        ) = saved_depths;
        Ok(Expression::Block {
            statements: statements?,
            loc: open.start,
        })
    }

    fn parse_braced_statements(&mut self) -> Result<Vec<Statement>, String> {
        let mut statements = Vec::new();
        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            statements.extend(self.parse_statement_group()?);
        }
        self.consume(&TokenType::RBrace, "Expected '}' after lambda body")?;
        Ok(statements)
    }

    /// `{` followed by `}` or by `name:` / `"name":` opens an object literal.
    fn brace_opens_object_literal(&self) -> bool {
        let first = self.peek_ahead(1);
        let key_like = matches!(first.token_type, TokenType::Ident | TokenType::String);
        first.token_type == TokenType::RBrace
            || (key_like && self.peek_ahead(2).token_type == TokenType::Colon)
    }

    /// Parses `||` (loosest binary operator) over `&&` chains.
    pub(crate) fn parse_logical_or(&mut self) -> Result<Expression, String> {
        self.parse_left_assoc(&TokenType::LogicalOr, Self::parse_logical_and)
    }

    /// Parses `&&` over `|` layering, so `a > 0 && b < 1` groups as expected.
    pub(crate) fn parse_logical_and(&mut self) -> Result<Expression, String> {
        self.parse_left_assoc(&TokenType::LogicalAnd, Self::parse_layer)
    }

    /// Folds `operand (op operand)*` into left-associative binary expressions.
    fn parse_left_assoc(
        &mut self,
        operator: &TokenType,
        operand: fn(&mut Self) -> Result<Expression, String>,
    ) -> Result<Expression, String> {
        let mut expr = operand(self)?;
        while self.check(operator) {
            let op_tok = self.advance();
            let right = operand(self)?;
            let loc = expr.location().clone();
            expr = Expression::BinaryExpression {
                operator: op_tok.value.to_string(),
                left: Box::new(expr),
                right: Box::new(right),
                loc,
            };
        }
        Ok(expr)
    }

    pub(crate) fn parse_relational(&mut self) -> Result<Expression, String> {
        let mut expr = self.parse_additive()?;

        while self.check(&TokenType::GreaterEqual)
            || self.check(&TokenType::LessEqual)
            || self.check(&TokenType::EqualEqual)
            || self.check(&TokenType::NotEqual)
            || (self.in_subexpression()
                && !self.in_pattern
                && (self.check(&TokenType::Pipe) || self.check(&TokenType::PipeRev)))
            || (self.in_subexpression() && self.check(&TokenType::SumPipe))
        {
            let op_tok = self.advance();
            let right = self.parse_additive()?;
            let loc = expr.location().clone();
            expr = Expression::BinaryExpression {
                operator: op_tok.value.to_string(),
                left: Box::new(expr),
                right: Box::new(right),
                loc,
            };
        }

        Ok(expr)
    }

    pub(crate) fn parse_additive(&mut self) -> Result<Expression, String> {
        let mut expr = self.parse_multiplicative()?;

        while self.can_continue_additive() {
            let op_tok = self.advance();
            let right = self.parse_multiplicative()?;
            let loc = expr.location().clone();
            expr = Expression::BinaryExpression {
                operator: op_tok.value.to_string(),
                left: Box::new(expr),
                right: Box::new(right),
                loc,
            };
        }

        Ok(expr)
    }

    pub(crate) fn parse_multiplicative(&mut self) -> Result<Expression, String> {
        let mut expr = self.parse_unary()?;

        while self.check(&TokenType::Star)
            || self.check(&TokenType::Slash)
            || self.check(&TokenType::Percent)
        {
            let op_tok = self.advance();
            let right = self.parse_unary()?;
            if self.in_pattern
                && op_tok.token_type == TokenType::Slash
                && let Expression::RomanNumeral {
                    ref numeral,
                    degree,
                    ref quality,
                    loc: ref r_loc,
                } = expr
            {
                let (bass_opt, outer_locks) = match &right {
                    Expression::NoteLiteral { note, .. } => (Some(note.as_str()), None),
                    Expression::Identifier { name, .. }
                        if crate::theory::parse_note(&alloc::format!("{name}3")).is_some() =>
                    {
                        (Some(name.as_str()), None)
                    }
                    Expression::ParamLock { target, params, .. } => match target.as_ref() {
                        Expression::NoteLiteral { note, .. } => {
                            (Some(note.as_str()), Some(params.clone()))
                        }
                        Expression::Identifier { name, .. }
                            if crate::theory::parse_note(&alloc::format!("{name}3")).is_some() =>
                        {
                            (Some(name.as_str()), Some(params.clone()))
                        }
                        _ => (None, None),
                    },
                    _ => (None, None),
                };
                if let Some(bass) = bass_opt {
                    let slash_roman = Expression::RomanNumeral {
                        numeral: alloc::format!("{numeral}/{bass}"),
                        degree,
                        quality: quality.clone(),
                        loc: r_loc.clone(),
                    };
                    expr = match outer_locks {
                        Some(params) => Expression::ParamLock {
                            loc: r_loc.clone(),
                            target: Box::new(slash_roman),
                            params,
                        },
                        None => slash_roman,
                    };
                    continue;
                }
            }
            let loc = expr.location().clone();
            expr = Expression::BinaryExpression {
                operator: op_tok.value.to_string(),
                left: Box::new(expr),
                right: Box::new(right),
                loc,
            };
        }

        Ok(expr)
    }

    pub(crate) fn parse_unary(&mut self) -> Result<Expression, String> {
        let is_relative_scale_prefix =
            !self.in_pattern && (self.check(&TokenType::Star) || self.check(&TokenType::Slash));
        if self.check(&TokenType::Plus) || self.check(&TokenType::Minus) || is_relative_scale_prefix
        {
            let op_tok = self.advance();
            if !self.in_pattern && (self.check(&TokenType::Star) || self.check(&TokenType::Slash)) {
                let nested = self.peek();
                return Err(format!(
                    "Relative scale operator '{}' must start an operand, not follow '{}' at line {}, column {}",
                    nested.value, op_tok.value, nested.start.line, nested.start.column
                ));
            }
            let right = self.parse_unary()?;
            return Ok(Expression::UnaryExpression {
                operator: op_tok.value.to_string(),
                argument: Box::new(right),
                loc: op_tok.start,
            });
        }

        if self.match_token(&[TokenType::Question]) {
            return self.parse_unary_question();
        }

        if self.match_token(&[TokenType::Exclamation, TokenType::Tilde]) {
            return self.parse_unary_bang_or_tilde();
        }

        let mut expr = self.parse_postfix()?;
        if matches!(&expr, Expression::RomanNumeral { .. }) && self.match_token(&[TokenType::Hat]) {
            let inv_tok =
                self.consume(&TokenType::Number, "Expected inversion number after '^'")?;
            if let Expression::RomanNumeral {
                ref mut numeral, ..
            } = expr
            {
                let updated = alloc::format!("{numeral}^{}", inv_tok.value);
                *numeral = updated;
            }
            while self.in_pattern {
                if self.match_token(&[TokenType::Colon]) {
                    expr = self.parse_colon_postfix_expr(expr)?;
                } else if self.match_token(&[TokenType::At]) {
                    expr = self.parse_at_velocity(expr)?;
                } else if self.match_token(&[TokenType::Question]) {
                    let prob = if self.check(&TokenType::Number)
                        && self.peek().start.offset == self.previous().end.offset
                    {
                        let p_tok = self.advance();
                        self.normalize_probability(p_tok.num_value.unwrap_or(0.5))
                    } else {
                        0.5
                    };
                    let loc = expr.location().clone();
                    expr = Expression::Probabilistic {
                        expr: Box::new(expr),
                        probability: prob,
                        loc,
                    };
                } else {
                    break;
                }
            }
        }
        Ok(expr)
    }

    fn parse_unary_question(&mut self) -> Result<Expression, String> {
        let op_tok = self.previous();
        if self.check(&TokenType::RBracket)
            || self.check(&TokenType::Comma)
            || self.check(&TokenType::Exclamation)
            || self.check(&TokenType::Tilde)
            || self.check(&TokenType::Question)
        {
            self.push_removed_literal_diag(
                "RemovedSpelling: prefix '?' step modifier is removed per SPEC.md Appendix B; use postfix '?' (e.g. 'x?0.5') instead.".to_string(),
                op_tok.start.line,
                op_tok.start.column,
                "x?".to_string(),
            );
            return Ok(Expression::Probabilistic {
                expr: Box::new(Expression::NumberLiteral {
                    value: 1.0,
                    unit: None,
                    loc: op_tok.start.clone(),
                }),
                probability: 0.5,
                loc: op_tok.start,
            });
        }
        // Explicit odds: a number immediately after `?` is the probability (`?0.3 Eb3`),
        // not the sounded value. A bare `?Eb3` (non-number operand) stays at 50%.
        let explicit_prob = if self.check(&TokenType::Number) {
            let tok = self.advance();
            Some(self.normalize_probability(tok.num_value.unwrap_or(0.5)))
        } else {
            None
        };
        let probability = explicit_prob.unwrap_or(0.5);
        if self.check(&TokenType::RBracket)
            || self.check(&TokenType::Comma)
            || self.check(&TokenType::Exclamation)
            || self.check(&TokenType::Tilde)
            || self.check(&TokenType::Question)
        {
            self.push_removed_literal_diag(
                "RemovedSpelling: prefix '?' step modifier is removed per SPEC.md Appendix B; use postfix '?' (e.g. 'x?0.5') instead.".to_string(),
                op_tok.start.line,
                op_tok.start.column,
                alloc::format!("x?{probability}"),
            );
            return Ok(Expression::Probabilistic {
                expr: Box::new(Expression::NumberLiteral {
                    value: 1.0,
                    unit: None,
                    loc: op_tok.start.clone(),
                }),
                probability,
                loc: op_tok.start,
            });
        }
        let right = self.parse_unary()?;
        let step_lbl = match &right {
            Expression::NoteLiteral { note, .. } => note.as_str(),
            Expression::Identifier { name, .. } => name.as_str(),
            _ => "x",
        };
        let sug = if let Some(p) = explicit_prob {
            alloc::format!("{step_lbl}?{p}")
        } else {
            alloc::format!("{step_lbl}?")
        };
        self.push_removed_literal_diag(
            alloc::format!(
                "RemovedSpelling: prefix '?{step_lbl}' step probability is removed per SPEC.md Appendix B; use postfix '{sug}' instead."
            ),
            op_tok.start.line,
            op_tok.start.column,
            sug,
        );
        Ok(Expression::Probabilistic {
            expr: Box::new(right),
            probability,
            loc: op_tok.start,
        })
    }

    fn parse_unary_bang_or_tilde(&mut self) -> Result<Expression, String> {
        let op_tok = self.previous();
        if self.check(&TokenType::RBracket)
            || self.check(&TokenType::Comma)
            || self.check(&TokenType::Exclamation)
            || self.check(&TokenType::Tilde)
            || self.check(&TokenType::Question)
        {
            let val = if op_tok.token_type == TokenType::Exclamation {
                1.0
            } else {
                0.35
            };
            if self.in_pattern {
                let sug = alloc::format!("x@{val}");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: '{}' velocity step modifier is removed per SPEC.md Appendix B; use '{sug}' instead.",
                        op_tok.value
                    ),
                    op_tok.start.line,
                    op_tok.start.column,
                    sug,
                );
            }
            return Ok(Expression::NumberLiteral {
                value: val,
                unit: None,
                loc: op_tok.start,
            });
        }
        let right = self.parse_unary()?;
        if self.in_pattern {
            if op_tok.token_type == TokenType::Exclamation {
                let lbl = match &right {
                    Expression::NoteLiteral { note, .. } => note.as_str(),
                    Expression::Identifier { name, .. } => name.as_str(),
                    _ => "C3",
                };
                let sug = alloc::format!("{lbl}@1");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: '!{lbl}' accent prefix is removed per SPEC.md Appendix B; use '{sug}' instead."
                    ),
                    op_tok.start.line,
                    op_tok.start.column,
                    sug,
                );
            } else if let Expression::NumberLiteral {
                value, unit: None, ..
            } = &right
            {
                let sug = alloc::format!("{value}.rev");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: '~{value}' reversed slice prefix is removed per SPEC.md Appendix B; use '{sug}' instead."
                    ),
                    op_tok.start.line,
                    op_tok.start.column,
                    sug,
                );
            } else {
                let lbl = match &right {
                    Expression::NoteLiteral { note, .. } => note.as_str(),
                    Expression::Identifier { name, .. } => name.as_str(),
                    _ => "C3",
                };
                let sug = alloc::format!("{lbl}@0.35");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: '~{lbl}' ghost prefix is removed per SPEC.md Appendix B; use '{sug}' instead."
                    ),
                    op_tok.start.line,
                    op_tok.start.column,
                    sug,
                );
            }
        }
        Ok(Expression::UnaryExpression {
            operator: op_tok.value.to_string(),
            argument: Box::new(right),
            loc: op_tok.start,
        })
    }

    pub(crate) fn parse_dot_postfix(&mut self, expr: Expression) -> Result<Expression, String> {
        let (property, loc, prop_end) = if self.check(&TokenType::Number) {
            let num_tok = self.advance();
            let mut prop_str = num_tok.value.to_string();
            let end = if self.check(&TokenType::Ident) {
                let id_tok = self.advance();
                prop_str.push_str(id_tok.value.as_str());
                id_tok.end.offset
            } else {
                num_tok.end.offset
            };
            (prop_str, num_tok.start, end)
        } else {
            let prop_token =
                self.consume_identifier_like("Expected property or method name after '.'")?;
            let mut prop_val = prop_token.value.to_string();
            let mut end_off = prop_token.end.offset;
            if self.check(&TokenType::SymbolTag)
                && self.peek().start.offset == end_off
                && !self.peek().value.is_empty()
                && self.peek().value.chars().all(|c| c.is_ascii_digit())
            {
                let idx_tok = self.advance();
                prop_val.push('#');
                prop_val.push_str(idx_tok.value.as_str());
                end_off = idx_tok.end.offset;
            }
            (prop_val, prop_token.start, end_off)
        };

        if self.check(&TokenType::LParen) {
            // SPEC §0.5 transform composition: for a pattern-setter method whose parenthesized
            // argument is separated by whitespace (`lead.notes (riff + 1.octave).reverse()…`), the
            // paren group PLUS any trailing `.transform()` chain is a SINGLE argument expression —
            // the transforms compose on the PATTERN, not on the node. A glued call (`.notes(…)`)
            // keeps normal argument-list parsing.
            let spaced = self.peek().start.offset > prop_end;
            if spaced && is_pattern_setter_method(&property) {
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
}

/// Interprets `(x, acc)` / `(a, b)` before `=>` as lambda parameters.
fn lambda_param_list(elements: &[Expression]) -> Result<Option<Vec<String>>, String> {
    let has_plain_name = elements.iter().any(|element| match element {
        Expression::Identifier { name, .. } => is_plain_name(name),
        Expression::NoteLiteral { note: name, .. }
        | Expression::RomanNumeral { numeral: name, .. } => is_plain_name(name),
        _ => false,
    });
    if !has_plain_name {
        return Ok(None);
    }
    elements
        .iter()
        .map(|element| match element {
            Expression::Identifier { name, .. } if is_plain_name(name) => Ok(name.to_string()),
            Expression::NoteLiteral { note: name, .. }
            | Expression::RomanNumeral { numeral: name, .. }
                if is_plain_name(name) =>
            {
                Ok(name.clone())
            }
            other => Err(alloc::format!(
                "Lambda parameter must be a plain name at line {}, column {}",
                other.location().line,
                other.location().column
            )),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

pub fn is_plain_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn expr_mentions_ident(expr: &Expression, target: &str) -> bool {
    match expr {
        Expression::Identifier { name, .. } => name.as_str() == target,
        Expression::BinaryExpression { left, right, .. } => {
            expr_mentions_ident(left, target) || expr_mentions_ident(right, target)
        }
        Expression::UnaryExpression { argument, .. } => expr_mentions_ident(argument, target),
        Expression::FunctionCall {
            args, named_args, ..
        } => {
            args.iter().any(|a| expr_mentions_ident(a, target))
                || named_args
                    .as_ref()
                    .is_some_and(|n| n.values().any(|v| expr_mentions_ident(v, target)))
        }
        Expression::MethodCall {
            object,
            args,
            named_args,
            ..
        } => {
            expr_mentions_ident(object, target)
                || args.iter().any(|a| expr_mentions_ident(a, target))
                || named_args
                    .as_ref()
                    .is_some_and(|n| n.values().any(|v| expr_mentions_ident(v, target)))
        }
        Expression::MemberAccess { object, .. } => expr_mentions_ident(object, target),
        _ => false,
    }
}
