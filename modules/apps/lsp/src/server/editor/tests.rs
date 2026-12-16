use std::path::PathBuf;

use folio_build::ProjectAnalysis;
use folio_format_declarations::DeclarationBundle;
use folio_papyrus::PapyrusDialect;
use folio_project_model::{
    DeclarationLocation, DeclaredScript, LoadedDependency, LoadedRoot, SourceFile, SourceId,
};
use folio_project_resolve::{
    LoadedProject,
    io::{FolioHome, InputSnapshot, LoadedSourceInput, WatchPlan},
};

use super::*;
use crate::{protocol::path_to_uri, server::documents::SessionDocuments};

mod language_hover;

#[test]
fn response_publication_may_reuse_the_completed_request_identity() {
    let pending = Mutex::new(BTreeSet::from(["1".to_owned(), "other".to_owned()]));
    let cancelled = Mutex::new(BTreeSet::from(["1".to_owned()]));
    finish_request(&pending, &cancelled, "1", || {
        assert!(!pending.lock().unwrap().contains("1"));
        assert!(!cancelled.lock().unwrap().contains("1"));
        // A response consumer may immediately register and cancel a new request with this id.
        pending.lock().unwrap().insert("1".into());
        cancelled.lock().unwrap().insert("1".into());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        *pending.lock().unwrap(),
        BTreeSet::from(["1".into(), "other".into()])
    );
    assert!(cancelled.lock().unwrap().contains("1"));
}

#[test]
fn only_identical_automatic_requests_are_coalesced() {
    let first = json!({"textDocument":{"uri":"file:///Demo.psc"},
        "range":{"start":{"line":0,"character":0},"end":{"line":4,"character":0}}});
    let mut other = first.clone();
    other["range"]["end"]["line"] = json!(8);
    let hints = query_meta("demo", "1", 2, "textDocument/inlayHint", &first);
    assert!(!hints.interactive);
    assert!(hints.coalesce_key.is_some());
    assert_eq!(
        hints.coalesce_key,
        query_meta("demo", "2", 2, "textDocument/inlayHint", &first).coalesce_key
    );
    assert_ne!(
        hints.coalesce_key,
        query_meta("demo", "3", 2, "textDocument/inlayHint", &other).coalesce_key
    );
    for method in [
        "textDocument/hover",
        "textDocument/completion",
        "textDocument/signatureHelp",
    ] {
        let meta = query_meta("demo", "4", 2, method, &first);
        assert!(meta.interactive);
        assert!(meta.coalesce_key.is_none());
    }
    assert!(
        query_meta("demo", "5", 2, "codeLens/resolve", &first)
            .coalesce_key
            .is_none()
    );
}

const SOURCE: &str = "ScriptName Demo\n{Demo documentation.}\nInt Function Add(Int left, Int right = 2)\n{Adds values.}\n Return left + right\nEndFunction\nInt Function Use()\n Return Add(1)\nEndFunction\n";

fn context() -> QueryContext { context_source(SOURCE) }

fn context_source(source: &str) -> QueryContext { context_project(source, None, None) }

fn context_project(
    source: &str,
    api: Option<DeclarationBundle>,
    psc: Option<&str>,
) -> QueryContext {
    let mut manifest = String::from(
        "[package]\nname='demo'\nversion='0.1.0'\n[languages.papyrus]\ndialect='skyrim'\nextensions=['psc']\n[build]\ntarget='skyrim-se'\nprofile='dev'\nemit=['pex']\n",
    );
    if api.is_some() {
        manifest.push_str("\n[[dependencies]]\nname='api'\n");
        manifest.push_str(if psc.is_some() {
            "kind='psc'\npath='../api'\n"
        } else {
            "kind='decl'\npath='../api.json'\n"
        });
    }
    let manifest = folio_project_resolve::manifest::parse("folio.toml", &manifest).unwrap();
    let mut loaded = LoadedProject {
        root_key: "D:/synthetic/src/folio.toml".into(),
        root: LoadedRoot {
            source_key: "D:/synthetic/src/folio.toml".into(),
            source_id: SourceId::Project,
            manifest,
            source_files: vec![SourceFile {
                path: "Demo.psc".into(),
                display_path: "Demo.psc".into(),
                script_candidate: "Demo".into(),
            }],
        },
        source_inputs: vec![LoadedSourceInput {
            package_key: "D:/synthetic/src/folio.toml".into(),
            canonical_path: PathBuf::from("D:/synthetic/src/Demo.psc"),
            display_path: "Demo.psc".into(),
            script_candidate: "Demo".into(),
            text: Arc::from(source),
        }],
        dependencies: Vec::new(),
        declaration_bundles: BTreeMap::new(),
        input_snapshots: Vec::new(),
        watch_plan: WatchPlan::default(),
        folio_home: FolioHome {
            path: PathBuf::from("D:/synthetic/home"),
        },
    };
    if let Some(bundle) = api {
        let spec = &loaded.root.manifest.dependencies[0];
        let script = &bundle.scripts[0];
        loaded.dependencies.push(LoadedDependency {
            source_key: "dependency:0".into(),
            source_id: SourceId::Dependency {
                index: 0,
                kind: spec.kind,
                path: spec.path.value.clone(),
                digest: folio_format_declarations::semantic_digest(&bundle),
            },
            kind: spec.kind,
            name: "api".into(),
            declared_path: spec.path.value.clone(),
            canonical_path: PathBuf::from("D:/synthetic/api"),
            declaration: spec.path.span.clone(),
            profile: bundle.profile.clone(),
            scripts: vec![DeclaredScript {
                name: script.name.clone(),
                location: DeclarationLocation {
                    carrier_path: spec.path.value.clone(),
                    script_name: script.name.clone(),
                    source_path: script.source.as_ref().map(|source| source.path.clone()),
                    line: script.source.as_ref().map(|source| source.line),
                    column: script.source.as_ref().map(|source| source.column),
                },
            }],
        });
        loaded
            .declaration_bundles
            .insert("dependency:0".into(), Arc::new(bundle));
    }
    if let Some(psc) = psc {
        loaded.input_snapshots.push(InputSnapshot::File {
            path: PathBuf::from("D:/synthetic/api/External.psc"),
            bytes: Arc::from(psc.as_bytes()),
        });
    }
    let snapshot = ProjectAnalysis::new()
        .sync_project(&loaded.resolve().unwrap())
        .unwrap();
    let project = EditorProject::new(&snapshot, None);
    let file = *project.documents.paths.values().next().unwrap();
    QueryContext {
        project_id: "demo".into(),
        project,
        opened: OpenUris::default(),
        versions: BTreeMap::from([(file, 7)]),
        encoding: PositionEncoding::Utf16,
        generation: 4,
        settings: settings::EditorSettings::default(),
        markdown: true,
        commands: true,
        virtual_documents: true,
        completions: CompletionCache::default(),
    }
}

fn query(context: &QueryContext, byte: usize) -> Value {
    let position = folio_ide::position(SOURCE, byte, context.encoding).unwrap();
    json!({"textDocument":{"uri":context.project.documents.uris.keys().next().unwrap()},
        "position":{"line":position.line,"character":position.character}})
}

#[test]
fn opened_alias_owns_navigation_and_versioned_workspace_edits() {
    let mut context = context();
    let path = context
        .project
        .documents
        .paths
        .keys()
        .next()
        .unwrap()
        .clone();
    let uri = "file:///D:/link/My%20Demo.psc";
    let mut documents = SessionDocuments::default();
    documents
        .open(uri, 7, Arc::from(SOURCE), |_| Some(path))
        .unwrap();
    context.opened = documents.opened;
    let mut params = query(&context, SOURCE.rfind("left +").unwrap());
    params["textDocument"]["uri"] = json!(uri);
    let location = context.answer("textDocument/definition", &params).unwrap();
    assert_eq!(location["uri"], uri);
    params["newName"] = json!("first");
    let result = context.answer("textDocument/rename", &params).unwrap();
    assert_eq!(
        result["documentChanges"][0]["textDocument"],
        json!({"uri":uri,"version":7})
    );
}

#[test]
fn reopened_disk_path_does_not_capture_an_existing_dependency_buffer() {
    let source = "ScriptName External\nFunction Run() Native\n";
    let mut context = language_hover::dependency(source);
    let uri = context
        .project
        .documents
        .uris
        .keys()
        .next()
        .unwrap()
        .clone();
    let path = context
        .project
        .documents
        .external_paths
        .keys()
        .next()
        .unwrap()
        .clone();
    let mut documents = SessionDocuments::default();
    documents
        .open(&uri, 7, Arc::from(source), |_| Some(path))
        .unwrap();
    context.opened = documents.opened;
    assert_eq!(context.file(&uri), None);
    assert_eq!(context.document_source(&uri).as_deref(), Some(source));
    let view = &context.project.view;
    let file = view.analysis.file_ids().next().unwrap();
    let outline = view.outline(file).unwrap();
    let symbols = outline.search("demo").collect::<Vec<_>>();
    assert_eq!(symbols.len(), 1);
    assert!(
        context
            .source_location(SourceSpan {
                file,
                range: symbols[0].range
            })
            .is_none()
    );
}

#[test]
fn unsupported_documents_return_protocol_appropriate_empty_results() {
    assert_eq!(
        empty_answer("textDocument/semanticTokens/full"),
        json!({"data":[]})
    );
    assert_eq!(empty_answer("textDocument/codeLens"), json!([]));
    assert_eq!(empty_answer("textDocument/signatureHelp"), Value::Null);
}

#[test]
fn completion_resolution_preserves_the_candidate_and_adds_selected_documentation() {
    let context = context();
    let result = context
        .answer(
            "textDocument/completion",
            &query(&context, SOURCE.rfind("Add(1)").unwrap()),
        )
        .unwrap();
    let item = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "Add")
        .unwrap();
    assert!(item.get("documentation").is_none());
    assert_eq!(item["data"]["project"], context.project_id);
    let mut other = item.clone();
    other["data"]["project"] = json!("other");
    assert_eq!(
        context
            .answer("completionItem/resolve", &other)
            .unwrap_err()
            .0,
        -32801
    );
    let resolved = context.answer("completionItem/resolve", item).unwrap();
    assert_eq!(resolved["textEdit"], item["textEdit"]);
    assert!(
        resolved["detail"]
            .as_str()
            .unwrap()
            .contains("Int Function Add")
    );
    assert!(
        resolved["documentation"]["value"]
            .as_str()
            .unwrap()
            .contains("Adds values.")
    );
    context.completions.clear();
    assert_eq!(
        context
            .answer("completionItem/resolve", item)
            .unwrap_err()
            .0,
        -32801
    );
}

