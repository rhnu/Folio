use super::*;

#[test]
fn defaulted_arguments_count_toward_the_packed_call_limit() {
    let mut body = TestBody::default();
    let call = body.method(
        "Work",
        Type::Void,
        vec![],
        &vec![(Type::Int, Some("1")); 512],
    );
    let input = body.program(vec![Statement::Expression(call)], Type::Void);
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
    field.symbol = symbol(MemberNamespace::Variable, "other");
    field.kind = MemberKind::Variable;
    field.flags.clear();
    let constant = script(vec![field.clone(), property(true)]);
    lower_script(&constant, target, &[]).unwrap();
    let mutable = script(vec![field, property(false)]);
    let errors = lower_script(&mutable, target, &[]).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, "target.variable-capacity");
}
