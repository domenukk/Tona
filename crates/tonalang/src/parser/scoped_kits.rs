//! Scoped multi-kit bindings (`name = kit { ... }`, `SPEC.md` §8).
//!
//! Each row of a scoped kit declares an independent `DrumMachine` track bound to
//! `<kit>__<voice>` starting from clean `Drum(#voice, ...)` engine defaults (unlike a bare
//! `kit { }` block, which patches the global standard drum voices). The kit name itself is bound
//! to `Bus(<kit>__<v1>, <kit>__<v2>, ...)` with any trailing `.device(...)` chain attached, so
//! the whole kit can be mixed, routed, ducked, and processed as a bus while individual voices are
//! addressed through dotted paths (`dry.kick [X _ _ _]`, `dry.snare.backbeat()`,
//! `dry.kick.decay = 400ms`, `mix { dry.hat_c -4db }`).

use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{CompactIdent, Diagnostic, Expression, Parser, SourceLocation, Statement, TokenType};
use crate::{
    ast::SongRow,
    types::{MacroBody, PresetBody, constants::SEVERITY_ERROR},
};

/// Separator placed between the scoped kit name and voice name in the generated track binding.
const SCOPED_KIT_SEP: &str = "__";
/// Constructor callee used for each generated scoped-kit voice track.
const DRUM_CTOR: &str = "Drum";
/// Constructor callee used for the kit's summing bus.
const BUS_CTOR: &str = "Bus";
/// Synthetic juxtaposition playback method matching `Parser::parse_statement_group`.
const PLAY_METHOD: &str = "play";

/// One parsed voice row inside either a bare `kit { ... }` or a scoped `name = kit { ... }` block.
pub(super) struct ParsedKitRow {
    pub(super) name: String,
    pub(super) args: Vec<Expression>,
    pub(super) named_args: Option<HashMap<String, Expression>>,
    pub(super) loc: SourceLocation,
}

/// Canonical track identifier backing `<kit>.<voice>`.
#[must_use]
fn scoped_kit_voice_id(kit: &str, voice: &str) -> String {
    format!("{kit}{SCOPED_KIT_SEP}{voice}")
}

/// Map from declared voice name (e.g. `"kick"`) to its backing track binding (e.g. `"dry__kick"`).
pub type ScopedKitVoices = HashMap<String, String>;

/// Map from scoped kit binding name (or imported alias) to its declared voice map.
pub type ScopedKitMap = HashMap<String, ScopedKitVoices>;

impl Parser {
    /// Parses `<name> = kit { <voice> [#tag] [(args)] ... }[.device(...)...]`.
    pub(super) fn parse_scoped_kit_binding(&mut self) -> Result<Vec<Statement>, String> {
        let kit_tok = self.advance();
        Self::reject_musical_binding_name(&kit_tok, "kit")?;
        Self::reject_keyword_binding_name(&kit_tok.value, &kit_tok.start)?;
        self.consume(&TokenType::Assign, "Expected '=' after scoped kit name")?;
        let _kit_kw = self.advance(); // consume `kit`
        let rows = self.parse_kit_rows()?;
        if rows.is_empty() {
            return Err(format!(
                "Scoped kit '{}' at line {} must declare at least one voice.",
                kit_tok.value, kit_tok.start.line
            ));
        }

        let kit_name = kit_tok.value.to_string();
        let mut voices = HashMap::with_capacity(rows.len());
        let mut stmts = Vec::with_capacity(rows.len() + 1);
        let mut bus_members = Vec::with_capacity(rows.len());

        for mut row in rows {
            let voice_id = scoped_kit_voice_id(&kit_name, &row.name);
            if voices.insert(row.name.clone(), voice_id.clone()).is_some() {
                return Err(format!(
                    "Duplicate voice '{}' in scoped kit '{}' at line {}.",
                    row.name, kit_name, row.loc.line
                ));
            }
            if row.args.is_empty() {
                row.args.push(Expression::StringLiteral {
                    value: row.name.clone(),
                    loc: row.loc.clone(),
                });
            }
            let target_ident = CompactIdent::new(&voice_id);
            stmts.push(Statement::Assignment {
                target: Expression::Identifier {
                    name: target_ident.clone(),
                    loc: row.loc.clone(),
                },
                value: Expression::FunctionCall {
                    callee: DRUM_CTOR.to_string(),
                    args: row.args,
                    named_args: row.named_args,
                    loc: row.loc.clone(),
                },
                loc: row.loc.clone(),
            });
            bus_members.push(Expression::Identifier {
                name: target_ident,
                loc: row.loc,
            });
            self.known_non_voice_tracks.insert(voice_id);
        }

        let bus_call = Expression::FunctionCall {
            callee: BUS_CTOR.to_string(),
            args: bus_members,
            named_args: None,
            loc: kit_tok.start.clone(),
        };
        let bus_expr = if self.check(&TokenType::Dot) {
            self.parse_postfix_tail(bus_call)?
        } else {
            bus_call
        };
        self.match_semicolon();

        stmts.push(Statement::Assignment {
            target: Expression::Identifier {
                name: CompactIdent::new(&kit_name),
                loc: kit_tok.start.clone(),
            },
            value: bus_expr,
            loc: kit_tok.start,
        });
        self.known_non_voice_tracks.insert(kit_name.clone());
        self.scoped_kits.insert(kit_name, voices);
        Ok(stmts)
    }