#[test]
fn hover_has_owner_complete_declaration_documentation_and_navigation() {
    let context = context();
    let result = context
        .answer(
            "textDocument/hover",
            &query(&context, SOURCE.rfind("Add(1)").unwrap()),
        )
        .unwrap();
    let text = result["contents"]["value"].as_str().unwrap();
    let link = text.split_once("command:folio.showReferences?").unwrap().1;
    let encoded = link.split_once(')').unwrap().0;
    let args: Value =
        serde_json::from_str(&crate::protocol::percent_decode(encoded).unwrap()).unwrap();
    let anchor = query(&context, SOURCE.rfind("Add(1)").unwrap());
    assert_eq!(
        args,
        json!([
            anchor["textDocument"]["uri"],
            anchor["position"],
            context.project_id,
            context.generation
        ])
    );
    let mut sections = text.split("\n\n---\n\n");
    let header = sections.next().unwrap();
    assert!(header.starts_with("Demo · demo 0.1.0"));
    assert!(header.contains("Demo.psc"));
    assert!(header.contains("Int Function Add(Int left, Int right = 2)"));
    assert!(sections.next().unwrap().contains("Adds values."));
    assert!(
        sections
            .next()
            .unwrap()
            .contains("command:folio.openLocation?")
    );
    let mut context = context;
    context.settings.hover.documentation = false;
    let result = context
        .answer(
            "textDocument/hover",
            &query(&context, SOURCE.rfind("Add(1)").unwrap()),
        )
        .unwrap();
    assert!(
        !result["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Adds values.")
    );
    context.settings.hover.details = false;
    let result = context
        .answer(
            "textDocument/hover",
            &query(&context, SOURCE.rfind("Add(1)").unwrap()),
        )
        .unwrap();
    assert!(
        !result["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("command:")
    );
}

#[test]
fn virtual_unknown_callable_navigation_uses_exact_generated_member_position() {
    let bundle=serde_json::from_value(json!({
        "format":"folio-declarations","schema":2,"profile":"papyrus-skyrim","origin":{"source":"fixture"},
        "scripts":[{"name":"External","documentation":"External API.","members":[{
            "name":"Run","documentation":"Runs a value.","kind":"unknown-callable","return_type":"Int",
            "parameters":[{"name":"value","ty":"Int","default":{"kind":"unknown"}}]
        }]}]
    })).unwrap();
    let context = context_project(SOURCE, Some(bundle), None);
    let other = Symbol::Member {
        namespace: folio_hir::MemberNamespace::Property,
        script: "External".into(),
        name: "Run".into(),
    };
    assert!(context.declaration_location(&other).is_none());
    let symbol = Symbol::Member {
        namespace: folio_hir::MemberNamespace::Callable,
        script: "External".into(),
        name: "Run".into(),
    };
    let location = context.declaration_location(&symbol).unwrap();
    assert_eq!(location["uri"], "folio-declaration:/demo/External.psc");
    let params =
        json!({"textDocument":{"uri":location["uri"]},"position":location["range"]["start"]});
    let document = context
        .answer("folio/declarationContent", &json!({"uri":location["uri"]}))
        .unwrap();
    let text = document["text"].as_str().unwrap();
    let range = crate::protocol::parse_range(&location["range"]).unwrap();
    let start = folio_ide::offset(text, range.start, context.encoding).unwrap();
    let end = folio_ide::offset(text, range.end, context.encoding).unwrap();
    assert_eq!(&text[start..end], "Run");
    let result = context.answer("textDocument/hover", &params).unwrap();
    let hover = result["contents"]["value"].as_str().unwrap();
    assert!(hover.contains("Callable Run(Int value)"));
    assert!(hover.contains("Runs a value."));
    assert!(hover.contains("Defaults not recoverable from PEX"));
    assert!(!hover.contains("Function Run"));
}

#[test]
fn reference_lens_resolves_to_the_real_call() {
    let context = context();
    let uri = context.project.documents.uris.keys().next().unwrap();
    let lenses = context
        .answer(
            "textDocument/codeLens",
            &json!({"textDocument":{"uri":uri}}),
        )
        .unwrap();
    let target = lenses
        .as_array()
        .unwrap()
        .iter()
        .find(|lens| lens["data"]["kind"] == "references" && lens["range"]["start"]["line"] == 2)
        .unwrap();
    let result = context.answer("codeLens/resolve", target).unwrap();
    assert_eq!(result["command"]["title"], "1 project references");
    let args = &result["command"]["arguments"];
    assert_eq!(
        *args,
        json!([
            uri,
            target["range"]["start"],
            context.project_id,
            context.generation
        ])
    );
    let references = context.answer("textDocument/references", &json!({
        "textDocument":{"uri":args[0]},"position":args[1],"context":{"includeDeclaration":false},
        "folioProject":args[2],"folioGeneration":args[3]
    })).unwrap();
    let locations = references.as_array().unwrap();
    assert_eq!(locations.len(), 1);
    assert_eq!(
        locations[0]["range"]["start"],
        json!({"line":7,"character":8})
    );
    let mut stale = target.clone();
    stale["data"]["project"] = json!("other");
    assert_eq!(
        context.answer("codeLens/resolve", &stale).unwrap_err().0,
        -32801
    );
    stale["data"]["project"] = json!(context.project_id);
    stale["data"]["generation"] = json!(3);
    assert_eq!(
        context.answer("codeLens/resolve", &stale).unwrap_err().0,
        -32801
    );
}

#[test]
fn implementation_lenses_apply_to_scripts_and_instance_callables() {
    let source = "ScriptName Demo\nInt Property Amount Auto\nFunction Utility() Global\nEndFunction\nFunction Run()\nEndFunction\n";
    let context = context_source(source);
    let uri = context.project.documents.uris.keys().next().unwrap();
    let lenses = context
        .answer(
            "textDocument/codeLens",
            &json!({"textDocument":{"uri":uri}}),
        )
        .unwrap();
    let hierarchy_lines = lenses
        .as_array()
        .unwrap()
        .iter()
        .filter(|lens| lens["data"]["kind"] == "implementations")
        .map(|lens| lens["range"]["start"]["line"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(hierarchy_lines, vec![0, 4]);
    for line in [1, 2] {
        assert!(lenses.as_array().unwrap().iter().any(|lens| {
            lens["data"]["kind"] == "references" && lens["range"]["start"]["line"] == line
        }));
    }
}

#[test]
fn rename_returns_versioned_edits_for_declaration_and_use() {
    let context = context();
    let mut params = query(&context, SOURCE.find("left,").unwrap());
    params["newName"] = json!("first");
    let result = context.answer("textDocument/rename", &params).unwrap();
    let documents = result["documentChanges"].as_array().unwrap();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0]["textDocument"]["version"], 7);
    let edits = documents[0]["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 2);
    assert!(edits.iter().all(|edit| edit["newText"] == "first"));
    assert!(
        edits
            .iter()
            .any(|edit| edit["range"]["start"] == json!({"line":2,"character":21}))
    );
    assert!(
        edits
            .iter()
            .any(|edit| edit["range"]["start"] == json!({"line":4,"character":8}))
    );
}
