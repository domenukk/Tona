//! Transitive WGSL shader & shader-helper function classification (`SPEC.md` §15.1 L685-703).
//!
//! Distinguishes WGSL pixel/SDF shader functions and their arbitrary-arity math helpers
//! (`fn ridge_y(x, row, t)`, `fn pulse_halo(p, radius)`, `fn ring_radius_at(ang, t)`) — where
//! `let x = e` declares a WGSL local variable — from musical `Tona` functions where `let`
//! is removed per Appendix B and undeclared track statements must fail with `SEVERITY_ERROR`.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};

use super::{Environment, Evaluator, Expression, Statement};

const SHADER_FN_ENV_PREFIX: &str = "__shader_fn__:";

const WGSL_SHADER_BUILTIN_CALLEES: &[&str] = &[
    "vec2",
    "vec3",
    "vec4",
    "sin",
    "cos",
    "tan",
    "tanh",
    "sinh",
    "cosh",
    "asin",
    "acos",
    "atan",
    "atan2",
    "exp",
    "exp2",
    "log",
    "log2",
    "pow",
    "sqrt",
    "inversesqrt",
    "abs",
    "sign",
    "floor",
    "ceil",
    "fract",
    "round",
    "trunc",
    "min",
    "max",
    "clamp",
    "saturate",
    "mix",
    "step",
    "smoothstep",
    "length",
    "distance",
    "dot",
    "cross",
    "normalize",
    "reflect",
    "refract",
    "fwidth",
    "dpdx",
    "dpdy",
    "fold",
    "curve_dist",
    "stroke",
    "fill",
    "glow",
    "palette",
    "spectrum",
    "wave",
    "wave_l",
    "wave_r",
    "fbm",
    "noise",
    "noise2",
    "noise3",
    "domain_warp",
    "neon_grid",
    "starfield",
    "smin",
    "smax",
    "ssub",
    "op_onion",
    "rgb",
    "hsv",
];

impl Evaluator {
    #[must_use]
    pub(super) fn shader_fn_env_key(name: &str) -> String {
        format!("{SHADER_FN_ENV_PREFIX}{name}")
    }

    #[must_use]
    pub(super) fn is_shader_function_def(
        name: &str,
        params: &[String],
        body: &[Statement],
        env: &Environment,
    ) -> bool {
        let is_canonical_sig = params.len() == 2
            && matches!(params[0].as_str(), "p" | "pos" | "uv")
            && params[1].as_str() == "t";
        if is_canonical_sig || env.get(&Self::shader_fn_env_key(name)).is_some() {
            return true;
        }
        Self::body_is_pure_wgsl_shader_helper(body)
    }

    /// Collects all `FunctionDef` names transitively reachable from `VideoOut(shader:/sdf:)`
    /// kwargs or `(p, t)` / `(pos, t)` / `(uv, t)` shader entrypoints.
    #[must_use]
    pub(super) fn collect_shader_function_names(stmts: &[Statement]) -> HashSet<String> {
        let mut shader_fns: HashSet<String> = HashSet::new();
        let mut fn_callees: HashMap<String, Vec<String>> = HashMap::new();
        for stmt in stmts {
            match stmt {
                Statement::FunctionDef {
                    name, params, body, ..
                } => {
                    let fn_name = name.clone();
                    if (params.len() == 2
                        && matches!(params[0].as_str(), "p" | "pos" | "uv")
                        && params[1].as_str() == "t")
                        || Self::body_is_pure_wgsl_shader_helper(body)
                    {
                        shader_fns.insert(fn_name.clone());
                    }
                    let mut callees = Vec::new();
                    for s in body {
                        Self::collect_callees_in_stmt(s, &mut callees);
                    }
                    fn_callees.insert(fn_name, callees);
                }
                Statement::Declaration {
                    init: Some(expr), ..
                }
                | Statement::Assignment { value: expr, .. }
                | Statement::ExpressionStatement {
                    expression: expr, ..
                } => {
                    Self::collect_video_shader_entrypoints(expr, &mut shader_fns);
                }
                Statement::PresetDef { body, .. } => match body {
                    crate::types::PresetBody::Instrument(expr) => {
                        Self::collect_video_shader_entrypoints(expr, &mut shader_fns);
                    }
                    crate::types::PresetBody::Fragment(steps) => {
                        for step in steps {
                            for key in ["shader", "sdf", "pixel_shader", "sdf_shader"] {
                                if let Some(Expression::Identifier { name, .. }) =
                                    step.named_args.get(key)
                                {
                                    shader_fns.insert(name.to_string());
                                }
                            }
                            for a in &step.args {
                                Self::collect_video_shader_entrypoints(a, &mut shader_fns);
                            }
                        }
                    }
                },
                _ => {}
            }
        }
        let mut changed = true;
        while changed {
            changed = false;
            let current: Vec<String> = shader_fns.iter().cloned().collect();
            for f in current {
                if let Some(targets) = fn_callees.get(&f) {
                    for tgt in targets {
                        if fn_callees.contains_key(tgt) && shader_fns.insert(tgt.clone()) {
                            changed = true;
                        }
                    }
                }
            }
        }
        shader_fns
    }

