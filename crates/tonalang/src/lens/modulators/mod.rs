//! AST and text lenses for per-device modulators (`Lfo`, `EnvFollow`) and `macro` controls (`SPEC.md` §11, `ML.14`, `M4.7`).
//!
//! Provides surgical bi-directional AST/text lenses for modulator declarations and routing:
//! - Canonical modulator declarations:
//!   `wobble = Lfo(rate: 1/4, shape: #triangle)`
//!   `side_env = EnvFollow(attack: 10.ms, release: 100.ms)`
//! - Canonical modulation routing:
//!   `wobble * 1.5.khz -> bass.lpf.cutoff`
//!   or `macro energy = 0.5 -> { lead.lpf.cutoff: 400.hz..6.khz }`
//! - Surgical attachment, depth scrubbing, and removal with zero orphan declarations.

extern crate alloc;

mod mutations;
mod warp_and_comp;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

pub use self::{mutations::*, warp_and_comp::*};
use super::{ByteSpan, SurgicalEditResult, apply_surgical_replacement};
use crate::types::ast::{Expression, Statement};

const DEFAULT_LFO_RATE: &str = "1/4";
const DEFAULT_LFO_SHAPE: &str = "#triangle";
const DEFAULT_ENV_ATTACK: &str = "10ms";
const DEFAULT_ENV_RELEASE: &str = "100ms";
const DEFAULT_MACRO_INIT_VALUE: &str = "0.5";
const DEFAULT_MACRO_RANGE: &str = "0.0..1.0";

const MOD_KIND_LFO: &str = "Lfo";
const MOD_KIND_ENV_FOLLOW: &str = "EnvFollow";
const MOD_KIND_MACRO: &str = "macro";
const ROUTE_ARROW: &str = "->";

/// Classification of modulator sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModulatorKind {
    /// Low frequency oscillator.
    Lfo,
    /// Envelope follower.
    EnvFollow,
    /// Performance macro control knob.
    Macro,
    /// Custom or user-defined modulator.
    Custom,
}

impl ModulatorKind {
    /// Resolves [`ModulatorKind`] from a string type specifier.
    #[must_use]
    pub fn from_type_name(name: &str) -> Self {
        let trimmed = name.trim();
        if trimmed.eq_ignore_ascii_case(MOD_KIND_LFO) || trimmed.starts_with(MOD_KIND_LFO) {
            Self::Lfo
        } else if trimmed.eq_ignore_ascii_case("envfollow")
            || trimmed.starts_with(MOD_KIND_ENV_FOLLOW)
        {
            Self::EnvFollow
        } else if trimmed.eq_ignore_ascii_case(MOD_KIND_MACRO) {
            Self::Macro
        } else {
            Self::Custom
        }
    }
}

/// Lens projection of a modulator declaration in the script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulatorDeclarationLens {
    /// Identifier name of the modulator (e.g. `"wobble"`, `"energy"`).
    pub name: String,
    /// Modulator kind.
    pub kind: ModulatorKind,
    /// Exact raw declaration text.
    pub raw_decl: String,
    /// Source byte span.
    pub span: ByteSpan,
}

/// Lens projection of a modulation routing statement or macro mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulationRouteLens {
    /// Modulator name providing the signal.
    pub mod_name: String,
    /// Parameter path receiving the modulation (e.g. `"bass.lpf.cutoff"`).
    pub target_path: String,
    /// Multiplier or range text (e.g. `"1.5.khz"`, `"400.hz..6.khz"`).
    pub depth_text: String,
    /// Exact raw route statement or target line.
    pub raw_route: String,
    /// Source byte span of the route.
    pub span: ByteSpan,
    /// Byte span of the depth/multiplier portion if available.
    pub depth_span: Option<ByteSpan>,
}

/// Unified lens covering all active modulators and their routes in a `.tona` script.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulatorSystemLens {
    /// Declared modulators.
    pub declarations: Vec<ModulatorDeclarationLens>,
    /// Active modulation routes.
    pub routes: Vec<ModulationRouteLens>,
}

