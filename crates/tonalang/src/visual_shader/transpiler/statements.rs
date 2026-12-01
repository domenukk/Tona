//! Statement lowering: `let`, assignment, `return`, nested blocks, and the terminal value.

use alloc::{format, string::String};

use super::{ShaderTranspiler, TypedExpr, name_reference};
use crate::{
    types::{Expression, Statement},
    visual_shader::{ShaderRole, WgslType},
};

/// Material channel value meaning "use the theme palette" for SDF hits.
const SDF_NO_MATERIAL: &str = "-1.0";

impl ShaderTranspiler<'_> {
    /// Compiles a function body into the current emission buffer and returns its final value.
    pub(super) fn compile_body_value(
        &mut self,
        statements: &[Statement],
        fn_name: &str,
    ) -> Result<TypedExpr, String> {
        self.compile_statements(statements)?.ok_or_else(|| {
            format!("Visual shader function `{fn_name}` must end with a value expression")
        })
    }

    /// Compiles statements into the current emission buffer; returns the value of the last one.
    pub(super) fn compile_statements(
        &mut self,
        statements: &[Statement],
    ) -> Result<Option<TypedExpr>, String> {
        let mut last_value = None;
        for (idx, stmt) in statements.iter().enumerate() {
            let is_last = idx + 1 == statements.len();
            last_value = self.compile_statement(stmt, is_last)?;
        }
        Ok(last_value)
    }

    fn compile_statement(
        &mut self,
        stmt: &Statement,
        is_last: bool,
    ) -> Result<Option<TypedExpr>, String> {
        match stmt {
            Statement::Declaration {
                name,
                init: Some(init),
                ..
            } => {
                let value = self.compile_expr(init)?;
                Ok(Some(self.declare_local(name, &value)))
            }
            Statement::Declaration { name, init: None, .. } => Err(format!(
                "Visual shader variable `{name}` must be initialized (`let {name} = ...`)"
            )),
            Statement::Assignment { target, value, .. } => {
                self.compile_assignment(target, value).map(Some)
            }
            Statement::Return {
                value: Some(expr), ..
            } if is_last => self.compile_expr(expr).map(Some),
            Statement::Return { .. } => Err(
                "Visual shaders support only a final `return value`; use `select(cond, a, b)` instead of early returns"
                    .into(),
            ),
            Statement::ExpressionStatement {
                expression: Expression::Block { statements, .. },
                ..
            } => self.compile_statements(statements),
            Statement::ExpressionStatement { expression, .. } if is_last => {
                self.compile_expr(expression).map(Some)
            }
            Statement::ExpressionStatement { expression, .. } => Err(format!(
                "Expression {} has no effect inside a visual shader; bind it with `let` or make it the final value",
                crate::visual_shader::format_shader_expr_summary(expression)
            )),
            other => Err(format!(
                "Unsupported {} inside visual shader function",
                crate::visual_shader::format_shader_stmt_summary(other)
            )),
        }
    }

    fn compile_assignment(
        &mut self,
        target: &Expression,
        value: &Expression,
    ) -> Result<TypedExpr, String> {
        let name = name_reference(target)
            .ok_or_else(|| {
                format!(
                    "Unsupported assignment target {} in shader",
                    crate::visual_shader::format_shader_expr_summary(target)
                )
            })?
            .to_string();
        let value = self.compile_expr(value)?;
        let Some(local) = self.scope.locals.get(&name).cloned() else {
            if crate::visual_shader::bindings::resolve_builtin_binding(&name).is_some() {
                return Err(format!(
                    "Cannot assign to read-only built-in shader binding `{name}`; declare a local with `let` instead"
                ));
            }
            return Err(format!(
                "Cannot assign to undeclared variable `{name}` in visual shader; use `let {name} = ...` to declare a local first (SPEC §15.1)"
            ));
        };
        if local.ty != value.ty {
            return Err(format!(
                "Cannot assign {} to `{name}` of type {} in visual shader; declare a new `let` instead",
                value.ty.as_wgsl(),
                local.ty.as_wgsl()
            ));
        }
        self.emit(format!("{} = {};", local.wgsl, value.wgsl));
        Ok(local)
    }
}

/// Coerces the final value of a `shader:` / `sdf:` function to the hook's return type.
///
/// `shader:` returns color (`f32` → grey, `vec2` → `(x, y, 0)`, `vec4` → `.xyz`, `bool` →
/// black/white). `sdf:` returns `vec4(distance, material)`; a bare distance gets the
/// "theme palette" material.
pub(super) fn coerce_entry_value(value: &TypedExpr, role: ShaderRole) -> String {
    let v = &value.wgsl;
    match (role, value.ty) {
        (ShaderRole::Pixel2d, WgslType::Vec3) | (ShaderRole::Sdf3d, WgslType::Vec4) => v.clone(),
        (ShaderRole::Pixel2d, WgslType::F32) => format!("vec3<f32>({v})"),
        (ShaderRole::Pixel2d, WgslType::Vec2) => format!("vec3<f32>({v}, 0.0)"),
        (ShaderRole::Pixel2d, WgslType::Vec4) => format!("({v}).xyz"),
        (ShaderRole::Pixel2d, WgslType::Bool) => format!("vec3<f32>(select(0.0, 1.0, {v}))"),
        (ShaderRole::Sdf3d, WgslType::F32) => {
            format!("vec4<f32>({v}, {SDF_NO_MATERIAL}, 0.0, 0.0)")
        }
        (ShaderRole::Sdf3d, WgslType::Vec2) => format!("vec4<f32>({v}, 0.0, 0.0)"),
        (ShaderRole::Sdf3d, WgslType::Vec3) => format!("vec4<f32>({v}, 0.0)"),
        (ShaderRole::Sdf3d, WgslType::Bool) => {
            format!("vec4<f32>(select(1.0, -1.0, {v}), {SDF_NO_MATERIAL}, 0.0, 0.0)")
        }
    }
}
