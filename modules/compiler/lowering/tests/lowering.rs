//! Lowering behavior observed through public HIR inputs and MIR outputs.
#[path = "common/support.rs"]
mod common;
#[path = "common/hir.rs"]
mod hir;
use common::*;
use folio_hir::{
    BinaryOperator, ExpressionKind, MemberFact, MemberKind, MemberNamespace, ParameterDefault,
    ParameterFact, Place, Statement, Symbol, Type,
};
use folio_lowering::lower_script;
use folio_mir::{BinaryOp, Local, Op, Value};
use folio_profiles::TargetProfile;
use hir::*;

#[test]
fn evaluates_named_arguments_in_source_order_then_places_them_in_parameter_order() {
    let mut body = TestBody::default();
    let first = body.method("Tick", Type::Int, vec![], &[]);
    let second = body.method("Tick", Type::Int, vec![], &[]);
    let result = body.method(
        "Combine",
        Type::Int,
        vec![
            argument(first, 1, Some("b")),
            argument(second, 0, Some("a")),
        ],
        &[(Type::Int, None), (Type::Int, None)],
    );
    let mut source = body.returns(result);
    source
        .members
        .extend([callable("Tick", Type::Int, true), combine()]);
    let (value, machine) = Machine::run(&lower(&source));
    assert_eq!(value, Value::Int(21));
    assert_eq!(machine.ticks, 2);
}

#[test]
fn passes_stable_call_values_without_copy_instructions() {
    let mut body = TestBody::default();
    let first = body.literal(Type::Int, 3);
    let second = body.literal(Type::Int, 2);
    let result = body.method(
        "Combine",
        Type::Int,
        vec![argument(first, 0, None), argument(second, 1, None)],
        &[(Type::Int, None), (Type::Int, None)],
    );
    let mut source = body.returns(result);
    source.members.push(combine());
    let lowered = lower(&source);
    let function = &lowered.functions[0];
    assert!(
        !function
            .instructions
            .iter()
            .any(|item| matches!(item.op, Op::Assign(_, _)))
    );
    assert_eq!(Machine::run(&lowered).0, Value::Int(32));
}

#[test]
fn consumes_generated_binary_operands_without_extra_copies() {
    let mut body = TestBody::default();
    let left = body.method("Tick", Type::Int, vec![], &[]);
    let right = body.method("Tick", Type::Int, vec![], &[]);
    let sum = body.expr(
        Type::Int,
        ExpressionKind::Binary {
            operator: BinaryOperator::Add,
            left,
            right,
        },
    );
    let mut source = body.returns(sum);
    source.members.push(callable("Tick", Type::Int, true));
    let lowered = lower(&source);
    assert_eq!(Machine::run(&lowered).0, Value::Int(3));
    assert!(
        !lowered.functions[0]
            .instructions
            .iter()
            .any(|item| matches!(item.op, Op::Assign(_, _)))
    );
}

#[test]
fn captures_a_field_before_a_later_argument_mutates_it() {
    let mut body = TestBody::default();
    let first = body.field("x", Type::Int);
    let second = body.method("SetX", Type::Int, vec![], &[]);
    let result = body.method(
        "Combine",
        Type::Int,
        vec![argument(first, 0, None), argument(second, 1, None)],
        &[(Type::Int, None), (Type::Int, None)],
    );
    let mut source = body.returns(result);
    with_field(&mut source);
    source.members.push(combine());
    let lowered = lower(&source);
    assert_eq!(Machine::run(&lowered).0, Value::Int(35));
    assert!(
        lowered.functions[0]
            .instructions
            .iter()
            .any(|item| matches!(&item.op, Op::Assign(_, Value::Identifier(name)) if name == "x"))
    );
}

#[test]
fn omits_unreachable_return_after_both_branches_return() {
    let mut body = TestBody::default();
    let condition = body.literal(Type::Bool, true);
    let first = body.literal(Type::Int, 1);
    let second = body.literal(Type::Int, 2);
    let then_return = body.nodes.push_stmt(Statement::Return {
        span: at(),
        value: Some(first),
    });
    let else_return = body.nodes.push_stmt(Statement::Return {
        span: at(),
        value: Some(second),
    });
    let source = body.program(
        vec![Statement::If {
            span: at(),
            condition,
            then_branch: vec![then_return],
            else_if: vec![],
            else_branch: vec![else_return],
        }],
        Type::Int,
    );
    let lowered = lower(&source);
    assert_eq!(
        lowered.functions[0]
            .instructions
            .iter()
            .filter(|item| matches!(item.op, Op::Return(_)))
            .count(),
        2
    );
    assert_eq!(Machine::run(&lowered).0, Value::Int(1));
}

