//! Expression lowering: literals, identifiers, operators, swizzles, and stem features.

use alloc::{format, string::String, vec::Vec};

use super::{ShaderTranspiler, TypedExpr, name_reference};
use crate::{
    evaluator::RuntimeValue,
    lexer::LogicalOperator,
    types::Expression,
    visual_shader::{
        WgslType,
        bindings::{
            StemFeature, resolve_builtin_binding, resolve_stem_feature_with_slot,
            resolve_theme_tag, stem_property_error,
        },
        format_f32,
    },
    visual_vocabulary::VideoStemSlot,
};

/// Swizzle component alphabets (`xyzw` or `rgba`, never mixed).
const SWIZZLE_SETS: [&str; 2] = ["xyzw", "rgba"];

impl ShaderTranspiler<'_> {
    pub(super) fn compile_expr(&mut self, expr: &Expression) -> Result<TypedExpr, String> {
        match expr {
            Expression::NumberLiteral { value, .. } => {
                Ok(TypedExpr::new(format_f32(*value)?, WgslType::F32))
            }
            Expression::NoteLiteral { note, freq, .. } => self
                .try_resolve_identifier(note)
                .unwrap_or_else(|| Ok(TypedExpr::new(format_f32(*freq)?, WgslType::F32))),
            Expression::Identifier { .. } | Expression::RomanNumeral { .. } => {
                let name = name_reference(expr).ok_or("Expected a name in visual shader")?;
                self.resolve_identifier(name)
            }
            Expression::SymbolTag { tag, .. } => {
                resolve_theme_tag(tag).map(|(wgsl, ty)| TypedExpr::new(wgsl, ty))
            }
            Expression::ArrayLiteral { elements, .. } => self.compile_array_literal(elements),
            Expression::UnaryExpression {
                operator, argument, ..
            } => self.compile_unary(operator, argument),
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } => self.compile_binary(operator, left, right),
            Expression::MemberAccess {
                object, property, ..
            } => self.compile_member(object, property),
            Expression::MethodCall {
                object,
                method,
                args,
                ..
            } => {
                let mut full_args = Vec::with_capacity(args.len() + 1);
                full_args.push(object.as_ref().clone());
                full_args.extend(args.iter().cloned());
                self.compile_call(method.as_str(), &full_args)
            }
            Expression::FunctionCall { callee, args, .. } => {
                self.compile_call(callee.as_str(), args)
            }
            Expression::Lambda { .. } => Err(
                "A lambda can only be passed to a function parameter (`fold`, `curve_dist`, or a user helper) in a visual shader"
                    .into(),
            ),
            other => Err(format!(
                "Unsupported expression {} inside visual shader",
                crate::visual_shader::format_shader_expr_summary(other)
            )),
        }
    }

    fn resolve_identifier(&self, name: &str) -> Result<TypedExpr, String> {
        self.try_resolve_identifier(name)
            .unwrap_or_else(|| Err(format!("Unknown identifier `{name}` in visual shader")))
    }

    /// Resolution order: locals → built-in bindings → numeric constants in the environment.
    fn try_resolve_identifier(&self, name: &str) -> Option<Result<TypedExpr, String>> {
        if let Some(local) = self.scope.locals.get(name) {
            return Some(Ok(local.clone()));
        }
        if self.scope.callables.contains_key(name) {
            return Some(Err(format!(
                "Function `{name}` used as a value in visual shader; call it as `{name}(...)`"
            )));
        }
        if let Some((wgsl, ty)) = resolve_builtin_binding(name) {
            return Some(Ok(TypedExpr::new(wgsl, ty)));
        }
        match self.env.get(name) {
            Some(RuntimeValue::Number(n)) => {
                Some(format_f32(*n).map(|wgsl| TypedExpr::new(wgsl, WgslType::F32)))
            }
            _ => None,
        }
    }

    fn compile_array_literal(&mut self, elements: &[Expression]) -> Result<TypedExpr, String> {
        let mut scalars = Vec::with_capacity(elements.len());
        for element in elements {
            let value = self.compile_expr(element)?;
            if value.ty != WgslType::F32 {
                return Err("Array literals in visual shaders must contain scalar numbers".into());
            }
            scalars.push(value.wgsl);
        }
        let ty = WgslType::float_with_components(scalars.len())
            .filter(|ty| *ty != WgslType::F32)
            .ok_or_else(|| {
                format!(
                    "Shader vector array literal must have 2, 3, or 4 elements, found {}",
                    scalars.len()
                )
            })?;
        Ok(TypedExpr::new(
            format!("{}({})", ty.as_wgsl(), scalars.join(", ")),
            ty,
        ))
    }

    fn compile_unary(
        &mut self,
        operator: &str,
        argument: &Expression,
    ) -> Result<TypedExpr, String> {
        let arg = self.compile_expr(argument)?;
        match (operator, arg.ty) {
            ("-", ty) if ty != WgslType::Bool => Ok(TypedExpr::new(format!("(-{})", arg.wgsl), ty)),
            ("+", ty) if ty != WgslType::Bool => Ok(arg),
            ("!", WgslType::Bool) => Ok(TypedExpr::new(format!("(!{})", arg.wgsl), WgslType::Bool)),
            (op, ty) => Err(format!(
                "Unary operator `{op}` is not defined for {} in visual shader",
                ty.as_wgsl()
            )),
        }
    }

    fn compile_binary(
        &mut self,
        operator: &str,
        left: &Expression,
        right: &Expression,
    ) -> Result<TypedExpr, String> {
        let lhs = self.compile_expr(left)?;
        let rhs = self.compile_expr(right)?;
        match operator {
            "+" | "-" | "*" | "/" => {
                let ty = arithmetic_result_type(operator, lhs.ty, rhs.ty)?;
                Ok(TypedExpr::new(
                    format!("({} {operator} {})", lhs.wgsl, rhs.wgsl),
                    ty,
                ))
            }
            "%" => lower_floored_mod(&lhs, &rhs),
            ">" | "<" | ">=" | "<=" => {
                require_types(operator, &[&lhs, &rhs], WgslType::F32)?;
                Ok(comparison(operator, &lhs, &rhs))
            }
            "==" | "!=" => {
                if lhs.ty != rhs.ty || !matches!(lhs.ty, WgslType::F32 | WgslType::Bool) {
                    return Err(format!(
                        "`{operator}` compares two scalars or two bools in visual shaders, got {} and {}",
                        lhs.ty.as_wgsl(),
                        rhs.ty.as_wgsl()
                    ));
                }
                Ok(comparison(operator, &lhs, &rhs))
            }
            other => match LogicalOperator::from_symbol(other) {
                Some(logical) => {
                    require_types(operator, &[&lhs, &rhs], WgslType::Bool)?;
                    Ok(comparison(logical.symbol(), &lhs, &rhs))
                }
                None => Err(format!("Unsupported binary operator `{other}` in shader")),
            },
        }
    }

    fn compile_member(&mut self, object: &Expression, property: &str) -> Result<TypedExpr, String> {
        let stem_ident =
            name_reference(object).filter(|name| !self.scope.locals.contains_key(*name));
        if let Some(ident) = stem_ident {
            if StemFeature::from_property(property).is_some() {
                let slot = self.stem_allocator.allocate_slot(ident)?;
                let (wgsl, ty) = resolve_stem_feature_with_slot(slot, ident, property)?;
                return Ok(TypedExpr::new(wgsl, ty));
            }
            if VideoStemSlot::from_shader_ident(ident).is_some()
                || VideoStemSlot::from_name(ident).is_some()
            {
                return Err(stem_property_error(ident, property));
            }
        }
        let obj = self.compile_expr(object)?;
        let ty = swizzle_type(obj.ty, property.trim())?;
        Ok(TypedExpr::new(
            format!("({}).{}", obj.wgsl, property.trim()),
            ty,
        ))
    }
}

