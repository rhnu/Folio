use folio_hir::{
    BinaryOperator, CallTarget, Dispatch, MemberNamespace, ParameterDefault, Place, StateFact,
    UnaryOperator,
};
use folio_mir::{SlotId, Terminator, Type as MirType};

use super::*;
#[path = "../tests/common/hir.rs"]
mod hir;
#[path = "../tests/common/mir.rs"]
mod mir;
use hir::{TestBody, argument, at as span, callable, name, script, symbol};
use mir::{operations, source_function};

mod capacity;
mod control_flow;
mod integers;
mod member_expressions;

#[test]
fn external_literal_trivia_is_normalized_before_target_values() {
    assert_eq!(
        literal("- ;/ note /; 0x10", &Type::Int),
        Some(Value::Int(-16))
    );
    assert_eq!(literal("- 1.5", &Type::Float), Some(Value::Float(-1.5)));
    assert_eq!(literal(" True ", &Type::Bool), Some(Value::Bool(true)));
    assert_eq!(
        literal(" \"a b\" ", &Type::String),
        Some(Value::String("a b".into()))
    );
}

fn property(read_only: bool) -> MemberFact {
    MemberFact {
        symbol: symbol(MemberNamespace::Property, "Amount"),
        kind: MemberKind::Property {
            auto: true,
            read_only,
        },
        ty: Type::Int,
        parameters: vec![],
        flags: vec![if read_only { "autoreadonly" } else { "auto" }.into()],
        initial_literal: Some("0x10".into()),
        span: span(),
    }
}

fn assert_literal_return(function: &folio_mir::Function, value: Value) {
    let [block] = function.blocks.as_slice() else {
        panic!("expected a direct return in {}", function.name);
    };
    assert_eq!(block.instructions, []);
    assert_eq!(block.terminator, Terminator::Return(value));
}

#[test]
fn conditional_and_custom_flags_route_to_declared_storage_and_property_scopes() {
    let mut member = property(false);
    member.flags.extend([
        "conditional".into(),
        "hidden".into(),
        "Stored".into(),
        "Listed".into(),
    ]);
    let flags = [
        UserFlag {
            name: "Stored".into(),
            bit: Some(7),
            scopes: vec![FlagScope::Variable],
        },
        UserFlag {
            name: "Listed".into(),
            bit: Some(12),
            scopes: vec![FlagScope::Property],
        },
    ];
    let source = script(vec![member]);
    let output = lower_script(&source, TargetProfile::skyrim_se(), &flags).unwrap();
    assert_eq!(output.variables[0].flags, (1 << 1) | (1 << 7));
    assert_eq!(output.properties[0].flags, 1 | (1 << 12));
    assert_eq!(output.variables[0].initial, Value::Int(16));
}

#[test]
fn read_only_property_has_a_literal_getter_without_persistent_storage() {
    let mut source = script(vec![property(true)]);
    let mut body = TestBody::default();
    let read = body.bound(
        "Amount",
        Type::Int,
        ExpressionKind::Place(Place::AutoProperty { read_only: true }),
        symbol(MemberNamespace::Property, "Amount"),
    );
    body.define(
        &mut source,
        callable("Read", Type::Int, false),
        vec![Statement::Return {
            span: span(),
            value: Some(read),
        }],
    );
    let output = lower_script(&source, TargetProfile::skyrim_se(), &[]).unwrap();
    assert_eq!(output.variables, [] as [folio_mir::Variable; 0]);
    assert!(output.properties[0].auto_var.is_none());
    assert_literal_return(
        output.properties[0].getter.as_ref().unwrap(),
        Value::Int(16),
    );
    assert_literal_return(source_function(&output, "Read"), Value::Int(16));
}

#[test]
fn read_only_property_rejects_flags_that_require_absent_storage() {
    for flag in ["conditional", "Stored"] {
        let mut member = property(true);
        member.flags.push(flag.into());
        let flags = [UserFlag {
            name: "Stored".into(),
            bit: Some(7),
            scopes: vec![FlagScope::Variable],
        }];
        assert!(
            lower_script(&script(vec![member]), TargetProfile::skyrim_se(), &flags)
                .unwrap_err()
                .iter()
                .any(|error| error.code == "target.read-only-storage-flag")
        );
    }
    let mut member = property(true);
    member.flags.push("Listed".into());
    let flags = [UserFlag {
        name: "Listed".into(),
        bit: Some(12),
        scopes: vec![FlagScope::Property, FlagScope::Variable],
    }];
    let output = lower_script(&script(vec![member]), TargetProfile::skyrim_se(), &flags).unwrap();
    assert_eq!(output.variables, [] as [folio_mir::Variable; 0]);
    assert_eq!(output.properties[0].flags, 1 << 12);
}

