//! AST → WGSL lowering for `Tona` visual shaders.
//!
//! Lines are generated without indentation into an emission buffer (`emitted`); expressions
//! that need statements (`fold`, `curve_dist`, inlined callables) hoist them into the buffer
//! ahead of the statement that uses them. Every WGSL local gets a unique name from
//! [`ShaderTranspiler::fresh_name`], so `let` shadowing and inlining never collide.

mod calls;
mod expressions;
mod forms;
mod statements;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{
    LexicalScope, ShaderFn, ShaderRole, WgslType,
    bindings::{RMS_WGSL, StemFeature},
    sanitize_ident,
};
use crate::{
    evaluator::Environment,
    types::{Expression, Statement},
    visual_vocabulary::VideoStemSlot,
};

/// Indentation unit of generated WGSL.
const INDENT: &str = "    ";
/// Maximum nesting of user helper calls / inlined callables (guards runaway recursion).
const MAX_CALL_DEPTH: usize = 32;
/// Maximum entry-point parameters: position, time, and an optional master-level alias.
const MAX_ENTRY_PARAMS: usize = 3;
/// WGSL names of the hook arguments declared by the generated entry signature.
const ENTRY_POSITION_ARG: &str = "vs_in_pos";
const ENTRY_TIME_ARG: &str = "vs_in_t";

/// The binding name an expression spells, if any. The lexer classifies short names musically
/// (`a` is a note, `i` / `iv` are roman numerals), so those spellings name locals too.
pub(super) fn name_reference(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::Identifier { name, .. } => Some(name.as_str()),
        Expression::NoteLiteral { note, .. } => Some(note.as_str()),
        Expression::RomanNumeral { numeral, .. } => Some(numeral.as_str()),
        _ => None,
    }
}

/// A typed WGSL expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TypedExpr {
    pub(super) wgsl: String,
    pub(super) ty: WgslType,
}

impl TypedExpr {
    pub(super) fn new(wgsl: impl Into<String>, ty: WgslType) -> Self {
        Self {
            wgsl: wgsl.into(),
            ty,
        }
    }
}

/// Lexical environment of the code being compiled.
#[derive(Clone, Debug, Default)]
struct Scope {
    /// `Tona` local name → WGSL variable.
    locals: HashMap<String, TypedExpr>,
    /// `Tona` name → function bound by a higher-order call (`curve_dist(p, f)`).
    callables: HashMap<String, ShaderFn>,
}

/// A WGSL helper function generated for a user `fn` called from shader code.
struct CompiledHelper {
    wgsl_name: String,
    return_type: WgslType,
    wgsl_code: String,
}

/// Tracks stem slot allocations (0..7) for explicit stem numbers, role aliases, and custom track names.
#[derive(Clone, Debug, Default)]
pub(super) struct StemSlotAllocator {
    allocations: HashMap<String, VideoStemSlot>,
    occupied: [bool; 8],
}

impl StemSlotAllocator {
    /// Pre-assigns a slot to a track name (if slot is available).
    pub(super) fn pre_assign(&mut self, track: &str, slot: VideoStemSlot) -> Result<(), String> {
        let clean = track.to_ascii_lowercase();
        if let Some(&existing) = self.allocations.get(&clean) {
            if existing == slot {
                return Ok(());
            }
            return Err(format!(
                "Track `{clean}` is assigned conflicting stem slots: {} vs {}",
                existing.number(),
                slot.number()
            ));
        }
        if self.occupied[slot.index()] {
            return Err(format!(
                "Stem slot {} (`{}`) is already allocated",
                slot.number(),
                slot.port_name()
            ));
        }
        self.occupied[slot.index()] = true;
        self.allocations.insert(clean, slot);
        Ok(())
    }