/// Direct-AST projection of a per-track modulator declaration and its routing (`SPEC.md` §11, `M4.7`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackModulatorLens {
    /// Identifier name of the modulator (e.g. `"wobble"`, `"energy"`).
    pub name: String,
    /// Modulator kind (`Lfo`, `EnvFollow`, `Macro`, etc.).
    pub kind: ModulatorKind,
    /// Raw declaration text in `.tona` source.
    pub raw_decl: String,
    /// Exact byte span of the declaration in source.
    pub span: ByteSpan,
    /// Target parameter path if routed (e.g. `"bass.lpf.cutoff"`).
    pub target_param: Option<String>,
    /// Modulation depth or range text if routed (e.g. `"1.5.khz"`, `"400.hz..6.khz"`).
    pub depth_text: Option<String>,
}

/// Expands a span `[start..end]` to cover the entire line including leading whitespace
/// and trailing newline, preventing leftover blank lines when surgically removed.
const fn expand_span_to_full_line(source: &str, start: usize, end: usize) -> (usize, usize) {
    let bytes = source.as_bytes();
    let mut line_start = start;
    while line_start > 0 && bytes[line_start - 1] != b'\n' {
        line_start -= 1;
    }

    let mut line_end = end;
    if line_end < bytes.len() && bytes[line_end] == b'\r' {
        line_end += 1;
    }
    if line_end < bytes.len() && bytes[line_end] == b'\n' {
        line_end += 1;
    }

    (line_start, line_end)
}

/// Helper to extract dot-separated member path from an expression.
fn expr_to_member_path(expr: &Expression) -> Option<String> {
    match expr {
        Expression::Identifier { name, .. } => Some(name.to_string()),
        Expression::MemberAccess {
            object, property, ..
        } => Some(format!("{}.{property}", expr_to_member_path(object)?)),
        _ => None,
    }
}

/// Formats a float concisely without unnecessary trailing zeros.
fn format_decimal(value: f64) -> String {
    let fixed = format!("{value:.6}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        String::from("0")
    } else {
        trimmed.to_string()
    }
}

/// Formats an AST expression into a canonical representation.
fn format_expr_value(expr: &Expression) -> String {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => {
            let num = format_decimal(*value);
            unit.as_ref().map_or_else(
                || num.clone(),
                |u| format!("{num}{}", u.trim_start_matches('.')),
            )
        }
        Expression::SymbolTag { tag, .. } => {
            if tag.starts_with('#') {
                tag.clone()
            } else {
                format!("#{tag}")
            }
        }
        Expression::Identifier { name, .. } => name.to_string(),
        Expression::StringLiteral { value, .. } => value.clone(),
        Expression::MemberAccess {
            object, property, ..
        } => {
            format!("{}.{property}", format_expr_value(object))
        }
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => {
            let (l, r) = (format_expr_value(left), format_expr_value(right));
            match operator.as_str() {
                ".." => format!("{l}..{r}"),
                "/" => format!("{l}/{r}"),
                _ => format!("{l} {operator} {r}"),
            }
        }
        Expression::UnaryExpression {
            operator, argument, ..
        } => format!("{operator}{}", format_expr_value(argument)),
        Expression::MethodCall {
            object,
            method,
            args,
            ..
        } => {
            let base = format_expr_value(object);
            if args.is_empty() {
                format!("{base}.{method}()")
            } else {
                let formatted: Vec<_> = args.iter().map(format_expr_value).collect();
                format!("{base}.{method}({})", formatted.join(", "))
            }
        }
        _ => String::new(),
    }
}

/// Finds the start and end byte offsets of the line enclosing `offset`.
fn find_line_span_at(source: &str, offset: usize) -> (usize, usize) {
    let bytes = source.as_bytes();
    let clamped = offset.min(bytes.len());
    let mut start = clamped;
    while start > 0 && bytes[start - 1] != b'\n' {
        start -= 1;
    }
    let mut end = clamped;
    while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
        end += 1;
    }
    (start, end)
}

