//! Compile-time AST Constant Folding and Static Loop Expansion Pass (`Track O.3`).

use alloc::{boxed::Box, string::String, vec::Vec};

use crate::types::{Expression, MacroBody, PresetBody, Program, Statement};

/// Runs compile-time constant folding and static array repetition expansion across a [`Program`].
pub fn optimize_program(program: &mut Program) {
    for stmt in &mut program.body {
        optimize_statement(stmt);
    }
}

fn optimize_statement(stmt: &mut Statement) {
    match stmt {
        Statement::GlobalSetting { value, .. } => {
            if let Expression::UnaryExpression { argument, .. } = value {
                **argument = fold_expression_constants((**argument).clone());
            } else {
                *value = fold_expression_constants(value.clone());
            }
        }
        Statement::ExpressionStatement {
            expression: value, ..
        }
        | Statement::Return {
            value: Some(value), ..
        } => {
            *value = fold_expression_constants(value.clone());
        }
        Statement::Assignment { target, value, .. } => {
            *target = fold_expression_constants(target.clone());
            *value = fold_expression_constants(value.clone());
        }
        Statement::Declaration { init, config, .. } => {
            if let Some(init_expr) = init {
                *init_expr = fold_expression_constants(init_expr.clone());
            }
            if let Some(cfg) = config {
                for val in cfg.values_mut() {
                    *val = fold_expression_constants(val.clone());
                }
            }
        }
        Statement::PipeStatement {
            source,
            destination,
            chain,
            ..
        } => {
            *source = fold_expression_constants(source.clone());
            *destination = fold_expression_constants(destination.clone());
            for hop in chain {
                hop.source = fold_expression_constants(hop.source.clone());
                hop.destination = fold_expression_constants(hop.destination.clone());
            }
        }
        Statement::LoopStatement { duration, body, .. } => {
            *duration = fold_expression_constants(duration.clone());
            for s in body {
                optimize_statement(s);
            }
        }
        Statement::SynthDef { params, body, .. } => {
            for (_, default_expr) in params {
                if let Some(e) = default_expr {
                    *e = fold_expression_constants(e.clone());
                }
            }
            for s in body {
                optimize_statement(s);
            }
        }
        Statement::FunctionDef { body, .. }
        | Statement::ModuleDef { body, .. }
        | Statement::TestBlock { body, .. } => {
            for s in body {
                optimize_statement(s);
            }
        }
        Statement::PresetDef { params, body, .. } => {
            for (_, default_expr) in params {
                if let Some(e) = default_expr {
                    *e = fold_expression_constants(e.clone());
                }
            }
            match body {
                PresetBody::Instrument(expr) => {
                    *expr = fold_expression_constants(expr.clone());
                }
                PresetBody::Fragment(steps) => {
                    for step in steps {
                        for arg in &mut step.args {
                            *arg = fold_expression_constants(arg.clone());
                        }
                        for (_, val) in &mut step.named_args {
                            *val = fold_expression_constants(val.clone());
                        }
                    }
                }
            }
        }
        Statement::LegacyMacroDef { body, .. } => match body {
            MacroBody::Transform(expr) => {
                *expr = fold_expression_constants(expr.clone());
            }
            MacroBody::Block(stmts) => {
                for s in stmts {
                    optimize_statement(s);
                }
            }
        },
        Statement::MacroDef(macro_def) => {
            macro_def.initial_value = fold_expression_constants(macro_def.initial_value.clone());
            for target in &mut macro_def.targets {
                target.min = fold_expression_constants(target.min.clone());
                target.max = fold_expression_constants(target.max.clone());
            }
        }
        Statement::Return { value: None, .. }
        | Statement::Use { .. }
        | Statement::UseSamplePack { .. }
        | Statement::AliasDirective { .. }
        | Statement::Song(_)
        | Statement::Mix(_)
        | Statement::Live(_)
        | Statement::Harmony { .. } => {}
    }
}

/// Folds constant numeric arithmetic (`440.hz * 2.0 + 100.hz` -> `980.hz`) and top-level static
/// array repetitions (`[x _] * 4`) in `expr`.
#[must_use]
pub fn fold_expression_constants(expr: Expression) -> Expression {
    fold_expr_inner(expr, false)
}

