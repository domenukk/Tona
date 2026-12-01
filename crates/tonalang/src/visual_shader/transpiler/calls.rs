//! Call lowering: bound callables, special forms, the builtin table, and user functions.

use alloc::{format, string::String, vec::Vec};

use super::{
    ShaderTranspiler, TypedExpr,
    expressions::{broadcast, lower_floored_mod, lower_safe_pow},
    name_reference,
};
use crate::{
    types::Expression,
    visual_shader::{
        ShaderFn, WgslType,
        builtins::{BuiltinFn, ReturnRule, SpecialForm, find_builtin},
    },
};

impl ShaderTranspiler<'_> {
    /// Dispatch order: callables bound by a higher-order call → special forms → builtins →
    /// user functions. Builtins take precedence over user functions of the same name.
    pub(super) fn compile_call(
        &mut self,
        callee: &str,
        args: &[Expression],
    ) -> Result<TypedExpr, String> {
        if let Some(callable) = self.scope.callables.get(callee).cloned() {
            return self.call_with_callables(&callable, args);
        }
        if let Some(form) = SpecialForm::from_name(callee) {
            return self.compile_special_form(form, callee, args);
        }
        if let Some(builtin) = find_builtin(callee) {
            let compiled = self.compile_args(args)?;
            return apply_builtin(builtin, callee, &compiled);
        }
        let user_fn = self
            .env
            .get(callee)
            .and_then(|value| ShaderFn::from_env_value(callee, value))
            .ok_or_else(|| format!("Unknown function `{callee}` in visual shader"))?;
        self.call_with_callables(&user_fn, args)
    }

    fn compile_args(&mut self, args: &[Expression]) -> Result<Vec<TypedExpr>, String> {
        args.iter().map(|arg| self.compile_expr(arg)).collect()
    }

    /// Calls a user function: as a cached WGSL helper when all arguments are values, or
    /// inlined when any argument is a function (higher-order call).
    fn call_with_callables(
        &mut self,
        func: &ShaderFn,
        args: &[Expression],
    ) -> Result<TypedExpr, String> {
        let mut values = Vec::with_capacity(args.len());
        let mut callables = Vec::new();
        for (idx, arg) in args.iter().enumerate() {
            match self.callable_arg(arg) {
                Some(callable) => callables.push((idx, callable)),
                None => values.push(self.compile_expr(arg)?),
            }
        }
        if callables.is_empty() && func.scope == crate::visual_shader::LexicalScope::Isolated {
            self.call_user_helper(func, &values)
        } else {
            self.inline_callable(func, &values, &callables)
        }
    }

    /// Returns the function an argument denotes, if any: a lambda literal, a callable bound in
    /// scope, or a named function in the environment that is not shadowed by a value.
    pub(super) fn callable_arg(&self, arg: &Expression) -> Option<ShaderFn> {
        if let Expression::Lambda { params, body, .. } = arg {
            return Some(ShaderFn::closure(params, body));
        }
        let name = name_reference(arg)?;
        if self.scope.locals.contains_key(name) {
            return None;
        }
        if let Some(callable) = self.scope.callables.get(name) {
            return Some(callable.clone());
        }
        self.env
            .get(name)
            .and_then(|value| ShaderFn::from_env_value(name, value))
    }

    fn compile_special_form(
        &mut self,
        form: SpecialForm,
        callee: &str,
        args: &[Expression],
    ) -> Result<TypedExpr, String> {
        match form {
            SpecialForm::Fold => self.compile_fold(args),
            SpecialForm::CurveDist => self.compile_curve_dist(args),
            SpecialForm::Vec2 => {
                vector_constructor(WgslType::Vec2, callee, &self.compile_args(args)?)
            }
            SpecialForm::Vec3 => {
                vector_constructor(WgslType::Vec3, callee, &self.compile_args(args)?)
            }
            SpecialForm::Vec4 => {
                vector_constructor(WgslType::Vec4, callee, &self.compile_args(args)?)
            }
            SpecialForm::Pow => match self.compile_args(args)?.as_slice() {
                [base, exponent] => lower_safe_pow(base, exponent),
                other => Err(arity_error(callee, "2", other.len())),
            },
            SpecialForm::Mod => match self.compile_args(args)?.as_slice() {
                [x, y] => lower_floored_mod(x, y),
                other => Err(arity_error(callee, "2", other.len())),
            },
            SpecialForm::Select => match self.compile_args(args)?.as_slice() {
                [cond, if_true, if_false] => lower_select(cond, if_true, if_false),
                other => Err(arity_error(callee, "3", other.len())),
            },
        }
    }
}

