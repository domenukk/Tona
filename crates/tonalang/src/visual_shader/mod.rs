//! `Tona` user-codable GPU visual shaders.
//!
//! Compiles `Tona` functions and lambdas passed to `VideoOut { shader: ..., sdf: ... }`
//! into the `include/user_scene_hooks.tmpl.wgsl` fragment of
//! `crates/tona-video/shaders/custom_user_scene.tmpl.wgsl` (`#custom` scene). The language
//! surface (types, bindings, builtins, special forms) is documented in SPEC §19.3.
//!
//! Layout:
//! - `bindings`: read-only identifiers (`t`, `bass`, `px`, `p0..p19`, `stem1.rms`, `#theme`).
//! - `builtins`: builtin function table and special forms.
//! - `transpiler`: AST → WGSL lowering (statements, expressions, calls, `fold`, `curve_dist`).
//! - `wgsl_template`: `wgsl-tmpl` fragment assembly and validation.

mod bindings;
mod builtins;
#[cfg(test)]
mod tests;
mod transpiler;
mod wgsl_template;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

pub use wgsl_tmpl::{TargetDialect, Template};

pub use self::{bindings::shader_binding_names, builtins::shader_builtin_names};
use self::{
    transpiler::ShaderTranspiler,
    wgsl_template::{
        DEFAULT_SHADER_BEATS_PER_BAR, UserHookSources, VISUAL_UNIFORMS_FRAGMENT_NAME,
        VISUAL_UNIFORMS_TMPL_SOURCE, build_custom_scene_template, build_user_scene_hooks_fragment,
    },
};
use crate::{
    evaluator::{Environment, RuntimeValue},
    types::{Expression, Statement},
    visual_vocabulary::VideoStemSlot,
};

/// Internal evaluator environment binding carrying the active `meter:` in beats per bar so
/// compiled visual shaders evaluate `bar = beat / beats_per_bar` accurately in any time signature.
pub const ENV_BEATS_PER_BAR_KEY: &str = "__beats_per_bar";

/// Substring identifying a hand-written WGSL compute kernel passed verbatim as `shader:`.
const RAW_WGSL_ENTRY_MARKER: &str = "@compute";
/// Prefix identifying a hand-written kernel that carries a `wgsl-tmpl` header.
const WGSL_TMPL_HEADER_MARKER: &str = "/*!";
const MISSING_STAGE_ERROR: &str = "VideoOut custom shader requires at least `shader:` or `sdf:`";

/// Inferred WGSL expression value type inside a `Tona` visual shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WgslType {
    /// Scalar 32-bit float (`f32`).
    F32,
    /// 2D float vector (`vec2<f32>`).
    Vec2,
    /// 3D float vector (`vec3<f32>`).
    Vec3,
    /// 4D float vector (`vec4<f32>`).
    Vec4,
    /// Boolean condition (`bool`).
    Bool,
}

impl WgslType {
    /// Returns the WGSL type keyword.
    #[must_use]
    pub const fn as_wgsl(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::Vec2 => "vec2<f32>",
            Self::Vec3 => "vec3<f32>",
            Self::Vec4 => "vec4<f32>",
            Self::Bool => "bool",
        }
    }

    /// Number of `f32` components (`0` for `bool`).
    #[must_use]
    pub const fn components(self) -> usize {
        match self {
            Self::Bool => 0,
            Self::F32 => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
            Self::Vec4 => 4,
        }
    }

    /// Float vector type with `n` components (`1` → `f32`).
    #[must_use]
    pub const fn float_with_components(n: usize) -> Option<Self> {
        match n {
            1 => Some(Self::F32),
            2 => Some(Self::Vec2),
            3 => Some(Self::Vec3),
            4 => Some(Self::Vec4),
            _ => None,
        }
    }
}

/// Which user stage a shader function implements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShaderRole {
    /// `shader:` — 2D pixel color `(p: vec2, t) -> vec3`.
    Pixel2d,
    /// `sdf:` — 3D signed distance `(pos: vec3, t) -> vec4(d, material)`.
    Sdf3d,
}