/// Converts a 0-indexed byte offset range into a [`ByteSpan`].
fn byte_offset_to_span(source: &str, start_byte: usize, end_byte: usize) -> ByteSpan {
    let mut line = 1;
    let mut col = 1;
    for (idx, ch) in source.char_indices() {
        if idx >= start_byte {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    ByteSpan {
        start_byte,
        end_byte,
        line,
        column: col,
    }
}

/// Finds the end offset of a method call's closing parenthesis starting at `start_offset`.
fn find_call_end_offset(source: &str, start_offset: usize) -> usize {
    let (mut depth, mut in_str) = (0usize, false);
    for (i, &b) in source.as_bytes().iter().enumerate().skip(start_offset) {
        if b == b'"' {
            in_str = !in_str;
        } else if !in_str {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (i + 1).min(source.len());
                }
            }
        }
    }
    source.len()
}

/// Locates a macro target entry within a macro's span and returns its span and raw text.
fn find_macro_target_span(
    source: &str,
    macro_start: usize,
    macro_end: usize,
    target_path: &str,
) -> (ByteSpan, String) {
    if macro_end <= source.len()
        && macro_start < macro_end
        && let Some(rel_start) =
            find_macro_target_key_offset(&source[macro_start..macro_end], target_path)
    {
        let item_start = macro_start + rel_start;
        let rem = &source[item_start..macro_end];
        let delim_end = rem.find([',', '}', '\n', '\r', ';']).unwrap_or(rem.len());
        let before_delim = &rem[..delim_end];
        let comment_trimmed = before_delim.find("//").unwrap_or(delim_end);
        let raw_slice = &rem[..comment_trimmed];
        let trimmed_len = raw_slice.trim_end().len();
        let item_end = item_start + trimmed_len;
        return (
            byte_offset_to_span(source, item_start, item_end),
            source[item_start..item_end].trim().to_string(),
        );
    }
    (
        byte_offset_to_span(source, macro_start, macro_end),
        target_path.to_string(),
    )
}

/// Returns the byte offset of `target_path:` inside `macro_slice`, skipping line comments and partial matches.
fn find_macro_target_key_offset(macro_slice: &str, target_path: &str) -> Option<usize> {
    let mut scan = 0usize;
    let bytes = macro_slice.as_bytes();
    while scan < bytes.len() {
        if scan + 1 < bytes.len() && bytes[scan] == b'/' && bytes[scan + 1] == b'/' {
            while scan < bytes.len() && bytes[scan] != b'\n' {
                scan += 1;
            }
            continue;
        }
        if macro_slice[scan..].starts_with(target_path) {
            let prev_is_ident = scan > 0
                && matches!(
                    bytes[scan - 1],
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.'
                );
            let after_offset = scan + target_path.len();
            let after = macro_slice[after_offset..].trim_start_matches([' ', '\t']);
            if !prev_is_ident && after.starts_with(':') {
                return Some(scan);
            }
        }
        let ch_len = macro_slice[scan..].chars().next().map_or(1, char::len_utf8);
        scan += ch_len;
    }
    None
}

/// Checks if an expression specifies an envelope follower shape/type.
fn is_env_follow_expr(expr: &Expression) -> bool {
    let s = match expr {
        Expression::SymbolTag { tag, .. } => tag.trim_start_matches('#'),
        Expression::StringLiteral { value, .. } => value.trim_start_matches('#'),
        Expression::Identifier { name, .. } => name.as_str(),
        _ => return false,
    };
    s.eq_ignore_ascii_case("env_follow") || s.eq_ignore_ascii_case("envfollow")
}

/// Determines whether an inline `.lfo(...)` call is an LFO or `EnvFollow`.
fn determine_inline_lfo_kind(
    named_args: Option<&HashMap<String, Expression>>,
    args: &[Expression],
) -> ModulatorKind {
    if let Some(named) = named_args
        && let Some(expr) = named.get("shape").or_else(|| named.get("type"))
        && is_env_follow_expr(expr)
    {
        return ModulatorKind::EnvFollow;
    }
    if args.iter().any(is_env_follow_expr) {
        ModulatorKind::EnvFollow
    } else {
        ModulatorKind::Lfo
    }
}

