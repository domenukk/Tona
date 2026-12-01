//! Top-level pattern looping across song and section spans (`ML.2`).

use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};

use crate::{
    evaluator::{
        Evaluator, TopLevelPatternRecord,
        values::{Environment, RuntimeValue},
    },
    types::{Expression, PipeHop, ScheduledEvent, Statement},
};

mod transforms_and_tiling;
use transforms_and_tiling::{
    apply_chord_transform, apply_gate_transform, apply_map_velocity_transform,
    extract_chord_notes_from_expr,
};

/// Desugars sections where an empty block `{}` on a preceding unit expression (`4.bars`)
/// caused the parser to consume the braces as struct named arguments and swallow
/// subsequent section headers into a single call.
pub fn desugar_swallowed_sections(stmts: &[Statement]) -> Vec<Statement> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        desugar_statement_into(stmt, &mut out);
    }
    Evaluator::merge_harmony_repeat_suffix(
        out.into_iter()
            .map(desugar_pattern_transforms_in_stmt)
            .collect(),
    )
}

fn clean_dur_expr(expr: &Expression) -> Expression {
    if let Expression::MethodCall {
        object,
        method,
        named_args: Some(na),
        loc,
        ..
    } = expr
        && na.is_empty()
    {
        return Expression::MemberAccess {
            object: object.clone(),
            property: method.clone(),
            loc: loc.clone(),
        };
    }
    expr.clone()
}

fn desugar_statement_into(stmt: &Statement, out: &mut Vec<Statement>) {
    let Statement::ExpressionStatement {
        expression:
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                loc,
            },
        loc: stmt_loc,
    } = stmt
    else {
        out.push(stmt.clone());
        return;
    };

    if (callee == "section" || callee == "sec") && args.len() >= 2 {
        // Check if any argument at index >= 2 is a SymbolTag introducing a swallowed section.
        let swallowed_idx = args
            .iter()
            .enumerate()
            .skip(2)
            .position(|(_, a)| matches!(a, Expression::SymbolTag { .. }))
            .map(|p| p + 2);

        if let Some(k) = swallowed_idx {
            // Section 1: args[0], clean_dur_expr(&args[1]), empty Block
            let dur1 = clean_dur_expr(&args[1]);
            let block1 = Expression::Block {
                statements: Vec::new(),
                loc: loc.clone(),
            };
            out.push(Statement::ExpressionStatement {
                expression: Expression::FunctionCall {
                    callee: callee.clone(),
                    args: vec![args[0].clone(), dur1, block1],
                    named_args: None,
                    loc: loc.clone(),
                },
                loc: stmt_loc.clone(),
            });

            // Section 2: args[k] converted to name, plus args[k+1..]
            let mut sec2_args = Vec::with_capacity(args.len() - k);
            if let Expression::SymbolTag { tag, loc: tag_loc } = &args[k] {
                sec2_args.push(Expression::StringLiteral {
                    value: tag.trim_start_matches('#').to_string(),
                    loc: tag_loc.clone(),
                });
            } else {
                sec2_args.push(args[k].clone());
            }
            sec2_args.extend(args[k + 1..].iter().cloned());

            let sec2_stmt = Statement::ExpressionStatement {
                expression: Expression::FunctionCall {
                    callee: callee.clone(),
                    args: sec2_args,
                    named_args: named_args.clone(),
                    loc: loc.clone(),
                },
                loc: stmt_loc.clone(),
            };
            // Recursively desugar Section 2 in case more sections were swallowed.
            desugar_statement_into(&sec2_stmt, out);
            return;
        }

        // Single section where args[1] had empty struct braces consumed
        if let Expression::MethodCall {
            object,
            method,
            named_args: Some(na),
            loc: mc_loc,
            ..
        } = &args[1]
            && na.is_empty()
        {
            let cleaned_dur = Expression::MemberAccess {
                object: object.clone(),
                property: method.clone(),
                loc: mc_loc.clone(),
            };
            let mut new_args = args.clone();
            new_args[1] = cleaned_dur;
            if new_args.len() == 2 {
                new_args.push(Expression::Block {
                    statements: Vec::new(),
                    loc: loc.clone(),
                });
            }
            out.push(Statement::ExpressionStatement {
                expression: Expression::FunctionCall {
                    callee: callee.clone(),
                    args: new_args,
                    named_args: named_args.clone(),
                    loc: loc.clone(),
                },
                loc: stmt_loc.clone(),
            });
            return;
        }
    }

    out.push(stmt.clone());
}

