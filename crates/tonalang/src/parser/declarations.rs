//! Synth, preset, macro, kit, global setting, and instrument declaration parsers.

use super::{
    CompactIdent, Expression, FxStep, HashMap, KW_EFFECT, KW_FILTER, KW_MOD, KW_SAMPLE, KW_SCALE,
    KW_SECTION, KW_SYNTH, MacroBody, Parser, PipeHop, PresetBody, SECTION_NAME_KEYWORDS,
    SourceLocation, Statement, String, ToString, Token, TokenType, Vec, is_pattern_setter_method,
};

impl Parser {
    pub(crate) fn parse_synth_def(&mut self) -> Result<Statement, String> {
        let synth_tok = self.advance();
        let name_tok = self.consume_identifier_like("Expected synth name after 'synth'")?;
        Self::reject_musical_binding_name(&name_tok, "synth")?;
        let mut params = Vec::new();
        if self.match_token(&[TokenType::LParen]) {
            if !self.check(&TokenType::RParen) {
                loop {
                    let p_tok = self
                        .consume_identifier_like("Expected parameter name in synth definition")?;
                    Self::reject_musical_binding_name(&p_tok, "synth parameter")?;
                    let def_val = if self.match_token(&[TokenType::Assign, TokenType::Colon]) {
                        Some(self.parse_expression()?)
                    } else {
                        None
                    };
                    params.push((p_tok.value.to_string(), def_val));
                    if !self.match_token(&[TokenType::Comma]) {
                        break;
                    }
                }
            }
            self.consume(
                &TokenType::RParen,
                "Expected ')' after synth parameter list",
            )?;
        }
        self.consume(
            &TokenType::LBrace,
            "Expected '{' before synth definition body",
        )?;
        let saved_db = self.db_const_bindings.clone();
        let saved_const = self.const_value_bindings.clone();
        let saved_non_scalar = self.non_scalar_bindings.clone();
        for (p_name, _) in &params {
            self.db_const_bindings.remove(p_name.as_str());
            self.const_value_bindings.remove(p_name.as_str());
            self.non_scalar_bindings.remove(p_name.as_str());
        }
        let body_res = (|| -> Result<Vec<Statement>, String> {
            let mut body = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                body.extend(self.parse_statement_group()?);
            }
            self.consume(
                &TokenType::RBrace,
                "Expected '}' after synth definition body",
            )?;
            Ok(body)
        })();
        self.db_const_bindings = saved_db;
        self.const_value_bindings = saved_const;
        self.non_scalar_bindings = saved_non_scalar;
        let body = body_res?;
        self.match_semicolon();

