//! Higher-order special forms: `fold` (bounded loop) and `curve_dist` (slope-corrected
//! distance to a function graph).

use alloc::{format, string::String};

use super::{INDENT, ShaderTranspiler, TypedExpr, indent_lines, name_reference};
use crate::{
    evaluator::RuntimeValue,
    types::Expression,
    visual_shader::{ShaderFn, WgslType, bindings::PIXEL_SIZE_WGSL},
};

/// Upper bound on `fold` iterations (keeps per-pixel GPU cost predictable).
const MAX_FOLD_ITERATIONS: usize = 256;
/// Parameters of a `fold` body: `(i, acc)`.
const FOLD_BODY_PARAMS: usize = 2;
/// Parameters of a `curve_dist` curve: `x -> y`.
const CURVE_PARAMS: usize = 1;

impl ShaderTranspiler<'_> {
    /// `fold(n, init, (i, acc) -> next)` → a WGSL `for` loop over `i = 0.0 .. n-1` threading
    /// `acc` (type fixed by `init`) through the body.
    pub(super) fn compile_fold(&mut self, args: &[Expression]) -> Result<TypedExpr, String> {
        let [count_expr, init_expr, body_expr] = args else {
            return Err(format!(
                "`fold(n, init, (i, acc) -> next)` expects 3 arguments, got {}",
                args.len()
            ));
        };
        let count = self.const_iteration_count(count_expr)?;
        let init = self.compile_expr(init_expr)?;
        let body = self.callable_arg(body_expr).ok_or_else(|| {
            String::from("`fold` third argument must be a function `(i, acc) -> next`")
        })?;
        require_params(&body, FOLD_BODY_PARAMS, "fold body `(i, acc) -> next`")?;

        let acc = self.fresh_name("fold_acc");
        let counter = self.fresh_name("fold_k");
        let index = self.fresh_name("fold_i");
        self.emit(format!("var {acc}: {} = {};", init.ty.as_wgsl(), init.wgsl));
        let acc_expr = TypedExpr::new(acc.clone(), init.ty);
        let (next, body_lines) = self.with_emission(|this| {
            this.with_scope(body.scope, |this| {
                this.bind_param(
                    &body.params[0],
                    TypedExpr::new(index.clone(), WgslType::F32),
                );
                this.bind_param(&body.params[1], acc_expr.clone());
                this.compile_body_value(&body.statements, "fold body")
            })
        })?;
        if next.ty != init.ty {
            return Err(format!(
                "`fold` body returns {} but the accumulator was initialized as {}; initialize it with a matching value (e.g. `vec3(0.0)`)",
                next.ty.as_wgsl(),
                init.ty.as_wgsl()
            ));
        }
        self.emit(format!(
            "for (var {counter}: u32 = 0u; {counter} < {count}u; {counter} = {counter} + 1u) {{"
        ));
        self.emit(format!("{INDENT}let {index}: f32 = f32({counter});"));
        for line in indent_lines(&body_lines, 1).lines() {
            self.emit(String::from(line));
        }
        self.emit(format!("{INDENT}{acc} = {};", next.wgsl));
        self.emit(String::from("}"));
        Ok(acc_expr)
    }

    /// `curve_dist(p, x -> y)` → `(p.y - f(p.x)) / sqrt(1 + f'(p.x)^2)`, the first-order signed
    /// distance from `p` to the graph of `f` (positive above it), with `f'` a one-pixel forward
    /// difference. Gives constant-width strokes on steep curves, unlike `p.y - f(p.x)`.
    pub(super) fn compile_curve_dist(&mut self, args: &[Expression]) -> Result<TypedExpr, String> {
        let [point_expr, curve_expr] = args else {
            return Err(format!(
                "`curve_dist(p, x -> y)` expects 2 arguments, got {}",
                args.len()
            ));
        };
        let point = self.compile_expr(point_expr)?;
        if point.ty != WgslType::Vec2 {
            return Err(format!(
                "`curve_dist` point must be vec2<f32>, got {}",
                point.ty.as_wgsl()
            ));
        }
        let curve = self.callable_arg(curve_expr).ok_or_else(|| {
            String::from("`curve_dist` second argument must be a function `x -> y`")
        })?;
        require_params(&curve, CURVE_PARAMS, "curve_dist curve `x -> y`")?;

        let point = self.bind_temp("curve_p", &point);
        let x0 = TypedExpr::new(format!("{}.x", point.wgsl), WgslType::F32);
        let x1 = TypedExpr::new(
            format!("({}.x + {PIXEL_SIZE_WGSL})", point.wgsl),
            WgslType::F32,
        );
        let y0 = self.inline_scalar_curve(&curve, x0)?;
        let y1 = self.inline_scalar_curve(&curve, x1)?;
        let slope = self.bind_temp(
            "curve_slope",
            &TypedExpr::new(
                format!("({} - {}) / {PIXEL_SIZE_WGSL}", y1.wgsl, y0.wgsl),
                WgslType::F32,
            ),
        );
        Ok(TypedExpr::new(
            format!(
                "(({}.y - {}) / sqrt(1.0 + {s} * {s}))",
                point.wgsl,
                y0.wgsl,
                s = slope.wgsl
            ),
            WgslType::F32,
        ))
    }

    fn inline_scalar_curve(&mut self, curve: &ShaderFn, x: TypedExpr) -> Result<TypedExpr, String> {
        let y = self.inline_callable(curve, &[x], &[])?;
        if y.ty != WgslType::F32 {
            return Err(format!(
                "`curve_dist` curve must return f32, `{}` returns {}",
                curve.name,
                y.ty.as_wgsl()
            ));
        }
        Ok(y)
    }

    /// Binds a parameter name directly to an existing WGSL expression (no copy).
    fn bind_param(&mut self, name: &str, value: TypedExpr) {
        self.scope.callables.remove(name);
        self.scope.locals.insert(String::from(name), value);
    }

    /// Evaluates a compile-time iteration count: a number literal or a numeric top-level
    /// constant, integral and within `1..=MAX_FOLD_ITERATIONS`.
    fn const_iteration_count(&self, expr: &Expression) -> Result<usize, String> {
        let value = match expr {
            Expression::NumberLiteral { value, .. } => Some(*value),
            other => name_reference(other)
                .filter(|name| !self.scope.locals.contains_key(*name))
                .and_then(|name| match self.env.get(name) {
                    Some(RuntimeValue::Number(n)) => Some(*n),
                    _ => None,
                }),
        }
        .ok_or_else(|| {
            String::from("`fold` count must be a number literal or a top-level numeric constant")
        })?;
        let in_range = value.fract() == 0.0 && value >= 1.0 && value <= MAX_FOLD_ITERATIONS as f64;
        if !in_range {
            return Err(format!(
                "`fold` count must be a whole number in 1..={MAX_FOLD_ITERATIONS}, got {value}"
            ));
        }
        Ok(value as usize)
    }
}

fn require_params(func: &ShaderFn, expected: usize, what: &str) -> Result<(), String> {
    if func.params.len() == expected {
        Ok(())
    } else {
        Err(format!(
            "{what} takes {expected} parameter(s), `{}` has {}",
            func.name,
            func.params.len()
        ))
    }
}
