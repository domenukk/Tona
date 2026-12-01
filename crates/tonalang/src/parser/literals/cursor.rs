//! Compound delimited primary expressions (`<...>`, `{...}`, `(...)`) and token-stream cursor helpers.

use crate::parser::{
    Box, EOF_TOKEN, Expression, HashMap, Parser, String, ToString, Token, TokenType, Vec, vec,
};

impl Parser {
    #[inline(never)]
    pub(super) fn parse_chord_cluster_primary(&mut self) -> Result<Expression, String> {
        let start_loc = self.previous().start;
        let mut elements = Vec::new();
        while !self.check(&TokenType::Pipe) && !self.is_at_end() {
            let mut elem = self.parse_postfix()?;
            while self.match_token(&[TokenType::Arrow, TokenType::Tilde]) {
                let op = self.previous();
                let right = self.parse_postfix()?;
                elem = Expression::BinaryExpression {
                    operator: op.value.to_string(),
                    left: Box::new(elem),
                    right: Box::new(right),
                    loc: op.start,
                };
            }
            elements.push(elem);
            self.match_token(&[TokenType::Comma]);
        }
        self.consume(
            &TokenType::Pipe,
            "Expected '>' at end of chord cluster '<...>'",
        )?;
        let mut params = HashMap::new();
        params.insert(
            "chord_cluster".to_string(),
            Expression::NumberLiteral {
                value: 1.0,
                unit: None,
                loc: start_loc.clone(),
            },
        );
        Ok(Expression::ParamLock {
            target: Box::new(Expression::ArrayLiteral {
                elements,
                loc: start_loc.clone(),
            }),
            params,
            loc: start_loc,
        })
    }

    #[inline(never)]
    pub(super) fn parse_brace_primary(&mut self) -> Result<Expression, String> {
        let start_loc = self.previous().start;
        self.config_depth += 1;
        let res = (|| -> Result<Expression, String> {
            let mut properties = HashMap::new();
            if !self.check(&TokenType::RBrace) {
                loop {
                    let key_name = if self.check(&TokenType::String) || self.check(&TokenType::Note)
                    {
                        self.advance().value.to_string()
                    } else {
                        self.consume_identifier_like("Expected property name in object literal")?
                            .value
                            .to_string()
                    };

                    self.consume(&TokenType::Colon, "Expected ':' after property name")?;
                    properties.insert(key_name, self.parse_expression()?);

                    self.match_token(&[TokenType::Comma, TokenType::Semicolon]);
                    if self.check(&TokenType::RBrace) {
                        break;
                    }
                }
            }
            self.consume(&TokenType::RBrace, "Expected '}' at end of object literal")?;
            Ok(Expression::ObjectLiteral {
                properties,
                loc: start_loc,
            })
        })();
        self.config_depth -= 1;
        res
    }

    pub(super) fn parse_paren_group(&mut self) -> Result<Expression, String> {
        let start_loc = self.previous().start;
        self.paren_depth += 1;
        let res = self.parse_paren_group_inner(start_loc);
        self.paren_depth -= 1;
        res
    }

    fn parse_paren_group_inner(
        &mut self,
        start_loc: crate::types::SourceLocation,
    ) -> Result<Expression, String> {
        if self.check(&TokenType::RParen) {
            self.advance();
            return Ok(Expression::ArrayLiteral {
                elements: Vec::new(),
                loc: start_loc,
            });
        }
        let first = self.parse_expression()?;
        if !self.check(&TokenType::RParen) {
            let mut elements = vec![first];
            while !self.check(&TokenType::RParen) && !self.is_at_end() {
                self.match_token(&[TokenType::Comma]);
                if self.check(&TokenType::RParen) {
                    break;
                }
                elements.push(self.parse_expression()?);
            }
            self.consume(
                &TokenType::RParen,
                "Expected ')' after group / chord elements",
            )?;
            return Ok(Expression::ArrayLiteral {
                elements,
                loc: start_loc,
            });
        }
        self.consume(&TokenType::RParen, "Expected ')' after group")?;
        Ok(first)
    }

    pub(crate) fn match_token(&mut self, types: &[TokenType]) -> bool {
        for t in types {
            if self.check(t) {
                self.advance();
                return true;
            }
        }
        false
    }

    pub(crate) fn match_semicolon(&mut self) -> bool {
        if self.check(&TokenType::Semicolon) {
            self.advance();
            return true;
        }
        false
    }

    pub(crate) fn check(&self, token_type: &TokenType) -> bool {
        if self.is_at_end() {
            return false;
        }
        &self.peek().token_type == token_type
    }

    pub(crate) fn advance(&mut self) -> Token {
        if !self.is_at_end() {
            self.current += 1;
        }
        self.previous()
    }

    pub(crate) fn is_at_end(&self) -> bool {
        self.tokens.is_empty()
            || self.current >= self.tokens.len()
            || self.tokens[self.current].token_type == TokenType::Eof
    }

    pub(crate) fn peek(&self) -> &Token {
        if self.tokens.is_empty() || self.current >= self.tokens.len() {
            &EOF_TOKEN
        } else {
            &self.tokens[self.current]
        }
    }

    pub(crate) fn peek_ahead(&self, offset: usize) -> &Token {
        if self.tokens.is_empty() {
            &EOF_TOKEN
        } else if self.current + offset >= self.tokens.len() {
            &self.tokens[self.tokens.len() - 1]
        } else {
            &self.tokens[self.current + offset]
        }
    }

    // PERF: previous() clones the Token because advance() returns an owned Token
    // that callers destructure into AST nodes (taking ownership of `value: String`,
    // `start/end: SourceLocation`, etc.). Returning `&Token` instead would require
    // callers to clone individual fields anyway, AND would create borrow-checker
    // conflicts: `advance(&mut self) -> &Token` would hold a shared borrow on
    // `self.tokens` while callers need to call other `&mut self` parser methods.
    // The clone cost is bounded by token count (not input size), and tokens are
    // small (2 Strings + 2 SourceLocations ≈ 80 bytes on 64-bit).
    pub(crate) fn previous(&self) -> Token {
        if self.tokens.is_empty() {
            EOF_TOKEN.clone()
        } else if self.current == 0 {
            self.tokens[0].clone()
        } else {
            let idx = (self.current - 1).min(self.tokens.len() - 1);
            self.tokens[idx].clone()
        }
    }

    pub(crate) fn consume(
        &mut self,
        token_type: &TokenType,
        message: &str,
    ) -> Result<Token, String> {
        if self.check(token_type) {
            Ok(self.advance())
        } else {
            let tok = self.peek();
            Err(alloc::format!(
                "{message} (got '{}' at line {}, col {})",
                tok.value,
                tok.start.line,
                tok.start.column
            ))
        }
    }

    pub(crate) fn synchronize(&mut self) {
        self.advance();
        while !self.is_at_end() {
            if self.previous().token_type == TokenType::Semicolon {
                return;
            }
            match self.peek().token_type {
                TokenType::Synth
                | TokenType::Filter
                | TokenType::Effect
                | TokenType::Seq
                | TokenType::Loop
                | TokenType::Let
                | TokenType::Bpm
                | TokenType::Root
                | TokenType::Scale
                | TokenType::Module
                | TokenType::Use
                | TokenType::Alias
                | TokenType::Test
                | TokenType::RBrace => return,
                _ => {
                    self.advance();
                }
            }
        }
    }
}