#[test]
fn supplies_declared_default_without_evaluating_another_expression() {
    let mut body = TestBody::default();
    let first = body.literal(Type::Int, 3);
    let result = body.method(
        "Combine",
        Type::Int,
        vec![argument(first, 0, None)],
        &[(Type::Int, None), (Type::Int, Some("2"))],
    );
    let mut source = body.returns(result);
    source.members.push(combine());
    let (value, machine) = Machine::run(&lower(&source));
    assert_eq!(value, Value::Int(32));
    assert_eq!(machine.ticks, 0);
}

#[test]
fn supplies_compatibility_default_at_the_omitted_call_slot() {
    let mut body = TestBody::default();
    let second = body.literal(Type::Int, 2);
    let result = body.method(
        "Combine",
        Type::Int,
        vec![argument(second, 1, Some("b"))],
        &[(Type::Int, Some("0")), (Type::Int, None)],
    );
    let mut source = body.returns(result);
    source.members.push(combine());
    let (value, machine) = Machine::run(&lower(&source));
    assert_eq!(value, Value::Int(2));
    assert_eq!(machine.ticks, 0);
}

#[test]
fn string_addition_casts_numeric_operand_before_concat() {
    for (left_type, left_text, right_type, right_text) in [
        (Type::String, "\"n=\"", Type::Int, "7"),
        (Type::Float, "1.5", Type::String, "\"x\""),
    ] {
        let mut body = TestBody::default();
        let left = body.literal(left_type, left_text);
        let right = body.literal(right_type, right_text);
        for operand in [left, right] {
            if matches!(body.nodes[operand].ty, Type::Int | Type::Float) {
                body.nodes[operand].conversion = Some(Type::String);
            }
        }
        let concat = body.expr(
            Type::String,
            ExpressionKind::Binary {
                operator: BinaryOperator::Add,
                left,
                right,
            },
        );
        let source = body.returns(concat);
        let lowered = lower(&source);
        let instructions = &lowered
            .functions
            .iter()
            .find(|item| item.name == "Use")
            .unwrap()
            .instructions;
        let cast = instructions
            .iter()
            .position(|item| matches!(item.op, Op::Cast(_, _)))
            .unwrap();
        let concat = instructions
            .iter()
            .position(|item| {
                matches!(
                    item.op,
                    Op::Binary {
                        operator: BinaryOp::AddString,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(cast < concat);
    }
}

#[test]
fn short_circuit_preserves_result_and_skips_only_the_unselected_rhs() {
    for (operator, left, expected, calls) in [
        (BinaryOperator::And, false, false, 0),
        (BinaryOperator::Or, true, true, 0),
        (BinaryOperator::Or, false, true, 1),
    ] {
        let mut body = TestBody::default();
        let left = body.literal(Type::Bool, left);
        let right = body.method("Mark", Type::Bool, vec![], &[]);
        let result = body.expr(
            Type::Bool,
            ExpressionKind::Binary {
                operator,
                left,
                right,
            },
        );
        let mut source = body.returns(result);
        source.members.push(callable("Mark", Type::Bool, true));
        let (value, machine) = Machine::run(&lower(&source));
        assert_eq!(value, Value::Bool(expected));
        assert_eq!(machine.ticks, calls);
    }
}

#[test]
fn truthy_condition_casts_before_branching() {
    let mut body = TestBody::default();
    let condition = body.literal(Type::Int, 1);
    body.nodes[condition].conversion = Some(Type::Bool);
    let yes = body.literal(Type::Bool, true);
    let no = body.literal(Type::Bool, false);
    let then_return = body.nodes.push_stmt(Statement::Return {
        span: at(),
        value: Some(yes),
    });
    let source = body.program(
        vec![
            Statement::If {
                span: at(),
                condition,
                then_branch: vec![then_return],
                else_if: vec![],
                else_branch: vec![],
            },
            Statement::Return {
                span: at(),
                value: Some(no),
            },
        ],
        Type::Bool,
    );
    let lowered = lower(&source);
    let instructions = &lowered
        .functions
        .iter()
        .find(|item| item.name == "Use")
        .unwrap()
        .instructions;
    assert!(
        instructions
            .windows(2)
            .any(|pair| matches!(pair[0].op, Op::Cast(_, Value::Int(1)))
                && matches!(pair[1].op, Op::JumpIf { .. }))
    );
}

#[test]
fn preserves_left_value_before_a_rhs_call_changes_its_storage() {
    let mut body = TestBody::default();
    let left = body.field("x", Type::Int);
    let right = body.method("SetX", Type::Int, vec![], &[]);
    let sum = body.expr(
        Type::Int,
        ExpressionKind::Binary {
            operator: BinaryOperator::Add,
            left,
            right,
        },
    );
    let mut source = body.returns(sum);
    with_field(&mut source);
    let (value, machine) = Machine::run(&lower(&source));
    assert_eq!(value, Value::Int(8));
    assert_eq!(machine.slots["x"], Value::Int(9));
}

#[test]
fn compound_assignment_uses_old_value_before_rhs_side_effect() {
    let mut body = TestBody::default();
    let target = body.field("x", Type::Int);
    let value = body.method("SetX", Type::Int, vec![], &[]);
    let result = body.field("x", Type::Int);
    let mut source = body.program(
        vec![
            Statement::Assignment {
                span: at(),
                target,
                value,
                compound: Some(BinaryOperator::Add),
            },
            Statement::Return {
                span: at(),
                value: Some(result),
            },
        ],
        Type::Int,
    );
    with_field(&mut source);
    let (value, _) = Machine::run(&lower(&source));
    assert_eq!(value, Value::Int(8));
}

#[test]
fn string_compound_assignment_casts_numeric_rhs() {
    let mut body = TestBody::default();
    let target = body.field("label", Type::String);
    let value = body.literal(Type::Int, 7);
    body.nodes[value].conversion = Some(Type::String);
    let result = body.field("label", Type::String);
    let mut source = body.program(
        vec![
            Statement::Assignment {
                span: at(),
                target,
                value,
                compound: Some(BinaryOperator::Add),
            },
            Statement::Return {
                span: at(),
                value: Some(result),
            },
        ],
        Type::String,
    );
    source.members.push(MemberFact {
        symbol: symbol(MemberNamespace::Variable, "label"),
        kind: MemberKind::Variable,
        ty: Type::String,
        parameters: vec![],
        flags: vec![],
        initial_literal: Some("\"n=\"".into()),
        span: at(),
    });
    let lowered = lower(&source);
    let instructions = &lowered
        .functions
        .iter()
        .find(|item| item.name == "Use")
        .unwrap()
        .instructions;
    let cast = instructions
        .iter()
        .position(|item| matches!(item.op, Op::Cast(_, _)))
        .unwrap();
    let concat = instructions
        .iter()
        .position(|item| {
            matches!(
                item.op,
                Op::Binary {
                    operator: BinaryOp::AddString,
                    ..
                }
            )
        })
        .unwrap();
    assert!(cast < concat);
}

#[test]
fn inequality_inverts_comparison() {
    for (right, expected) in [(4, false), (5, true)] {
        let mut body = TestBody::default();
        let left = body.literal(Type::Int, 4);
        let right = body.literal(Type::Int, right);
        let comparison = body.expr(
            Type::Bool,
            ExpressionKind::Binary {
                operator: BinaryOperator::NotEqual,
                left,
                right,
            },
        );
        let source = body.returns(comparison);
        assert_eq!(Machine::run(&lower(&source)).0, Value::Bool(expected));
    }
}

#[test]
fn rejects_array_allocation_outside_skyrim_contract_at_original_use() {
    for size in [0, 129] {
        let mut body = TestBody::default();
        let length = body.literal(Type::Int, size);
        let array = body.expr(
            Type::Array(Box::new(Type::Int)),
            ExpressionKind::NewArray {
                element_type: Type::Int,
                length,
            },
        );
        let source = body.returns(array);
        assert!(
            lower_script(&source, TargetProfile::skyrim_se(), &[])
                .unwrap_err()
                .iter()
                .any(|issue| issue.code == "target.array-size" && issue.primary == Some(at()))
        );
    }
    let mut body = TestBody::default();
    let length = body.bound(
        "size",
        Type::Int,
        ExpressionKind::Place(Place::Frame),
        Symbol::Parameter {
            owner: Box::new(symbol(MemberNamespace::Callable, "Use")),
            name: "size".into(),
        },
    );
    let array = body.expr(
        Type::Array(Box::new(Type::Int)),
        ExpressionKind::NewArray {
            element_type: Type::Int,
            length,
        },
    );
    let mut source = body.returns(array);
    source.members[0].parameters.push(ParameterFact {
        name: "size".into(),
        ty: Type::Int,
        default: ParameterDefault::Required,
        span: at(),
    });
    assert!(
        lower_script(&source, TargetProfile::skyrim_se(), &[])
            .unwrap_err()
            .iter()
            .any(|issue| issue.code == "target.array-size" && issue.primary == Some(at()))
    );
}

#[test]
fn rejects_nonvoid_fallthrough_and_incompatible_state_abi() {
    let source = TestBody::default().program(vec![], Type::Int);
    assert!(
        lower_script(&source, TargetProfile::skyrim_se(), &[])
            .unwrap_err()
            .iter()
            .any(|issue| issue.code == "target.missing-return")
    );

    let mut body = TestBody::default();
    let one = body.literal(Type::Int, 1);
    let mut source = body.returns(one);
    source.states.push(folio_hir::StateFact {
        name: "Ready".into(),
        auto: false,
        span: at(),
    });
    let mut event = callable("OnBeginState", Type::Void, false);
    event.symbol = Symbol::StateMember {
        script: SCRIPT.into(),
        state: "Ready".into(),
        name: "OnBeginState".into(),
    };
    event.kind = MemberKind::Function {
        event: true,
        global: false,
        native: false,
    };
    event.parameters.push(ParameterFact {
        name: "oldState".into(),
        ty: Type::String,
        default: ParameterDefault::Required,
        span: at(),
    });
    TestBody::default().define(&mut source, event, vec![]);
    assert!(
        lower_script(&source, TargetProfile::skyrim_se(), &[])
            .unwrap_err()
            .iter()
            .any(|issue| issue.code == "target.state-event-signature")
    );

    let mut body = TestBody::default();
    let one = body.literal(Type::Int, 1);
    let mut source = body.returns(one);
    source.states.push(folio_hir::StateFact {
        name: "Ready".into(),
        auto: false,
        span: at(),
    });
    let mut variant = callable("Use", Type::Bool, false);
    variant.symbol = Symbol::StateMember {
        script: SCRIPT.into(),
        state: "Ready".into(),
        name: "Use".into(),
    };
    let mut body = TestBody::default();
    let yes = body.literal(Type::Bool, true);
    body.define(
        &mut source,
        variant,
        vec![Statement::Return {
            span: at(),
            value: Some(yes),
        }],
    );
    assert!(
        lower_script(&source, TargetProfile::skyrim_se(), &[])
            .unwrap_err()
            .iter()
            .any(|issue| issue.code == "target.override-signature")
    );
}

#[test]
fn accessor_parameters_belong_to_their_property_only() {
    let mut source = TestBody::default().program(vec![], Type::Void);
    for (property, ty, parameter_name) in [
        ("First", Type::Int, "firstValue"),
        ("Second", Type::String, "secondValue"),
    ] {
        source.members.push(MemberFact {
            symbol: symbol(MemberNamespace::Property, property),
            kind: MemberKind::Property {
                auto: false,
                read_only: false,
            },
            ty: ty.clone(),
            parameters: vec![],
            flags: vec![],
            initial_literal: None,
            span: at(),
        });
        let accessor = Symbol::PropertyAccessor {
            script: SCRIPT.into(),
            property: property.into(),
            name: "Set".into(),
        };
        let parameter = ParameterFact {
            name: parameter_name.into(),
            ty: ty.clone(),
            default: ParameterDefault::Required,
            span: at(),
        };
        source.declarations.push(folio_hir::DeclarationFact {
            symbol: Symbol::Parameter {
                owner: Box::new(accessor.clone()),
                name: parameter_name.into(),
            },
            ty,
            span: at(),
        });
        let mut setter = callable("Set", Type::Void, false);
        setter.symbol = accessor;
        setter.parameters.push(parameter);
        TestBody::default().define(&mut source, setter, vec![]);
    }
    let mir = lower_script(&source, TargetProfile::skyrim_se(), &[]).unwrap();
    let first = mir
        .properties
        .iter()
        .find(|property| property.name == "First")
        .unwrap()
        .setter
        .as_ref()
        .unwrap();
    let second = mir
        .properties
        .iter()
        .find(|property| property.name == "Second")
        .unwrap()
        .setter
        .as_ref()
        .unwrap();
    assert_eq!(
        first.parameters,
        vec![Local {
            name: "firstValue".into(),
            ty: "Int".into()
        }]
    );
    assert_eq!(
        second.parameters,
        vec![Local {
            name: "secondValue".into(),
            ty: "String".into()
        }]
    );
}
