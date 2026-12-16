use folio_project_model::{DeclarationLocation, DeclaredScript, LoadedDependency, LoadedRoot};

use super::{
    super::{FolioHome, WatchPlan},
    *,
};

pub(super) fn project() -> LoadedProject {
    let manifest=crate::manifest::parse("folio.toml",
        "[package]\nname='demo'\nversion='0.1.0'\n[languages.papyrus]\ndialect='skyrim'\nextensions=['psc']\n[build]\ntarget='skyrim-se'\nprofile='dev'\nemit=['pex']\n[[dependencies]]\nname='api'\nkind='psc'\npath='../api'\nencoding='windows1252'\n").unwrap();
    let source = "ScriptName External\nString Function Run() Native\n{Original documentation.}\n";
    let bundle = generate(
        GenerationOptions {
            source: "dependency/0",
            dialect: manifest.compilation.dialect,
        },
        &[SourceInput {
            path: "External.psc",
            text: source,
        }],
    )
    .unwrap();
    let specification = &manifest.dependencies[0];
    let dependency = LoadedDependency {
        source_key: "dependency:0".into(),
        source_id: SourceId::Dependency {
            index: 0,
            kind: DependencyKind::Psc,
            path: "../api".into(),
            digest: semantic_digest(&bundle),
        },
        kind: DependencyKind::Psc,
        name: "api".into(),
        declared_path: "../api".into(),
        canonical_path: PathBuf::from("D:/synthetic/api"),
        declaration: specification.path.span.clone(),
        profile: bundle.profile.clone(),
        scripts: bundle
            .scripts
            .iter()
            .map(|script| DeclaredScript {
                name: script.name.clone(),
                location: DeclarationLocation {
                    carrier_path: "../api".into(),
                    script_name: script.name.to_ascii_lowercase(),
                    source_path: Some("External.psc".into()),
                    line: Some(1),
                    column: Some(1),
                },
            })
            .collect(),
    };
    LoadedProject {
        root_key: "root".into(),
        root: LoadedRoot {
            source_key: "root".into(),
            source_id: SourceId::Project,
            manifest,
            source_files: Vec::new(),
        },
        dependencies: vec![dependency],
        declaration_bundles: BTreeMap::from([("dependency:0".into(), Arc::new(bundle))]),
        source_inputs: Vec::new(),
        input_snapshots: vec![InputSnapshot::File {
            path: PathBuf::from("D:/synthetic/api/External.psc"),
            bytes: Arc::from(source.as_bytes()),
        }],
        watch_plan: WatchPlan::default(),
        folio_home: FolioHome {
            path: PathBuf::from("D:/synthetic/home"),
        },
    }
}

#[test]
fn opening_a_dependency_or_editing_only_its_body_keeps_the_selected_graph() {
    let disk = project().resolve().unwrap();
    let (path, source) = disk.declaration_source("External").unwrap().unwrap();
    let amended: Arc<str> = format!("{source}; editor-only comment\n").into();
    for text in [source, amended] {
        let revision = disk
            .with_overlays(BTreeMap::from([(path.clone(), Arc::clone(&text))]))
            .unwrap();
        assert!(std::ptr::eq(revision.metadata(), disk.metadata()));
        assert_eq!(
            revision.declaration_source("External").unwrap().unwrap().1,
            text
        );
    }
}

#[test]
fn dependency_buffers_update_docs_and_navigation_without_compiling_bodies() {
    let loaded = project();
    let original_id = loaded.dependencies[0].source_id.clone();
    let path = PathBuf::from("D:/synthetic/api/External.psc");
    let text = Arc::<str>::from(
        "; unsaved\nScriptName External\nString Function Run() Native\n{New café documentation.}\n",
    );
    let buffers = BTreeMap::from([(path.clone(), Arc::clone(&text))]);
    let disk = loaded.resolve().unwrap();
    let revision = disk.with_overlays(buffers).unwrap();
    let loaded = revision.loaded();
    assert_eq!(loaded.dependencies[0].source_id, original_id);
    assert_eq!(loaded.dependencies[0].scripts[0].location.line, Some(2));
    assert_eq!(
        loaded.declaration_bundles["dependency:0"].scripts[0].members[0]
            .documentation
            .as_deref(),
        Some("New café documentation.")
    );
    assert!(loaded.source_inputs.is_empty());
    let (selected_path, selected_text) = revision.declaration_source("External").unwrap().unwrap();
    let original = disk.declaration_source("External").unwrap().unwrap();
    assert!(original.1.contains("Original documentation"));
    assert_eq!(selected_path, path);
    assert_eq!(selected_text, text);
}

