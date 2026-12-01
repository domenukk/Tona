//! Module, import (`use`/`from`), export, test-block, and alias-directive parsers.

use super::{
    Box, Diagnostic, Expression, KW_AS, KW_FROM, KW_IMPORT, KW_SAMPLE_PACK, KW_USE, Parser,
    Statement, String, ToString, TokenType, UseItem, Vec,
};

impl Parser {
    /// Parses a `test "name" { <statements> }` or `test name { <statements> }` block.
    pub(crate) fn parse_test_block(&mut self) -> Result<Statement, String> {
        let test_tok = self.advance(); // consume `test`

        let name = if self.check(&TokenType::String) || self.is_identifier_like() {
            self.advance().value.to_string()
        } else {
            let tok = self.peek();
            return Err(alloc::format!(
                "Expected test name string or identifier after 'test' at line {}, col {} (got '{}')",
                tok.start.line,
                tok.start.column,
                tok.value
            ));
        };

        self.consume(&TokenType::LBrace, "Expected '{' before test body")?;
        let body = self.parse_braced_statement_body();
        self.consume(&TokenType::RBrace, "Expected '}' after test body")?;
        self.match_semicolon();

        Ok(Statement::TestBlock {
            name,
            body,
            loc: test_tok.start,
        })
    }

    /// Parses statements inside `{ ... }`, recording and synchronizing past any malformed statement.
    pub(super) fn parse_braced_statement_body(&mut self) -> Vec<Statement> {
        let mut body = Vec::new();
        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            match self.parse_statement_group() {
                Ok(stmts) => body.extend(stmts),
                Err(err_msg) => {
                    let peek_tok = self.peek();
                    self.diagnostics.push(Diagnostic::new(
                        err_msg,
                        peek_tok.start.line,
                        peek_tok.start.column,
                        crate::types::constants::SEVERITY_ERROR,
                    ));
                    self.synchronize();
                }
            }
        }
        body
    }

    /// Parses a `module Name { <statements> }` definition.
    pub(crate) fn parse_module_def(&mut self) -> Result<Statement, String> {
        let mod_tok = self.advance(); // consume `module`
        let name_tok = self.consume_identifier_like("Expected module name after 'module'")?;
        Self::reject_musical_binding_name(&name_tok, "module")?;

        self.consume(&TokenType::LBrace, "Expected '{' before module body")?;
        let saved_db = self.db_const_bindings.clone();
        let saved_const = self.const_value_bindings.clone();
        let saved_non_scalar = self.non_scalar_bindings.clone();
        let body = self.parse_braced_statement_body();
        self.db_const_bindings = saved_db;
        self.const_value_bindings = saved_const;
        self.non_scalar_bindings = saved_non_scalar;
        let mod_name = name_tok.value.to_string();
        self.db_const_bindings.remove(mod_name.as_str());
        self.const_value_bindings.remove(mod_name.as_str());
        self.non_scalar_bindings.insert(mod_name.clone());
        self.consume(&TokenType::RBrace, "Expected '}' after module body")?;
        self.match_semicolon();

        Ok(Statement::ModuleDef {
            name: mod_name,
            body,
            loc: mod_tok.start,
        })
    }

    /// Parses an `export { a, b as c }` re-export/alias block.
    pub(crate) fn parse_export_brace_list(&mut self) -> Result<Vec<Statement>, String> {
        const EXPORT_ALIAS_DECL_KIND: &str = "export_alias";
        let items = self.parse_braced_use_items()?;
        self.match_semicolon();
        let mut stmts = Vec::new();
        for item in items {
            if let Some(alias) = item.alias {
                stmts.push(Statement::Declaration {
                    kind: EXPORT_ALIAS_DECL_KIND.to_string(),
                    name: alias,
                    module_type: None,
                    init: Some(Expression::Identifier {
                        name: item.name.into(),
                        loc: item.loc.clone(),
                    }),
                    config: None,
                    loc: item.loc,
                });
            }
        }
        Ok(stmts)
    }

    fn parse_braced_use_items(&mut self) -> Result<Vec<UseItem>, String> {
        self.consume(&TokenType::LBrace, "Expected '{' before import/export list")?;
        let mut items = Vec::new();
        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            let item_tok = self.consume_identifier_like("Expected item name in import list")?;
            let alias = if self.check(&TokenType::As)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
            {
                self.advance(); // consume `as`
                let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
                Some(a_tok.value.to_string())
            } else {
                None
            };
            items.push(UseItem {
                name: item_tok.value.to_string(),
                alias,
                loc: item_tok.start,
            });
            if !self.check(&TokenType::RBrace) {
                self.match_token(&[TokenType::Comma, TokenType::Semicolon]);
            }
        }
        self.consume(&TokenType::RBrace, "Expected '}' after import list")?;
        Ok(items)
    }

    fn parse_import_source(&mut self, context: &str) -> Result<Expression, String> {
        if self.check(&TokenType::String) {
            let s_tok = self.advance();
            Ok(Expression::StringLiteral {
                value: s_tok.value.to_string(),
                loc: s_tok.start,
            })
        } else {
            let m_tok = self.consume_identifier_like(&alloc::format!(
                "Expected module name or file path after '{context}'"
            ))?;
            let mut expr = Expression::Identifier {
                name: m_tok.value,
                loc: m_tok.start,
            };
            while self.check(&TokenType::Dot) {
                self.advance();
                let prop_tok = self.consume_identifier_like(
                    "Expected member identifier after '.' in module path",
                )?;
                let loc = expr.location().clone();
                expr = Expression::MemberAccess {
                    object: Box::new(expr),
                    property: prop_tok.value.to_string(),
                    loc,
                };
            }
            Ok(expr)
        }
    }

    /// Parses Python-style `from "path.tona" import { a, b as c }`, `from "path.tona" import a, b`,
    /// or `from "path.tona" import * [as Alias]` (also accepts `use` in place of `import`).
    pub(crate) fn parse_from_import_statement(&mut self) -> Result<Statement, String> {
        let from_tok = self.advance(); // consume `from`
        self.diagnostics.push(Diagnostic::new(
            "'from ... import' syntax is deprecated per SPEC.md §17; use 'use \"path.tona\"' instead",
            from_tok.start.line,
            from_tok.start.column,
            crate::types::constants::SEVERITY_WARNING,
        ));
        let source = self.parse_import_source("from")?;

        let is_import_or_use = self.check(&TokenType::Use)
            || (self.is_identifier_like()
                && (self.peek().value.eq_ignore_ascii_case(KW_IMPORT)
                    || self.peek().value.eq_ignore_ascii_case(KW_USE)));
        if !is_import_or_use {
            return Err(alloc::format!(
                "Expected 'import' or 'use' after module source in 'from' statement at line {}, col {}",
                self.peek().start.line,
                self.peek().start.column
            ));
        }
        self.advance(); // consume `import` / `use`

        if self.check(&TokenType::Star) {
            self.advance(); // consume `*`
            let alias = if self.check(&TokenType::As)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
            {
                self.advance();
                let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
                Some(a_tok.value.to_string())
            } else {
                None
            };
            self.match_semicolon();
            return Ok(Statement::Use {
                source,
                items: None,
                alias,
                loc: from_tok.start,
            });
        }

        if self.check(&TokenType::LBrace) {
            let items = self.parse_braced_use_items()?;
            self.match_semicolon();
            return Ok(Statement::Use {
                source,
                items: Some(items),
                alias: None,
                loc: from_tok.start,
            });
        }

        let mut items = Vec::new();
        loop {
            let item_tok =
                self.consume_identifier_like("Expected imported symbol name after 'import'")?;
            let alias = if self.check(&TokenType::As)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
            {
                self.advance();
                let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
                Some(a_tok.value.to_string())
            } else {
                None
            };
            items.push(UseItem {
                name: item_tok.value.to_string(),
                alias,
                loc: item_tok.start,
            });
            if !self.match_token(&[TokenType::Comma]) {
                break;
            }
        }
        self.match_semicolon();

        Ok(Statement::Use {
            source,
            items: Some(items),
            alias: None,
            loc: from_tok.start,
        })
    }

    /// Parses `use ...` and `import ...` statements:
    /// - `use sample_pack "name", from: "url"` / `import sample_pack "name", from: "url"`
    /// - `import * [as Alias] from "path.tona"` / `use * [as Alias] from Module`
    /// - `use { a, b as c } from Module` / `import { a, b as c } from "path.tona"`
    /// - `import a, b as c from "path.tona"` / `use a, b as c from Module`
    /// - `use Module [as Alias]` / `import Module [as Alias]`
    /// - `use "path.tona" [as Alias]` / `import "path.tona" [as Alias]`
    /// - `use #tag`
    pub(crate) fn parse_use_statement(&mut self) -> Result<Statement, String> {
        let use_tok = self.advance(); // consume `use` or `import`
        self.check_legacy_import_deprecation(&use_tok);

        // Case 1: `use sample_pack "name", from: "path_or_url"`
        if self.check(&TokenType::SamplePack)
            || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_SAMPLE_PACK))
        {
            self.advance(); // consume `sample_pack`
            let name_tok = if self.check(&TokenType::String) {
                self.advance()
            } else {
                self.consume_identifier_like("Expected sample pack name")?
            };

            // Comma is optional per SPEC §0.1 Law 5
            self.match_token(&[TokenType::Comma]);

            let is_from_or_url = self.is_identifier_like()
                && (self.peek().value.eq_ignore_ascii_case(KW_FROM)
                    || self.peek().value.eq_ignore_ascii_case("url")
                    || self.peek().value.eq_ignore_ascii_case("source")
                    || self.peek().value.eq_ignore_ascii_case("path"));

            if !is_from_or_url {
                return Err(alloc::format!(
                    "Expected 'from:' or 'url:' in sample_pack declaration at line {}, col {}",
                    self.peek().start.line,
                    self.peek().start.column
                ));
            }
            self.advance(); // consume `from`/`url`/`source`/`path`
            self.consume(&TokenType::Colon, "Expected ':' after 'from'/'url'")?;

            let src_tok = self.consume(
                &TokenType::String,
                "Expected URL or file path for sample_pack",
            )?;
            self.match_semicolon();

            return Ok(Statement::UseSamplePack {
                name: name_tok.value.to_string(),
                source: src_tok.value.to_string(),
                loc: use_tok.start,
            });
        }

        // Case 2a: `import * [as Alias] from Source`
        if self.check(&TokenType::Star) {
            self.advance(); // consume `*`
            let alias = if self.check(&TokenType::As)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
            {
                self.advance(); // consume `as`
                let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
                Some(a_tok.value.to_string())
            } else {
                None
            };
            let is_from = self.check(&TokenType::From)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_FROM));
            if !is_from {
                return Err(alloc::format!(
                    "Expected 'from' after '*' in import statement at line {}, col {}",
                    self.peek().start.line,
                    self.peek().start.column
                ));
            }
            self.advance(); // consume `from`
            let source = self.parse_import_source("from")?;
            self.match_semicolon();
            return Ok(Statement::Use {
                source,
                items: None,
                alias,
                loc: use_tok.start,
            });
        }

        // Case 2b: `use { a, b as c } from Source` / `import { a, b as c } from Source`
        if self.check(&TokenType::LBrace) {
            let items = self.parse_braced_use_items()?;

            let is_from = self.check(&TokenType::From)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_FROM));
            if !is_from {
                return Err(alloc::format!(
                    "Expected 'from' after import list at line {}, col {}",
                    self.peek().start.line,
                    self.peek().start.column
                ));
            }
            self.advance(); // consume `from`
            let source = self.parse_import_source("from")?;
            self.match_semicolon();

            return Ok(Statement::Use {
                source,
                items: Some(items),
                alias: None,
                loc: use_tok.start,
            });
        }

        // Case 3 & 4: `use Module [as Alias]`, `use "path.tona" [as Alias]`, `use #tag`,
        // OR unbraced selective import `import a, b as c from Source`
        if self.check(&TokenType::String) {
            let s_tok = self.advance();
            let source = Expression::StringLiteral {
                value: s_tok.value.to_string(),
                loc: s_tok.start,
            };
            let alias = if self.check(&TokenType::As)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
            {
                self.advance();
                let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
                Some(a_tok.value.to_string())
            } else {
                None
            };
            self.match_semicolon();
            return Ok(Statement::Use {
                source,
                items: None,
                alias,
                loc: use_tok.start,
            });
        }

        if self.check(&TokenType::SymbolTag) {
            let t_tok = self.advance();
            let source = Expression::SymbolTag {
                tag: t_tok.value.to_string(),
                loc: t_tok.start,
            };
            let alias = if self.check(&TokenType::As)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
            {
                self.advance();
                let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
                Some(a_tok.value.to_string())
            } else {
                None
            };
            self.match_semicolon();
            return Ok(Statement::Use {
                source,
                items: None,
                alias,
                loc: use_tok.start,
            });
        }

        let m_tok = self
            .consume_identifier_like("Expected module name or import path after 'use'/'import'")?;
        let mut expr = Expression::Identifier {
            name: m_tok.value.clone(),
            loc: m_tok.start.clone(),
        };
        let mut has_dots = false;
        while self.check(&TokenType::Dot) {
            has_dots = true;
            self.advance();
            let prop_tok = self.consume_identifier_like(
                "Expected member identifier after '.' in use/import clause",
            )?;
            let loc = expr.location().clone();
            expr = Expression::MemberAccess {
                object: Box::new(expr),
                property: prop_tok.value.to_string(),
                loc,
            };
        }

        let first_alias = if self.check(&TokenType::As)
            || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
        {
            self.advance(); // consume `as`
            let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
            Some(a_tok.value.to_string())
        } else {
            None
        };

        let next_is_from = self.check(&TokenType::From)
            || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_FROM));
        if !has_dots && (self.check(&TokenType::Comma) || next_is_from) {
            let mut items = alloc::vec![UseItem {
                name: m_tok.value.to_string(),
                alias: first_alias,
                loc: m_tok.start,
            }];
            while self.match_token(&[TokenType::Comma]) {
                let is_from_now = self.check(&TokenType::From)
                    || (self.is_identifier_like()
                        && self.peek().value.eq_ignore_ascii_case(KW_FROM));
                if is_from_now {
                    break;
                }
                let item_tok = self.consume_identifier_like("Expected item name in import list")?;
                let item_alias = if self.check(&TokenType::As)
                    || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_AS))
                {
                    self.advance();
                    let a_tok = self.consume_identifier_like("Expected alias name after 'as'")?;
                    Some(a_tok.value.to_string())
                } else {
                    None
                };
                items.push(UseItem {
                    name: item_tok.value.to_string(),
                    alias: item_alias,
                    loc: item_tok.start,
                });
            }
            let is_from_end = self.check(&TokenType::From)
                || (self.is_identifier_like() && self.peek().value.eq_ignore_ascii_case(KW_FROM));
            if !is_from_end {
                return Err(alloc::format!(
                    "Expected 'from' after import list at line {}, col {}",
                    self.peek().start.line,
                    self.peek().start.column
                ));
            }
            self.advance(); // consume `from`
            let source = self.parse_import_source("from")?;
            self.match_semicolon();
            return Ok(Statement::Use {
                source,
                items: Some(items),
                alias: None,
                loc: use_tok.start,
            });
        }

        self.match_semicolon();

        Ok(Statement::Use {
            source: expr,
            items: None,
            alias: first_alias,
            loc: use_tok.start,
        })
    }

    /// Parses `alias #canonical = #alias1 = #alias2` directives.
    pub(crate) fn parse_alias_directive(&mut self) -> Result<Statement, String> {
        let alias_tok = self.advance(); // consume `alias` (or glued `alias#tag`)

        let canonical = if let Some((_, glued_tag)) = alias_tok.value.split_once('#')
            && !glued_tag.is_empty()
        {
            glued_tag.to_string()
        } else {
            let canonical_tok = if self.check(&TokenType::SymbolTag) {
                self.advance()
            } else {
                self.consume_identifier_like(
                    "Expected canonical symbol tag (e.g. #lofi) after 'alias'",
                )?
            };
            canonical_tok.value.trim_start_matches('#').to_string()
        };

        let mut aliases = Vec::new();
        while self.match_token(&[TokenType::Assign]) {
            let a_tok = if self.check(&TokenType::SymbolTag) {
                self.advance()
            } else {
                self.consume_identifier_like("Expected symbol tag in alias chain")?
            };
            let clean = a_tok.value.trim_start_matches('#').to_string();
            aliases.push(clean);
        }

        if aliases.is_empty() {
            return Err(alloc::format!(
                "Alias directive for '#{}' requires at least one alias synonym (e.g. alias #{} = #synonym) at line {}",
                canonical,
                canonical,
                alias_tok.start.line
            ));
        }
        self.match_semicolon();

        Ok(Statement::AliasDirective {
            canonical,
            aliases,
            loc: alias_tok.start,
        })
    }
}