impl ShaderRole {
    /// `VideoOut` key naming this stage.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Pixel2d => "shader",
            Self::Sdf3d => "sdf",
        }
    }

    /// Parameter names used for bare expressions / blocks without an explicit signature.
    const fn default_params(self) -> [&'static str; 2] {
        match self {
            Self::Pixel2d => ["p", "t"],
            Self::Sdf3d => ["pos", "t"],
        }
    }

    /// Type of the position parameter.
    pub(crate) const fn position_type(self) -> WgslType {
        match self {
            Self::Pixel2d => WgslType::Vec2,
            Self::Sdf3d => WgslType::Vec3,
        }
    }

    /// WGSL return type of the stage hook.
    pub(crate) const fn return_type(self) -> WgslType {
        match self {
            Self::Pixel2d => WgslType::Vec3,
            Self::Sdf3d => WgslType::Vec4,
        }
    }

    /// WGSL hook name called by `custom_user_scene.tmpl.wgsl`.
    pub(crate) const fn hook_name(self) -> &'static str {
        match self {
            Self::Pixel2d => "vs_eval_user_shader",
            Self::Sdf3d => "vs_eval_user_sdf",
        }
    }
}

/// Whether a user function body may see the caller's locals when inlined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LexicalScope {
    /// A lambda literal written inside shader code: captures the enclosing locals.
    Closure,
    /// A named function (or a top-level lambda value): sees only its own parameters.
    Isolated,
}

/// A `Tona` function body ready for lowering.
#[derive(Clone, Debug)]
pub(super) struct ShaderFn {
    /// Name used in diagnostics and WGSL helper names.
    pub(super) name: String,
    pub(super) params: Vec<String>,
    pub(super) statements: Vec<Statement>,
    pub(super) scope: LexicalScope,
}

impl ShaderFn {
    /// Wraps a lambda literal written inside shader code.
    pub(super) fn closure(params: &[String], body: &Expression) -> Self {
        Self {
            name: "lambda".to_string(),
            params: params.to_vec(),
            statements: body_statements(body),
            scope: LexicalScope::Closure,
        }
    }

    /// Builds a callable from a function or lambda value stored in the environment.
    pub(super) fn from_env_value(name: &str, value: &RuntimeValue) -> Option<Self> {
        let (params, statements) = match value {
            RuntimeValue::Function { params, body, .. } => (params.clone(), body.clone()),
            RuntimeValue::Lambda { params, body, .. } => (params.clone(), body_statements(body)),
            _ => return None,
        };
        Some(Self {
            name: name.to_string(),
            params,
            statements,
            scope: LexicalScope::Isolated,
        })
    }
}

/// Statements of a lambda body (`x -> expr` or `x -> { ... }`).
fn body_statements(body: &Expression) -> Vec<Statement> {
    match body {
        Expression::Block { statements, .. } => statements.clone(),
        other => vec![Statement::ExpressionStatement {
            expression: other.clone(),
            loc: other.location().clone(),
        }],
    }
}

/// User stages present in a compiled custom scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CustomStages {
    /// A `shader:` 2D pixel hook was supplied.
    pub pixel_2d: bool,
    /// An `sdf:` 3D raymarching hook was supplied.
    pub sdf_3d: bool,
}

/// Transpiled user hooks as a validated `wgsl-tmpl` fragment.
#[derive(Clone, Debug)]
pub struct UserSceneHooks {
    /// `include/user_scene_hooks.tmpl.wgsl` fragment source.
    pub fragment: String,
    /// Which stages the fragment implements.
    pub stages: CustomStages,
    /// Referenced audio stems mapped to their allocated slots.
    pub referenced_stems: Vec<(String, VideoStemSlot)>,
}

/// Returns the raw kernel when `shader:` is a hand-written `@compute` WGSL string.
fn raw_wgsl_kernel(shader_expr: Option<&Expression>) -> Option<&str> {
    match shader_expr {
        Some(Expression::StringLiteral { value, .. }) if value.contains(RAW_WGSL_ENTRY_MARKER) => {
            Some(value.as_str())
        }
        _ => None,
    }
}