    /// Gets or allocates a slot for `track`.
    pub(super) fn allocate_slot(&mut self, track: &str) -> Result<VideoStemSlot, String> {
        let clean = track.to_ascii_lowercase();
        if let Some(&slot) = self.allocations.get(&clean) {
            return Ok(slot);
        }
        // 1. Try explicit shader ident (e.g. stem1..stem8, kick_stem)
        if let Some(slot) = VideoStemSlot::from_shader_ident(&clean)
            && !self.occupied[slot.index()]
        {
            self.occupied[slot.index()] = true;
            self.allocations.insert(clean, slot);
            return Ok(slot);
        }
        // 2. Try role alias (e.g. kick, hats, bass)
        if let Some(slot) = VideoStemSlot::from_name(&clean)
            && !self.occupied[slot.index()]
        {
            self.occupied[slot.index()] = true;
            self.allocations.insert(clean, slot);
            return Ok(slot);
        }
        // 3. Next available slot
        let available = self.occupied.iter().position(|&occ| !occ).ok_or_else(|| {
            format!(
                "Visual shader references more than 8 audio tracks (maximum 8 stem slots): exceeds capacity at `{clean}`"
            )
        })?;
        let slot = VideoStemSlot::ALL[available];
        self.occupied[slot.index()] = true;
        self.allocations.insert(clean, slot);
        Ok(slot)
    }

    /// Returns all allocated tracks (excluding explicit shader stem idents) and their slots, sorted by slot index.
    pub(super) fn referenced_stems(&self) -> Vec<(String, VideoStemSlot)> {
        let mut list: Vec<(String, VideoStemSlot)> = self
            .allocations
            .iter()
            .filter(|(k, _)| VideoStemSlot::from_shader_ident(k).is_none())
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        list.sort_by_key(|(_, slot)| slot.index());
        list
    }

    /// Plans stem slot allocations by scanning functions in 3 deterministic phases:
    /// Phase 1: Explicit stem identifiers (stem1..stem8, `arp_stem`, etc.)
    /// Phase 2: Role aliases (kick, hats, bass, etc.)
    /// Phase 3: Custom track names sorted lexicographically
    pub(super) fn plan_stems(
        &mut self,
        funcs: &[&ShaderFn],
        env: &Environment,
    ) -> Result<(), String> {
        let mut explicit_tracks: Vec<(String, VideoStemSlot)> = Vec::new();
        let mut role_tracks: Vec<(String, VideoStemSlot)> = Vec::new();
        let mut custom_tracks: Vec<String> = Vec::new();
        let mut seen = hashbrown::HashSet::new();
        let mut visited_helpers = hashbrown::HashSet::new();

        for func in funcs {
            visited_helpers.insert(func.name.clone());
            let mut tracks = Vec::new();
            scan_statements_for_tracks(
                &func.statements,
                &func.params,
                env,
                &mut visited_helpers,
                &mut tracks,
            );
            for track in tracks {
                let clean = track.to_ascii_lowercase();
                if func.params.iter().any(|p| p.eq_ignore_ascii_case(&clean)) {
                    continue;
                }
                if !seen.insert(clean.clone()) {
                    continue;
                }
                if let Some(slot) = VideoStemSlot::from_shader_ident(&clean) {
                    explicit_tracks.push((clean, slot));
                } else if let Some(slot) = VideoStemSlot::from_name(&clean) {
                    role_tracks.push((clean, slot));
                } else {
                    custom_tracks.push(clean);
                }
            }
        }

        for (track, slot) in explicit_tracks {
            self.pre_assign(&track, slot)?;
        }
        for (track, slot) in role_tracks {
            if self.occupied[slot.index()] {
                custom_tracks.push(track);
            } else {
                self.pre_assign(&track, slot)?;
            }
        }
        custom_tracks.sort();
        for track in custom_tracks {
            self.allocate_slot(&track)?;
        }
        Ok(())
    }
}

fn scan_statements_for_tracks(
    stmts: &[Statement],
    params: &[String],
    env: &Environment,
    visited_helpers: &mut hashbrown::HashSet<String>,
    out: &mut Vec<String>,
) {
    for stmt in stmts {
        match stmt {
            Statement::ExpressionStatement { expression, .. } => {
                scan_expr_for_tracks(expression, params, env, visited_helpers, out);
            }
            Statement::Assignment { target, value, .. } => {
                scan_expr_for_tracks(target, params, env, visited_helpers, out);
                scan_expr_for_tracks(value, params, env, visited_helpers, out);
            }
            Statement::Declaration {
                init: Some(init), ..
            } => {
                scan_expr_for_tracks(init, params, env, visited_helpers, out);
            }
            Statement::Return {
                value: Some(value), ..
            } => {
                scan_expr_for_tracks(value, params, env, visited_helpers, out);
            }
            _ => {}
        }
    }
}