#[test]
fn private_fields_preserve_owners_without_conflicting_with_child_storage() {
    let mut own = property(false);
    own.symbol = symbol(MemberNamespace::Variable, "x");
    own.kind = MemberKind::Variable;
    own.flags.clear();
    let mut source = script(vec![own.clone()]);
    source.parent = Some(name("Base"));
    for owner in ["Base", "Grandparent"] {
        let mut inherited = own.clone();
        inherited.symbol = Symbol::Member {
            namespace: MemberNamespace::Variable,
            script: owner.into(),
            name: "x".into(),
        };
        source.external_members.push(inherited);
    }
    let output = lower_script(&source, TargetProfile::skyrim_se(), &[]).unwrap();
    assert_eq!(output.variables.len(), 1);
    assert_eq!(output.external_slots.len(), 2);
    assert_eq!(output.external_slots[0].owner, "Base");
    assert_eq!(output.external_slots[1].owner, "Grandparent");
}

#[test]
fn state_capacity_counts_the_empty_state() {
    let mut source = script(vec![]);
    source.states = (0..127)
        .map(|index| StateFact {
            name: format!("S{index}"),
            auto: false,
            span: span(),
        })
        .collect();
    assert!(lower_script(&source, TargetProfile::skyrim_se(), &[]).is_ok());
    source.states.push(StateFact {
        name: "TooMany".into(),
        auto: false,
        span: span(),
    });
    assert!(
        lower_script(&source, TargetProfile::skyrim_se(), &[])
            .unwrap_err()
            .iter()
            .any(|error| error.code == "target.state-capacity")
    );
}

#[test]
fn integer_decoder_is_used_for_literals_and_signed_decimal_minimum() {
    assert_eq!(literal("0x10", &Type::Int), Some(Value::Int(16)));
    assert_eq!(
        literal("-2147483648", &Type::Int),
        Some(Value::Int(i32::MIN))
    );
    assert_eq!(literal("0xffffffff", &Type::Int), Some(Value::Int(-1)));
    assert_eq!(literal("0x10", &Type::Float), Some(Value::Float(16.0)));
}