fn transpile_user_hooks(
    shader_expr: Option<&Expression>,
    sdf_expr: Option<&Expression>,
    env: &Environment,
) -> Result<(UserHookSources, Vec<(String, VideoStemSlot)>), String> {
    if shader_expr.is_none() && sdf_expr.is_none() {
        return Err(MISSING_STAGE_ERROR.to_string());
    }
    let sdf_func = sdf_expr
        .map(|expr| resolve_shader_function(expr, env, ShaderRole::Sdf3d))
        .transpose()?;
    let shader_func = shader_expr
        .map(|expr| resolve_shader_function(expr, env, ShaderRole::Pixel2d))
        .transpose()?;

    let mut entry_funcs = Vec::new();
    if let Some(ref func) = sdf_func {
        entry_funcs.push(func);
    }
    if let Some(ref func) = shader_func {
        entry_funcs.push(func);
    }

    let mut transpiler = ShaderTranspiler::new(env);
    transpiler.init_stems(&entry_funcs)?;

    let sdf_fn = sdf_func
        .as_ref()
        .map(|func| transpiler.compile_entry_fn(func, ShaderRole::Sdf3d))
        .transpose()?;
    let shader_fn = shader_func
        .as_ref()
        .map(|func| transpiler.compile_entry_fn(func, ShaderRole::Pixel2d))
        .transpose()?;

    let referenced_stems = transpiler.referenced_stems();
    Ok((
        UserHookSources {
            helpers: transpiler.helpers_wgsl(),
            sdf_fn,
            shader_fn,
            beats_per_bar: env
                .peek_without_read(ENV_BEATS_PER_BAR_KEY)
                .map_or(DEFAULT_SHADER_BEATS_PER_BAR, RuntimeValue::as_f64),
        },
        referenced_stems,
    ))
}

/// Compiles `shader:` / `sdf:` into a validated `include/user_scene_hooks.tmpl.wgsl` fragment.
///
/// Returns `Ok(None)` if `shader:` is a hand-written `@compute` WGSL kernel (used verbatim).
///
/// # Errors
///
/// Returns a descriptive error if neither stage is given, transpilation fails, or `wgsl-tmpl`
/// fragment validation fails.
pub fn compile_tonalang_visual_shader_hooks(
    shader_expr: Option<&Expression>,
    sdf_expr: Option<&Expression>,
    env: &Environment,
) -> Result<Option<UserSceneHooks>, String> {
    if raw_wgsl_kernel(shader_expr).is_some() {
        return Ok(None);
    }
    compile_user_hooks(shader_expr, sdf_expr, env).map(Some)
}

fn compile_user_hooks(
    shader_expr: Option<&Expression>,
    sdf_expr: Option<&Expression>,
    env: &Environment,
) -> Result<UserSceneHooks, String> {
    let (sources, referenced_stems) = transpile_user_hooks(shader_expr, sdf_expr, env)?;
    Ok(UserSceneHooks {
        fragment: build_user_scene_hooks_fragment(&sources)?,
        stages: sources.stages(),
        referenced_stems,
    })
}

/// Compiles `shader:` / `sdf:` into a validated [`wgsl_tmpl::Template`] for any
/// [`TargetDialect`].
///
/// # Errors
///
/// Returns a descriptive error if neither stage is given, a referenced function is undefined,
/// an unsupported construct is used, or `wgsl-tmpl` validation fails.
pub fn compile_tonalang_visual_shader_template(
    shader_expr: Option<&Expression>,
    sdf_expr: Option<&Expression>,
    env: &Environment,
) -> Result<Template, String> {
    if let Some(kernel) = raw_wgsl_kernel(shader_expr) {
        return Ok(Template::new(kernel.to_string())
            .include(VISUAL_UNIFORMS_FRAGMENT_NAME, VISUAL_UNIFORMS_TMPL_SOURCE));
    }
    let hooks = compile_user_hooks(shader_expr, sdf_expr, env)?;
    build_custom_scene_template(hooks.fragment, hooks.stages)
}

/// A compiled `#custom` scene.
#[derive(Clone, Debug)]
pub struct CompiledUserScene {
    /// Transpiled hooks fragment; `None` for a hand-written `@compute` kernel.
    pub hooks: Option<UserSceneHooks>,
    /// Complete kernel expanded for the requested dialect.
    pub kernel_wgsl: String,
    /// Referenced audio stems mapped to their allocated slots.
    pub referenced_stems: Vec<(String, VideoStemSlot)>,
}

/// Compiles `shader:` / `sdf:` once into both the hooks fragment and the expanded kernel.
///
/// # Errors
///
/// Returns a descriptive error if compilation or `wgsl-tmpl` validation/expansion fails.
pub fn compile_tonalang_user_scene(
    shader_expr: Option<&Expression>,
    sdf_expr: Option<&Expression>,
    env: &Environment,
    dialect: TargetDialect,
) -> Result<CompiledUserScene, String> {
    if let Some(kernel) = raw_wgsl_kernel(shader_expr) {
        let kernel_wgsl = if kernel.trim_start().starts_with(WGSL_TMPL_HEADER_MARKER) {
            let tmpl = Template::new(kernel.to_string())
                .include(VISUAL_UNIFORMS_FRAGMENT_NAME, VISUAL_UNIFORMS_TMPL_SOURCE);
            expand_template(tmpl, dialect)?
        } else {
            kernel.to_string()
        };
        return Ok(CompiledUserScene {
            hooks: None,
            kernel_wgsl,
            referenced_stems: Vec::new(),
        });
    }
    let hooks = compile_user_hooks(shader_expr, sdf_expr, env)?;
    let template = build_custom_scene_template(hooks.fragment.clone(), hooks.stages)?;
    let referenced_stems = hooks.referenced_stems.clone();
    Ok(CompiledUserScene {
        kernel_wgsl: expand_template(template, dialect)?,
        hooks: Some(hooks),
        referenced_stems,
    })
}