fn scan_helper_fn_by_name(
    callee: &str,
    env: &Environment,
    visited_helpers: &mut hashbrown::HashSet<String>,
    out: &mut Vec<String>,
) {
    if visited_helpers.len() >= MAX_CALL_DEPTH || !visited_helpers.insert(callee.to_string()) {
        return;
    }
    if let Some(val) = env.get(callee)
        && let Some(helper_fn) = ShaderFn::from_env_value(callee, val)
    {
        let mut helper_tracks = Vec::new();
        scan_statements_for_tracks(
            &helper_fn.statements,
            &helper_fn.params,
            env,
            visited_helpers,
            &mut helper_tracks,
        );
        for trk in helper_tracks {
            if !helper_fn
                .params
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&trk))
            {
                out.push(trk);
            }
        }
    }
}

fn scan_expr_for_tracks(
    expr: &Expression,
    params: &[String],
    env: &Environment,
    visited_helpers: &mut hashbrown::HashSet<String>,
    out: &mut Vec<String>,
) {
    match expr {
        Expression::MemberAccess {
            object, property, ..
        } => {
            if StemFeature::from_property(property).is_some()
                && let Some(name) = name_reference(object)
                && !params.iter().any(|p| p.eq_ignore_ascii_case(name))
            {
                out.push(name.to_string());
            }
            scan_expr_for_tracks(object, params, env, visited_helpers, out);
        }
        Expression::BinaryExpression { left, right, .. } => {
            scan_expr_for_tracks(left, params, env, visited_helpers, out);
            scan_expr_for_tracks(right, params, env, visited_helpers, out);
        }
        Expression::UnaryExpression { argument, .. } => {
            scan_expr_for_tracks(argument, params, env, visited_helpers, out);
        }
        Expression::FunctionCall { callee, args, .. } => {
            scan_helper_fn_by_name(callee, env, visited_helpers, out);
            for arg in args {
                if let Some(arg_name) = name_reference(arg) {
                    scan_helper_fn_by_name(arg_name, env, visited_helpers, out);
                }
                scan_expr_for_tracks(arg, params, env, visited_helpers, out);
            }
        }
        Expression::MethodCall { object, args, .. } => {
            scan_expr_for_tracks(object, params, env, visited_helpers, out);
            for arg in args {
                scan_expr_for_tracks(arg, params, env, visited_helpers, out);
            }
        }
        Expression::ArrayLiteral { elements, .. } => {
            for el in elements {
                scan_expr_for_tracks(el, params, env, visited_helpers, out);
            }
        }
        Expression::Block { statements, .. } => {
            scan_statements_for_tracks(statements, params, env, visited_helpers, out);
        }
        Expression::Lambda {
            params: l_params,
            body,
            ..
        } => {
            let mut combined_params = params.to_vec();
            combined_params.extend(l_params.iter().cloned());
            scan_expr_for_tracks(body, &combined_params, env, visited_helpers, out);
        }
        _ => {}
    }
}

pub(super) struct ShaderTranspiler<'env> {
    env: &'env Environment,
    scope: Scope,
    pub(super) stem_allocator: StemSlotAllocator,
    emitted: Vec<String>,
    helpers: Vec<CompiledHelper>,
    /// `name:arg_types` → index into `helpers`.
    helper_index: HashMap<String, usize>,
    /// Active helper / inline call keys (recursion guard).
    call_stack: Vec<String>,
    next_id: usize,
}

impl<'env> ShaderTranspiler<'env> {
    pub(super) fn new(env: &'env Environment) -> Self {
        Self {
            env,
            scope: Scope::default(),
            stem_allocator: StemSlotAllocator::default(),
            emitted: Vec::new(),
            helpers: Vec::new(),
            helper_index: HashMap::new(),
            call_stack: Vec::new(),
            next_id: 0,
        }
    }

    /// Pre-assigns stem slots based on scanned function bodies.
    pub(super) fn init_stems(&mut self, funcs: &[&ShaderFn]) -> Result<(), String> {
        self.stem_allocator.plan_stems(funcs, self.env)
    }

    /// Returns referenced audio stems mapped to allocated slots.
    pub(super) fn referenced_stems(&self) -> Vec<(String, VideoStemSlot)> {
        self.stem_allocator.referenced_stems()
    }

    /// All generated helper functions, in dependency order.
    pub(super) fn helpers_wgsl(&self) -> String {
        self.helpers.iter().fold(String::new(), |mut out, helper| {
            out.push_str(&helper.wgsl_code);
            out.push('\n');
            out
        })
    }

