use super::*;

#[test]
fn named_state_methods_require_instance_contracts() {
    let (diagnostics, _) = analyze_sources(&[
        "ScriptName ParentScript\nFunction Inherited() Global Native\n",
        "ScriptName ChildScript Extends ParentScript
Function Local() Global Native
State Busy
 Function Local()
 EndFunction
 Function Inherited()
 EndFunction
EndState
",
    ]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|item| item.code == "semantic.state-contract")
            .count(),
        2,
        "{diagnostics:?}"
    );
}

#[test]
fn state_contract_lookup_can_reach_an_instance_declaration_behind_a_global() {
    let (diagnostics, _) = analyze_sources(&[
        "ScriptName Example\n",
        "ScriptName ParentScript\nExample Function Work(Example[] values) Native\n",
        "ScriptName MiddleScript Extends ParentScript\nInt Function Work() Global Native\n",
        "ScriptName ChildScript Extends MiddleScript
State Busy
 example Function Work(eXaMpLe[] values)
  Return None
 EndFunction
EndState
",
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
