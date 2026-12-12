use super::*;

#[test]
fn defaulted_arguments_count_toward_the_packed_call_limit() {
    let mut callee = expression(Type::Void, ExpressionKind::Reference(name("Work")));
    callee.binding = Some(Binding {
        name: name("Work"),
        symbol: symbol("Work"),
        definition: None,
    });
    let call = expression(
        Type::Void,
        ExpressionKind::Call {
            callee: Box::new(callee),
            arguments: vec![],
            argument_ordinals: vec![],
            parameter_defaults: vec![Some((Type::Int, "1".into())); 512],
            is_global: false,
        },
    );
    let input = function_program(vec![Statement::Expression(call)]);
    let errors = lower_script(&input, TargetProfile::skyrim_se(), &[]).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, "target.argument-capacity");
}

#[test]
fn mutable_auto_storage_uses_a_variable_slot_but_constant_getters_do_not() {
    let target = TargetProfile {
        max_variables: 1,
        ..TargetProfile::skyrim_se()
    };
    let mut field = property(false);
    field.symbol = symbol("other");
    field.kind = MemberKind::Variable;
    field.flags.clear();
    let constant = script(vec![field.clone(), property(true)]);
    lower_script(&constant, target, &[]).unwrap();
    let mutable = script(vec![field, property(false)]);
    let errors = lower_script(&mutable, target, &[]).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, "target.variable-capacity");
}