        Ok(Statement::SynthDef {
            name: name_tok.value.to_string(),
            params,
            body,
            loc: synth_tok.start,
        })
    }

    /// Parses a `preset Name(params) = <chain>` definition (SPEC §0.7). An FX-only chain fragment
    /// is disambiguated by a leading `>` after `=`; otherwise the RHS is an instrument-chain
    /// expression instantiated via the synth-definition machinery.
    pub(crate) fn parse_preset_def(&mut self) -> Result<Statement, String> {
        let preset_tok = self.advance(); // consume `preset`
        let name_tok = self.consume_identifier_like("Expected preset name after 'preset'")?;
        Self::reject_musical_binding_name(&name_tok, "preset")?;
        let params = self.parse_optional_param_list("preset parameter")?;
        self.consume(&TokenType::Assign, "Expected '=' in preset definition")?;

        let body = if self.check(&TokenType::Dot) || self.check(&TokenType::Pipe) {
            // FX-only chain fragment: canonical `.hpf(400.hz).lpf(3.2.khz).saturate(0.2)` (SPEC §17)
            // or legacy `> hpf(400.hz) > lpf(3.2.khz) > drive(0.2)`.
            let mut steps = Vec::new();
            let mut pipe_loc: Option<crate::types::SourceLocation> = None;
            while self.match_token(&[TokenType::Dot, TokenType::Pipe]) {
                let sep_tok = self.previous();
                if sep_tok.token_type == TokenType::Pipe && pipe_loc.is_none() {
                    pipe_loc = Some(sep_tok.start);
                }
                let m_tok = self.consume_identifier_like(
                    "Expected FX method name after '.' or '>' in preset",
                )?;
                let (args, named_opt) = if self.check(&TokenType::LParen) {
                    self.parse_call_arguments()?
                } else {
                    (Vec::new(), None)
                };
                steps.push(FxStep {
                    method: m_tok.value.to_string(),
                    args,
                    named_args: named_opt.unwrap_or_else(hashbrown::HashMap::new),
                });
            }
            if steps.is_empty() {
                return Err(alloc::format!(
                    "Empty FX-fragment preset '{}' at line {}",
                    name_tok.value,
                    preset_tok.start.line
                ));
            }
            if let Some(p_loc) = pipe_loc {
                let mut chain_sug = String::new();
                for step in &steps {
                    chain_sug.push('.');
                    chain_sug.push_str(&step.method.to_ascii_lowercase());
                    chain_sug.push_str("(...)");
                }
                let sug = alloc::format!("preset {} = {chain_sug}", name_tok.value);
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: '>' pipe in 'preset {} = > ...' is removed per SPEC.md Appendix B; use method chain '{sug}' instead.",
                        name_tok.value
                    ),
                    p_loc.line,
                    p_loc.column,
                    sug,
                );
            }
            PresetBody::Fragment(steps)
        } else {
            let saved_db = self.db_const_bindings.clone();
            let saved_const = self.const_value_bindings.clone();
            for (p_name, _) in &params {
                self.db_const_bindings.remove(p_name.as_str());
                self.const_value_bindings.remove(p_name.as_str());
            }
            self.paren_depth += 1;
            let expr = self.parse_expression();
            self.paren_depth -= 1;
            self.db_const_bindings = saved_db;
            self.const_value_bindings = saved_const;
            PresetBody::Instrument(expr?)
        };
        if let PresetBody::Instrument(ref expr) = body {
            self.record_track_voice_classification(name_tok.value.as_str(), expr);
        } else {
            self.voice_tracks.remove(name_tok.value.as_str());
            self.known_non_voice_tracks
                .insert(name_tok.value.to_string());
        }
        self.match_semicolon();

        Ok(Statement::PresetDef {
            name: name_tok.value.to_string(),
            params,
            body,
            loc: preset_tok.start,
        })
    }

    /// Parses a `macro name = init { target: min..max, ... }` performance macro (SPEC.md §11, ML.14),
    /// rejecting legacy `->` block headers and legacy pattern/kit macro definitions with `RemovedSpelling`.
    pub(crate) fn parse_macro_def(&mut self) -> Result<Statement, String> {
        let macro_tok = self.advance(); // consume `macro`
        let start_offset = macro_tok.start.offset;
        let name_tok = self.consume_identifier_like("Expected macro name after 'macro'")?;
        Self::reject_musical_binding_name(&name_tok, "macro")?;
        self.consume(&TokenType::Assign, "Expected '=' in macro definition")?;

        let body = if self.check(&TokenType::LBrace) {
            let sug = alloc::format!("{} = ...", name_tok.value);
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: 'macro {} = {{ ... }}' block macro is removed per SPEC.md Appendix B; use '{sug}' or performance macro 'macro {} = 0.5 {{ ... }}' instead.",
                    name_tok.value, name_tok.value
                ),
                macro_tok.start.line,
                macro_tok.start.column,
                sug,
            );

            self.advance(); // consume `{`
            let mut stmts = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                stmts.extend(self.parse_statement_group()?);
            }
            self.consume(&TokenType::RBrace, "Expected '}' after macro block body")?;
            self.match_semicolon();
            return Ok(Statement::LegacyMacroDef {
                name: name_tok.value.to_string(),
                body: MacroBody::Block(stmts),
                loc: macro_tok.start,
            });
        } else {
            self.paren_depth += 1;
            let expr = self.parse_expression();
            self.paren_depth -= 1;
            expr?
        };

        if self.match_token(&[TokenType::Arrow]) {
            let arrow_loc = self.previous().start;
            let sug = alloc::format!("macro {} = 0.5 {{ ... }}", name_tok.value);
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: '->' in 'macro {} = ... -> {{ ... }}' is removed per SPEC.md Appendix B; write '{sug}' without '->'.",
                    name_tok.value
                ),
                arrow_loc.line,
                arrow_loc.column,
                sug,
            );
        }
        if self.check(&TokenType::LBrace) {
            self.consume(&TokenType::LBrace, "Expected '{' in macro definition")?;
            let mut targets = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                while self.match_token(&[TokenType::Semicolon]) {}
                if self.check(&TokenType::RBrace) {
                    break;
                }
                let target = self.parse_macro_target()?;
                targets.push(target);
                self.match_token(&[TokenType::Comma, TokenType::Semicolon]);
            }
            let rbrace = self.consume(&TokenType::RBrace, "Expected '}' to close macro targets")?;
            let end_offset = rbrace.end.offset;
            self.match_semicolon();

            return Ok(Statement::MacroDef(crate::ast::MacroDef::new(
                name_tok.value.to_string(),
                body,
                targets,
                macro_tok.start,
                Some((start_offset, end_offset)),
            )));
        }

        let sug = alloc::format!("{} = ...", name_tok.value);
        self.push_removed_literal_diag(
            alloc::format!(
                "RemovedSpelling: 'macro {} = ...' for patterns/values is removed per SPEC.md Appendix B; write plain value binding '{sug}' instead.",
                name_tok.value
            ),
            macro_tok.start.line,
            macro_tok.start.column,
            sug,
        );

        self.match_semicolon();
        Ok(Statement::LegacyMacroDef {
            name: name_tok.value.to_string(),
            body: MacroBody::Transform(body),
            loc: macro_tok.start,
        })
    }

    /// Parses a single macro target entry: `<target_path>: <min>..<max>` (`SPEC.md` §11, `ML.14`).
    pub(crate) fn parse_macro_target(&mut self) -> Result<crate::ast::MacroTarget, String> {
        let first_tok =
            self.consume_identifier_like("Expected target parameter identifier in macro")?;
        let mut path = first_tok.value.to_string();
        while self.check(&TokenType::Dot) {
            self.advance(); // consume Dot
            let seg = self.consume_identifier_like("Expected identifier in target path")?;
            path.push('.');
            path.push_str(&seg.value);
        }

        self.consume(&TokenType::Colon, "Expected ':' after macro target path")?;

        let min = self.parse_expression()?;
        self.consume(
            &TokenType::DotDot,
            "Expected '..' between min and max in macro target",
        )?;
        let max = self.parse_expression()?;

        Ok(crate::ast::MacroTarget { path, min, max })
    }

    /// Parses an optional `(name = default, ...)` parameter list for a preset definition.
    pub(crate) fn parse_optional_param_list(
        &mut self,
        context: &str,
    ) -> Result<Vec<(String, Option<Expression>)>, String> {
        if self.match_token(&[TokenType::LParen]) {
            self.paren_depth += 1;
            let res = (|| -> Result<Vec<(String, Option<Expression>)>, String> {
                let mut p = Vec::new();
                if !self.check(&TokenType::RParen) {
                    loop {
                        let p_tok =
                            self.consume_identifier_like("Expected parameter name in definition")?;
                        Self::reject_musical_binding_name(&p_tok, context)?;
                        let def_val = if self.match_token(&[TokenType::Assign, TokenType::Colon]) {
                            Some(self.parse_expression()?)
                        } else {
                            None
                        };
                        p.push((p_tok.value.to_string(), def_val));
                        if !self.match_token(&[TokenType::Comma]) {
                            break;
                        }
                    }
                }
                self.consume(&TokenType::RParen, "Expected ')' after parameter list")?;
                Ok(p)
            })();
            self.paren_depth -= 1;
            res
        } else {
            Ok(Vec::new())
        }
    }

    pub(crate) fn parse_kit_def(&mut self) -> Result<Statement, String> {
        let kit_tok = self.advance(); // consume `kit`
        let name_tok = self.consume_identifier_like("Expected kit name after 'kit'")?;
        Self::reject_musical_binding_name(&name_tok, "kit")?;
        self.consume(&TokenType::Assign, "Expected '=' in kit definition")?;
        self.consume(&TokenType::LBrace, "Expected '{' in kit definition")?;
        let mut stmts = Vec::new();
        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            stmts.extend(self.parse_statement_group()?);
        }
        self.consume(&TokenType::RBrace, "Expected '}' after kit block body")?;
        self.match_semicolon();
        Ok(Statement::LegacyMacroDef {
            name: name_tok.value.to_string(),
            body: MacroBody::Block(stmts),
            loc: kit_tok.start,
        })
    }

    pub(crate) fn parse_kit_block(&mut self) -> Result<Vec<Statement>, String> {
        let kit_tok = self.advance(); // consume kit
        let mut stmts = Vec::new();

        if !self.check(&TokenType::LBrace) {
            let preset_expr = if self.check(&TokenType::SymbolTag) {
                let tok = self.advance();
                Expression::StringLiteral {
                    value: tok.value.trim_start_matches('#').to_string(),
                    loc: tok.start,
                }
            } else if self.check(&TokenType::Ident) || self.check(&TokenType::String) {
                let tok = self.advance();
                Expression::StringLiteral {
                    value: tok.value.to_string(),
                    loc: tok.start,
                }
            } else {
                return Err(alloc::format!(
                    "Expected kit preset name or '{{' after 'kit' at line {}",
                    kit_tok.start.line
                ));
            };
            stmts.push(Statement::GlobalSetting {
                setting: "kit".to_string(),
                value: preset_expr.clone(),
                loc: kit_tok.start.clone(),
            });
            // `kit #preset` without a `{ ... }` block is a removed statement spelling; use `kit: #preset`.
            if !self.check(&TokenType::LBrace) {
                let kit_lbl = match &preset_expr {
                    Expression::StringLiteral { value, .. } => value.as_str(),
                    _ => "punchy_dance",
                };
                let sug = alloc::format!("kit: #{kit_lbl}");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: 'kit #{kit_lbl}' statement without ':' is removed per SPEC.md Appendix B; write '{sug}' instead."
                    ),
                    kit_tok.start.line,
                    kit_tok.start.column,
                    sug,
                );
                return Ok(stmts);
            }
        }

        let rows = self.parse_kit_rows()?;
        for row in rows {
            stmts.push(Statement::Declaration {
                kind: "kit_voice".to_string(),
                name: row.name,
                module_type: Some("DrumMachine".to_string()),
                init: Some(Expression::FunctionCall {
                    callee: "Drum".to_string(),
                    args: row.args,
                    named_args: row.named_args,
                    loc: row.loc.clone(),
                }),
                config: None,
                loc: row.loc,
            });
        }

        Ok(stmts)
    }

    /// Parses the `{ <voice> [#tag] [(args)] ... }` body shared by bare `kit { ... }` blocks and
    /// scoped `name = kit { ... }` bindings.
    pub(super) fn parse_kit_rows(
        &mut self,
    ) -> Result<Vec<super::scoped_kits::ParsedKitRow>, String> {
        self.consume(&TokenType::LBrace, "Expected '{{' at start of kit block")?;
        let mut rows = Vec::new();

        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            let name_tok = self.consume_identifier_like("Expected drum voice name in kit block")?;
            Self::reject_musical_binding_name(&name_tok, "drum voice")?;
            let mut args = Vec::new();
            if self.check(&TokenType::SymbolTag) {
                let tag_tok = self.advance();
                args.push(Expression::StringLiteral {
                    value: tag_tok.value.trim_start_matches('#').to_string(),
                    loc: tag_tok.start,
                });
            } else if self.check(&TokenType::String) {
                let str_tok = self.advance();
                args.push(Expression::StringLiteral {
                    value: str_tok.value.to_string(),
                    loc: str_tok.start,
                });
            }

            let mut named_args = HashMap::new();
            if self.check(&TokenType::LParen) || self.check(&TokenType::LBrace) {
                let is_paren = self.check(&TokenType::LParen);
                self.advance();
                let end_tok = if is_paren {
                    TokenType::RParen
                } else {
                    TokenType::RBrace
                };
                while !self.check(&end_tok) && !self.is_at_end() {
                    let key_tok = self.consume_identifier_like("Expected parameter key")?;
                    if self.check(&TokenType::Colon) {
                        self.advance();
                    }
                    let val_expr = self.parse_expression()?;
                    named_args.insert(key_tok.value.to_string(), val_expr);
                    if self.check(&TokenType::Comma) {
                        self.advance();
                    }
                }
                self.consume(&end_tok, "Expected closing delimiter after drum parameters")?;
            }

            while self.is_identifier_like() && self.peek_ahead(1).token_type == TokenType::Colon {
                let key_tok = self.advance();
                self.advance(); // consume :
                let val_expr = self.parse_expression()?;
                named_args.insert(key_tok.value.to_string(), val_expr);
                if self.check(&TokenType::Comma) {
                    self.advance();
                }
            }

            if self.check(&TokenType::Semicolon) || self.check(&TokenType::Comma) {
                self.advance();
            }

            rows.push(super::scoped_kits::ParsedKitRow {
                name: name_tok.value.to_string(),
                args,
                named_args: if named_args.is_empty() {
                    None
                } else {
                    Some(named_args)
                },
                loc: name_tok.start,
            });
        }

        self.consume(&TokenType::RBrace, "Expected '}' at end of kit block")?;
        Ok(rows)
    }

    pub(crate) fn parse_global_setting(&mut self) -> Result<Statement, String> {
        let token = self.advance();
        let setting_name = token.value.to_ascii_lowercase();
        self.match_token(&[TokenType::Colon, TokenType::Assign]);
        let mut value =
            if setting_name == crate::lexer::constants::KW_BPM && self.check(&TokenType::Arrow) {
                let zero_from = Expression::NumberLiteral {
                    value: 0.0,
                    unit: None,
                    loc: token.start.clone(),
                };
                self.config_depth += 1;
                let res = self.parse_arrow_tail(zero_from);
                self.config_depth -= 1;
                res?
            } else if setting_name == crate::lexer::constants::KW_BPM {
                self.config_depth += 1;
                let res = self.parse_expression();
                self.config_depth -= 1;
                res?
            } else {
                self.parse_expression()?
            };

        if setting_name == crate::lexer::constants::KW_BPM
            && let Expression::UnaryExpression {
                ref operator,
                ref argument,
                ref loc,
            } = value
            && (operator == "*" || operator == "/")
        {
            let factor_lbl = match argument.as_ref() {
                Expression::NumberLiteral { value: v, .. } => alloc::format!("{v}"),
                _ => String::from("2"),
            };
            let sug = alloc::format!("bpm = bpm {operator} {factor_lbl}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: relative 'bpm {operator}{factor_lbl}' scaling is removed per SPEC.md Appendix B; write '{sug}' instead."
                ),
                loc.line,
                loc.column,
                sug,
            );
        }

        // Handle compound scale syntax like: scale Eb minor (only on the same line)
        if setting_name == KW_SCALE
            && !self.is_at_end()
            && self.peek().start.line == token.start.line
            && (self.check(&TokenType::Ident) || self.check(&TokenType::String))
            && !crate::lexer::constants::GLOBAL_SETTING_KEYWORDS
                .iter()
                .any(|k| self.peek().value.eq_ignore_ascii_case(k))
        {
            let next_tok = self.advance();
            let compound = alloc::format!(
                "{} {}",
                match &value {
                    Expression::Identifier { name, .. } => name.to_string(),
                    Expression::NoteLiteral { .. } => token.value.to_string(),
                    Expression::StringLiteral { value: s, .. } => s.clone(),
                    _ => String::new(),
                },
                next_tok.value
            );
            value = Expression::StringLiteral {
                value: compound,
                loc: token.start.clone(),
            };
        }

        self.match_semicolon();

        Ok(Statement::GlobalSetting {
            setting: setting_name,
            value,
            loc: token.start,
        })
    }

    pub(crate) fn parse_declaration_group(&mut self) -> Result<Vec<Statement>, String> {
        let mut stmts = Vec::new();
        let kind_tok = self.advance();
        let kind = kind_tok.value.to_ascii_lowercase();
        let name_tok = self
            .consume_identifier_like(&alloc::format!("Expected identifier name after '{kind}'"))?;
        Self::reject_musical_binding_name(&name_tok, &alloc::format!("{kind} binding"))?;

        let mut module_type = None;
        let mut init = None;
        let mut config = None;

        if self.match_token(&[TokenType::Colon]) {
            if self.check(&TokenType::LBrace) {
                config = Some(self.parse_config_block()?);
            } else {
                let type_name = if self.is_identifier_like() {
                    Some(self.advance().value.to_string())
                } else {
                    None
                };

                if self.check(&TokenType::LBrace) {
                    module_type = type_name;
                    config = Some(self.parse_config_block()?);
                } else if self.check(&TokenType::LParen) {
                    if let Some(t_name) = type_name {
                        let (args, named_args) = self.parse_call_arguments()?;
                        module_type = Some(t_name);
                        config = named_args;
                        if !args.is_empty() {
                            init = Some(Expression::ArrayLiteral {
                                elements: args,
                                loc: kind_tok.start.clone(),
                            });
                        }
                    }
                } else if self.check(&TokenType::Dot) {
                    if let Some(t_name) = type_name {
                        let mut expr = Expression::Identifier {
                            name: t_name.into(),
                            loc: kind_tok.start.clone(),
                        };
                        while self.check(&TokenType::Dot) {
                            self.advance();
                            expr = self.parse_dot_postfix(expr)?;
                        }
                        init = Some(expr);
                    }
                } else if !self.check(&TokenType::Semicolon) {
                    if type_name.is_some() {
                        module_type = type_name;
                    } else {
                        init = Some(self.parse_expression()?);
                    }
                }
            }
        } else if self.match_token(&[TokenType::Assign]) {
            let is_struct_literal = ([KW_SYNTH, KW_FILTER, KW_EFFECT, KW_SAMPLE, KW_MOD, "plugin"]
                .contains(&kind.as_str())
                || self
                    .peek()
                    .value
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_uppercase())
                || crate::audio_engine_bridge::is_known_audio_module(&self.peek().value))
                && self.peek_ahead(1).token_type == TokenType::LBrace;

            if is_struct_literal {
                let type_name = self.advance().value.to_string();
                let mut properties = HashMap::new();
                self.consume(&TokenType::LBrace, "Expected '{' at start of struct config")?;
                self.config_depth += 1;
                if !self.check(&TokenType::RBrace) {
                    loop {
                        if self.check(&TokenType::RBrace) {
                            break;
                        }
                        let key_name = if self.peek_ahead(1).token_type == TokenType::Colon {
                            self.advance().value.to_string()
                        } else {
                            self.consume_identifier_like("Expected property name")?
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
                self.consume(&TokenType::RBrace, "Expected '}' at end of struct config")?;
                self.config_depth -= 1;
                module_type = Some(type_name);
                config = Some(properties);
            } else {
                self.paren_depth += 1;
                let parsed_init = self.parse_expression();
                self.paren_depth -= 1;
                init = Some(parsed_init?);
                if self.check(&TokenType::LBrace) {
                    config = Some(self.parse_config_block()?);
                }
            }
        }

        if module_type
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("Voice") || self.voice_tracks.contains(m))
        {
            self.voice_tracks.insert(name_tok.value.to_string());
            self.known_non_voice_tracks.remove(name_tok.value.as_str());
        } else if let Some(ref expr) = init {
            self.record_track_voice_classification(name_tok.value.as_str(), expr);
        } else if module_type.as_deref().is_some_and(|m| {
            self.has_imports
                && !self.known_non_voice_tracks.contains(m)
                && !crate::audio_engine_bridge::module_registry()
                    .is_registered(&crate::audio_engine_bridge::resolve_canonical_module(m))
        }) {
            self.voice_tracks.remove(name_tok.value.as_str());
            self.known_non_voice_tracks.remove(name_tok.value.as_str());
        } else {
            self.voice_tracks.remove(name_tok.value.as_str());
            self.known_non_voice_tracks
                .insert(name_tok.value.to_string());
        }

        stmts.push(Statement::Declaration {
            kind,
            name: name_tok.value.to_string(),
            module_type,
            init,
            config,
            loc: kind_tok.start,
        });

        if self.check(&TokenType::Pipe)
            || self.check(&TokenType::PipeRev)
            || self.check(&TokenType::SumPipe)
            || self.check(&TokenType::Arrow)
        {
            let mut hops = Vec::new();
            let mut current_source = Expression::Identifier {
                name: name_tok.value.clone(),
                loc: name_tok.start.clone(),
            };
            let mut first_op = String::from(">");

            while self.check(&TokenType::Pipe)
                || self.check(&TokenType::PipeRev)
                || self.check(&TokenType::SumPipe)
                || self.check(&TokenType::Arrow)
            {
                let op_token = self.advance();
                let op = op_token.value.to_string();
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
                .map_or_else(|| current_source.clone(), |h| h.destination.clone());
            stmts.push(Statement::PipeStatement {
                source: Expression::Identifier {
                    name: name_tok.value,
                    loc: name_tok.start.clone(),
                },
                operator: first_op,
                destination: last_dest,
                chain: hops,
                loc: name_tok.start,
            });
        }

        self.match_semicolon();

        Ok(stmts)
    }

    pub(super) fn extract_section_callee_arg(
        &mut self,
        callee_token: &Token,
        callee_name: &mut CompactIdent,
        all_args: &mut Vec<Expression>,
    ) {
        if callee_token.token_type == TokenType::String {
            all_args.push(Expression::StringLiteral {
                value: callee_token.value.to_string(),
                loc: callee_token.start.clone(),
            });
            *callee_name = CompactIdent::new(KW_SECTION);
        } else if callee_token.token_type == TokenType::SymbolTag {
            let clean = callee_token.value.trim_start_matches('#').to_string();
            all_args.push(Expression::StringLiteral {
                value: clean,
                loc: callee_token.start.clone(),
            });
            *callee_name = CompactIdent::new(KW_SECTION);
        } else if self.check(&TokenType::String) {
            let name_token = self.advance();
            all_args.push(Expression::StringLiteral {
                value: name_token.value.to_string(),
                loc: name_token.start,
            });
        } else if self.check(&TokenType::SymbolTag) {
            let sym_token = self.advance();
            let clean = sym_token.value.trim_start_matches('#').to_string();
            all_args.push(Expression::StringLiteral {
                value: clean,
                loc: sym_token.start,
            });
        } else if self.is_identifier_like()
            && matches!(
                self.peek_ahead(1).token_type,
                TokenType::LParen | TokenType::LBrace | TokenType::Number
            )
        {
            let name_token = self.advance();
            all_args.push(Expression::StringLiteral {
                value: name_token.value.to_string(),
                loc: name_token.start,
            });
        } else if SECTION_NAME_KEYWORDS.contains(&callee_name.as_str()) {
            all_args.push(Expression::StringLiteral {
                value: callee_name.to_string(),
                loc: callee_token.start.clone(),
            });
        }
    }

    pub(super) fn parse_section_or_timing_block(&mut self) -> Result<Statement, String> {
        let callee_token = self.advance();
        let mut callee_name = callee_token.value.clone();
        let mut all_args = Vec::new();
        let mut named_args = None;
        let is_legacy_section_kw = callee_token.token_type == TokenType::Section
            || SECTION_NAME_KEYWORDS.contains(&callee_name.as_str());

        self.extract_section_callee_arg(&callee_token, &mut callee_name, &mut all_args);

        let had_paren_header = self.check(&TokenType::LParen);
        if had_paren_header {
            let (args, n_args) = self.parse_call_arguments()?;
            all_args.extend(args);
            named_args = n_args;
            if self.match_token(&[TokenType::PipeRev]) {
                let base_expr = self.parse_expression()?;
                named_args
                    .get_or_insert_with(HashMap::new)
                    .insert("inherit".to_string(), base_expr);
            }
        } else if !self.check(&TokenType::LBrace) && !self.is_at_end() {
            let mut n_map = HashMap::new();
            while !self.check(&TokenType::LBrace) && !self.is_at_end() {
                if self.match_token(&[TokenType::PipeRev]) {
                    let base_expr = self.parse_expression()?;
                    n_map.insert("inherit".to_string(), base_expr);
                } else if self.is_identifier_like()
                    && self.peek_ahead(1).token_type == TokenType::Colon
                {
                    let key_tok = self.advance();
                    self.consume(&TokenType::Colon, "Expected ':' after section option")?;
                    let val = self.parse_expression()?;
                    n_map.insert(key_tok.value.to_string(), val);
                } else {
                    all_args.push(self.parse_expression()?);
                }
                self.match_token(&[TokenType::Comma]);
            }
            if !n_map.is_empty() {
                named_args = Some(n_map);
            }
        }

        self.check_removed_section_header_form(
            &callee_token,
            &callee_name,
            is_legacy_section_kw,
            had_paren_header,
            &all_args,
        );

        if self.check(&TokenType::LBrace) {
            self.advance();
            let mut body = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                body.extend(self.parse_statement_group()?);
            }
            self.consume(&TokenType::RBrace, "Expected '}' after block")?;
            self.match_semicolon();
            all_args.push(Expression::Block {
                statements: body,
                loc: self.previous().start,
            });
        }

        let loc = callee_token.start;
        Ok(Statement::ExpressionStatement {
            expression: Expression::FunctionCall {
                callee: callee_name.to_string(),
                args: all_args,
                named_args,
                loc: loc.clone(),
            },
            loc,
        })
    }

    pub(super) fn check_removed_section_header_form(
        &mut self,
        callee_token: &Token,
        callee_name: &CompactIdent,
        is_legacy_section_kw: bool,
        had_paren_header: bool,
        all_args: &[Expression],
    ) {
        let loc = &callee_token.start;
        if callee_name.eq_ignore_ascii_case("pickup") {
            self.push_removed_literal_diag(
                "RemovedSpelling: 'pickup(...)' block is removed per SPEC.md Appendix B; use 'last(1bar) { ... }' instead.".to_string(),
                loc.line,
                loc.column,
                "last(1bar) { ... }".to_string(),
            );
            return;
        }
        let first_label = all_args.first().and_then(|e| match e {
            Expression::StringLiteral { value, .. } => Some(value.as_str()),
            Expression::SymbolTag { tag, .. } => Some(tag.as_str()),
            Expression::Identifier { name, .. } => Some(name.as_str()),
            _ => None,
        });
        let slug = Self::slugify_section_label(first_label.unwrap_or("verse"));
        if is_legacy_section_kw || callee_token.token_type == TokenType::String {
            let sug = alloc::format!("#{slug} 4bars {{ ... }}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: '{}' section header is removed per SPEC.md Appendix B; write '{sug}' instead.",
                    callee_token.value
                ),
                loc.line,
                loc.column,
                sug,
            );
        } else if callee_token.token_type == TokenType::SymbolTag && had_paren_header {
            let sug = alloc::format!("#{slug} 4bars {{ ... }}");
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: parenthesized section duration '{}(...)' is removed per SPEC.md Appendix B; write '{sug}' without parentheses.",
                    callee_token.value
                ),
                loc.line,
                loc.column,
                sug,
            );
        }
    }

    pub(super) fn check_removed_parenless_member_juxtaposition(
        &mut self,
        prop: &str,
        trailing_args: &[Expression],
        named_opt: Option<&HashMap<String, Expression>>,
        loc: &SourceLocation,
    ) {
        if prop.eq_ignore_ascii_case("duck")
            && matches!(trailing_args.first(), Some(Expression::ArrayLiteral { .. }))
        {
            self.push_removed_literal_diag(
                "RemovedSpelling: '.duck [...]' bracket target list is removed per SPEC.md Appendix B; use '.duck(a, b)' instead.".to_string(),
                loc.line,
                loc.column,
                ".duck(b)".to_string(),
            );
        } else if !is_pattern_setter_method(prop)
            && named_opt.is_none()
            && trailing_args.len() == 1
            && matches!(
                trailing_args.first(),
                Some(
                    Expression::NumberLiteral { .. }
                        | Expression::UnaryExpression { .. }
                        | Expression::SymbolTag { .. }
                        | Expression::StringLiteral { .. }
                        | Expression::NoteLiteral { .. }
                )
            )
        {
            self.push_removed_literal_diag(
                alloc::format!(
                    "RemovedSpelling: bare parameter juxtaposition '.{prop} <value>' without '->' or '=' is removed per SPEC.md Appendix B; write '.{prop} -> <value>' or '.{prop} = <value>' instead."
                ),
                loc.line,
                loc.column,
                alloc::format!(".{prop} ->"),
            );
        }
    }
}