fn desugar_pattern_transforms_in_stmt(stmt: Statement) -> Statement {
    match stmt {
        Statement::Declaration {
            kind,
            name,
            module_type,
            init,
            config,
            loc,
        } => Statement::Declaration {
            kind,
            name,
            module_type,
            init: init.map(desugar_pattern_transforms_in_expr),
            config: config.map(|cfg| {
                cfg.into_iter()
                    .map(|(k, v)| (k, desugar_pattern_transforms_in_expr(v)))
                    .collect()
            }),
            loc,
        },
        Statement::FunctionDef {
            name,
            params,
            body,
            loc,
        } => Statement::FunctionDef {
            name,
            params,
            body: body
                .into_iter()
                .map(desugar_pattern_transforms_in_stmt)
                .collect(),
            loc,
        },
        Statement::Assignment { target, value, loc } => Statement::Assignment {
            target: desugar_pattern_transforms_in_expr(target),
            value: desugar_pattern_transforms_in_expr(value),
            loc,
        },
        Statement::PipeStatement {
            source,
            operator,
            destination,
            chain,
            loc,
        } => Statement::PipeStatement {
            source: desugar_pattern_transforms_in_expr(source),
            operator,
            destination: desugar_pattern_transforms_in_expr(destination),
            chain: chain
                .into_iter()
                .map(|hop| PipeHop {
                    source: desugar_pattern_transforms_in_expr(hop.source),
                    operator: hop.operator,
                    destination: desugar_pattern_transforms_in_expr(hop.destination),
                })
                .collect(),
            loc,
        },
        Statement::LoopStatement {
            duration,
            body,
            loc,
        } => Statement::LoopStatement {
            duration: desugar_pattern_transforms_in_expr(duration),
            body: body
                .into_iter()
                .map(desugar_pattern_transforms_in_stmt)
                .collect(),
            loc,
        },
        Statement::SynthDef {
            name,
            params,
            body,
            loc,
        } => Statement::SynthDef {
            name,
            params: params
                .into_iter()
                .map(|(k, opt_v)| (k, opt_v.map(desugar_pattern_transforms_in_expr)))
                .collect(),
            body: body
                .into_iter()
                .map(desugar_pattern_transforms_in_stmt)
                .collect(),
            loc,
        },
        Statement::PresetDef {
            name,
            params,
            body,
            loc,
        } => Statement::PresetDef {
            name,
            params: params
                .into_iter()
                .map(|(k, opt_v)| (k, opt_v.map(desugar_pattern_transforms_in_expr)))
                .collect(),
            body: match body {
                crate::types::PresetBody::Instrument(expr) => {
                    crate::types::PresetBody::Instrument(desugar_pattern_transforms_in_expr(expr))
                }
                crate::types::PresetBody::Fragment(steps) => crate::types::PresetBody::Fragment(
                    steps
                        .into_iter()
                        .map(|step| crate::types::FxStep {
                            method: step.method,
                            args: step
                                .args
                                .into_iter()
                                .map(desugar_pattern_transforms_in_expr)
                                .collect(),
                            named_args: step
                                .named_args
                                .into_iter()
                                .map(|(k, v)| (k, desugar_pattern_transforms_in_expr(v)))
                                .collect(),
                        })
                        .collect(),
                ),
            },
            loc,
        },
        Statement::LegacyMacroDef { name, body, loc } => Statement::LegacyMacroDef {
            name,
            body: match body {
                crate::types::MacroBody::Transform(expr) => {
                    crate::types::MacroBody::Transform(desugar_pattern_transforms_in_expr(expr))
                }
                crate::types::MacroBody::Block(stmts) => crate::types::MacroBody::Block(
                    stmts
                        .into_iter()
                        .map(desugar_pattern_transforms_in_stmt)
                        .collect(),
                ),
            },
            loc,
        },
        Statement::MacroDef(mut macro_def) => {
            macro_def.initial_value = desugar_pattern_transforms_in_expr(macro_def.initial_value);
            for t in &mut macro_def.targets {
                t.min = desugar_pattern_transforms_in_expr(t.min.clone());
                t.max = desugar_pattern_transforms_in_expr(t.max.clone());
            }
            Statement::MacroDef(macro_def)
        }
        Statement::ExpressionStatement { expression, loc } => Statement::ExpressionStatement {
            expression: desugar_pattern_transforms_in_expr(expression),
            loc,
        },
        Statement::Return { value, loc } => Statement::Return {
            value: value.map(desugar_pattern_transforms_in_expr),
            loc,
        },
        Statement::ModuleDef { name, body, loc } => Statement::ModuleDef {
            name,
            body: body
                .into_iter()
                .map(desugar_pattern_transforms_in_stmt)
                .collect(),
            loc,
        },
        Statement::TestBlock { name, body, loc } => Statement::TestBlock {
            name,
            body: body
                .into_iter()
                .map(desugar_pattern_transforms_in_stmt)
                .collect(),
            loc,
        },
        other => other,
    }
}

