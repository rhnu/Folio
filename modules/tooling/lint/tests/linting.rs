//! Public crate behavior over in-memory inputs.
use std::collections::BTreeMap;

use folio_diagnostics::Severity;
use folio_hir::{
    BinaryOperator, Block, Body, BodyNodes, ExprId, ExpressionFact, ExpressionKind, MemberId,
    Script, Statement, Type,
};
use folio_lint::{LintConfig, PREFER_TRUTHY_NONE_CHECK, lint_script};
use folio_source::{FileId, SourceSpan, TextRange};

fn at(start: usize) -> SourceSpan {
    SourceSpan {
        file: FileId(3),
        range: TextRange {
            start,
            end: start + 5,
        },
    }
}

fn value(ty: Type, kind: ExpressionKind, start: usize) -> ExpressionFact {
    ExpressionFact {
        span: at(start),
        ty,
        binding: None,
        conversion: None,
        kind,
    }
}

fn comparison(nodes: &mut BodyNodes, ty: Type, reversed: bool, start: usize) -> ExprId {
    let reference = nodes.push_expr(value(ty, ExpressionKind::Literal("value".into()), start));
    let none = nodes.push_expr(value(
        Type::None,
        ExpressionKind::Literal("None".into()),
        start + 1,
    ));
    let (left, right) = if reversed {
        (none, reference)
    } else {
        (reference, none)
    };
    nodes.push_expr(value(
        Type::Bool,
        ExpressionKind::Binary {
            operator: BinaryOperator::NotEqual.at(at(start)),
            left,
            right,
        },
        start,
    ))
}

fn script(nodes: BodyNodes, entry: Block) -> Script {
    Script {
        bodies: vec![Body {
            member: MemberId(0),
            nodes,
            entry,
        }],
        ..Default::default()
    }
}

fn conditions(inputs: impl IntoIterator<Item = (Type, bool, usize)>) -> Script {
    let mut nodes = BodyNodes::default();
    let entry = inputs
        .into_iter()
        .map(|(ty, reversed, start)| {
            let condition = comparison(&mut nodes, ty, reversed, start);
            nodes.push_stmt(Statement::If {
                span: at(start),
                condition,
                then_branch: vec![],
                else_if: vec![],
                else_branch: vec![],
            })
        })
        .collect();
    script(nodes, entry)
}

#[test]
fn warns_for_script_reference_on_either_side_of_none() {
    let input = conditions([
        (Type::Script("Actor".into()), false, 10),
        (Type::Script("Actor".into()), true, 30),
        (Type::Array(Box::new(Type::Int)), false, 50),
    ]);
    let diagnostics = lint_script(&input, &LintConfig::default());
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].primary, Some(at(10)));
    assert_eq!(diagnostics[1].primary, Some(at(30)));
    assert!(
        diagnostics
            .iter()
            .all(|item| item.code == PREFER_TRUTHY_NONE_CHECK)
    );
}

#[test]
fn config_disables_or_promotes_only_the_known_rule() {
    let input = conditions([(Type::Script("Actor".into()), false, 10)]);
    let disabled = LintConfig::from_rules(&BTreeMap::from([(
        PREFER_TRUTHY_NONE_CHECK.into(),
        "off".into(),
    )]))
    .unwrap();
    assert_eq!(
        lint_script(&input, &disabled),
        [] as [folio_diagnostics::Diagnostic; 0]
    );
    let promoted = LintConfig::from_rules(&BTreeMap::from([(
        PREFER_TRUTHY_NONE_CHECK.into(),
        "error".into(),
    )]))
    .unwrap();
    assert_eq!(lint_script(&input, &promoted)[0].severity, Severity::Error);
    assert!(LintConfig::from_rules(&BTreeMap::from([("unknown".into(), "off".into())])).is_err());
}

#[test]
fn visits_else_if_and_nested_while_but_skips_invalid_conditions() {
    let mut nodes = BodyNodes::default();
    let valid = comparison(&mut nodes, Type::Script("Actor".into()), false, 20);
    let nested = comparison(&mut nodes, Type::Script("Actor".into()), false, 40);
    let invalid = comparison(&mut nodes, Type::Error, false, 60);
    nodes[invalid].ty = Type::Error;
    let inner = nodes.push_stmt(Statement::While {
        span: at(30),
        condition: nested,
        body: vec![],
    });
    let outer = nodes.push_stmt(Statement::If {
        span: at(0),
        condition: invalid,
        then_branch: vec![],
        else_if: vec![(valid, vec![inner])],
        else_branch: vec![],
    });
    let input = script(nodes, vec![outer]);
    let diagnostics = lint_script(&input, &LintConfig::default());
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].primary, Some(at(20)));
    assert_eq!(diagnostics[1].primary, Some(at(40)));
}
