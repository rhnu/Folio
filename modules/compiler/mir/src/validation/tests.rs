use super::*;
use crate::{ExternalSlot, FunctionOrigin, Local, Op, Terminator, Variable};
#[path = "../../tests/common/support.rs"]
mod common;
use common::{block, function, script, source};

mod capacity;
mod operations;

fn issues(body: Function) -> Vec<ValidationError> {
    let mut input = script();
    input.functions.push(body);
    validate(&input).err().unwrap_or_default()
}

#[test]
fn accepts_back_edges_and_closed_unreachable_blocks() {
    let mut body = function(vec![Op::Assign(SlotId::Local(0), Value::Int(3))]);
    body.blocks[0].terminator = Terminator::Branch {
        condition: Value::Bool(true),
        when_true: BlockId(0),
        when_false: BlockId(1),
    };
    body.blocks
        .push(block(vec![], Terminator::Return(Value::None)));
    body.blocks
        .push(block(vec![], Terminator::Goto(BlockId(2))));
    assert_eq!(issues(body), [] as [ValidationError; 0]);
}

#[test]
fn rejects_unknown_storage_and_writes_to_self_at_the_original_use() {
    let mut body = function(vec![
        Op::Assign(SlotId::SelfRef, Value::Slot(SlotId::Parameter(0))),
        Op::Assign(SlotId::Local(1), Value::Int(2)),
    ]);
    let instructions = &mut body.blocks[0].instructions;
    instructions[0].source.range.start = 11;
    instructions[1].source.range.start = 13;
    let errors = issues(body);
    assert_eq!(errors.len(), 3);
    for (kind, start) in [
        (ValidationErrorKind::InvalidDestination, 11),
        (ValidationErrorKind::UnknownSlot(SlotId::Parameter(0)), 11),
        (ValidationErrorKind::UnknownSlot(SlotId::Local(1)), 13),
    ] {
        assert!(
            errors
                .iter()
                .any(|error| error.kind == kind && error.source.range.start == start)
        );
    }
}

#[test]
fn validates_every_edge_and_operand_of_unreachable_blocks() {
    let mut body = function(vec![]);
    body.blocks.push(block(
        vec![Op::Assign(SlotId::Local(0), Value::Slot(SlotId::Field(9)))],
        Terminator::Branch {
            condition: Value::Int(1),
            when_true: BlockId(8),
            when_false: BlockId(7),
        },
    ));
    body.blocks
        .push(block(vec![], Terminator::Goto(BlockId(6))));
    let errors = issues(body);
    for target in [6, 7, 8] {
        assert!(
            errors
                .iter()
                .any(|error| error.kind == ValidationErrorKind::MissingBlock(BlockId(target)))
        );
    }
    assert!(
        errors
            .iter()
            .any(|error| error.kind == ValidationErrorKind::UnknownSlot(SlotId::Field(9)))
    );
    assert!(errors.iter().any(|error| matches!(
        error.kind,
        ValidationErrorKind::TypeMismatch {
            expected: Type::Bool,
            ..
        }
    )));
}

#[test]
fn rejects_instance_access_in_globals_and_distinguishes_native_bodies() {
    let mut body = function(vec![]);
    body.is_global = true;
    body.return_type = Type::Object("Child".into());
    body.blocks[0].terminator = Terminator::Return(Value::Slot(SlotId::SelfRef));
    assert!(
        issues(body.clone())
            .iter()
            .any(|error| error.kind == ValidationErrorKind::InstanceInGlobal)
    );
    body.is_native = true;
    assert!(
        issues(body.clone())
            .iter()
            .any(|error| error.kind == ValidationErrorKind::NativeBody)
    );
    body.blocks.clear();
    assert_eq!(issues(body.clone()), [] as [ValidationError; 0]);
    body.is_native = false;
    assert!(
        issues(body)
            .iter()
            .any(|error| error.kind == ValidationErrorKind::MissingBlock(BlockId(0)))
    );
}