fn arity_error(callee: &str, expected: &str, got: usize) -> String {
    format!("`{callee}(...)` expects {expected} arguments in visual shader, got {got}")
}

/// Applies a plain builtin: arity check, trailing defaults, and return-type rule.
fn apply_builtin(
    builtin: &BuiltinFn,
    callee: &str,
    args: &[TypedExpr],
) -> Result<TypedExpr, String> {
    if args.len() < builtin.required || args.len() > builtin.max_args() {
        let expected = if builtin.defaults.is_empty() {
            format!("{}", builtin.required)
        } else {
            format!("{}..={}", builtin.required, builtin.max_args())
        };
        return Err(arity_error(callee, &expected, args.len()));
    }
    let (mut wgsl_args, ret): (Vec<String>, WgslType) = match builtin.ret {
        ReturnRule::Fixed(ty) => (args.iter().map(|a| a.wgsl.clone()).collect(), ty),
        ReturnRule::SameAsFirst => (args.iter().map(|a| a.wgsl.clone()).collect(), args[0].ty),
        ReturnRule::Broadcast => broadcast(args)?,
    };
    let omitted = builtin.max_args() - args.len();
    let defaults = &builtin.defaults[builtin.defaults.len() - omitted..];
    wgsl_args.extend(defaults.iter().map(|default| String::from(*default)));
    Ok(TypedExpr::new(
        format!("{}({})", builtin.wgsl, wgsl_args.join(", ")),
        ret,
    ))
}

/// `vecN(...)`: a single scalar splats; otherwise the component counts must sum to `N`.
fn vector_constructor(
    target: WgslType,
    callee: &str,
    args: &[TypedExpr],
) -> Result<TypedExpr, String> {
    let components: usize = args.iter().map(|arg| arg.ty.components()).sum();
    let splat = matches!(args, [single] if single.ty == WgslType::F32);
    let has_bool = args.iter().any(|arg| arg.ty == WgslType::Bool);
    if has_bool || !(splat || components == target.components()) {
        let got: Vec<&str> = args.iter().map(|arg| arg.ty.as_wgsl()).collect();
        return Err(format!(
            "`{callee}(...)` needs one scalar or components summing to {}, got ({})",
            target.components(),
            got.join(", ")
        ));
    }
    let joined: Vec<&str> = args.iter().map(|arg| arg.wgsl.as_str()).collect();
    Ok(TypedExpr::new(
        format!("{}({})", target.as_wgsl(), joined.join(", ")),
        target,
    ))
}

/// `select(cond, if_true, if_false)` → WGSL `select(if_false, if_true, cond)`.
fn lower_select(
    cond: &TypedExpr,
    if_true: &TypedExpr,
    if_false: &TypedExpr,
) -> Result<TypedExpr, String> {
    if cond.ty != WgslType::Bool {
        return Err(format!(
            "`select` condition must be a bool comparison, got {}",
            cond.ty.as_wgsl()
        ));
    }
    let (branches, ty) = if if_true.ty == WgslType::Bool && if_false.ty == WgslType::Bool {
        (
            Vec::from([if_true.wgsl.clone(), if_false.wgsl.clone()]),
            WgslType::Bool,
        )
    } else {
        broadcast(&[if_true.clone(), if_false.clone()])?
    };
    Ok(TypedExpr::new(
        format!("select({}, {}, {})", branches[1], branches[0], cond.wgsl),
        ty,
    ))
}