    /// Returns a unique WGSL identifier derived from `base`.
    fn fresh_name(&mut self, base: &str) -> String {
        let id = self.next_id;
        self.next_id += 1;
        format!("vs_{}_{id}", sanitize_ident(base))
    }

    fn emit(&mut self, line: String) {
        self.emitted.push(line);
    }

    /// Declares a mutable WGSL local bound to `name` in the current scope.
    fn declare_local(&mut self, name: &str, value: &TypedExpr) -> TypedExpr {
        let wgsl_name = self.fresh_name(name);
        self.emit(format!(
            "var {wgsl_name}: {} = {};",
            value.ty.as_wgsl(),
            value.wgsl
        ));
        let local = TypedExpr::new(wgsl_name, value.ty);
        self.scope.locals.insert(name.to_string(), local.clone());
        local
    }

    /// Hoists `value` into an immutable WGSL temporary and returns its name.
    fn bind_temp(&mut self, base: &str, value: &TypedExpr) -> TypedExpr {
        let wgsl_name = self.fresh_name(base);
        self.emit(format!(
            "let {wgsl_name}: {} = {};",
            value.ty.as_wgsl(),
            value.wgsl
        ));
        TypedExpr::new(wgsl_name, value.ty)
    }

    /// Runs `body` in a child scope, restoring the current scope afterwards (also on error).
    fn with_scope<T>(
        &mut self,
        scope: LexicalScope,
        body: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let saved = match scope {
            LexicalScope::Closure => self.scope.clone(),
            LexicalScope::Isolated => core::mem::take(&mut self.scope),
        };
        let result = body(self);
        self.scope = saved;
        result
    }

    /// Runs `body` with a fresh emission buffer and returns its result plus the emitted lines.
    fn with_emission<T>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<(T, Vec<String>), String> {
        let outer = core::mem::take(&mut self.emitted);
        let result = body(self);
        let lines = core::mem::replace(&mut self.emitted, outer);
        result.map(|value| (value, lines))
    }

    /// Runs `body` with `key` on the call stack, rejecting recursion and runaway nesting.
    fn with_call_guard<T>(
        &mut self,
        key: String,
        display_name: &str,
        body: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.call_stack.contains(&key) {
            return Err(format!(
                "Recursive visual shader function call `{display_name}` is not permitted in WGSL"
            ));
        }
        if self.call_stack.len() >= MAX_CALL_DEPTH {
            return Err(format!(
                "Visual shader call nesting exceeds {MAX_CALL_DEPTH} levels at `{display_name}`"
            ));
        }
        self.call_stack.push(key);
        let result = body(self);
        self.call_stack.pop();
        result
    }