fn expand_template(template: Template, dialect: TargetDialect) -> Result<String, String> {
    template
        .expand_for(dialect)
        .map(wgsl_tmpl::ExpandedShader::into_string)
        .map_err(|err| format!("wgsl-tmpl template expansion failed: {err}"))
}

/// Compiles `shader:` / `sdf:` into a complete WGSL kernel lowered for `dialect`.
///
/// # Errors
///
/// Returns a descriptive error if compilation or `wgsl-tmpl` validation/expansion fails.
pub fn compile_tonalang_visual_shader_for_dialect(
    shader_expr: Option<&Expression>,
    sdf_expr: Option<&Expression>,
    env: &Environment,
    dialect: TargetDialect,
) -> Result<String, String> {
    compile_tonalang_user_scene(shader_expr, sdf_expr, env, dialect).map(|scene| scene.kernel_wgsl)
}

/// Compiles `shader:` / `sdf:` into a complete Vulkan-dialect WGSL kernel.
///
/// # Errors
///
/// See [`compile_tonalang_visual_shader_for_dialect`].
pub fn compile_tonalang_visual_shader(
    shader_expr: Option<&Expression>,
    sdf_expr: Option<&Expression>,
    env: &Environment,
) -> Result<String, String> {
    compile_tonalang_visual_shader_for_dialect(shader_expr, sdf_expr, env, TargetDialect::Vulkan)
}

/// Resolves the value passed to `shader:` / `sdf:` into a function body.
fn resolve_shader_function(
    expr: &Expression,
    env: &Environment,
    role: ShaderRole,
) -> Result<ShaderFn, String> {
    let with_default_params = |statements: Vec<Statement>| ShaderFn {
        name: role.key().to_string(),
        params: role.default_params().map(ToString::to_string).to_vec(),
        statements,
        scope: LexicalScope::Isolated,
    };
    match expr {
        Expression::Identifier { .. }
        | Expression::NoteLiteral { .. }
        | Expression::RomanNumeral { .. } => {
            let name = transpiler::name_reference(expr).ok_or("Expected a function name")?;
            lookup_fn_in_env(name, env, role)
        }
        Expression::SymbolTag { tag, .. } => {
            lookup_fn_in_env(tag.trim_start_matches(['#', ':']), env, role)
        }
        Expression::StringLiteral { value, .. } => {
            let clean = value.trim().trim_start_matches('#');
            if env.get(clean).is_some() {
                return lookup_fn_in_env(clean, env, role);
            }
            parse_shader_source(value, role).map(with_default_params)
        }
        Expression::Lambda { params, body, .. } => Ok(ShaderFn {
            name: role.key().to_string(),
            ..ShaderFn::closure(params, body)
        }),
        Expression::Block { statements, .. } => Ok(with_default_params(statements.clone())),
        other => Ok(with_default_params(body_statements(other))),
    }
}

/// Parses an inline `Tona` shader body passed as a string.
fn parse_shader_source(source: &str, role: ShaderRole) -> Result<Vec<Statement>, String> {
    let key = role.key();
    let tokens = crate::lexer::Lexer::new(source)
        .tokenize()
        .map_err(|e| format!("Failed to tokenize `{key}:` string: {e}"))?;
    let mut parser = crate::parser::Parser::new(tokens);
    let program = parser.parse();
    if let Some(first) = parser.diagnostics.first() {
        return Err(format!(
            "Parse error in `{key}:` expression: {}",
            first.message
        ));
    }
    Ok(program.body)
}

const fn describe_runtime_value_kind(val: &RuntimeValue) -> &'static str {
    match val {
        RuntimeValue::Number(_) => "a number",
        RuntimeValue::Bool(_) => "a boolean",
        RuntimeValue::Str(_) => "a string",
        RuntimeValue::Array(_) => "an array",
        RuntimeValue::Object(_) => "an object",
        RuntimeValue::NodeRef(_) => "an audio node",
        RuntimeValue::ParamTarget { .. } => "a parameter target",
        RuntimeValue::Module(_) => "a module",
        RuntimeValue::Pattern(_) => "a rhythm pattern",
        RuntimeValue::Function { .. } | RuntimeValue::Lambda { .. } => "a function",
        _ => "a non-callable value",
    }
}

