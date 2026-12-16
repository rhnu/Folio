use super::*;
use crate::{BinaryOp, UnaryOp};

const RESULT: SlotId = SlotId::Local(0);

#[test]
fn validates_numeric_operations_and_returns_without_implicit_casts() {
    let mut body = function(vec![
        Op::Unary {
            operator: UnaryOp::NegInt,
            dest: RESULT,
            value: Value::Bool(true),
        },
        Op::Binary {
            operator: BinaryOp::AddInt,
            dest: RESULT,
            left: Value::Int(2),
            right: Value::Float(3.0),
        },
        Op::Assign(RESULT, Value::String("3".into())),
    ]);
    body.return_type = Type::Float;
    body.blocks[0].terminator = Terminator::Return(Value::Slot(RESULT));
    let errors = issues(body);
    assert_eq!(errors.len(), 4);
    assert!(
        errors
            .iter()
            .all(|issue| matches!(issue.kind, ValidationErrorKind::TypeMismatch { .. }))
    );
}

#[test]
fn array_creation_requires_a_constant_length_and_exact_element_types() {
    let array = SlotId::Local(1);
    let create = |length| {
        let mut body = function(vec![
            Op::ArrayCreate {
                dest: array,
                length,
            },
            Op::ArrayGet {
                dest: RESULT,
                array: Value::Slot(array),
                index: Value::Int(0),
            },
            Op::ArrayFind {
                dest: RESULT,
                array: Value::Slot(array),
                value: Value::Int(1),
                start: Value::Int(-1),
                reverse: true,
            },
        ]);
        body.locals.push(Local {
            name: "values".into(),
            ty: Type::Array(Box::new(Type::Int)),
        });
        body
    };
    for size in [1, 128] {
        assert_eq!(issues(create(Value::Int(size))), [] as [ValidationError; 0]);
    }
    for size in [
        Value::Int(0),
        Value::Int(129),
        Value::Slot(RESULT),
        Value::Float(3.0),
    ] {
        let errors = issues(create(size));
        assert!(matches!(
            errors.as_slice(),
            [ValidationError {
                kind: ValidationErrorKind::InvalidArrayLength { limit: 128 },
                ..
            }]
        ));
    }
    let mut body = create(Value::Int(2));
    body.blocks[0].instructions.push(crate::Instruction {
        op: Op::ArraySet {
            array: Value::Slot(array),
            index: Value::Bool(false),
            value: Value::Float(2.0),
        },
        source: source(),
    });
    let errors = issues(body);
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().all(|issue| matches!(
        issue.kind,
        ValidationErrorKind::TypeMismatch {
            expected: Type::Int,
            ..
        }
    )));
}

#[test]
fn none_is_nullable_but_arrays_cannot_be_reinterpreted() {
    let mut body = function(vec![]);
    let mut ops = Vec::new();
    for ty in [
        Type::Bool,
        Type::Object("Actor".into()),
        Type::Array(Box::new(Type::Object("Actor".into()))),
        Type::Array(Box::new(Type::Object("Form".into()))),
    ] {
        let index = body.locals.len();
        body.locals.push(Local {
            name: format!("v{index}"),
            ty,
        });
        ops.push(Op::Cast(SlotId::Local(index), Value::None));
    }
    body.blocks[0] = block(ops, Terminator::Return(Value::None));
    assert_eq!(issues(body.clone()), [] as [ValidationError; 0]);
    body.blocks[0].instructions.push(crate::Instruction {
        op: Op::Cast(SlotId::Local(4), Value::Slot(SlotId::Local(3))),
        source: source(),
    });
    assert!(
        issues(body)
            .iter()
            .any(|issue| matches!(issue.kind, ValidationErrorKind::TypeMismatch { .. }))
    );
}