fn desugar_pattern_transforms_in_expr(expr: Expression) -> Expression {
    match expr {
        Expression::MemberAccess {
            object,
            property,
            loc,
        } => Expression::MemberAccess {
            object: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*object)),
            property,
            loc,
        },
        Expression::ArrayLiteral { elements, loc } => Expression::ArrayLiteral {
            elements: elements
                .into_iter()
                .map(desugar_pattern_transforms_in_expr)
                .collect(),
            loc,
        },
        Expression::ObjectLiteral { properties, loc } => Expression::ObjectLiteral {
            properties: properties
                .into_iter()
                .map(|(k, v)| (k, desugar_pattern_transforms_in_expr(v)))
                .collect(),
            loc,
        },
        Expression::BinaryExpression {
            operator,
            left,
            right,
            loc,
        } => Expression::BinaryExpression {
            operator,
            left: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*left)),
            right: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*right)),
            loc,
        },
        Expression::UnaryExpression {
            operator,
            argument,
            loc,
        } => Expression::UnaryExpression {
            operator,
            argument: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*argument)),
            loc,
        },
        Expression::FunctionCall {
            callee,
            args,
            named_args,
            loc,
        } => Expression::FunctionCall {
            callee,
            args: args
                .into_iter()
                .map(desugar_pattern_transforms_in_expr)
                .collect(),
            named_args: named_args.map(|na| {
                na.into_iter()
                    .map(|(k, v)| (k, desugar_pattern_transforms_in_expr(v)))
                    .collect()
            }),
            loc,
        },
        Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            loc,
        } => {
            let desugared_object = desugar_pattern_transforms_in_expr(*object);
            let desugared_args: Vec<Expression> = args
                .into_iter()
                .map(desugar_pattern_transforms_in_expr)
                .collect();
            let desugared_named_args: Option<HashMap<String, Expression>> = named_args.map(|na| {
                na.into_iter()
                    .map(|(k, v)| (k, desugar_pattern_transforms_in_expr(v)))
                    .collect()
            });

            let is_cluster = !matches!(desugared_object, Expression::ArrayLiteral { .. });
            match method.as_str() {
                "drop2" | "inv" | "spread" => {
                    if let Some(notes) = extract_chord_notes_from_expr(&desugared_object) {
                        apply_chord_transform(
                            &notes,
                            method.as_str(),
                            &desugared_args,
                            is_cluster,
                            &loc,
                        )
                    } else {
                        Expression::MethodCall {
                            object: alloc::boxed::Box::new(desugared_object),
                            method,
                            args: desugared_args,
                            named_args: desugared_named_args,
                            loc,
                        }
                    }
                }
                "gate" => apply_gate_transform(
                    desugared_object,
                    &desugared_args,
                    desugared_named_args,
                    &loc,
                ),
                "map_velocity" => apply_map_velocity_transform(
                    desugared_object,
                    &desugared_args,
                    desugared_named_args,
                    &loc,
                ),
                _ => Expression::MethodCall {
                    object: alloc::boxed::Box::new(desugared_object),
                    method,
                    args: desugared_args,
                    named_args: desugared_named_args,
                    loc,
                },
            }
        }
        Expression::Block { statements, loc } => Expression::Block {
            statements: Evaluator::merge_harmony_repeat_suffix(
                statements
                    .into_iter()
                    .map(desugar_pattern_transforms_in_stmt)
                    .collect(),
            ),
            loc,
        },
        Expression::Lambda { params, body, loc } => Expression::Lambda {
            params,
            body: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*body)),
            loc,
        },
        Expression::Choose {
            choices,
            weights,
            loc,
        } => Expression::Choose {
            choices: choices
                .into_iter()
                .map(desugar_pattern_transforms_in_expr)
                .collect(),
            weights: weights.map(|w| {
                w.into_iter()
                    .map(desugar_pattern_transforms_in_expr)
                    .collect()
            }),
            loc,
        },
        Expression::Rand { min, max, loc } => Expression::Rand {
            min: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*min)),
            max: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*max)),
            loc,
        },
        Expression::Probabilistic {
            expr,
            probability,
            loc,
        } => Expression::Probabilistic {
            expr: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*expr)),
            probability,
            loc,
        },
        Expression::ParamLock {
            target,
            params,
            loc,
        } => {
            let desugared_target = match *target {
                Expression::Identifier {
                    ref name,
                    loc: ref id_loc,
                } if crate::theory::is_chord_symbol(name.as_str()) => Expression::StringLiteral {
                    value: name.to_string(),
                    loc: id_loc.clone(),
                },
                other => desugar_pattern_transforms_in_expr(other),
            };
            Expression::ParamLock {
                target: alloc::boxed::Box::new(desugared_target),
                params: params
                    .into_iter()
                    .map(|(k, v)| (k, desugar_pattern_transforms_in_expr(v)))
                    .collect(),
                loc,
            }
        }
        Expression::Sweep {
            from,
            to,
            dur,
            curve,
            loc,
        } => Expression::Sweep {
            from: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*from)),
            to: alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*to)),
            dur: dur.map(|d| alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*d))),
            curve: curve.map(|c| alloc::boxed::Box::new(desugar_pattern_transforms_in_expr(*c))),
            loc,
        },
        other => other,
    }
}
