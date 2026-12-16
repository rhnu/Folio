use super::*;
use crate::io::project::{LoadedSourceInput, SourceFile, tests::project};

fn disk_source() -> (ResolvedProject, PathBuf) {
    let mut loaded = project();
    let source = "Source/Scripts/Main.psc";
    let path = PathBuf::from("D:/workspace").join(source);
    let text = "ScriptName Main\n";
    loaded.root.source_files.push(SourceFile {
        path: source.into(),
        display_path: source.into(),
        script_candidate: "Main".into(),
    });
    loaded.source_inputs.push(LoadedSourceInput {
        package_key: loaded.root_key.clone(),
        display_path: source.into(),
        canonical_path: path.clone(),
        text: Arc::from(text),
        script_candidate: "Main".into(),
    });
    loaded.input_snapshots.push(InputSnapshot::File {
        path: path.clone(),
        bytes: Arc::from(text.as_bytes()),
    });
    (loaded.resolve().unwrap(), path)
}

#[test]
fn identical_sources_reuse_the_revision_and_changes_update_text_and_physical_bytes_together() {
    let (disk, path) = disk_source();
    let unchanged = disk
        .with_source_bytes(BTreeMap::from([(
            path.clone(),
            Arc::from("ScriptName Main\n".as_bytes()),
        )]))
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&unchanged.disk, &disk.disk));
    let bytes: Arc<[u8]> = Arc::from("\u{feff}ScriptName Main Hidden\n".as_bytes());
    let edited = disk
        .with_source_bytes(BTreeMap::from([(path.clone(), Arc::clone(&bytes))]))
        .unwrap()
        .unwrap();
    assert!(std::ptr::eq(disk.metadata(), edited.metadata()));
    assert_eq!(&*disk.loaded().source_inputs[0].text, "ScriptName Main\n");
    assert_eq!(
        &*edited.loaded().source_inputs[0].text,
        "ScriptName Main Hidden\n"
    );
    assert!(
        edited
            .loaded()
            .input_snapshots
            .contains(&InputSnapshot::File { path, bytes })
    );
}

#[test]
fn new_sources_and_dependency_overlaps_require_full_selection() {
    let (disk, path) = disk_source();
    assert!(disk.ordinary_root(&path));
    assert!(!disk.ordinary_root(&path.with_file_name("Extra.psc")));
    let mut overlap = disk.loaded().clone();
    overlap.dependencies[0].canonical_path = path.parent().unwrap().into();
    let overlap = overlap.resolve().unwrap();
    assert!(!overlap.ordinary_root(&path));
}

#[test]
fn invalid_source_update_never_replaces_the_disk_text() {
    let (disk, path) = disk_source();
    assert!(matches!(
        disk.with_source_bytes(BTreeMap::from([(path, Arc::from([0xFF]))])),
        Err(LoadError::SourceDeclarations { .. })
    ));
    assert_eq!(&*disk.loaded().source_inputs[0].text, "ScriptName Main\n");
}

#[test]
fn root_text_edits_reuse_the_live_dependency_selection_until_the_dependency_closes() {
    let (disk, root) = disk_source();
    let api = disk.declaration_source("External").unwrap().unwrap().0;
    let mut buffers = BTreeMap::from([(
        api.clone(),
        Arc::from("ScriptName External\nInt Function Run() Native\n"),
    )]);
    let live = disk.with_overlays(buffers.clone()).unwrap();
    assert_ne!(
        live.loaded().dependencies[0].source_id,
        disk.loaded().dependencies[0].source_id
    );
    buffers.insert(root.clone(), Arc::from("ScriptName Main Hidden\n"));
    let edited = live.with_overlays(buffers.clone()).unwrap();
    assert!(std::ptr::eq(live.metadata(), edited.metadata()));
    assert_eq!(
        &**edited.source_text(edited.disk_source(&root).unwrap()),
        "ScriptName Main Hidden\n"
    );
    buffers.remove(&api);
    let closed = edited.with_overlays(buffers).unwrap();
    assert_eq!(
        closed.loaded().dependencies[0].source_id,
        disk.loaded().dependencies[0].source_id
    );
}
