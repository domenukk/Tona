//! Postfix slice range (`[a..b]`) and array index (`[idx]`) lookahead and parsing.

use super::{Box, Expression, Parser, String, ToString, TokenType, vec};

impl Parser {
    pub(super) fn parse_slice_range_postfix(
        &mut self,
        expr: Expression,
    ) -> Result<Expression, String> {
        self.consume(&TokenType::LBracket, "Expected '[' for slice")?;
        let saved_in_pattern = self.in_pattern;
        self.in_pattern = false;
        let start = match self.parse_expression() {
            Ok(s) => s,
            Err(e) => {
                self.in_pattern = saved_in_pattern;
                return Err(e);
            }
        };
        if let Err(e) = self.consume(&TokenType::DotDot, "Expected '..' in slice range") {
            self.in_pattern = saved_in_pattern;
            return Err(e);
        }
        let end_res = self.parse_expression();
        self.in_pattern = saved_in_pattern;
        let end = end_res?;
        self.consume(&TokenType::RBracket, "Expected ']' after slice range")?;
        let loc = expr.location().clone();
        Ok(Expression::MethodCall {
            object: Box::new(expr),
            method: "slice_range".to_string(),
            args: vec![start, end],
            named_args: None,
            loc,
        })
    }

    #[must_use]
    pub(crate) fn looks_like_postfix_slice_range(&self) -> bool {
        let open_tok = self.peek();
        if open_tok.start.offset != self.previous().end.offset
            || open_tok.start.line != self.previous().end.line
        {
            return false;
        }
        if self.peek_ahead(1).token_type == TokenType::Number
            && self.peek_ahead(2).token_type == TokenType::DotDot
        {
            return true;
        }
        let open_line = open_tok.start.line;
        let mut paren_depth = 0usize;
        let mut dotdot_rel: Option<usize> = None;
        let mut prev_top_is_value = false;
        let mut rel = 1usize;
        while self.current + rel < self.tokens.len() {
            let tok = self.peek_ahead(rel);
            if tok.start.line != open_line {
                return false;
            }
            match tok.token_type {
                TokenType::LParen => {
                    if paren_depth == 0 && prev_top_is_value {
                        prev_top_is_value = true;
                    }
                    paren_depth += 1;
                }
                TokenType::RParen => {
                    if paren_depth == 0 {
                        return false;
                    }
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        prev_top_is_value = true;
                    }
                }
                TokenType::RBracket if paren_depth == 0 => {
                    return dotdot_rel.is_some_and(|dd| dd > 1 && rel > dd + 1);
                }
                TokenType::DotDot if paren_depth == 0 => {
                    if dotdot_rel.is_some() || rel == 1 {
                        return false;
                    }
                    dotdot_rel = Some(rel);
                    prev_top_is_value = false;
                }
                TokenType::LBracket
                | TokenType::LBrace
                | TokenType::RBrace
                | TokenType::Note
                | TokenType::SymbolTag
                | TokenType::Pipe
                | TokenType::Colon
                | TokenType::Comma
                | TokenType::Semicolon
                | TokenType::Eof => return false,
                ref tt
                    if paren_depth == 0
                        && (*tt == TokenType::Number || Self::is_identifier_like_token(tt)) =>
                {
                    if prev_top_is_value {
                        return false;
                    }
                    prev_top_is_value = true;
                }
                _ if paren_depth == 0 => {
                    prev_top_is_value = false;
                }
                _ => {}
            }
            rel += 1;
        }
        false
    }

    pub(super) fn parse_array_index_postfix(
        &mut self,
        expr: Expression,
    ) -> Result<Expression, String> {
        self.consume(&TokenType::LBracket, "Expected '[' for array index")?;
        let saved_in_pattern = self.in_pattern;
        self.in_pattern = false;
        let idx_res = self.parse_expression();
        self.in_pattern = saved_in_pattern;
        let idx_expr = idx_res?;
        self.consume(&TokenType::RBracket, "Expected ']' after array index")?;
        let loc = expr.location().clone();
        Ok(Expression::MethodCall {
            object: Box::new(expr),
            method: crate::parser::ARRAY_INDEX_METHOD.to_string(),
            args: vec![idx_expr],
            named_args: None,
            loc,
        })
    }

    #[must_use]
    pub(super) fn looks_like_postfix_array_index(&self) -> bool {
        let open_tok = self.peek();
        if open_tok.start.offset != self.previous().end.offset
            || open_tok.start.line != self.previous().end.line
        {
            return false;
        }
        let open_line = open_tok.start.line;
        let mut paren_depth = 0usize;
        let mut bracket_depth = 0usize;
        let mut prev_top_is_value = false;
        let mut rel = 1usize;
        while self.current + rel < self.tokens.len() {
            let tok = self.peek_ahead(rel);
            if tok.start.line != open_line {
                return false;
            }
            if paren_depth == 0 && bracket_depth == 0 {
                match tok.token_type {
                    TokenType::RBracket => return rel > 1 && prev_top_is_value,
                    TokenType::LParen => paren_depth += 1,
                    TokenType::LBracket
                        if prev_top_is_value
                            && tok.start.offset == self.peek_ahead(rel - 1).end.offset =>
                    {
                        bracket_depth += 1;
                    }
                    TokenType::Number | TokenType::String => {
                        if prev_top_is_value {
                            return false;
                        }
                        prev_top_is_value = true;
                    }
                    ref tt
                        if *tt != TokenType::Note
                            && Self::is_identifier_like_token(tt)
                            && tok.value.as_str() != "_"
                            && !prev_top_is_value =>
                    {
                        prev_top_is_value = true;
                    }
                    TokenType::Dot
                    | TokenType::Plus
                    | TokenType::Minus
                    | TokenType::Star
                    | TokenType::Slash
                    | TokenType::Percent => {
                        prev_top_is_value = false;
                    }
                    _ => return false,
                }
            } else {
                match tok.token_type {
                    TokenType::LParen => paren_depth += 1,
                    TokenType::RParen => {
                        if paren_depth == 0 {
                            return false;
                        }
                        paren_depth -= 1;
                        if paren_depth == 0 && bracket_depth == 0 {
                            prev_top_is_value = true;
                        }
                    }
                    TokenType::LBracket => bracket_depth += 1,
                    TokenType::RBracket => {
                        if bracket_depth == 0 {
                            return false;
                        }
                        bracket_depth -= 1;
                        if paren_depth == 0 && bracket_depth == 0 {
                            prev_top_is_value = true;
                        }
                    }
                    TokenType::Eof => return false,
                    _ => {}
                }
            }
            rel += 1;
        }
        false
    }

    #[must_use]
    pub(crate) fn can_continue_additive(&self) -> bool {
        if !(self.check(&TokenType::Plus) || self.check(&TokenType::Minus))
            || self.at_pattern_step_boundary()
        {
            return false;
        }
        let op_tok = self.peek();
        if op_tok.start.line == self.previous().end.line {
            return true;
        }
        if self.config_depth > 0 || self.has_unclosed_expr_delimiter() {
            return true;
        }
        let next_tok = self.peek_ahead(1);
        if next_tok.start.offset == op_tok.end.offset {
            return false;
        }
        !self.line_has_top_level_stmt_operator(op_tok.start.line)
    }

    #[must_use]
    fn has_unclosed_expr_delimiter(&self) -> bool {
        let mut closed_parens = 0usize;
        let mut closed_brackets = 0usize;
        let mut closed_braces = 0usize;
        for tok in self.tokens[..self.current].iter().rev() {
            match tok.token_type {
                TokenType::RParen => closed_parens += 1,
                TokenType::LParen => {
                    if closed_parens > 0 {
                        closed_parens -= 1;
                    } else {
                        return true;
                    }
                }
                TokenType::RBracket => closed_brackets += 1,
                TokenType::LBracket => {
                    if closed_brackets > 0 {
                        closed_brackets -= 1;
                    } else {
                        return !self.in_pattern;
                    }
                }
                TokenType::RBrace => closed_braces += 1,
                TokenType::LBrace => {
                    if closed_braces > 0 {
                        closed_braces -= 1;
                    } else {
                        return self.config_depth > 0;
                    }
                }
                _ => {}
            }
        }
        false
    }

    #[must_use]
    fn line_has_top_level_stmt_operator(&self, line: usize) -> bool {
        let mut depth = 0usize;
        let mut idx = self.current + 1;
        while idx < self.tokens.len() {
            let tok = &self.tokens[idx];
            if tok.start.line != line {
                break;
            }
            match tok.token_type {
                TokenType::LParen | TokenType::LBracket | TokenType::LBrace => depth += 1,
                TokenType::RParen | TokenType::RBracket | TokenType::RBrace => {
                    depth = depth.saturating_sub(1);
                }
                TokenType::Arrow
                | TokenType::Pipe
                | TokenType::PipeRev
                | TokenType::SumPipe
                | TokenType::Assign
                    if depth == 0 =>
                {
                    return true;
                }
                TokenType::Eof => break,
                _ => {}
            }
            idx += 1;
        }
        false
    }
}