#[test]
fn dependency_signature_edits_change_provider_identity_and_reject_wrong_filenames() {
    let disk = project().resolve().unwrap();
    let original_id = disk.loaded().dependencies[0].source_id.clone();
    let path = PathBuf::from("D:/synthetic/api/External.psc");
    let changed = disk
        .with_overlays(BTreeMap::from([(
            path.clone(),
            Arc::from("ScriptName External\nInt Function Run(Int count = 3) Native\n"),
        )]))
        .unwrap();
    assert_ne!(changed.loaded().dependencies[0].source_id, original_id);
    assert!(
        disk.with_overlays(BTreeMap::from([(path, Arc::from("ScriptName Wrong\n"))]))
            .is_err()
    );
    assert_eq!(disk.loaded().dependencies[0].source_id, original_id);
}

#[test]
fn root_edits_share_the_disk_selection_until_membership_changes() {
    let mut loaded = project();
    loaded.root_key = "D:/workspace/folio.toml".into();
    let first = "Source/Scripts/Root.psc";
    let path = PathBuf::from("D:/workspace").join(first);
    loaded.root.source_files.push(SourceFile {
        path: first.into(),
        display_path: first.into(),
        script_candidate: "Root".into(),
    });
    loaded.source_inputs.push(LoadedSourceInput {
        package_key: loaded.root_key.clone(),
        display_path: first.into(),
        canonical_path: path.clone(),
        text: Arc::from("ScriptName Root\n"),
        script_candidate: "Root".into(),
    });
    let disk = loaded.resolve().unwrap();
    let changed = disk
        .with_overlays(BTreeMap::from([(
            path,
            Arc::from("ScriptName Root Hidden\n"),
        )]))
        .unwrap();
    let input = &disk.loaded().source_inputs[0];
    assert_eq!(disk.source_text(input).as_ref(), "ScriptName Root\n");
    assert_eq!(
        changed.source_text(input).as_ref(),
        "ScriptName Root Hidden\n"
    );
    assert!(std::ptr::eq(disk.metadata(), changed.metadata()));

    let added = disk
        .with_overlays(BTreeMap::from([
            (
                PathBuf::from("D:/workspace/Source/Scripts/new/Extra.psc"),
                Arc::from("ScriptName Extra\n"),
            ),
            (
                PathBuf::from("D:/workspace/other/Outside.psc"),
                Arc::from("ScriptName Outside\n"),
            ),
        ]))
        .unwrap();
    assert!(
        added
            .metadata()
            .scripts
            .iter()
            .any(|script| script.script == "extra")
    );
    assert!(
        !added
            .metadata()
            .scripts
            .iter()
            .any(|script| script.script == "outside")
    );
    assert!(
        !disk
            .metadata()
            .scripts
            .iter()
            .any(|script| script.script == "extra")
    );
}

#[test]
fn replacing_buffers_restores_the_original_provider_and_drops_closed_roots() {
    let mut loaded = project();
    loaded.root_key = "D:/workspace/folio.toml".into();
    let disk = loaded.resolve().unwrap();
    let root = PathBuf::from("D:/workspace/Source/Scripts/Extra.psc");
    let dependency = PathBuf::from("D:/synthetic/api/External.psc");
    let edit = Arc::<str>::from("ScriptName External\nInt Function Run(Int n) Native\n");
    let edited = disk
        .with_overlays(BTreeMap::from([
            (root.clone(), Arc::from("ScriptName Extra\n")),
            (dependency, Arc::clone(&edit)),
        ]))
        .unwrap();
    let root_only = edited
        .with_overlays(BTreeMap::from([(
            root,
            Arc::from("ScriptName Extra Hidden\n"),
        )]))
        .unwrap();
    let closed = root_only.with_overlays(BTreeMap::new()).unwrap();

    assert_eq!(
        edited.declaration_source("external").unwrap().unwrap().1,
        edit
    );
    assert_eq!(
        root_only.declaration_source("external").unwrap(),
        disk.declaration_source("external").unwrap()
    );
    assert_eq!(root_only.loaded().dependencies, disk.loaded().dependencies);
    assert_eq!(root_only.loaded().source_inputs.len(), 1);
    assert_eq!(closed.metadata(), disk.metadata());
    assert!(closed.loaded().source_inputs.is_empty());
}