fn fold_expr_inner(expr: Expression, in_array_step: bool) -> Expression {
    match expr {
        Expression::BinaryExpression {
            operator,
            left,
            right,
            loc,
        } => {
            let folded_left = fold_expr_inner(*left, in_array_step);
            let folded_right = fold_expr_inner(*right, in_array_step);

            let is_step_repeat = in_array_step && operator == "*";
            if !is_step_repeat
                && let (Some((l_val, l_unit)), Some((r_val, r_unit))) = (
                    extract_numeric_operand(&folded_left),
                    extract_numeric_operand(&folded_right),
                )
                && let Some((val, unit)) =
                    fold_numeric_pair(&operator, l_val, l_unit, r_val, r_unit)
            {
                return Expression::NumberLiteral {
                    value: val,
                    unit,
                    loc,
                };
            }

            if !in_array_step
                && operator == "*"
                && let (
                    Expression::ArrayLiteral {
                        elements,
                        loc: arr_loc,
                    },
                    Expression::NumberLiteral {
                        value, unit: None, ..
                    },
                ) = (&folded_left, &folded_right)
            {
                let rounded = value.round();
                if (value - rounded).abs() < 1e-6 && (1.0..=64.0).contains(&rounded) {
                    let count = rounded as usize;
                    let mut expanded = Vec::with_capacity(elements.len() * count);
                    for _ in 0..count {
                        expanded.extend_from_slice(elements);
                    }
                    return Expression::ArrayLiteral {
                        elements: expanded,
                        loc: arr_loc.clone(),
                    };
                }
            }

            Expression::BinaryExpression {
                operator,
                left: Box::new(folded_left),
                right: Box::new(folded_right),
                loc,
            }
        }
        Expression::ArrayLiteral { elements, loc } => Expression::ArrayLiteral {
            elements: elements
                .into_iter()
                .map(|el| fold_expr_inner(el, true))
                .collect(),
            loc,
        },
        Expression::ObjectLiteral {
            mut properties,
            loc,
        } => {
            for val in properties.values_mut() {
                *val = fold_expr_inner(val.clone(), false);
            }
            Expression::ObjectLiteral { properties, loc }
        }
        Expression::FunctionCall {
            callee,
            args,
            named_args,
            loc,
        } => Expression::FunctionCall {
            callee,
            args: args
                .into_iter()
                .map(|a| fold_expr_inner(a, false))
                .collect(),
            named_args: named_args.map(|mut map| {
                for v in map.values_mut() {
                    *v = fold_expr_inner(v.clone(), false);
                }
                map
            }),
            loc,
        },
        Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            loc,
        } => Expression::MethodCall {
            object: Box::new(fold_expr_inner(*object, in_array_step)),
            method,
            args: args
                .into_iter()
                .map(|a| fold_expr_inner(a, false))
                .collect(),
            named_args: named_args.map(|mut map| {
                for v in map.values_mut() {
                    *v = fold_expr_inner(v.clone(), false);
                }
                map
            }),
            loc,
        },
        Expression::MemberAccess {
            object,
            property,
            loc,
        } => Expression::MemberAccess {
            object: Box::new(fold_expr_inner(*object, in_array_step)),
            property,
            loc,
        },
        Expression::ParamLock {
            target,
            mut params,
            loc,
        } => {
            for v in params.values_mut() {
                *v = fold_expr_inner(v.clone(), false);
            }
            Expression::ParamLock {
                target: Box::new(fold_expr_inner(*target, in_array_step)),
                params,
                loc,
            }
        }
        Expression::UnaryExpression {
            operator,
            argument,
            loc,
        } => Expression::UnaryExpression {
            operator,
            argument: Box::new(fold_expr_inner(*argument, in_array_step)),
            loc,
        },
        Expression::Block {
            mut statements,
            loc,
        } => {
            for s in &mut statements {
                optimize_statement(s);
            }
            Expression::Block { statements, loc }
        }
        Expression::Sweep {
            from,
            to,
            dur,
            curve,
            loc,
        } => Expression::Sweep {
            from: Box::new(fold_expr_inner(*from, false)),
            to: Box::new(fold_expr_inner(*to, false)),
            dur: dur.map(|d| Box::new(fold_expr_inner(*d, false))),
            curve: curve.map(|c| Box::new(fold_expr_inner(*c, false))),
            loc,
        },
        Expression::Lambda { params, body, loc } => Expression::Lambda {
            params,
            body: Box::new(fold_expr_inner(*body, false)),
            loc,
        },
        Expression::Choose {
            choices,
            weights,
            loc,
        } => Expression::Choose {
            choices: choices
                .into_iter()
                .map(|c| fold_expr_inner(c, false))
                .collect(),
            weights: weights.map(|ws| ws.into_iter().map(|w| fold_expr_inner(w, false)).collect()),
            loc,
        },
        Expression::Rand { min, max, loc } => Expression::Rand {
            min: Box::new(fold_expr_inner(*min, false)),
            max: Box::new(fold_expr_inner(*max, false)),
            loc,
        },
        Expression::Probabilistic {
            expr: inner,
            probability,
            loc,
        } => Expression::Probabilistic {
            expr: Box::new(fold_expr_inner(*inner, in_array_step)),
            probability,
            loc,
        },
        other => other,
    }
}

fn is_unit_property(prop: &str) -> bool {
    matches!(
        prop.to_ascii_lowercase().as_str(),
        "hz" | "khz"
            | "ms"
            | "s"
            | "sec"
            | "secs"
            | "db"
            | "bar"
            | "bars"
            | "beat"
            | "beats"
            | "bt"
            | "bpm"
            | "st"
            | "semitone"
            | "semitones"
            | "cent"
            | "cents"
            | "octave"
            | "octaves"
            | "oct"
    )
}

