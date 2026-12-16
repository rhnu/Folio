use super::*;
use crate::tests::{file, project};

#[test]
fn outline_search_preserves_containers_and_excludes_body_locals() {
    let text = "ScriptName Sample\nInt Function GetValue(Int amount = 1) Global Native\nState On\n Event OnInit()\n  Int localValue = 0\n EndEvent\nEndState\nInt Property Value\n Int Function Get()\n  Return 2\n EndFunction\nEndProperty\n";
    let view = project(&[("Sample", text)]);
    let file = file(&view, "Sample");
    let outline = crate::syntax_outline(text, folio_papyrus::PapyrusDialect::Skyrim);
    let members = &outline[0].children;
    assert_eq!(members[0].kind, 12);
    assert!(members[0].detail.contains("GetValue(Int amount = 1)"));
    assert_eq!(members[1].children[0].name, "OnInit");
    assert_eq!(
        members[1].children[0].children,
        [] as [crate::DocumentSymbol; 0]
    );
    assert_eq!(members[2].children[0].name, "Get");
    view.seed_outline(file, std::sync::Arc::new(Outline::new(outline)));
    let outline = view.outline(file).unwrap();
    let results = outline.search("get").collect::<Vec<_>>();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].container, Some("Sample"));
    assert_eq!(results[1].container, Some("Value"));
    let selection = results[1].range;
    assert_eq!(&text[selection.start..selection.end], "Get");
    assert_eq!(
        outline.search("localvalue").collect::<Vec<_>>(),
        [] as [WorkspaceSymbol; 0]
    );
}

#[test]
fn declaration_and_case_insensitive_uses_share_identity() {
    let text = "Scriptname Example\nInt Property Count Auto\nFunction Use()\n Count = count + 1\nEndFunction\n";
    let view = project(&[("Example", text)]);
    let file = file(&view, "Example");
    let target = text.find("Count").unwrap();
    let refs = references(&view, file, target, true);
    assert_eq!(refs.len(), 3);
    assert_eq!(references(&view, file, target, false).len(), 2);
    assert!(matches!(
        symbol_at(&view, file, target).unwrap().symbol,
        Symbol::Member { .. }
    ));
}

#[test]
fn same_named_locals_in_different_bodies_do_not_mix() {
    let text = "Scriptname Example\nFunction A()\n Int value = 1\n value = 2\nEndFunction\nFunction B()\n Int value = 3\n value = 4\nEndFunction\n";
    let view = project(&[("Example", text)]);
    let file = file(&view, "Example");
    assert_eq!(
        references(&view, file, text.find("value").unwrap(), true).len(),
        2
    );
}

#[test]
fn types_and_inheritance_are_semantic_script_references() {
    let base = "Scriptname Base\nFunction Work()\nEndFunction\n";
    let child =
        "Scriptname Child Extends Base\nBase Property Owner Auto\nFunction Work()\nEndFunction\n";
    let view = project(&[("Base", base), ("Child", child)]);
    let base_file = file(&view, "Base");
    assert_eq!(
        references(&view, base_file, base.find("Base").unwrap(), false).len(),
        2
    );
    assert_eq!(
        implementations(&view, base_file, base.find("Base").unwrap()).len(),
        1
    );
    assert_eq!(
        implementations(&view, base_file, base.find("Work").unwrap()).len(),
        1
    );
}

#[test]
fn parameter_references_include_named_argument_labels() {
    let text = "Scriptname Example\nFunction Work(Int amount)\n Int result = amount\nEndFunction\nFunction Use()\n Work(amount=1)\nEndFunction\n";
    let view = project(&[("Example", text)]);
    let file = file(&view, "Example");
    assert_eq!(
        references(&view, file, text.find("amount").unwrap(), true).len(),
        3
    );
}

