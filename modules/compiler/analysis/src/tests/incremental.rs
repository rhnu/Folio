use super::*;

fn replace_source(host: &mut AnalysisHost, file: u32, revision: u64, text: &str) {
    host.upsert(
        FileId(file),
        Revision(revision),
        Arc::from(text),
        PapyrusDialect::Skyrim,
    )
    .unwrap();
}

#[test]
fn a_body_edit_preserves_callers_but_a_changed_contract_rebinds_them() {
    let mut host = AnalysisHost::new();
    replace_source(
        &mut host,
        0,
        1,
        "ScriptName Library\nInt Function Read() Global\nReturn 1\nEndFunction\n",
    );
    replace_source(
        &mut host,
        1,
        1,
        "ScriptName Consumer\nInt Function Use()\nReturn Library.Read()\nEndFunction\n",
    );
    replace_source(&mut host, 2, 1, "ScriptName Other\nInt count\n");
    let first = host.view();
    let caller = first.hir(FileId(1)).unwrap();
    let other = first.hir(FileId(2)).unwrap();
    assert_eq!(
        first.diagnostics(FileId(1)).unwrap(),
        [] as [folio_diagnostics::Diagnostic; 0]
    );
    replace_source(
        &mut host,
        0,
        2,
        "ScriptName Library\nInt Function Read() Global\nReturn 200\nEndFunction\n",
    );
    let second = host.view();
    assert!(Arc::ptr_eq(&caller, &second.hir(FileId(1)).unwrap()));
    assert!(!Arc::ptr_eq(
        &first.hir(FileId(0)).unwrap(),
        &second.hir(FileId(0)).unwrap()
    ));
    replace_source(
        &mut host,
        0,
        3,
        "ScriptName Library\nString Function Read() Global\nReturn \"test\"\nEndFunction\n",
    );
    let third = host.view();
    assert!(
        third
            .diagnostics(FileId(1))
            .unwrap()
            .iter()
            .any(|issue| issue.code == "semantic.return-type")
    );
    assert!(Arc::ptr_eq(&other, &third.hir(FileId(2)).unwrap()));
    assert_eq!(
        second.diagnostics(FileId(1)).unwrap(),
        [] as [folio_diagnostics::Diagnostic; 0]
    );
}

#[test]
fn imports_and_definition_moves_invalidate_successful_bindings() {
    let mut host = AnalysisHost::new();
    let provider = "ScriptName Remote\nFunction Ping() Global Native\n";
    let consumer =
        "ScriptName Caller\nImport Remote\nImport Extra\nFunction Run()\n Ping()\nEndFunction\n";
    replace_source(&mut host, 0, 1, provider);
    replace_source(&mut host, 1, 1, consumer);
    replace_source(&mut host, 2, 1, "ScriptName Extra\n");
    let at = consumer.find("Ping").unwrap();
    let first = host.view();
    assert_eq!(
        first.definition(FileId(1), at).unwrap().range.start,
        provider.find("Ping").unwrap()
    );
    let moved = provider.replace("Function", "; comment\nFunction");
    replace_source(&mut host, 0, 2, &moved);
    let second = host.view();
    assert_eq!(
        second.definition(FileId(1), at).unwrap().range.start,
        moved.find("Ping").unwrap()
    );
    replace_source(
        &mut host,
        2,
        2,
        "ScriptName Extra\nFunction Ping() Global Native\n",
    );
    assert!(
        host.view()
            .diagnostics(FileId(1))
            .unwrap()
            .iter()
            .any(|issue| issue.code == "semantic.ambiguous-import")
    );
    replace_source(&mut host, 2, 3, "ScriptName Extra\n");
    assert_eq!(
        host.view().diagnostics(FileId(1)).unwrap(),
        [] as [folio_diagnostics::Diagnostic; 0]
    );
}

#[test]
fn malformed_named_calls_keep_argument_identity_and_conversion_on_the_same_node() {
    let mut host = AnalysisHost::new();
    let script = "ScriptName Demo\nFunction Target(Float amount, Int count) Native\nFunction Test()\nTarget(bad=2,count=3,amount=4)\nEndFunction\n";
    replace_source(&mut host, 0, 1, script);
    let view = host.view();
    assert!(
        view.diagnostics(FileId(0))
            .unwrap()
            .iter()
            .any(|issue| issue.code == "semantic.unknown-argument")
    );
    let hir = view.hir(FileId(0)).unwrap();
    let (body, args) = hir
        .expressions()
        .find_map(|(body, expr)| match &expr.kind {
            folio_hir::ExpressionKind::Call { arguments, .. } => Some((body, arguments)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        args.iter().map(|arg| arg.parameter).collect::<Vec<_>>(),
        [None, Some(1), Some(0)]
    );
    let original = &body[args[2].value];
    let (_, at_use) = hir.expression_at(script.find("4)").unwrap()).unwrap();
    assert!(std::ptr::eq(original, at_use));
    assert_eq!(at_use.ty, Type::Int);
    assert_eq!(at_use.conversion, Some(Type::Float));
}