/// Formats a `Tona` expression cleanly for shader diagnostics without leaking Rust `Debug` AST dumps.
#[must_use]
pub(super) fn format_shader_expr_summary(expr: &Expression) -> String {
    match expr {
        Expression::Identifier { name, .. } => format!("`{name}`"),
        Expression::NumberLiteral { value, unit, .. } => match unit {
            Some(u) => format!("`{value}{u}`"),
            None => format!("`{value}`"),
        },
        Expression::StringLiteral { value, .. } => format!("`\"{value}\"`"),
        Expression::SymbolTag { tag, .. } => format!("`#{}`", tag.trim_start_matches('#')),
        Expression::NoteLiteral { note, .. } => format!("`{note}`"),
        Expression::MemberAccess {
            object, property, ..
        } => {
            let obj = format_shader_expr_summary(object);
            let obj_clean = obj.trim_matches('`');
            format!("`{obj_clean}.{property}`")
        }
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => {
            let l = format_shader_expr_summary(left);
            let r = format_shader_expr_summary(right);
            format!(
                "`{} {operator} {}`",
                l.trim_matches('`'),
                r.trim_matches('`')
            )
        }
        Expression::UnaryExpression {
            operator, argument, ..
        } => {
            let a = format_shader_expr_summary(argument);
            format!("`{operator}{}`", a.trim_matches('`'))
        }
        Expression::FunctionCall { callee, .. } => format!("`{callee}(...)`"),
        Expression::MethodCall { method, .. } => format!("`.{method}(...)`"),
        Expression::ArrayLiteral { .. } => String::from("an array literal"),
        Expression::ObjectLiteral { .. } => String::from("an object literal"),
        Expression::Lambda { .. } => String::from("a lambda expression"),
        Expression::Block { .. } => String::from("a block expression"),
        _ => String::from("an unsupported expression"),
    }
}

/// Formats a `Tona` statement kind cleanly for shader diagnostics without leaking Rust `Debug` AST dumps.
#[must_use]
pub(super) const fn format_shader_stmt_summary(stmt: &Statement) -> &'static str {
    match stmt {
        Statement::Declaration { .. } => "variable declaration",
        Statement::Assignment { .. } => "assignment",
        Statement::Return { .. } => "`return` statement",
        Statement::ExpressionStatement { .. } => "expression statement",
        Statement::PipeStatement { .. } => "pipe routing statement",
        Statement::GlobalSetting { .. } => "global setting directive",
        Statement::FunctionDef { .. } => "nested `fn` definition",
        Statement::SynthDef { .. } => "`synth` definition",
        Statement::PresetDef { .. } => "`preset` definition",
        Statement::ModuleDef { .. } => "`module` definition",
        Statement::Use { .. } => "`use` import",
        Statement::LoopStatement { .. } => "loop statement",
        Statement::Mix(_) => "`mix { }` block",
        Statement::Song(_) => "`song { }` block",
        Statement::Live(_) => "`live { }` block",
        Statement::TestBlock { .. } => "`test { }` block",
        _ => "unsupported statement",
    }
}

fn lookup_fn_in_env(name: &str, env: &Environment, role: ShaderRole) -> Result<ShaderFn, String> {
    let key = role.key();
    let value = env.get(name).ok_or_else(|| {
        format!("Undefined visual shader function `{name}` referenced in `{key}:`")
    })?;
    ShaderFn::from_env_value(name, value).ok_or_else(|| {
        format!(
            "`{name}` passed to `{key}:` must be a function (`fn {name}(p, t) {{ ... }}`) or lambda, found {}",
            describe_runtime_value_kind(value)
        )
    })
}

/// Maps an arbitrary `Tona` name onto the WGSL identifier alphabet.
pub(super) fn sanitize_ident(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Formats a numeric literal as a WGSL abstract float. Non-finite values are an error.
pub(super) fn format_f32(v: f64) -> Result<String, String> {
    let value = v as f32;
    if !value.is_finite() {
        return Err(format!(
            "Numeric literal `{v}` is not representable as a finite f32"
        ));
    }
    let s = format!("{value}");
    Ok(if s.contains(['.', 'e', 'E']) {
        s
    } else {
        format!("{s}.0")
    })
}