    fn collect_video_shader_entrypoints(expr: &Expression, out: &mut HashSet<String>) {
        match expr {
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            } => {
                if callee.eq_ignore_ascii_case("VideoOut")
                    && let Some(n_args) = named_args
                {
                    for key in ["shader", "sdf", "pixel_shader", "sdf_shader"] {
                        if let Some(Expression::Identifier { name, .. }) = n_args.get(key) {
                            out.insert(name.to_string());
                        }
                    }
                }
                for a in args {
                    Self::collect_video_shader_entrypoints(a, out);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                Self::collect_video_shader_entrypoints(object, out);
                for a in args {
                    Self::collect_video_shader_entrypoints(a, out);
                }
            }
            _ => {}
        }
    }

    #[must_use]
    fn body_is_pure_wgsl_shader_helper(body: &[Statement]) -> bool {
        let mut has_wgsl_call = false;
        for stmt in body {
            if Self::stmt_has_audio_or_pattern_action(stmt) {
                return false;
            }
            let mut callees = Vec::new();
            Self::collect_callees_in_stmt(stmt, &mut callees);
            if callees.iter().any(|c| Self::is_wgsl_shader_builtin(c)) {
                has_wgsl_call = true;
            }
        }
        has_wgsl_call
    }

    #[must_use]
    fn is_wgsl_shader_builtin(name: &str) -> bool {
        WGSL_SHADER_BUILTIN_CALLEES.contains(&name)
            || name.starts_with("sd_")
            || name.starts_with("sdf_")
            || name.starts_with("op_")
    }

    #[must_use]
    fn stmt_has_audio_or_pattern_action(stmt: &Statement) -> bool {
        match stmt {
            Statement::PipeStatement { .. } => true,
            Statement::Declaration {
                module_type: Some(m),
                ..
            } if crate::audio_engine_bridge::is_known_audio_module(m) => true,
            Statement::Declaration { init: Some(e), .. }
            | Statement::Assignment { value: e, .. }
            | Statement::ExpressionStatement { expression: e, .. }
            | Statement::Return { value: Some(e), .. } => Self::expr_has_audio_or_pattern_action(e),
            _ => false,
        }
    }

    #[must_use]
    fn expr_has_audio_or_pattern_action(expr: &Expression) -> bool {
        match expr {
            Expression::ArrayLiteral { .. } => true,
            Expression::FunctionCall { callee, args, .. } => {
                let c_str = callee.as_str();
                let is_upper_audio_ctor = c_str.chars().next().is_some_and(char::is_uppercase)
                    && (crate::audio_engine_bridge::is_known_audio_module(c_str)
                        || matches!(
                            c_str,
                            "Voice" | "Audio" | "Sample" | "Looper" | "Drum" | "Bus" | "Layer"
                        ));
                is_upper_audio_ctor || args.iter().any(Self::expr_has_audio_or_pattern_action)
            }
            Expression::MethodCall {
                object,
                method,
                args,
                ..
            } => {
                method.eq_ignore_ascii_case("play")
                    || method.eq_ignore_ascii_case("duck")
                    || Self::expr_has_audio_or_pattern_action(object)
                    || args.iter().any(Self::expr_has_audio_or_pattern_action)
            }
            Expression::BinaryExpression { left, right, .. } => {
                Self::expr_has_audio_or_pattern_action(left)
                    || Self::expr_has_audio_or_pattern_action(right)
            }
            Expression::UnaryExpression { argument, .. } => {
                Self::expr_has_audio_or_pattern_action(argument)
            }
            _ => false,
        }
    }

    fn collect_callees_in_stmt(stmt: &Statement, out: &mut Vec<String>) {
        match stmt {
            Statement::Declaration { init: Some(e), .. }
            | Statement::Assignment { value: e, .. }
            | Statement::ExpressionStatement { expression: e, .. }
            | Statement::Return { value: Some(e), .. } => Self::collect_callees_in_expr(e, out),
            _ => {}
        }
    }

    fn collect_callees_in_expr(expr: &Expression, out: &mut Vec<String>) {
        match expr {
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            } => {
                out.push(callee.clone());
                for a in args {
                    Self::collect_callees_in_expr(a, out);
                }
                if let Some(n) = named_args {
                    for v in n.values() {
                        Self::collect_callees_in_expr(v, out);
                    }
                }
            }
            Expression::MethodCall {
                object,
                args,
                named_args,
                ..
            } => {
                Self::collect_callees_in_expr(object, out);
                for a in args {
                    Self::collect_callees_in_expr(a, out);
                }
                if let Some(n) = named_args {
                    for v in n.values() {
                        Self::collect_callees_in_expr(v, out);
                    }
                }
            }
            Expression::BinaryExpression { left, right, .. } => {
                Self::collect_callees_in_expr(left, out);
                Self::collect_callees_in_expr(right, out);
            }
            Expression::UnaryExpression { argument, .. } => {
                Self::collect_callees_in_expr(argument, out);
            }
            Expression::Lambda { body, .. } => {
                Self::collect_callees_in_expr(body, out);
            }
            Expression::Block { statements, .. } => {
                for s in statements {
                    Self::collect_callees_in_stmt(s, out);
                }
            }
            Expression::MemberAccess { object, .. } => {
                Self::collect_callees_in_expr(object, out);
            }
            _ => {}
        }
    }
}