    /// Takes the scoped-kit metadata parsed from this file so `use` imports can expose it to
    /// importing files.
    #[must_use]
    pub(crate) fn take_scoped_kits(&mut self) -> ScopedKitMap {
        core::mem::take(&mut self.scoped_kits)
    }

    /// Rewrites references to declared scoped-kit voices (`dry.kick`) to their generated track
    /// bindings (`dry__kick`) across the entire parsed program, and rejects undeclared drum voice
    /// names addressed on a scoped kit (`dry.snare`).
    pub(super) fn rewrite_scoped_kit_refs(&mut self, stmts: &mut [Statement]) {
        if self.scoped_kits.is_empty() {
            return;
        }
        let mut diags = Vec::new();
        for stmt in stmts {
            rewrite_stmt(stmt, &self.scoped_kits, &mut diags);
        }
        self.diagnostics.extend(diags);
    }
}

/// Rewrites `stmt` for scoped kits imported via `use` when `kits` is non-empty, returning
/// `Cow::Borrowed(stmt)` with zero allocation otherwise. When `existing_diags` is provided,
/// appends any newly detected unknown-voice diagnostics not already recorded at the same span.
#[must_use]
pub fn maybe_rewrite_stmt<'a>(
    stmt: &'a Statement,
    kits: &ScopedKitMap,
    existing_diags: Option<&mut Vec<Diagnostic>>,
) -> Cow<'a, Statement> {
    if kits.is_empty() {
        return Cow::Borrowed(stmt);
    }
    let mut cloned = stmt.clone();
    let mut diags = Vec::new();
    rewrite_stmt(&mut cloned, kits, &mut diags);
    if let Some(out) = existing_diags {
        for diag in diags {
            let duplicate = out.iter().any(|d| {
                d.line == diag.line && d.column == diag.column && d.message == diag.message
            });
            if !duplicate {
                out.push(diag);
            }
        }
    }
    Cow::Owned(cloned)
}

fn push_unknown_voice_diag(
    kits: &ScopedKitMap,
    kit: &str,
    voice: &str,
    loc: &SourceLocation,
    diags: &mut Vec<Diagnostic>,
) {
    let Some(voices) = kits.get(kit) else {
        return;
    };
    if voices.contains_key(voice)
        || !crate::audio_engine_bridge::drum_params::is_known_drum_voice(voice)
    {
        return;
    }
    let mut declared: Vec<&str> = voices.keys().map(String::as_str).collect();
    declared.sort_unstable();
    let msg = format!(
        "Unknown voice '{voice}' in scoped kit '{kit}'; declared voices: {}.",
        declared.join(", ")
    );
    diags.push(Diagnostic::new(
        msg,
        loc.line.max(1),
        loc.column.max(1),
        SEVERITY_ERROR,
    ));
}

/// If `path` is `<kit>.<voice>` (or `<mod>.<kit>.<voice>`) optionally followed by `.<rest>` for a
/// declared scoped kit voice, rewrites the kit+voice prefix to the voice's backing track ID.
fn rewrite_dotted_path(path: &mut String, kits: &ScopedKitMap) {
    let mut split_at = path.find('.');
    while let Some(dot) = split_at {
        let kit = &path[..dot];
        let rest = &path[dot + 1..];
        let (voice, tail) = match rest.split_once('.') {
            Some((v, t)) => (v, Some(t)),
            None => (rest, None),
        };
        if let Some(id) = kit_voice_id(kits, kit, voice) {
            *path = match tail {
                Some(t) => format!("{id}.{t}"),
                None => id.to_string(),
            };
            return;
        }
        split_at = rest.find('.').map(|next| dot + 1 + next);
    }
}

