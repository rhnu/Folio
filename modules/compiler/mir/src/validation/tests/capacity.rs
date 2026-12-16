use super::*;

#[test]
fn call_capacity_excludes_fixed_operands_in_all_three_forms() {
    for n in [511, 512] {
        let args = vec![Value::Int(1); n];
        let dest = SlotId::Local(0);
        let calls = [
            Op::CallMethod {
                name: "Get".into(),
                receiver: Value::Slot(SlotId::SelfRef),
                dest,
                args: args.clone(),
            },
            Op::CallStatic {
                script: "Api".into(),
                name: "Get".into(),
                dest,
                args: args.clone(),
            },
            Op::CallParent {
                name: "Get".into(),
                dest,
                args,
            },
        ];
        for call in calls {
            let mut body = function(vec![call]);
            body.blocks[0].instructions[0].source.range.start = 12;
            let at = body.blocks[0].instructions[0].source;
            let errors = issues(body);
            if n == 511 {
                assert!(errors.is_empty(), "{errors:?}");
            } else {
                assert_eq!(
                    errors,
                    [ValidationError {
                        source: at,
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
        ..function(vec![])
    };
    input.functions.extend([
        member("Run", "", false),
        member("Stop", "", false),
        member("Run", "Busy", false),
        member("Run", "Idle", false),
        member("Utility", "", true),
    ]);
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
        ty: Type::Int,
    });
    input.variables.push(Variable {
        name: "::Value_var".into(),
        ty: Type::Int,
        initial: Value::Int(0),
        flags: 0,
        source: source(),
    });
    let property = Property {
        name: "Value".into(),
        ty: Type::Int,
        auto_var: Some(SlotId::Field(0)),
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
            name: "Get".into(),
            return_type: Type::Int,
            blocks: vec![block(vec![], Terminator::Return(Value::Int(2)))],
            ..function(vec![])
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
    let mut setter = function(vec![]);
    setter.name = "Set".into();
    setter.parameters.push(Local {
        name: "incoming".into(),
        ty: Type::Int,
    });
    setter.locals[0].name = "::temp".into();
    setter.locals.push(Local {
        name: "copy".into(),
        ty: Type::Int,
    });
    input.properties.push(Property {
        name: "Value".into(),
        ty: Type::Int,
        auto_var: None,
        read_only: false,
        getter: None,
        setter: Some(setter),
        flags: 0,
        source: source(),
    });
    input.target.max_frame_slots = 3;
    validate(&input).unwrap();
    input.target.max_frame_slots = 2;
    let errors = validate(&input).unwrap_err();
    assert!(matches!(
        errors.as_slice(),
        [ValidationError {
            kind: ValidationErrorKind::Capacity {
                resource: Capacity::FrameSlots,
                actual: 3,
                limit: 2
            },
            ..
        }]
    ));
}