fn comparison(operator: &str, lhs: &TypedExpr, rhs: &TypedExpr) -> TypedExpr {
    TypedExpr::new(
        format!("({} {operator} {})", lhs.wgsl, rhs.wgsl),
        WgslType::Bool,
    )
}

fn require_types(operator: &str, operands: &[&TypedExpr], ty: WgslType) -> Result<(), String> {
    match operands.iter().find(|operand| operand.ty != ty) {
        Some(bad) => Err(format!(
            "`{operator}` expects {} operands in visual shader, got {}",
            ty.as_wgsl(),
            bad.ty.as_wgsl()
        )),
        None => Ok(()),
    }
}

/// WGSL arithmetic allows scalar ⊗ vector and same-size vector ⊗ vector.
fn arithmetic_result_type(
    operator: &str,
    lhs: WgslType,
    rhs: WgslType,
) -> Result<WgslType, String> {
    match (lhs, rhs) {
        (WgslType::Bool, _) | (_, WgslType::Bool) => Err(format!(
            "`{operator}` is not defined for bool in visual shader"
        )),
        (WgslType::F32, other) | (other, WgslType::F32) => Ok(other),
        (a, b) if a == b => Ok(a),
        (a, b) => Err(format!(
            "Type mismatch in shader `{operator}`: {} vs {}",
            a.as_wgsl(),
            b.as_wgsl()
        )),
    }
}

