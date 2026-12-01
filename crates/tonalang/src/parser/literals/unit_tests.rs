//! Parser literal and expression unit tests.

use crate::{
    lexer::{Lexer, LogicalOperator},
    parser::{Parser, parse_script},
    types::{DiagnosticCode, Expression, Statement},
};

#[test]
fn test_normalize_velocity_and_probability_literals() {
    let tokens = Lexer::new("kick [x@0.8 o?0.5 _ x]")
        .tokenize()
        .expect("lex");
    let mut parser = Parser::new(tokens);
    let prog = parser.parse();
    assert_eq!(prog.body.len(), 1);
    assert!(parser.diagnostics.is_empty(), "expected empty");

    let legacy_tokens = Lexer::new("kick [x@80% o?50% _ x]")
        .tokenize()
        .expect("lex");
    let mut legacy_parser = Parser::new(legacy_tokens);
    let legacy_prog = legacy_parser.parse();
    assert_eq!(legacy_prog.body.len(), 1);
    assert!(
        legacy_parser
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::RemovedSpelling))
    );
}

#[test]
fn test_per_step_param_locks_postfix_order_invariance() {
    for src in [
        "lead [C3:2@0.9(cutoff: 300hz) _]",
        "lead [C3(cutoff: 300hz)@0.9:2 _]",
        "lead [C3:2@0.9?0.75(cutoff: 300hz) _]",
    ] {
        let prog = parse_script(src).expect("valid param-locked step syntax");
        assert_eq!(prog.body.len(), 1);
    }
}

#[test]
fn test_parse_drums_block_expands_voices() {
    let src = "drums { kick punch: 0.95; hat_c #hat_closed, decay: 45ms }";
    let tokens = Lexer::new(src).tokenize().expect("lexing succeeded");
    let mut parser = Parser::new(tokens);
    let prog = parser.parse();
    assert_eq!(prog.body.len(), 2);
    assert!(matches!(&prog.body[0], Statement::Declaration { name, .. } if name == "kick"));
    assert!(matches!(&prog.body[1], Statement::Declaration { name, .. } if name == "hat_c"));
}

fn parse_single_expression(src: &str) -> Expression {
    let tokens = Lexer::new(src).tokenize().expect("lexing succeeded");
    let mut parser = Parser::new(tokens);
    let prog = parser.parse();
    assert!(parser.diagnostics.is_empty(), "{:?}", parser.diagnostics);
    match prog.body.into_iter().next() {
        Some(Statement::ExpressionStatement { expression, .. }) => expression,
        other => panic!("expected an expression statement, got {other:?}"),
    }
}

fn first_call_arg(expr: Expression) -> Expression {
    match expr {
        Expression::FunctionCall { mut args, .. } => args.remove(0),
        other => panic!("expected a call, got {other:?}"),
    }
}

#[test]
fn logical_operators_bind_looser_than_comparisons() {
    let arg = first_call_arg(parse_single_expression("f(x > 0 && y < 1 || z == 2)"));
    let Expression::BinaryExpression { operator, left, .. } = arg else {
        panic!("expected `||` at the root");
    };
    assert_eq!(operator, LogicalOperator::Or.symbol());
    assert!(matches!(
        *left,
        Expression::BinaryExpression { ref operator, .. } if operator == LogicalOperator::And.symbol()
    ));
}

#[test]
fn lambda_params_accept_note_spelled_names() {
    let arg = first_call_arg(parse_single_expression("f((i, a) => a + i)"));
    let Expression::Lambda { params, .. } = arg else {
        panic!("expected a lambda");
    };
    assert_eq!(params, ["i", "a"]);
}

#[test]
fn lambda_param_lists_reject_non_names() {
    let tokens = Lexer::new("f((i, 2) => i)")
        .tokenize()
        .expect("lexing succeeded");
    let mut parser = Parser::new(tokens);
    parser.parse();
    assert!(
        parser
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Lambda parameter must be a plain name")),
        "{:?}",
        parser.diagnostics
    );
}

#[test]
fn block_bodied_lambda_parses_statements() {
    let arg = first_call_arg(parse_single_expression(
        "f((i, acc) => { let y = i * 2.0\n acc + y })",
    ));
    let Expression::Lambda { body, .. } = arg else {
        panic!("expected a lambda");
    };
    let Expression::Block { statements, .. } = *body else {
        panic!("expected a block body");
    };
    assert_eq!(statements.len(), 2);
}

#[test]
fn lambda_returning_object_literal_stays_object() {
    let arg = first_call_arg(parse_single_expression("f(x => { gain: x })"));
    let Expression::Lambda { body, .. } = arg else {
        panic!("expected a lambda");
    };
    assert!(matches!(*body, Expression::ObjectLiteral { .. }));
}