/// Extracts depth text from an inline `.lfo(...)` call.
fn extract_inline_lfo_depth(
    named_args: Option<&HashMap<String, Expression>>,
    args: &[Expression],
) -> String {
    if let Some(named) = named_args
        && let Some(expr) = named.get("depth")
    {
        let val = format_expr_value(expr);
        if !val.is_empty() {
            return val;
        }
    }
    if let Some(expr) = args.get(1) {
        let val = format_expr_value(expr);
        if !val.is_empty() {
            return val;
        }
    }
    "0.5".to_string()
}

/// Extracts modulator identifier and depth multiplier from a modulation pipe source.
fn extract_mod_source_info(expr: &Expression, source: &str) -> (String, String) {
    if let Expression::BinaryExpression {
        operator,
        left,
        right,
        ..
    } = expr
        && operator == "*"
    {
        let mod_name = expr_to_member_path(left).unwrap_or_else(|| {
            tracing::trace!("Modulation pipe left operand is not a member path");
            String::new()
        });
        let depth_text = if left.location().offset < source.len() {
            let after_left = &source[left.location().offset..];
            if let Some(star_pos) = after_left.find('*') {
                let after_star = &after_left[star_pos + 1..];
                if let Some(arrow_pos) = after_star.find(ROUTE_ARROW) {
                    let end_line = after_star[..arrow_pos].find('\n').unwrap_or(arrow_pos);
                    after_star[..end_line].trim().to_string()
                } else {
                    format_expr_value(right)
                }
            } else {
                format_expr_value(right)
            }
        } else {
            format_expr_value(right)
        };
        (mod_name, depth_text)
    } else if let Some(mod_name) = expr_to_member_path(expr) {
        (mod_name, String::new())
    } else {
        (String::new(), String::new())
    }
}

/// Recursively traverses expressions to find nested blocks (e.g. section call arguments).
fn walk_expression_nested_blocks(
    expr: &Expression,
    source: &str,
    declarations: &mut Vec<ModulatorDeclarationLens>,
    routes: &mut Vec<ModulationRouteLens>,
) {
    match expr {
        Expression::Block { statements, .. } => {
            walk_ast_statements(statements, source, declarations, routes);
        }
        Expression::FunctionCall { args, .. } => {
            for arg in args {
                walk_expression_nested_blocks(arg, source, declarations, routes);
            }
        }
        Expression::MethodCall { args, object, .. } => {
            walk_expression_nested_blocks(object, source, declarations, routes);
            for arg in args {
                walk_expression_nested_blocks(arg, source, declarations, routes);
            }
        }
        _ => {}
    }
}