#[test]
fn checks_call_receiver_known_signature_and_void_result_storage() {
    let receiver = Value::Slot(SlotId::SelfRef);
    let mut body = function(vec![Op::CallMethod {
        name: "GotoState".into(),
        receiver: receiver.clone(),
        dest: RESULT,
        args: vec![Value::String("Ready".into())],
    }]);
    body.locals[0].ty = Type::None;
    assert_eq!(issues(body.clone()), [] as [ValidationError; 0]);
    body.blocks[0] = block(
        vec![
            Op::CallMethod {
                name: "GotoState".into(),
                receiver,
                dest: RESULT,
                args: vec![Value::Bool(true)],
            },
            Op::CallMethod {
                name: "Run".into(),
                receiver: Value::Int(1),
                dest: RESULT,
                args: vec![],
            },
        ],
        Terminator::Return(Value::Slot(RESULT)),
    );
    let errors = issues(body);
    assert_eq!(errors.len(), 3);
    assert!(errors.iter().any(|issue| matches!(
        issue.kind,
        ValidationErrorKind::TypeMismatch {
            expected: Type::String,
            ..
        }
    )));
    assert!(errors.iter().any(|issue| matches!(
        issue.kind,
        ValidationErrorKind::InvalidType {
            actual: Type::Int,
            ..
        }
    )));
    assert!(errors.iter().any(|issue| matches!(
        issue.kind,
        ValidationErrorKind::InvalidType {
            actual: Type::None,
            ..
        }
    )));
}

#[test]
fn auto_storage_requires_matching_owned_fields_and_constant_initializers() {
    let mut input = script();
    input.variables.push(Variable {
        name: "::amount_var".into(),
        ty: Type::Int,
        initial: Value::Int(1),
        flags: 0,
        source: source(),
    });
    input.properties.push(Property {
        name: "Amount".into(),
        ty: Type::Int,
        auto_var: Some(SlotId::Field(0)),
        getter: None,
        setter: None,
        read_only: false,
        flags: 0,
        source: source(),
    });
    validate(&input).unwrap();
    for slot in [
        SlotId::Field(1),
        SlotId::Inherited(0),
        SlotId::State,
        SlotId::Local(0),
    ] {
        input.properties[0].auto_var = Some(slot);
        assert!(
            validate(&input)
                .unwrap_err()
                .iter()
                .any(|error| error.kind == ValidationErrorKind::InvalidProperty)
        );
    }
    input.properties[0].auto_var = Some(SlotId::Field(0));
    input.properties[0].ty = Type::String;
    input.variables[0].initial = Value::Slot(SlotId::Field(0));
    let errors = validate(&input).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|error| error.kind == ValidationErrorKind::InvalidProperty)
    );
    assert!(
        errors
            .iter()
            .any(|error| error.kind == ValidationErrorKind::NonConstantInitializer)
    );
}

#[test]
fn dispatch_respects_known_instance_static_and_parent_boundaries() {
    let mut input = script();
    let mut utility = function(vec![]);
    utility.name = "Utility".into();
    utility.is_global = true;
    utility.return_type = Type::Int;
    utility.blocks[0].terminator = Terminator::Return(Value::Int(1));
    input.functions.push(utility);
    input.functions.push(function(vec![
        Op::CallMethod {
            name: "utility".into(),
            receiver: Value::Slot(SlotId::SelfRef),
            dest: RESULT,
            args: vec![],
        },
        Op::CallStatic {
            script: "Child".into(),
            name: "Evaluate".into(),
            dest: RESULT,
            args: vec![],
        },
    ]));
    let errors = validate(&input).unwrap_err();
    assert_eq!(errors.len(), 2);
    assert!(
        errors
            .iter()
            .all(|issue| matches!(issue.kind, ValidationErrorKind::InvalidCall(_)))
    );

    let mut global = function(vec![Op::CallParent {
        name: "Inherited".into(),
        dest: RESULT,
        args: vec![],
    }]);
    global.is_global = true;
    input.parent.clear();
    *input.functions.last_mut().unwrap() = global;
    let errors = validate(&input).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|issue| issue.kind == ValidationErrorKind::MissingParent)
    );
    assert!(
        errors
            .iter()
            .any(|issue| issue.kind == ValidationErrorKind::InstanceInGlobal)
    );
}
