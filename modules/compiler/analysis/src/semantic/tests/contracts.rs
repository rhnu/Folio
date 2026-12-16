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

#[test]
fn only_storage_can_be_assigned_and_only_calls_can_produce_function_results() {
    let (diagnostics, _) = analyze_sources(&["ScriptName BadTargets
Int Function Count() Native
Function Run()
 Self.Count = 2
 Count += 1
 Self = Self
 Int value = Count
 Int next = Self.Count
EndFunction
"]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|issue| issue.code == "semantic.not-assignable")
            .count(),
        3,
        "{diagnostics:?}"
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|issue| issue.code == "semantic.function-value")
            .count(),
        2,
        "{diagnostics:?}"
    );
}

#[test]
fn indirect_calls_must_not_consume_a_previous_calls_binding() {
    let (diagnostics, _) = analyze_sources(&["ScriptName Calls
Int Function Tick() Native
Int Function F(Int n) Native
Function Run(Calls other)
 F(Tick())(2)
 (other.F)(1)
EndFunction
"]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|issue| issue.code == "semantic.not-callable")
            .count(),
        2,
        "{diagnostics:?}"
    );
}

#[test]
fn lifecycle_contracts_apply_to_all_states_including_the_empty_state() {
    let (diagnostics, _) = analyze_sources(&["ScriptName Wrong
Event OnBeginState(String oldState)
EndEvent
Function OnEndState()
EndFunction
State Active
 Event OnBeginState(String oldState)
 EndEvent
EndState
"]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|issue| issue.code == "semantic.state-contract")
            .count(),
        3,
        "{diagnostics:?}"
    );
}

#[test]
fn a_continuation_before_the_operator_is_trivia() {
    let (diagnostics, _) = analyze_sources(&[
        "ScriptName Continued\nInt Function Run()\n Return 1 \\\n + 2\nEndFunction\n",
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn native_property_accessors_retain_their_own_function_flags() {
    let (diagnostics, scripts) = analyze_sources(&["ScriptName NativeProperty
Int Property Amount
 Int Function Get() Native
 Function Set(Int next) Native
EndProperty
"]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let accessors: Vec<_> = scripts[0]
        .members
        .iter()
        .filter(|member| matches!(member.symbol, Symbol::PropertyAccessor { .. }))
        .collect();
    assert_eq!(accessors.len(), 2);
    assert!(accessors.iter().all(|member| matches!(
        member.kind,
        HirMemberKind::Function {
            native: true,
            global: false,
            ..
        }
    )));
}

#[test]
fn a_property_cannot_hide_an_unknown_inherited_callable_contract() {
    let bundle = decode(br#"{"format":"folio-declarations","schema":2,"profile":"papyrus-skyrim","origin":{"source":"fixture"},"scripts":[{"name":"Base","members":[{"name":"Run","kind":"property","ty":"Int","access":{"kind":"auto"}},{"name":"Run","kind":"unknown-callable"}]}]}"#).unwrap();
    let mut host = crate::AnalysisHost::new();
    host.set_external_declarations(vec![bundle]);
    host.upsert(
        FileId(1),
        folio_source::Revision(1),
        "ScriptName Child Extends Base\nFunction Run()\nEndFunction\n".into(),
        folio_papyrus::PapyrusDialect::Skyrim,
    )
    .unwrap();
    let diagnostics = host.view().diagnostics(FileId(1)).unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|issue| issue.code == "semantic.override-ambiguous"),
        "{diagnostics:?}"
    );
}