/// Recursively walks AST statements to extract modulator declarations and routes.
fn walk_ast_statements(
    stmts: &[Statement],
    source: &str,
    declarations: &mut Vec<ModulatorDeclarationLens>,
    routes: &mut Vec<ModulationRouteLens>,
) {
    let push_route = |source_expr: &Expression,
                      dest_expr: &Expression,
                      loc: &crate::types::SourceLocation,
                      routes: &mut Vec<ModulationRouteLens>| {
        if let Some(target_path) = expr_to_member_path(dest_expr) {
            let (mod_name, depth_text) = extract_mod_source_info(source_expr, source);
            if !mod_name.is_empty() {
                let (start, end) = find_line_span_at(source, loc.offset);
                let raw_route = if end <= source.len() && start < end {
                    source[start..end].trim().to_string()
                } else {
                    format!("{mod_name} -> {target_path}")
                };
                routes.push(ModulationRouteLens {
                    mod_name,
                    target_path,
                    depth_text,
                    raw_route,
                    span: byte_offset_to_span(source, start, end),
                    depth_span: None,
                });
            }
        }
    };

    let push_decl = |name: String,
                     kind: ModulatorKind,
                     loc: &crate::types::SourceLocation,
                     decls: &mut Vec<ModulatorDeclarationLens>| {
        let (start, end) = find_line_span_at(source, loc.offset);
        let raw_decl = if end <= source.len() && start < end {
            source[start..end].trim().to_string()
        } else {
            format!("{name} = Lfo()")
        };
        decls.push(ModulatorDeclarationLens {
            name,
            kind,
            raw_decl,
            span: byte_offset_to_span(source, start, end),
        });
    };

    for stmt in stmts {
        match stmt {
            Statement::MacroDef(macro_def) => {
                let (start_byte, end_byte) = macro_def
                    .span
                    .unwrap_or((macro_def.loc.offset, macro_def.loc.offset));
                let (line_start, line_end) = if macro_def.span.is_some() {
                    (start_byte, end_byte)
                } else {
                    find_line_span_at(source, macro_def.loc.offset)
                };
                let decl_span = byte_offset_to_span(source, line_start, line_end);
                let raw_decl = if line_end <= source.len() && line_start < line_end {
                    source[line_start..line_end].trim().to_string()
                } else {
                    format!(
                        "macro {} = {}",
                        macro_def.name,
                        format_expr_value(&macro_def.initial_value)
                    )
                };
                declarations.push(ModulatorDeclarationLens {
                    name: macro_def.name.clone(),
                    kind: ModulatorKind::Macro,
                    raw_decl,
                    span: decl_span,
                });

                for target in &macro_def.targets {
                    let depth_text = format!(
                        "{}..{}",
                        format_expr_value(&target.min),
                        format_expr_value(&target.max)
                    );
                    let (route_span, raw_route) =
                        find_macro_target_span(source, line_start, line_end, &target.path);
                    routes.push(ModulationRouteLens {
                        mod_name: macro_def.name.clone(),
                        target_path: target.path.clone(),
                        depth_text,
                        raw_route,
                        span: route_span,
                        depth_span: None,
                    });
                }
            }
            Statement::Declaration {
                name,
                module_type,
                init,
                loc,
                ..
            } => {
                let mut resolved_kind = module_type.as_deref().map(ModulatorKind::from_type_name);
                if !matches!(
                    resolved_kind,
                    Some(ModulatorKind::Lfo | ModulatorKind::EnvFollow)
                ) && let Some(Expression::FunctionCall { callee, .. }) = init
                {
                    resolved_kind = Some(ModulatorKind::from_type_name(callee));
                }
                if let Some(kind) = resolved_kind
                    && matches!(kind, ModulatorKind::Lfo | ModulatorKind::EnvFollow)
                {
                    push_decl(name.clone(), kind, loc, declarations);
                }
            }
            Statement::Assignment { target, value, loc } => {
                if let Some(name) = expr_to_member_path(target) {
                    let kind = match value {
                        Expression::FunctionCall { callee, .. } => {
                            Some(ModulatorKind::from_type_name(callee))
                        }
                        _ => None,
                    };
                    if let Some(kind) = kind
                        && matches!(kind, ModulatorKind::Lfo | ModulatorKind::EnvFollow)
                    {
                        push_decl(name, kind, loc, declarations);
                    }
                }
            }
            Statement::PipeStatement {
                source: pipe_source,
                operator,
                destination,
                chain,
                loc,
            } => {
                if chain.is_empty() {
                    if operator == ROUTE_ARROW {
                        push_route(pipe_source, destination, loc, routes);
                    }
                } else {
                    for hop in chain {
                        if hop.operator == ROUTE_ARROW {
                            push_route(&hop.source, &hop.destination, loc, routes);
                        }
                    }
                }
            }
            Statement::ExpressionStatement { expression, loc } => match expression {
                Expression::MethodCall {
                    object,
                    method,
                    args,
                    named_args,
                    ..
                } if method.eq_ignore_ascii_case("lfo") => {
                    if let Some(target_path) = expr_to_member_path(object) {
                        let kind = determine_inline_lfo_kind(named_args.as_ref(), args);
                        let depth_text = extract_inline_lfo_depth(named_args.as_ref(), args);
                        let mod_name = format!("{}_lfo", target_path.replace('.', "_"));

                        let (line_start, _) = find_line_span_at(source, loc.offset);
                        let call_end = find_call_end_offset(source, loc.offset);
                        let (_, line_end) = find_line_span_at(source, call_end);
                        let span = byte_offset_to_span(source, line_start, line_end);
                        let raw_snippet = if line_end <= source.len() && line_start < line_end {
                            source[line_start..line_end].trim().to_string()
                        } else {
                            format!("{target_path}.lfo(depth: {depth_text})")
                        };

                        declarations.push(ModulatorDeclarationLens {
                            name: mod_name.clone(),
                            kind,
                            raw_decl: raw_snippet.clone(),
                            span: span.clone(),
                        });
                        routes.push(ModulationRouteLens {
                            mod_name,
                            target_path,
                            depth_text,
                            raw_route: raw_snippet,
                            span,
                            depth_span: None,
                        });
                    }
                }
                Expression::BinaryExpression {
                    operator,
                    left,
                    right,
                    ..
                } if operator == ROUTE_ARROW => {
                    push_route(left, right, loc, routes);
                }
                Expression::Block { statements, .. } => {
                    walk_ast_statements(statements, source, declarations, routes);
                }
                _ => {
                    walk_expression_nested_blocks(expression, source, declarations, routes);
                }
            },
            Statement::LoopStatement { body, .. }
            | Statement::FunctionDef { body, .. }
            | Statement::ModuleDef { body, .. }
            | Statement::SynthDef { body, .. } => {
                walk_ast_statements(body, source, declarations, routes);
            }
            Statement::LegacyMacroDef {
                body: crate::types::ast::MacroBody::Block(stmts),
                ..
            } => {
                walk_ast_statements(stmts, source, declarations, routes);
            }
            _ => {}
        }
    }
}

