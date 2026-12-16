use super::*;

#[test]
fn qualified_field_returns_apply_the_contextual_conversion() {
    for return_type in [Type::Bool, Type::String] {
        let mut owner = expression(
            Type::Script("Example".into()),
            ExpressionKind::Reference(name("Self")),
        );
        owner.binding = Some(Binding {
            name: name("Self"),
            symbol: Symbol::Script("Example".into()),
            definition: None,
        });
        let mut field = expression(
            Type::Float,
            ExpressionKind::Member {
                owner: Box::new(owner),
                name: name("amount"),
            },
        );
        field.binding = Some(Binding {
            name: name("amount"),
            symbol: symbol("amount"),
            definition: None,
        });
        field.conversion = Some(return_type.clone());
        let mut input = function_program(vec![Statement::Return {
            value: Some(field),
            span: span(),
        }]);
        input.members[0].ty = return_type.clone();
        input.bodies[0].return_type = return_type;
        input.members.push(MemberFact {
            symbol: symbol("amount"),
            kind: MemberKind::Variable,
            ty: Type::Float,
            parameters: vec![],
            flags: vec![],
            initial_literal: None,
            span: span(),
        });

        let output = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap();
        let function = &output.functions[0];
        let [cast, ret] = function.instructions.as_slice() else {
            panic!("expected cast and return: {:?}", function.instructions);
        };
        let Op::Cast(Value::Identifier(converted), Value::Identifier(source)) = &cast.op else {
            panic!("expected a cast of the field: {cast:?}");
        };
        assert_eq!(source, "amount");
        assert_eq!(ret.op, Op::Return(Value::Identifier(converted.clone())));
        assert!(
            function
                .locals
                .iter()
                .any(|local| local.name == *converted && local.ty == function.return_type),
            "{function:?}"
        );
    }
}

#[test]
fn explicit_self_and_a_parameter_with_the_same_name_have_distinct_storage() {
    let mut owner = expression(
        Type::Script("Example".into()),
        ExpressionKind::Reference(name("Self")),
    );
    owner.binding = Some(Binding {
        name: name("Self"),
        symbol: Symbol::Script("Example".into()),
        definition: None,
    });
    let mut field = expression(
        Type::Int,
        ExpressionKind::Member {
            owner: Box::new(owner),
            name: name("counter"),
        },
    );
    field.binding = Some(Binding {
        name: name("counter"),
        symbol: symbol("counter"),
        definition: None,
    });
    let mut value = expression(Type::Int, ExpressionKind::Reference(name("Counter")));
    value.binding = Some(Binding {
        name: name("Counter"),
        symbol: Symbol::Parameter {
            owner: Box::new(symbol("Run")),
            name: "Counter".into(),
        },
        definition: None,
    });
    let mut input = function_program(vec![Statement::Assignment {
        span: span(),
        target: Box::new(field),
        value: Box::new(value),
        operator: "=".into(),
    }]);
    let parameter = folio_hir::ParameterFact {
        name: "Counter".into(),
        ty: Type::Int,
        default_literal: None,
        span: span(),
    };
    input.bodies[0].parameters.push(parameter.clone());
    input.members[0].parameters.push(parameter);
    input.members.push(MemberFact {
        symbol: symbol("counter"),
        kind: MemberKind::Variable,
        ty: Type::Int,
        parameters: vec![],
        flags: vec![],
        initial_literal: None,
        span: span(),
    });
    let script = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap();
    let function = &script.functions[0];
    let Op::Assign(Value::Identifier(dest), Value::Identifier(source)) =
        &function.instructions[0].op
    else {
        panic!("expected a field assignment");
    };
    assert_eq!(dest, &script.variables[0].name);
    assert_eq!(source, &function.parameters[0].name);
    assert!(!dest.eq_ignore_ascii_case(source));
}

#[test]
fn invalid_expression_type_cannot_become_a_void_temporary() {
    let mut callee = expression(Type::Error, ExpressionKind::Reference(name("F")));
    callee.binding = Some(Binding {
        name: name("F"),
        symbol: symbol("F"),
        definition: None,
    });
    let call = expression(
        Type::Array(Box::new(Type::Array(Box::new(Type::Int)))),
        ExpressionKind::Call {
            callee: Box::new(callee),
            arguments: vec![],
            argument_ordinals: vec![],
            parameter_defaults: vec![],
            is_global: false,
        },
    );
    let script = function_program(vec![Statement::Expression(call)]);
    let errors = lower_script(&script, TargetProfile::skyrim_se(), &[]).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|issue| issue.code == "target.invalid-type")
    );
}

#[test]
fn array_length_cannot_be_lowered_as_a_property_assignment() {
    let length = || expression(Type::Int, ExpressionKind::Literal("1".into()));
    let target = expression(
        Type::Int,
        ExpressionKind::Member {
            owner: Box::new(expression(
                Type::Array(Box::new(Type::Int)),
                ExpressionKind::NewArray {
                    element_type: Type::Int,
                    length: Box::new(length()),
                },
            )),
            name: name("Length"),
        },
    );
    for operator in ["=", "+="] {
        let input = function_program(vec![Statement::Assignment {
            target: Box::new(target.clone()),
            value: Box::new(length()),
            operator: operator.into(),
            span: span(),
        }]);
        let errors = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].code, "lowering.invalid-target");
    }
}