/// Type of `.xy` / `.rgb` style swizzles, validated against the vector width.
fn swizzle_type(object: WgslType, swizzle: &str) -> Result<WgslType, String> {
    let width = object.components();
    let valid = width >= 2
        && SWIZZLE_SETS
            .iter()
            .any(|set| swizzle.chars().all(|c| set[..width].contains(c)));
    if !valid {
        return Err(format!(
            "Invalid swizzle `.{swizzle}` on {} in visual shader",
            object.as_wgsl()
        ));
    }
    WgslType::float_with_components(swizzle.len())
        .ok_or_else(|| format!("Swizzle `.{swizzle}` is longer than 4 components"))
}

/// Splats scalar operands to the common vector type of `operands` (component-wise builtins).
pub(super) fn broadcast(operands: &[TypedExpr]) -> Result<(Vec<String>, WgslType), String> {
    let mut target = WgslType::F32;
    for operand in operands {
        match (target, operand.ty) {
            (_, WgslType::Bool) => {
                return Err("Component-wise shader math is not defined for bool".into());
            }
            (_, WgslType::F32) => {}
            (WgslType::F32, vector) => target = vector,
            (current, vector) if current == vector => {}
            (current, vector) => {
                return Err(format!(
                    "Mismatched vector sizes in visual shader: {} vs {}",
                    current.as_wgsl(),
                    vector.as_wgsl()
                ));
            }
        }
    }
    let splatted = operands
        .iter()
        .map(|operand| {
            if operand.ty == target {
                operand.wgsl.clone()
            } else {
                format!("{}({})", target.as_wgsl(), operand.wgsl)
            }
        })
        .collect();
    Ok((splatted, target))
}

/// Smallest positive base allowed by `pow` / `^` (WGSL `pow` is undefined for `x < 0`).
const POW_MIN_BASE: &str = "0.0001";

/// `x ^ y` / `pow(x, y)` with a positive-base guard; scalars broadcast to vectors.
pub(super) fn lower_safe_pow(base: &TypedExpr, exponent: &TypedExpr) -> Result<TypedExpr, String> {
    let (args, ty) = broadcast(&[base.clone(), exponent.clone()])?;
    let floor = if ty == WgslType::F32 {
        String::from(POW_MIN_BASE)
    } else {
        format!("{}({POW_MIN_BASE})", ty.as_wgsl())
    };
    Ok(TypedExpr::new(
        format!("pow(max({}, {floor}), {})", args[0], args[1]),
        ty,
    ))
}

/// `x % y` / `mod(x, y)`: floored modulo (result has the sign of `y`), unlike WGSL's `%`.
pub(super) fn lower_floored_mod(x: &TypedExpr, y: &TypedExpr) -> Result<TypedExpr, String> {
    let ty = arithmetic_result_type("%", x.ty, y.ty)?;
    let (x, y) = (&x.wgsl, &y.wgsl);
    Ok(TypedExpr::new(
        format!("({x} - {y} * floor({x} / {y}))"),
        ty,
    ))
}