#[cfg(test)]
mod decl_unit_tests {
    use crate::{lexer::Lexer, parser::Parser, types::Statement};

    #[test]
    fn test_parse_preset_and_macro_declarations() {
        let src = r#"preset AcidChain = Saw(cutoff: 400hz).lpf(res: 0.8, type: #ladder)
macro cutoff_val = 820hz"#;
        let tokens = Lexer::new(src).tokenize().expect("lexing succeeded");
        let mut parser = Parser::new(tokens);
        let prog = parser.parse();
        assert_eq!(prog.body.len(), 2);
        assert!(matches!(prog.body[0], Statement::PresetDef { .. }));
        assert!(matches!(prog.body[1], Statement::LegacyMacroDef { .. }));

        let macro_src =
            "macro energy = 0.5 { lead.lpf.cutoff: 400hz..6khz, space.reverb.mix: 0.15..0.55 }";
        let macro_tokens = Lexer::new(macro_src).tokenize().expect("lexing succeeded");
        let mut macro_parser = Parser::new(macro_tokens);
        let macro_prog = macro_parser.parse();
        assert_eq!(macro_parser.diagnostics.len(), 0);
        assert_eq!(macro_prog.body.len(), 1);
        assert!(matches!(macro_prog.body[0], Statement::MacroDef(..)));

        let arrow_macro_src =
            "macro energy = 0.65 -> { chords.cutoff: 800hz..5.4khz, space.reverb.mix: 0.15..0.55 }";
        let arrow_tokens = Lexer::new(arrow_macro_src)
            .tokenize()
            .expect("lexing succeeded");
        let mut arrow_parser = Parser::new(arrow_tokens);
        let arrow_prog = arrow_parser.parse();
        assert!(
            arrow_parser
                .diagnostics
                .iter()
                .any(|d| d.code == Some(crate::types::DiagnosticCode::RemovedSpelling))
        );
        assert_eq!(arrow_prog.body.len(), 1);
        assert!(matches!(arrow_prog.body[0], Statement::MacroDef(..)));
    }
}