#[test]
fn script_occurrences_preserve_identifier_ranges_and_skip_unknown_types() {
    let target = "Scriptname Target\n";
    let text = "Scriptname Example Extends Target\nImport tArGeT\nTarget[] Property Owners Auto\nMissing Property Unknown Auto\nFunction Use(Target value)\n Target local = value\nEndFunction\n";
    let view = project(&[("Target", target), ("Example", text)]);
    let file = file(&view, "Example");
    let target_file = crate::tests::file(&view, "Target");
    let spans = references(&view, target_file, target.find("Target").unwrap(), false);
    assert_eq!(spans.len(), 5);
    assert!(spans.iter().all(|span| span.file == file
        && text[span.range.start..span.range.end].eq_ignore_ascii_case("Target")));
    for span in spans {
        assert_eq!(
            crate::source_declaration(&view, file, span.range.start),
            definition_of(&view, &Symbol::Script("target".into()))
        );
    }
    assert!(symbol_at(&view, file, text.find("Missing").unwrap()).is_none());
    assert!(symbol_at(&view, file, text.len()).is_none());
}

#[test]
fn selected_external_descendants_and_state_implementations_are_included() {
    use folio_format_declarations::{DeclarationBundle, Member, MemberData, Origin, Script, State};
    let text = "Scriptname Base\nFunction Work()\nEndFunction\nInt Property Count Auto\nFunction Utility() Global\nEndFunction\n";
    let mut view = project(&[("Base", text)]);
    let member = |name: &str, global| Member {
        name: name.into(),
        documentation: None,
        flags: Vec::new(),
        data: MemberData::Function {
            return_type: None,
            global,
            native: true,
            parameters: Vec::new(),
        },
    };
    let external = Script {
        name: "ExternalChild".into(),
        documentation: None,
        parent: Some("Base".into()),
        is_native: false,
        flags: Vec::new(),
        imports: Vec::new(),
        members: vec![
            member("Work", false),
            member("Count", false),
            member("Utility", false),
        ],
        states: vec![State {
            name: "Busy".into(),
            documentation: None,
            auto: false,
            members: vec![member("Work", false)],
        }],
        source: None,
    };
    let mut host = folio_analysis::AnalysisHost::new();
    host.set_external_declarations(vec![DeclarationBundle {
        format: folio_format_declarations::FORMAT.into(),
        schema: folio_format_declarations::SCHEMA_VERSION,
        profile: folio_papyrus::PapyrusDialect::Skyrim
            .declaration_profile()
            .into(),
        origin: Origin {
            source: "Synthetic".into(),
            input_digest: None,
        },
        scripts: vec![external],
    }]);
    for file in view.analysis.file_ids() {
        host.upsert(
            file,
            folio_source::Revision(1),
            view.analysis.text(file).unwrap().into(),
            view.analysis.dialect(file).unwrap(),
        )
        .unwrap();
    }
    view = IdeSnapshot::from(folio_build::ProjectAnalysisView {
        analysis: host.view(),
        sources: view.sources.clone(),
        issues: Vec::new(),
    });
    assert_eq!(
        implementation_symbols(&view, &Symbol::Script("Base".into())),
        vec![Symbol::Script("ExternalChild".into())]
    );
    assert_eq!(
        implementation_symbols(
            &view,
            &Symbol::Member {
                namespace: folio_hir::MemberNamespace::Callable,
                script: "Base".into(),
                name: "Work".into()
            }
        )
        .len(),
        2
    );
    for name in ["Count", "Utility"] {
        assert_eq!(
            implementation_symbols(
                &view,
                &Symbol::Member {
                    namespace: if name == "Count" {
                        folio_hir::MemberNamespace::Property
                    } else {
                        folio_hir::MemberNamespace::Callable
                    },
                    script: "Base".into(),
                    name: name.into()
                }
            ),
            [] as [folio_hir::Symbol; 0]
        );
    }
}

#[test]
fn only_bound_named_arguments_navigate_to_parameter_declarations() {
    let text = "ScriptName Example\nFunction Work(Int amount)\nEndFunction\nFunction Use()\n Work(AMOUNT=1, amount=2)\nEndFunction\n";
    let view = project(&[("Example", text)]);
    let file = file(&view, "Example");
    let definition = text.find("amount").unwrap();
    let first = text.find("AMOUNT").unwrap();
    let duplicate = text.rfind("amount").unwrap();
    assert_eq!(
        crate::source_declaration(&view, file, first)
            .unwrap()
            .range
            .start,
        definition
    );
    assert!(crate::source_declaration(&view, file, duplicate).is_none());
    assert_eq!(references(&view, file, definition, false).len(), 1);
}