fn extract_numeric_operand(expr: &Expression) -> Option<(f64, Option<&str>)> {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => Some((*value, unit.as_deref())),
        Expression::UnaryExpression {
            operator, argument, ..
        } if operator == "-" || operator == "+" => {
            let (val, unit) = extract_numeric_operand(argument)?;
            Some((if operator == "-" { -val } else { val }, unit))
        }
        Expression::MemberAccess {
            object, property, ..
        } if is_unit_property(property) => {
            if let Expression::NumberLiteral {
                value, unit: None, ..
            } = object.as_ref()
            {
                Some((*value, Some(property.as_str())))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn fold_numeric_pair(
    operator: &str,
    l_val: f64,
    l_unit: Option<&str>,
    r_val: f64,
    r_unit: Option<&str>,
) -> Option<(f64, Option<String>)> {
    match operator {
        "*" => {
            let unit = match (l_unit, r_unit) {
                (Some(u), None) | (None, Some(u)) => Some(String::from(u)),
                (Some(u1), Some(u2)) if u1.eq_ignore_ascii_case(u2) => Some(String::from(u1)),
                (None, None) => None,
                _ => return None,
            };
            Some((l_val * r_val, unit))
        }
        "/" => {
            if r_val.abs() <= 1e-12 {
                return None;
            }
            // Preserve unitless `/` fractions (e.g. `1/4`, `1/8`, `3/16`) in the AST so
            // `tempo_synced_division_literal` can distinguish musical note divisions from
            // raw scalar floats when bound to LFO rate or delay time parameters.
            let unit = match (l_unit, r_unit) {
                (Some(u), None) => Some(String::from(u)),
                _ => return None,
            };
            Some((l_val / r_val, unit))
        }
        "+" | "-" => {
            let unit = match (l_unit, r_unit) {
                (Some(u1), Some(u2)) if u1.eq_ignore_ascii_case(u2) => Some(String::from(u1)),
                (Some(u), None) | (None, Some(u)) => Some(String::from(u)),
                (None, None) => None,
                _ => return None,
            };
            let val = if operator == "+" {
                l_val + r_val
            } else {
                l_val - r_val
            };
            Some((val, unit))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_script;

    #[test]
    fn test_ast_constant_folding_pass() {
        let mut prog = parse_script(
            r#"s = Saw(cutoff: 440hz * 2.0 + 100hz)
pat = [x _] * 4"#,
        )
        .expect("parse");
        optimize_program(&mut prog);

        let Statement::Assignment { value, .. } = &prog.body[0] else {
            panic!("Expected Assignment statement for s");
        };
        let Expression::FunctionCall {
            named_args: Some(named),
            ..
        } = value
        else {
            panic!("Expected FunctionCall with named_args");
        };
        let cutoff_expr = named.get("cutoff").expect("cutoff arg");
        match cutoff_expr {
            Expression::NumberLiteral { value, unit, .. } => {
                assert!(
                    (*value - 980.0).abs() < 1e-6,
                    "Expected folded cutoff 980.0, got {value}"
                );
                assert_eq!(unit.as_deref(), Some("hz"));
            }
            other => panic!("Expected folded NumberLiteral(980.0), got {other:?}"),
        }

        let Statement::Assignment {
            value: pat_expr, ..
        } = &prog.body[1]
        else {
            panic!("Expected Assignment statement for pat");
        };
        match pat_expr {
            Expression::ArrayLiteral { elements, .. } => {
                assert_eq!(
                    elements.len(),
                    8,
                    "Expected [x _] * 4 to expand to 8 elements"
                );
            }
            other => panic!("Expected expanded ArrayLiteral, got {other:?}"),
        }

        // Verify folding inside section Block, UnaryExpression (-12cents * 2), and Sweep
        let compiled = crate::compile(
            r#"keys = Saw(detune: -12cents * 2.0)
#drop 8bars {
    keys.cutoff = 220hz * 4.0
    keys [C4 _ _ _]
}
"#,
        );
        assert!(
            compiled.diagnostics.is_empty(),
            "{:?}",
            compiled.diagnostics
        );
        let ast = compiled.ast.expect("compiled ast");
        let Statement::ExpressionStatement {
            expression: Expression::FunctionCall { args, .. },
            ..
        } = &ast.body[1]
        else {
            panic!(
                "Expected section FunctionCall ExpressionStatement, got {:?}",
                ast.body[1]
            );
        };
        let Expression::Block { statements, .. } = &args[2] else {
            panic!("Expected Block arg in section call, got {:?}", args[2]);
        };
        let Statement::Assignment { value, .. } = &statements[0] else {
            panic!("Expected Assignment inside #drop block");
        };
        match value {
            Expression::NumberLiteral { value, unit, .. } => {
                assert!((*value - 880.0).abs() < 1e-6);
                assert_eq!(unit.as_deref(), Some("hz"));
            }
            other => panic!("Expected folded 880.hz inside #drop block, got {other:?}"),
        }
    }
}