#[test]
fn sibling_local_identities_have_independent_slots_and_uninitialized_loop_locals_are_not_reset() {
    let declaration = |identity| folio_hir::DeclarationFact {
        symbol: Symbol::Local {
            owner: Box::new(symbol(MemberNamespace::Callable, "Use")),
            name: "x".into(),
            identity,
        },
        ty: Type::Int,
        span: span(),
    };
    let mut body = TestBody::default();
    let first = body.literal(Type::Int, 1);
    let second = body.literal(Type::Int, 2);
    let then_local = body.nodes.push_stmt(Statement::Variable {
        declaration: declaration(1),
        value: Some(first),
    });
    let else_local = body.nodes.push_stmt(Statement::Variable {
        declaration: declaration(2),
        value: Some(second),
    });
    let loop_local = body.nodes.push_stmt(Statement::Variable {
        declaration: declaration(3),
        value: None,
    });
    let branch = body.literal(Type::Bool, false);
    let repeat = body.literal(Type::Bool, false);
    let input = body.program(
        vec![
            Statement::If {
                span: span(),
                condition: branch,
                then_branch: vec![then_local],
                else_if: vec![],
                else_branch: vec![else_local],
            },
            Statement::While {
                span: span(),
                condition: repeat,
                body: vec![loop_local],
            },
        ],
        Type::Void,
    );
    let output = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap();
    let function = source_function(&output, "Use");
    assert_eq!(function.locals.len(), 3);
    let writes = operations(function)
        .filter_map(|op| match op {
            Op::Assign(destination, _) => Some(*destination),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(writes.len(), 2);
    assert_ne!(writes[0], writes[1]);
    let Terminator::Branch {
        when_true,
        when_false,
        ..
    } = &function.blocks[0].terminator
    else {
        panic!("expected both sibling scopes to branch from the entry block");
    };
    for (branch, expected) in [(when_true, 1), (when_false, 2)] {
        assert!(function.blocks[branch.0].instructions.iter().any(|item| {
            matches!(&item.op, Op::Assign(SlotId::Local(_), Value::Int(value)) if *value == expected)
        }));
    }
    assert!(!writes.contains(&SlotId::Local(2)));
}

#[test]
fn legal_parent_call_remains_callparent_and_parent_values_are_rejected() {
    let parent = |body: &mut TestBody| {
        body.bound(
            "Parent",
            Type::Script("Base".into()),
            ExpressionKind::Reference(name("Parent")),
            Symbol::ParentReceiver {
                script: "Base".into(),
            },
        )
    };
    let mut body = TestBody::default();
    let owner = parent(&mut body);
    let mut inherited = callable("F", Type::Void, true);
    inherited.symbol = Symbol::Member {
        namespace: MemberNamespace::Callable,
        script: "Base".into(),
        name: "F".into(),
    };
    let callee = body.bound(
        "F",
        Type::Void,
        ExpressionKind::Member {
            owner,
            name: name("F"),
        },
        inherited.symbol.clone(),
    );
    let call = body.expr(
        Type::Void,
        ExpressionKind::Call {
            callee,
            target: Some(CallTarget {
                name: "F".into(),
                dispatch: Dispatch::Parent,
                parameters: vec![],
            }),
            arguments: vec![],
            parameter_defaults: vec![],
        },
    );
    let mut input = body.program(vec![Statement::Expression(call)], Type::Void);
    input.parent = Some(name("Base"));
    input.external_members.push(inherited);
    let output = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap();
    assert!(
        matches!(&source_function(&output, "Use").blocks[0].instructions[0].op, Op::CallParent { name, .. } if name == "F")
    );
    let mut body = TestBody::default();
    let owner = parent(&mut body);
    let mut invalid = body.program(vec![Statement::Expression(owner)], Type::Void);
    invalid.parent = Some(name("Base"));
    assert!(
        lower_script(&invalid, TargetProfile::skyrim_se(), &[])
            .unwrap_err()
            .iter()
            .any(|error| error.code == "lowering.parent-value")
    );
}

#[test]
fn hexadecimal_defaults_arrays_and_signed_minimum_share_the_literal_decoder() {
    let mut body = TestBody::default();
    let length = body.literal(Type::Int, "0x10");
    let constructor = body.expr(
        Type::Array(Box::new(Type::Int)),
        ExpressionKind::NewArray {
            element_type: Type::Int,
            length,
        },
    );
    let operand = body.literal(Type::Int, "2147483648");
    let minimum = body.expr(
        Type::Int,
        ExpressionKind::Unary {
            operator: UnaryOperator::Negative,
            operand,
        },
    );
    let call = body.method(
        "WithDefault",
        Type::Void,
        vec![],
        &[(Type::Int, Some("0x10"))],
    );
    let mut input = body.program(
        vec![
            Statement::Expression(constructor),
            Statement::Expression(minimum),
            Statement::Expression(call),
        ],
        Type::Void,
    );
    let mut member = callable("WithDefault", Type::Void, true);
    member.parameters.push(folio_hir::ParameterFact {
        name: "value".into(),
        ty: Type::Int,
        default: ParameterDefault::Literal("0x10".into()),
        span: span(),
    });
    input.members.push(member);
    let output = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap();
    let function = source_function(&output, "Use");
    assert!(operations(function).any(|op| matches!(
        op,
        Op::ArrayCreate {
            length: Value::Int(16),
            ..
        }
    )));
    assert!(
        operations(function)
            .any(|op| matches!(op, Op::CallMethod { args, .. } if args == &[Value::Int(16)]))
    );
    // The signed minimum is a literal value, with no overflowing positive intermediate.
    assert!(!operations(function).any(|op| matches!(
        op,
        Op::Unary {
            operator: UnaryOp::NegInt,
            ..
        }
    )));
}

#[test]
fn call_defaults_fill_earlier_slots_without_reordering_argument_evaluation() {
    let mut body = TestBody::default();
    let driver = body.method("Driver", Type::Int, vec![], &[]);
    let defaulted = body.method(
        "Travel",
        Type::Int,
        vec![argument(driver, 1, Some("driver"))],
        &[(Type::Int, Some("-1")), (Type::Int, None)],
    );
    let driver = body.method("Driver", Type::Int, vec![], &[]);
    let destination = body.method("Destination", Type::Int, vec![], &[]);
    let reordered = body.method(
        "Travel",
        Type::Int,
        vec![
            argument(driver, 1, Some("driver")),
            argument(destination, 0, Some("destination")),
        ],
        &[(Type::Int, None), (Type::Int, None)],
    );
    let input = body.program(
        vec![
            Statement::Expression(defaulted),
            Statement::Expression(reordered),
        ],
        Type::Void,
    );
    let output = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap();
    let calls: Vec<_> = source_function(&output, "Use").blocks[0]
        .instructions
        .iter()
        .filter_map(|instruction| {
            if let Op::CallMethod {
                name, dest, args, ..
            } = &instruction.op
            {
                Some((name.as_str(), *dest, args))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        calls.iter().map(|call| call.0).collect::<Vec<_>>(),
        ["Driver", "Travel", "Driver", "Destination", "Travel"]
    );
    assert_eq!(calls[1].2, &[Value::Int(-1), Value::Slot(calls[0].1)]);
    assert_eq!(
        calls[4].2,
        &[Value::Slot(calls[3].1), Value::Slot(calls[2].1)]
    );
}

#[test]
fn override_signatures_compare_script_and_array_types_case_insensitively() {
    let inherited = MemberFact {
        symbol: Symbol::Member {
            namespace: MemberNamespace::Callable,
            script: "Base".into(),
            name: "Work".into(),
        },
        kind: MemberKind::Function {
            event: false,
            global: false,
            native: true,
        },
        ty: Type::from_spelling("Example", folio_profiles::PapyrusDialect::Skyrim),
        parameters: vec![folio_hir::ParameterFact {
            name: "values".into(),
            ty: Type::from_spelling("Example[]", folio_profiles::PapyrusDialect::Skyrim),
            default: ParameterDefault::Required,
            span: span(),
        }],
        flags: vec![],
        initial_literal: None,
        span: span(),
    };
    let mut ordinary = inherited.clone();
    ordinary.symbol = symbol(MemberNamespace::Callable, "Work");
    ordinary.ty = Type::from_spelling("example", folio_profiles::PapyrusDialect::Skyrim);
    ordinary.parameters[0].ty =
        Type::from_spelling("EXAMPLE[]", folio_profiles::PapyrusDialect::Skyrim);
    let mut state = ordinary.clone();
    state.symbol = Symbol::StateMember {
        script: "Example".into(),
        state: "Busy".into(),
        name: "Work".into(),
    };
    let mut source = script(vec![ordinary, state]);
    source.parent = Some(name("Base"));
    source.external_members.push(inherited);
    let mut diagnostics = Vec::new();
    validate_function_shapes(&source, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    source.external_members[0].parameters[0].ty =
        Type::from_spelling("Other[]", folio_profiles::PapyrusDialect::Skyrim);
    validate_function_shapes(&source, &mut diagnostics);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|item| item.code == "target.override-signature")
            .count(),
        2,
        "{diagnostics:?}"
    );
}

#[test]
fn named_state_signature_ignores_ancestor_global_functions() {
    let state = MemberFact {
        symbol: Symbol::StateMember {
            script: "Example".into(),
            state: "Busy".into(),
            name: "Work".into(),
        },
        kind: MemberKind::Function {
            event: false,
            global: false,
            native: false,
        },
        ty: Type::Int,
        parameters: vec![],
        flags: vec![],
        initial_literal: None,
        span: span(),
    };
    let instance = MemberFact {
        symbol: Symbol::Member {
            namespace: MemberNamespace::Callable,
            script: "Base".into(),
            name: "Work".into(),
        },
        ..state.clone()
    };
    let global = MemberFact {
        symbol: Symbol::Member {
            namespace: MemberNamespace::Callable,
            script: "Middle".into(),
            name: "Work".into(),
        },
        kind: MemberKind::Function {
            event: false,
            global: true,
            native: true,
        },
        ty: Type::String,
        ..state.clone()
    };
    let mut source = script(vec![state]);
    source.parent = Some(name("Middle"));
    source.external_members.extend([global, instance]);
    let mut diagnostics = Vec::new();
    validate_function_shapes(&source, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