fn kit_voice_id<'a>(kits: &'a ScopedKitMap, kit: &str, voice: &str) -> Option<&'a str> {
    kits.get(kit)?.get(voice).map(String::as_str)
}

/// Extracts a dotted kit key (`"dry"` or `"k.dry"`) from an identifier or module-qualified
/// member access expression.
fn scoped_kit_key(expr: &Expression) -> Option<Cow<'_, str>> {
    match expr {
        Expression::Identifier { name, .. } => Some(Cow::Borrowed(name.as_str())),
        Expression::MemberAccess {
            object, property, ..
        } => {
            if let Expression::Identifier { name: mod_name, .. } = object.as_ref() {
                Some(Cow::Owned(format!("{mod_name}.{property}")))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn rewrite_stmt(stmt: &mut Statement, kits: &ScopedKitMap, diags: &mut Vec<Diagnostic>) {
    match stmt {
        Statement::GlobalSetting { value, .. } => rewrite_expr(value, kits, diags),
        Statement::Declaration { init, config, .. } => {
            if let Some(expr) = init {
                rewrite_expr(expr, kits, diags);
            }
            if let Some(map) = config {
                for expr in map.values_mut() {
                    rewrite_expr(expr, kits, diags);
                }
            }
        }
        Statement::FunctionDef { body, .. }
        | Statement::LoopStatement { body, .. }
        | Statement::ModuleDef { body, .. }
        | Statement::TestBlock { body, .. } => {
            for s in body {
                rewrite_stmt(s, kits, diags);
            }
        }
        Statement::SynthDef { params, body, .. } => {
            for (_, default) in params {
                if let Some(expr) = default {
                    rewrite_expr(expr, kits, diags);
                }
            }
            for s in body {
                rewrite_stmt(s, kits, diags);
            }
        }
        Statement::PresetDef { params, body, .. } => {
            for (_, default) in params {
                if let Some(expr) = default {
                    rewrite_expr(expr, kits, diags);
                }
            }
            match body {
                PresetBody::Instrument(expr) => rewrite_expr(expr, kits, diags),
                PresetBody::Fragment(steps) => {
                    for step in steps {
                        for arg in &mut step.args {
                            rewrite_expr(arg, kits, diags);
                        }
                        for arg in step.named_args.values_mut() {
                            rewrite_expr(arg, kits, diags);
                        }
                    }
                }
            }
        }
        Statement::LegacyMacroDef { body, .. } => match body {
            MacroBody::Transform(expr) => rewrite_expr(expr, kits, diags),
            MacroBody::Block(stmts) => {
                for s in stmts {
                    rewrite_stmt(s, kits, diags);
                }
            }
        },
        Statement::MacroDef(def) => {
            rewrite_expr(&mut def.initial_value, kits, diags);
            for target in &mut def.targets {
                rewrite_dotted_path(&mut target.path, kits);
                rewrite_expr(&mut target.min, kits, diags);
                rewrite_expr(&mut target.max, kits, diags);
            }
        }
        Statement::Assignment { target, value, .. } => {
            rewrite_expr(target, kits, diags);
            rewrite_expr(value, kits, diags);
        }
        Statement::PipeStatement {
            source,
            destination,
            chain,
            ..
        } => {
            rewrite_expr(source, kits, diags);
            rewrite_expr(destination, kits, diags);
            for hop in chain {
                rewrite_expr(&mut hop.source, kits, diags);
                rewrite_expr(&mut hop.destination, kits, diags);
            }
        }
        Statement::ExpressionStatement { expression, .. } => rewrite_expr(expression, kits, diags),
        Statement::Return { value, .. } => {
            if let Some(expr) = value {
                rewrite_expr(expr, kits, diags);
            }
        }
        Statement::Mix(mix) => {
            for row in &mut mix.rows {
                rewrite_dotted_path(&mut row.target, kits);
            }
        }
        Statement::Song(song) => {
            for row in &mut song.rows {
                match row {
                    SongRow::Track(tr) => rewrite_dotted_path(&mut tr.track, kits),
                    SongRow::Rest(rr) => rewrite_dotted_path(&mut rr.track, kits),
                    SongRow::Automation(ar) => rewrite_dotted_path(&mut ar.target, kits),
                    SongRow::Section(_) | SongRow::Marker(_) | SongRow::Loop(_) => {}
                }
            }
        }
        Statement::Harmony { pattern, .. } => rewrite_expr(pattern, kits, diags),
        Statement::Use { .. }
        | Statement::UseSamplePack { .. }
        | Statement::AliasDirective { .. }
        | Statement::Live(_) => {}
    }
}

fn rewrite_expr(expr: &mut Expression, kits: &ScopedKitMap, diags: &mut Vec<Diagnostic>) {
    match expr {
        Expression::MemberAccess {
            object,
            property,
            loc,
        } => {
            if let Some(kit_key) = scoped_kit_key(object.as_ref()) {
                if let Some(voice_id) = kit_voice_id(kits, &kit_key, property) {
                    *expr = Expression::Identifier {
                        name: CompactIdent::new(voice_id),
                        loc: loc.clone(),
                    };
                    return;
                }
                push_unknown_voice_diag(kits, &kit_key, property, loc, diags);
            }
            rewrite_expr(object, kits, diags);
        }
        Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            loc,
        } => {
            for arg in args.iter_mut() {
                rewrite_expr(arg, kits, diags);
            }
            if let Some(map) = named_args {
                for arg in map.values_mut() {
                    rewrite_expr(arg, kits, diags);
                }
            }
            if let Some(kit_key) = scoped_kit_key(object.as_ref()) {
                if let Some(voice_id) = kit_voice_id(kits, &kit_key, method) {
                    // Keep object.loc == call loc so the evaluator recognizes juxtaposition play.
                    **object = Expression::Identifier {
                        name: CompactIdent::new(voice_id),
                        loc: loc.clone(),
                    };
                    *method = PLAY_METHOD.to_string();
                    return;
                }
                push_unknown_voice_diag(kits, &kit_key, method, loc, diags);
            }
            rewrite_expr(object, kits, diags);
        }
        Expression::ArrayLiteral { elements, .. } => {
            for el in elements {
                rewrite_expr(el, kits, diags);
            }
        }
        Expression::ObjectLiteral { properties, .. } => {
            for val in properties.values_mut() {
                rewrite_expr(val, kits, diags);
            }
        }
        Expression::BinaryExpression { left, right, .. } => {
            rewrite_expr(left, kits, diags);
            rewrite_expr(right, kits, diags);
        }
        Expression::UnaryExpression { argument, .. } => rewrite_expr(argument, kits, diags),
        Expression::FunctionCall {
            args, named_args, ..
        } => {
            for arg in args {
                rewrite_expr(arg, kits, diags);
            }
            if let Some(map) = named_args {
                for arg in map.values_mut() {
                    rewrite_expr(arg, kits, diags);
                }
            }
        }
        Expression::Block { statements, .. } => {
            for s in statements {
                rewrite_stmt(s, kits, diags);
            }
        }
        Expression::Lambda { body, .. } => rewrite_expr(body, kits, diags),
        Expression::Choose { choices, .. } => {
            for c in choices {
                rewrite_expr(c, kits, diags);
            }
        }
        Expression::Rand { min, max, .. } => {
            rewrite_expr(min, kits, diags);
            rewrite_expr(max, kits, diags);
        }
        Expression::Probabilistic { expr: inner, .. } => rewrite_expr(inner, kits, diags),
        Expression::ParamLock { target, params, .. } => {
            rewrite_expr(target, kits, diags);
            for val in params.values_mut() {
                rewrite_expr(val, kits, diags);
            }
        }
        Expression::Sweep {
            from,
            to,
            dur,
            curve,
            ..
        } => {
            rewrite_expr(from, kits, diags);
            rewrite_expr(to, kits, diags);
            if let Some(d) = dur {
                rewrite_expr(d, kits, diags);
            }
            if let Some(c) = curve {
                rewrite_expr(c, kits, diags);
            }
        }
        Expression::NumberLiteral { .. }
        | Expression::StringLiteral { .. }
        | Expression::NoteLiteral { .. }
        | Expression::RomanNumeral { .. }
        | Expression::SymbolTag { .. }
        | Expression::Identifier { .. }
        | Expression::SliceTransform { .. } => {}
    }
}