#[test]
fn inherited_fields_remain_distinct_but_shadowed_storage_cannot_be_encoded() {
    let mut input = script();
    input.external_slots = ["Base", "Grandparent"]
        .map(|owner| ExternalSlot {
            owner: owner.into(),
            name: "x".into(),
            ty: Type::Int,
        })
        .into();
    let load = |slot| function(vec![Op::Assign(SlotId::Local(0), Value::Slot(slot))]);
    input.functions.push(load(SlotId::Inherited(0)));
    validate(&input).unwrap();
    *input.functions.last_mut().unwrap() = load(SlotId::Inherited(1));
    assert!(validate(&input).unwrap_err().iter().any(|error| {
        matches!(
            error.kind,
            ValidationErrorKind::ShadowedSlot {
                slot: SlotId::Inherited(1),
                ..
            }
        )
    }));

    input.variables.push(Variable {
        name: "X".into(),
        ty: Type::Int,
        initial: Value::Int(1),
        flags: 0,
        source: source(),
    });
    *input.functions.last_mut().unwrap() = load(SlotId::Field(0));
    validate(&input).unwrap();
    *input.functions.last_mut().unwrap() = load(SlotId::Inherited(0));
    assert!(validate(&input).unwrap_err().iter().any(|error| {
        matches!(
            error.kind,
            ValidationErrorKind::ShadowedSlot {
                slot: SlotId::Inherited(0),
                ..
            }
        )
    }));
    let mut body = load(SlotId::Field(0));
    body.parameters.push(Local {
        name: "x".into(),
        ty: Type::Int,
    });
    *input.functions.last_mut().unwrap() = body;
    assert!(validate(&input).unwrap_err().iter().any(|error| {
        matches!(
            error.kind,
            ValidationErrorKind::ShadowedSlot {
                slot: SlotId::Field(0),
                ..
            }
        )
    }));
    input.external_slots.push(ExternalSlot {
        owner: "BASE".into(),
        name: "X".into(),
        ty: Type::Int,
    });
    assert!(validate(&input).unwrap_err().iter().any(
        |error| matches!(&error.kind, ValidationErrorKind::DuplicateName(name) if name == "BASE/X")
    ));
}

#[test]
fn state_methods_require_the_generated_abi_and_source_methods_cannot_read_state() {
    let mut input = script();
    input.functions.reverse();
    validate(&input).unwrap();
    let get = input.functions.pop().unwrap();
    assert!(validate(&input).unwrap_err().iter().any(
        |error| matches!(&error.kind, ValidationErrorKind::InvalidStateMethod(name) if name == "GetState")
    ));
    let mut fake = get.clone();
    fake.origin = FunctionOrigin::Source;
    input.functions.push(fake);
    let errors = validate(&input).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|error| matches!(error.kind, ValidationErrorKind::InvalidStateMethod(_)))
    );
    assert!(
        errors
            .iter()
            .any(|error| error.kind == ValidationErrorKind::InvalidStateAccess)
    );
    *input.functions.last_mut().unwrap() = get;
    input.functions[0].blocks[0].instructions.swap(0, 2);
    assert!(validate(&input).unwrap_err().iter().any(
        |error| matches!(&error.kind, ValidationErrorKind::InvalidStateMethod(name) if name == "GotoState")
    ));
}

#[test]
fn flags_require_reserved_bits_and_valid_application_sites() {
    let mut input = script();
    input.flag_table = vec![("Hidden".into(), 0), ("custom".into(), 31)];
    input.flags = 1 | (1 << 31);
    validate(&input).unwrap();
    for flags in [
        vec![("Other".into(), 0)],
        vec![("Hidden".into(), 1)],
        vec![("Other".into(), 32)],
        vec![("A".into(), 3), ("B".into(), 3)],
    ] {
        let mut invalid = input.clone();
        invalid.flags = 0;
        invalid.flag_table = flags;
        assert!(
            validate(&invalid)
                .unwrap_err()
                .iter()
                .any(|error| error.kind == ValidationErrorKind::InvalidFlags)
        );
    }
    let mut body = function(vec![]);
    body.flags = 1;
    input.functions.push(body);
    assert!(
        validate(&input)
            .unwrap_err()
            .iter()
            .any(|error| error.kind == ValidationErrorKind::InvalidFlags)
    );
}