/// Extracts all modulator declarations and routes from `.tona` source text.
#[must_use]
pub fn extract_modulators(source: &str) -> ModulatorSystemLens {
    if !source.contains(ROUTE_ARROW)
        && !source.contains(MOD_KIND_LFO)
        && !source.contains("lfo")
        && !source.contains(MOD_KIND_ENV_FOLLOW)
        && !source.contains("envfollow")
        && !source.contains(MOD_KIND_MACRO)
    {
        return ModulatorSystemLens::default();
    }

    let program = crate::parser::parse_script_lenient(source);
    let mut declarations = Vec::new();
    let mut routes = Vec::new();

    walk_ast_statements(&program.body, source, &mut declarations, &mut routes);

    ModulatorSystemLens {
        declarations,
        routes,
    }
}

/// Extracts all active modulators affecting `track_id` (or declared for `track_id`).
#[must_use]
pub fn extract_track_modulators(source: &str, track_id: &str) -> Vec<TrackModulatorLens> {
    extract_track_modulators_from_system(&extract_modulators(source), track_id)
}

/// Extracts all active modulators affecting `track_id` from a pre-extracted [`ModulatorSystemLens`].
#[must_use]
pub fn extract_track_modulators_from_system(
    system: &ModulatorSystemLens,
    track_id: &str,
) -> Vec<TrackModulatorLens> {
    let mut result = Vec::new();
    let track_prefix = format!("{track_id}.");
    for decl in &system.declarations {
        let matching_routes: Vec<&ModulationRouteLens> = system
            .routes
            .iter()
            .filter(|r| {
                r.mod_name == decl.name
                    && (track_id.is_empty()
                        || r.target_path.starts_with(&track_prefix)
                        || r.target_path == track_id)
            })
            .collect();
        if matching_routes.is_empty() {
            let is_unrouted_macro = decl.kind == ModulatorKind::Macro
                && system.routes.iter().all(|r| r.mod_name != decl.name);
            if track_id.is_empty() || decl.name.starts_with(track_id) || is_unrouted_macro {
                result.push(TrackModulatorLens {
                    name: decl.name.clone(),
                    kind: decl.kind,
                    raw_decl: decl.raw_decl.clone(),
                    span: decl.span.clone(),
                    target_param: None,
                    depth_text: None,
                });
            }
        } else {
            for route in matching_routes {
                result.push(TrackModulatorLens {
                    name: decl.name.clone(),
                    kind: decl.kind,
                    raw_decl: decl.raw_decl.clone(),
                    span: decl.span.clone(),
                    target_param: Some(route.target_path.clone()),
                    depth_text: Some(route.depth_text.clone()),
                });
            }
        }
    }
    result
}