    /// Compiles a `shader:` / `sdf:` function into its WGSL hook.
    pub(super) fn compile_entry_fn(
        &mut self,
        func: &ShaderFn,
        role: ShaderRole,
    ) -> Result<String, String> {
        if func.params.len() > MAX_ENTRY_PARAMS {
            return Err(format!(
                "`{}:` function `{}` takes at most {MAX_ENTRY_PARAMS} parameters (position, time, level), got {}",
                role.key(),
                func.name,
                func.params.len()
            ));
        }
        let entry_args = [
            TypedExpr::new(ENTRY_POSITION_ARG, role.position_type()),
            TypedExpr::new(ENTRY_TIME_ARG, WgslType::F32),
            TypedExpr::new(RMS_WGSL, WgslType::F32),
        ];
        let (value, lines) = self.with_emission(|this| {
            this.with_scope(LexicalScope::Isolated, |this| {
                for (param, arg) in func.params.iter().zip(entry_args.iter()) {
                    this.declare_local(param, arg);
                }
                this.compile_body_value(&func.statements, &func.name)
            })
        })?;
        let ret = statements::coerce_entry_value(&value, role);
        Ok(format!(
            r#"fn {}({ENTRY_POSITION_ARG}: {}, {ENTRY_TIME_ARG}: f32) -> {} {{
{}{INDENT}return {ret};
}}
"#,
            role.hook_name(),
            role.position_type().as_wgsl(),
            role.return_type().as_wgsl(),
            indent_lines(&lines, 1),
        ))
    }

    /// Compiles (or reuses) a WGSL helper for a user `fn` called with `args`; returns the call.
    fn call_user_helper(
        &mut self,
        func: &ShaderFn,
        args: &[TypedExpr],
    ) -> Result<TypedExpr, String> {
        if func.params.len() != args.len() {
            return Err(format!(
                "Shader function `{}` expects {} arguments, got {}",
                func.name,
                func.params.len(),
                args.len()
            ));
        }
        let arg_types: Vec<&str> = args.iter().map(|arg| arg.ty.as_wgsl()).collect();
        let key = format!("{}:{}", func.name, arg_types.join(","));
        let (wgsl_name, return_type) = match self.helper_index.get(&key) {
            Some(&idx) => (
                self.helpers[idx].wgsl_name.clone(),
                self.helpers[idx].return_type,
            ),
            None => self.compile_user_helper(func, args, key)?,
        };
        let joined: Vec<&str> = args.iter().map(|arg| arg.wgsl.as_str()).collect();
        Ok(TypedExpr::new(
            format!("{wgsl_name}({})", joined.join(", ")),
            return_type,
        ))
    }

    fn compile_user_helper(
        &mut self,
        func: &ShaderFn,
        args: &[TypedExpr],
        key: String,
    ) -> Result<(String, WgslType), String> {
        let wgsl_name = self.fresh_name(&format!("user_{}", func.name));
        let signature: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(idx, arg)| format!("vs_hin_{idx}: {}", arg.ty.as_wgsl()))
            .collect();
        let (value, lines) = self.with_call_guard(key.clone(), &func.name, |this| {
            this.with_emission(|this| {
                this.with_scope(LexicalScope::Isolated, |this| {
                    for (idx, (param, arg)) in func.params.iter().zip(args).enumerate() {
                        this.declare_local(param, &TypedExpr::new(format!("vs_hin_{idx}"), arg.ty));
                    }
                    this.compile_body_value(&func.statements, &func.name)
                })
            })
        })?;
        let wgsl_code = format!(
            r#"fn {wgsl_name}({}) -> {} {{
{}{INDENT}return {};
}}"#,
            signature.join(", "),
            value.ty.as_wgsl(),
            indent_lines(&lines, 1),
            value.wgsl
        );
        self.helper_index.insert(key, self.helpers.len());
        self.helpers.push(CompiledHelper {
            wgsl_name: wgsl_name.clone(),
            return_type: value.ty,
            wgsl_code,
        });
        Ok((wgsl_name, value.ty))
    }

    /// Inlines `func` at the current emission point with value and callable arguments bound,
    /// returning a temporary holding its result.
    fn inline_callable(
        &mut self,
        func: &ShaderFn,
        args: &[TypedExpr],
        callable_args: &[(usize, ShaderFn)],
    ) -> Result<TypedExpr, String> {
        let arity = args.len() + callable_args.len();
        if func.params.len() != arity {
            return Err(format!(
                "Shader function `{}` expects {} arguments, got {arity}",
                func.name,
                func.params.len()
            ));
        }
        let key = match func.scope {
            LexicalScope::Isolated => format!("inline:{}", func.name),
            LexicalScope::Closure => format!("closure:{}", self.call_stack.len()),
        };
        let value = self.with_call_guard(key, &func.name, |this| {
            this.with_scope(func.scope, |this| {
                let mut value_args = args.iter();
                for (idx, param) in func.params.iter().enumerate() {
                    if let Some((_, callable)) = callable_args.iter().find(|(slot, _)| *slot == idx)
                    {
                        this.scope.locals.remove(param);
                        this.scope.callables.insert(param.clone(), callable.clone());
                    } else {
                        let arg = value_args.next().ok_or_else(|| {
                            format!("Missing argument `{param}` for `{}`", func.name)
                        })?;
                        this.scope.callables.remove(param);
                        this.declare_local(param, arg);
                    }
                }
                this.compile_body_value(&func.statements, &func.name)
            })
        })?;
        Ok(self.bind_temp(&format!("{}_ret", func.name), &value))
    }
}

/// Indents generated lines by `depth` levels and joins them with trailing newlines.
fn indent_lines(lines: &[String], depth: usize) -> String {
    let prefix = INDENT.repeat(depth);
    lines.iter().fold(String::new(), |mut out, line| {
        out.push_str(&prefix);
        out.push_str(line);
        out.push('\n');
        out
    })
}
