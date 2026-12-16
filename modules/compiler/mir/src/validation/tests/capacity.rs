use super::*;
use crate::{ExternalSlot, Local, Property, Variable};

fn script() -> Script {
    Script {
        target: TargetProfile::skyrim_se(),
        name: "Example".into(),
        parent: "Base".into(),
        flags: 0,
        flag_table: vec![],
        auto_state: String::new(),
        variables: vec![],
        external_slots: vec![],
        properties: vec![],
        functions: vec![],
        state_names: vec![],
        source: source(),
        decisions: vec![],
    }
}

#[test]
fn call_capacity_excludes_fixed_operands_in_all_three_forms() {
    for n in [511, 512] {
        let args = vec![Value::Int(1); n];
        let dest = Value::Identifier("result".into());
        let calls = [
            Op::CallMethod {
                name: "Get".into(),
                receiver: Value::Identifier("self".into()),
                dest: dest.clone(),
                args: args.clone(),
            },
            Op::CallStatic {
                script: "Api".into(),
                name: "Get".into(),
                dest: dest.clone(),
                args: args.clone(),
            },
            Op::CallParent {
                name: "Get".into(),
                dest,
                args,
            },
        ];
        for call in calls {
            let mut body = function(vec![call, Op::Return(Value::None)]);
            body.instructions[0].source.range.start = 12;
            let errors = issues(&body);
            if n == 511 {
                assert!(errors.is_empty(), "{errors:?}");
            } else {
                assert_eq!(
                    errors,
                    [ValidationError {
                        source: body.instructions[0].source,
                        kind: ValidationErrorKind::Capacity {
                            resource: Capacity::CallArguments,
                            actual: 512,
                            limit: 511
                        },
                    }]
                );
            }
        }
    }
}

#[test]
fn state_and_global_tables_have_independent_limits() {
    let mut input = script();
    input.state_names = vec!["Busy".into(), "Idle".into()];
    input.target.max_named_state_members = 1;
    input.target.max_global_functions = 1;
    input.target.max_empty_state_members = 4;
    let member = |name: &str, state: &str, global| Function {
        name: name.into(),
        state: state.into(),
        is_global: global,
        ..function(vec![Op::Return(Value::None)])
    };
    input.functions = vec![
        member("Run", "", false),
        member("Stop", "", false),
        member("Run", "Busy", false),
        member("Run", "Idle", false),
        member("Utility", "", true),
    ];
    validate(&input).unwrap();
    input.functions.extend([
        member("Stop", "BUSY", false),
        member("Other", "", true),
        member("Reset", "", false),
    ]);
    let errors = validate(&input).unwrap_err();
    assert_eq!(errors.len(), 3);
    let overflows = errors
        .into_iter()
        .filter_map(|error| match error.kind {
            ValidationErrorKind::Capacity { resource, .. } => Some(resource),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(overflows.contains(&Capacity::GlobalFunctions));
    assert!(overflows.contains(&Capacity::EmptyStateMembers));
    assert!(overflows.iter().any(|resource| {
        matches!(resource, Capacity::NamedStateMembers(name) if name.eq_ignore_ascii_case("Busy"))
    }));
}

#[test]
fn local_storage_excludes_inherited_slots_and_counts_accessors_separately() {
    let mut input = script();
    input.target.max_variables = 1;
    input.target.max_properties = 1;
    input.target.max_empty_state_members = 2;
    input.external_slots.push(ExternalSlot {
        owner: "Base".into(),
        name: "value".into(),
        ty: "Int".into(),
    });
    input.variables.push(Variable {
        name: "::Value_var".into(),
        ty: "Int".into(),
        initial: Value::Int(0),
        flags: 0,
        source: source(),
    });
    let property = Property {
        name: "Value".into(),
        ty: "Int".into(),
        auto_var: Some("::Value_var".into()),
        read_only: false,
        getter: None,
        setter: None,
        flags: 0,
        source: source(),
    };
    input.properties.push(property.clone());
    validate(&input).unwrap();
    input.properties.push(Property {
        name: "Constant".into(),
        auto_var: None,
        read_only: true,
        getter: Some(Function {
            return_type: "Int".into(),
            ..function(vec![Op::Return(Value::Int(2))])
        }),
        ..property
    });
    let errors = validate(&input).unwrap_err();
    assert!(matches!(
        errors.as_slice(),
        [ValidationError {
            kind: ValidationErrorKind::Capacity {
                resource: Capacity::Properties,
                ..
            },
            ..
        }]
    ));
}

#[test]
fn accessor_frame_counts_parameters_and_temporaries_together() {
    let mut input = script();
    let mut setter = function(vec![Op::Return(Value::None)]);
    setter.parameters.push(Local {
        name: "incoming".into(),
        ty: "Int".into(),
    });
    setter.locals[0].name = "::temp".into();
    input.properties.push(Property {
        name: "Value".into(),
        ty: "Int".into(),
        auto_var: None,
        read_only: false,
        getter: None,
        setter: Some(setter),
        flags: 0,
        source: source(),
    });
    input.target.max_frame_slots = 2;
    validate(&input).unwrap();
    input.target.max_frame_slots = 1;
    let errors = validate(&input).unwrap_err();
    assert!(matches!(
        errors.as_slice(),
        [ValidationError {
            kind: ValidationErrorKind::Capacity {
                resource: Capacity::FrameSlots,
                actual: 2,
                limit: 1
            },
            ..
        }]
    ));
}
