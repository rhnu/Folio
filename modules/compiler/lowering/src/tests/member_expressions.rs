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
