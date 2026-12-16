use super::*;

#[test]
fn qualified_field_returns_apply_the_contextual_conversion() {
    for return_type in [Type::Bool, Type::String] {
        let mut body = TestBody::default();
        let field = body.field("amount", Type::Float);
        body.nodes[field].conversion = Some(return_type.clone());
        let mut input = body.program(
            vec![Statement::Return {
                span: span(),
                value: Some(field),
            }],
            return_type,
        );
        input.members.push(MemberFact {
            symbol: symbol(MemberNamespace::Variable, "amount"),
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
    let mut body = TestBody::default();
    let field = body.field("counter", Type::Int);
    let value = body.bound(
        "Counter",
        Type::Int,
        ExpressionKind::Place(Place::Frame),
        Symbol::Parameter {
            owner: Box::new(symbol(MemberNamespace::Callable, "Use")),
            name: "Counter".into(),
        },
    );
    let mut input = body.program(
        vec![Statement::Assignment {
            span: span(),
            target: field,
            value,
            compound: None,
        }],
        Type::Void,
    );
    input.members[0].parameters.push(folio_hir::ParameterFact {
        name: "Counter".into(),
        ty: Type::Int,
        default: ParameterDefault::Required,
        span: span(),
    });
    input.members.push(MemberFact {
        symbol: symbol(MemberNamespace::Variable, "counter"),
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
    let mut body = TestBody::default();
    let call = body.method(
        "F",
        Type::Array(Box::new(Type::Array(Box::new(Type::Int)))),
        vec![],
        &[],
    );
    let script = body.program(vec![Statement::Expression(call)], Type::Void);
    let errors = lower_script(&script, TargetProfile::skyrim_se(), &[]).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|issue| issue.code == "target.invalid-type")
    );
}

#[test]
fn array_length_cannot_be_lowered_as_a_property_assignment() {
    for compound in [None, Some(BinaryOperator::Add)] {
        let mut body = TestBody::default();
        let length = body.literal(Type::Int, 1);
        let array = body.expr(
            Type::Array(Box::new(Type::Int)),
            ExpressionKind::NewArray {
                element_type: Type::Int,
                length,
            },
        );
        let target = body.expr(
            Type::Int,
            ExpressionKind::ArrayLength {
                array,
                name: name("Length"),
            },
        );
        let value = body.literal(Type::Int, 1);
        let input = body.program(
            vec![Statement::Assignment {
                target,
                value,
                compound,
                span: span(),
            }],
            Type::Void,
        );
        let errors = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].code, "lowering.invalid-target");
    }
}