/// Extracts all modulation routes and macro target mappings from `.tona` source.
#[must_use]
pub fn extract_modulation_routes(source: &str) -> Vec<ModulationRouteLens> {
    extract_modulators(source).routes
}

fn is_valid_user_macro_ident(name: &str) -> bool {
    let trimmed = name.trim();
    let Some(&first) = trimmed.as_bytes().first() else {
        return false;
    };
    !first.is_ascii_digit()
        && trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn eval_macro_initial_value(expr: &Expression) -> f64 {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => {
            if !value.is_finite() {
                return 0.5;
            }
            if unit
                .as_deref()
                .is_some_and(|u| u.trim_start_matches('.') == "%")
            {
                (*value / 100.0).clamp(0.0, 1.0)
            } else {
                value.clamp(0.0, 1.0)
            }
        }
        Expression::UnaryExpression {
            operator, argument, ..
        } if operator == "-" => (-eval_macro_initial_value(argument)).clamp(0.0, 1.0),
        _ => 0.5,
    }
}

fn format_user_macro_ast_stmt(spec: &super::devices::UserMacroSpec, multiline: bool) -> String {
    let val = (spec.value.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let items: Vec<String> = spec
        .mappings
        .iter()
        .filter(|(t, min_s, max_s)| {
            !t.trim().is_empty() && !min_s.trim().is_empty() && !max_s.trim().is_empty()
        })
        .map(|(t, min_s, max_s)| format!("{}: {}..{}", t.trim(), min_s.trim(), max_s.trim()))
        .collect();
    if items.is_empty() {
        format!("macro {} = {val:.2} {{ }}", spec.name.trim())
    } else if multiline {
        let body = items
            .iter()
            .map(|entry| format!("    {entry}"))
            .collect::<Vec<String>>()
            .join(",\n");
        format!(
            r#"macro {} = {val:.2} {{
{body}
}}"#,
            spec.name.trim()
        )
    } else {
        format!(
            "macro {} = {val:.2} {{ {} }}",
            spec.name.trim(),
            items.join(", ")
        )
    }
}

fn find_ast_macro_decl_span(source: &str, name: &str) -> Option<(usize, usize, bool)> {
    let program = crate::parser::parse_script_lenient(source);
    let clean = name.trim();
    for stmt in &program.body {
        if let Statement::MacroDef(macro_def) = stmt
            && macro_def.name.eq_ignore_ascii_case(clean)
            && let Some((start, end)) = macro_def.span
            && end <= source.len()
            && start < end
        {
            let is_multiline = source[start..end].contains('\n');
            return Some((start, end, is_multiline));
        }
    }
    None
}

fn find_macro_ast_insert_offset(source: &str) -> usize {
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("mix ")
            || trimmed.starts_with("mix{")
            || trimmed.starts_with('#')
            || trimmed.starts_with("song ")
            || trimmed.starts_with("song{")
            || trimmed.starts_with("live ")
            || trimmed.starts_with("live{")
        {
            return offset;
        }
        offset += line.len();
    }
    source.len()
}

/// Extracts all single-line and multi-line `macro <name> = <val> { ... }` blocks via the AST (`M40.3`).
#[must_use]
pub fn extract_user_macros_ast(source: &str) -> Vec<super::devices::UserMacroSpec> {
    if !source.contains(MOD_KIND_MACRO) {
        return Vec::new();
    }
    let program = crate::parser::parse_script_lenient(source);
    let mut out = Vec::new();
    for stmt in &program.body {
        if let Statement::MacroDef(macro_def) = stmt
            && is_valid_user_macro_ident(&macro_def.name)
        {
            let value = eval_macro_initial_value(&macro_def.initial_value);
            let mappings = macro_def
                .targets
                .iter()
                .filter_map(|target| {
                    let lo = format_expr_value(&target.min);
                    let hi = format_expr_value(&target.max);
                    if target.path.trim().is_empty() || lo.is_empty() || hi.is_empty() {
                        None
                    } else {
                        Some((target.path.clone(), lo, hi))
                    }
                })
                .collect();
            out.push(super::devices::UserMacroSpec {
                name: macro_def.name.clone(),
                value,
                mappings,
            });
        }
    }
    out
}

