use super::*;

#[test]
fn qualified_field_returns_apply_the_contextual_conversion() {
    for (return_type, expected) in [(Type::Bool, MirType::Bool), (Type::String, MirType::String)] {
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
        let function = source_function(&output, "Use");
        let block = &function.blocks[0];
        let [cast] = block.instructions.as_slice() else {
            panic!("expected cast before return: {block:?}");
        };
        let Op::Cast(SlotId::Local(converted), Value::Slot(SlotId::Field(source))) = &cast.op
        else {
            panic!("expected a cast of the field: {cast:?}");
        };
        assert_eq!(output.variables[*source].name, "amount");
        assert_eq!(function.return_type, expected);
        assert_eq!(function.locals[*converted].ty, expected);
        assert_eq!(
            block.terminator,
            Terminator::Return(Value::Slot(SlotId::Local(*converted)))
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
    let function = source_function(&script, "Use");
    let Op::Assign(dest, Value::Slot(source)) = &function.blocks[0].instructions[0].op else {
        panic!("expected a field assignment");
    };
    assert_eq!(*dest, SlotId::Field(0));
    assert_eq!(*source, SlotId::Parameter(0));
    let (field_name, field_ty) = script.slot(function, *dest).unwrap();
    let (parameter_name, parameter_ty) = script.slot(function, *source).unwrap();
    assert_eq!(field_name, "counter");
    assert!(!field_name.eq_ignore_ascii_case(parameter_name));
    assert_eq!(*field_ty, MirType::Int);
    assert_eq!(*parameter_ty, MirType::Int);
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
    for compound in [None, Some(BinaryOperator::Add.at(span()))] {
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