/// Surgically inserts or updates a single-line or multi-line `macro <name> = <val> { ... }` using AST spans (`M40.3`).
///
/// # Errors
/// Returns an error if the macro identifier is invalid.
pub fn upsert_user_macro_ast(
    source: &str,
    spec: &super::devices::UserMacroSpec,
) -> Result<String, String> {
    let clean = spec.name.trim();
    if !is_valid_user_macro_ident(clean) {
        return Err(format!("Invalid macro identifier '{}'", spec.name));
    }
    if let Some((start, end, was_multiline)) = find_ast_macro_decl_span(source, clean) {
        let replacement = format_user_macro_ast_stmt(spec, was_multiline);
        let mut next = String::with_capacity(source.len() + replacement.len());
        next.push_str(&source[..start]);
        next.push_str(&replacement);
        next.push_str(&source[end..]);
        if !next.ends_with('\n') {
            next.push('\n');
        }
        return Ok(next);
    }
    let stmt = format_user_macro_ast_stmt(spec, false);
    let insert_at = find_macro_ast_insert_offset(source);
    let mut next = String::with_capacity(source.len() + stmt.len() + 2);
    next.push_str(&source[..insert_at]);
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(&stmt);
    next.push('\n');
    next.push_str(&source[insert_at..]);
    if !next.ends_with('\n') {
        next.push('\n');
    }
    Ok(next)
}

/// Surgically removes a single-line or multi-line `macro <name> = ... { ... }` using AST spans (`M40.3`).
///
/// # Errors
/// Returns an error if `name` is empty.
pub fn remove_user_macro_ast(source: &str, name: &str) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(String::from("Macro name must not be empty"));
    }
    if let Some((start, end, _)) = find_ast_macro_decl_span(source, clean) {
        let (line_start, line_end) = expand_span_to_full_line(source, start, end);
        let mut next = String::with_capacity(source.len());
        next.push_str(&source[..line_start]);
        next.push_str(&source[line_end..]);
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        return Ok(next);
    }
    Ok(source.to_string())
}

/// Renames an existing single-line or multi-line `macro` block while preserving its style & mappings (`M40.3`).
///
/// # Errors
/// Returns an error if `new_name` is invalid or `old_name` is not declared.
pub fn rename_user_macro_ast(
    source: &str,
    old_name: &str,
    new_name: &str,
) -> Result<String, String> {
    let (old_clean, new_clean) = (old_name.trim(), new_name.trim());
    if !is_valid_user_macro_ident(new_clean) {
        return Err(format!("Invalid macro identifier '{new_name}'"));
    }
    let existing = extract_user_macros_ast(source)
        .into_iter()
        .find(|m| m.name.eq_ignore_ascii_case(old_clean))
        .ok_or_else(|| format!("Macro '{old_clean}' not found"))?;
    let was_multiline =
        find_ast_macro_decl_span(source, old_clean).is_some_and(|(_, _, multiline)| multiline);
    if let Some((start, end, _)) = find_ast_macro_decl_span(source, old_clean) {
        let renamed_spec = super::devices::UserMacroSpec {
            name: String::from(new_clean),
            value: existing.value,
            mappings: existing.mappings,
        };
        let replacement = format_user_macro_ast_stmt(&renamed_spec, was_multiline);
        let mut next = String::with_capacity(source.len() + replacement.len());
        next.push_str(&source[..start]);
        next.push_str(&replacement);
        next.push_str(&source[end..]);
        if !next.ends_with('\n') {
            next.push('\n');
        }
        return Ok(next);
    }
    let stripped = remove_user_macro_ast(source, old_clean)?;
    upsert_user_macro_ast(
        &stripped,
        &super::devices::UserMacroSpec {
            name: String::from(new_clean),
            value: existing.value,
            mappings: existing.mappings,
        },
    )
}
