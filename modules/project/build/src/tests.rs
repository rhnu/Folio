use super::*;

#[path = "../tests/common/support.rs"]
pub(super) mod support;

fn source(path: &str, text: &str) -> ProjectSource {
    ProjectSource {
        package_key: "package".into(),
        canonical_path: PathBuf::from(path),
        display_path: path.into(),
        script_candidate: Path::new(path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        dialect: PapyrusDialect::Skyrim,
        text: Arc::from(text),
    }
}

#[test]
fn stable_file_identity_and_header_feedback_use_shared_analysis() {
    let mut project = ProjectAnalysis::new();
    let first = project
        .sync_sources([source("Sky.psc", "Scriptname SKY\nFunction F() Native\n")])
        .unwrap();
    let file = first.file_for("package", Path::new("Sky.psc")).unwrap();
    assert_eq!(first.issues, [] as [SourceIssue; 0]);
    let second = project
        .sync_sources([source("Sky.psc", "Scriptname Other\nFunction F() Native\n")])
        .unwrap();
    assert_eq!(second.file_for("package", Path::new("Sky.psc")), Some(file));
    assert_eq!(second.analysis.revision(file), Some(Revision(2)));
    assert_eq!(
        second.issues,
        vec![SourceIssue::NameMismatch {
            file,
            candidate: "Sky".into(),
            declared: "Other".into()
        }]
    );
    assert_eq!(first.analysis.revision(file), Some(Revision(1)));
    let empty = project.sync_sources([]).unwrap();
    assert!(empty.analysis.parse(file).is_none());
    let readded = project
        .sync_sources([source("Sky.psc", "Scriptname Sky\n")])
        .unwrap();
    assert_eq!(
        readded.file_for("package", Path::new("Sky.psc")),
        Some(file)
    );
    assert_eq!(readded.analysis.revision(file), Some(Revision(4)));
}

#[test]
fn duplicate_project_source_keeps_previous_generation() {
    let mut project = ProjectAnalysis::new();
    let first = project
        .sync_sources([source("One.psc", "Scriptname One\n")])
        .unwrap();
    let failure = project.sync_sources([
        source("Two.psc", "Scriptname Two\n"),
        source("Two.psc", "Scriptname Two\n"),
    ]);
    assert!(matches!(
        failure,
        Err(ProjectionError::DuplicateSource { .. })
    ));
    let same = project
        .sync_sources([source("One.psc", "Scriptname One\n")])
        .unwrap();
    assert_eq!(same.analysis.generation(), first.analysis.generation());
}

#[test]
fn cached_projection_keeps_source_edits_and_language_policy_current() {
    let mut loaded = support::fixture("Scriptname Root\n", "Root");
    support::add_declarations(&mut loaded, "api", support::declarations());
    let mut service = ProjectAnalysis::new();
    let first = service.sync_project(&support::resolve(&loaded)).unwrap();
    let first = first.view();
    let file = first.analysis.file_ids().next().unwrap();
    loaded.source_inputs[0].text = Arc::from("Scriptname Other\n");
    loaded.root.manifest.compilation.fill_missing_arguments = true;
    let mut flag = folio_profiles::UserFlag::from("Custom");
    flag.bit = Some(2);
    loaded
        .root
        .manifest
        .compilation
        .user_flags
        .push(flag.clone());
    let edited = service.sync_project(&support::resolve(&loaded)).unwrap();
    let edited = edited.view();
    assert!(
        matches!(edited.issues.as_slice(), [SourceIssue::NameMismatch { declared, .. }] if declared == "Other")
    );
    assert_eq!(edited.analysis.revision(file), Some(Revision(2)));
    assert!(edited.analysis.fill_missing_arguments());
    assert_eq!(edited.analysis.user_flags(), &[flag]);
    assert_eq!(first.analysis.text(file), Some("Scriptname Root\n"));
}

#[test]
fn projection_refreshes_replaced_declaration_content_and_root_selection() {
    let mut loaded = support::fixture("Scriptname Root\n", "Root");
    support::add_declarations(&mut loaded, "api", support::declarations());
    let mut service = ProjectAnalysis::new();
    let first = service.sync_project(&support::resolve(&loaded)).unwrap();
    let first = first.view();
    // Documentation can change without changing semantic provider identity.
    let bundle = Arc::make_mut(loaded.declaration_bundles.get_mut("dependency:0").unwrap());
    bundle
        .scripts
        .iter_mut()
        .find(|script| script.name == "Actor")
        .unwrap()
        .documentation = Some("Updated API".into());
    let updated = service.sync_project(&support::resolve(&loaded)).unwrap();
    let updated = updated.view();
    let actor = updated
        .analysis
        .external_declarations()
        .iter()
        .flat_map(|bundle| &bundle.scripts)
        .find(|script| script.name == "Actor")
        .unwrap();
    assert_eq!(actor.documentation.as_deref(), Some("Updated API"));
    assert!(
        first
            .analysis
            .external_declarations()
            .iter()
            .flat_map(|bundle| &bundle.scripts)
            .find(|script| script.name == "Actor")
            .unwrap()
            .documentation
            .is_none()
    );
    loaded.root.source_files[0].script_candidate = "Actor".into();
    loaded.source_inputs[0].script_candidate = "Actor".into();
    loaded.source_inputs[0].text = Arc::from("Scriptname Actor\n");
    let selected = service.sync_project(&support::resolve(&loaded)).unwrap();
    let selected = selected.view();
    assert!(
        selected
            .analysis
            .external_declarations()
            .iter()
            .flat_map(|bundle| &bundle.scripts)
            .all(|script| script.name != "Actor")
    );
    assert_eq!(
        selected.diagnostics(),
        [] as [folio_diagnostics::Diagnostic; 0]
    );
}

#[test]
fn cached_projection_rejects_missing_selected_source_without_removing_previous_file() {
    let mut loaded = support::fixture("Scriptname Root\n", "Root");
    let mut service = ProjectAnalysis::new();
    let first = service.sync_project(&support::resolve(&loaded)).unwrap();
    let first = first.view();
    loaded.source_inputs.clear();
    assert!(matches!(
        service.sync_project(&support::resolve(&loaded)),
        Err(ProjectionError::MissingSelectedProvider)
    ));
    assert_eq!(
        service.analysis.view().generation(),
        first.analysis.generation()
    );
}

#[test]
fn missing_selected_dependency_does_not_publish_an_empty_api() {
    let mut loaded = support::fixture("Scriptname Root\n", "Root");
    support::add_declarations(&mut loaded, "api", support::declarations());
    let mut service = ProjectAnalysis::new();
    let original = service.sync_project(&support::resolve(&loaded)).unwrap();
    loaded.dependencies[0].source_key = "unmapped-dependency".into();
    let changed = loaded.resolve().unwrap();
    assert!(matches!(
        service.sync_project(&changed),
        Err(ProjectionError::MissingDeclaration(_))
    ));
    assert_eq!(
        service.analysis.view().generation(),
        original.view().analysis.generation()
    );
    assert!(original.view().analysis.external_script("Actor").is_some());
}

#[test]
fn changing_only_artifact_options_reuses_analysis_but_preserves_both_contexts() {
    let mut loaded = support::fixture("Scriptname Root\n", "Root");
    let mut service = ProjectAnalysis::new();
    let original = service.sync_project(&support::resolve(&loaded)).unwrap();
    loaded.root.manifest.compilation.build.debug_info = false;
    let updated = service.sync_project(&support::resolve(&loaded)).unwrap();
    assert_eq!(
        original.view().analysis.generation(),
        updated.view().analysis.generation()
    );
    assert!(original.project().context().build.debug_info);
    assert!(!updated.project().context().build.debug_info);
}

#[test]
fn live_root_edits_and_discard_keep_file_identity_and_snapshot_isolation() {
    let disk = support::resolve(&support::fixture("Scriptname Root\n", "Root"));
    let path = disk.loaded().source_inputs[0].canonical_path.clone();
    let mut service = ProjectAnalysis::new();
    let first = service.sync_project(&disk).unwrap();
    let file = first.view().analysis.file_ids().next().unwrap();
    let edited = disk
        .with_overlays(BTreeMap::from([(path, Arc::from("Scriptname Other\n"))]))
        .unwrap();
    let live = service.sync_project(&edited).unwrap();
    let repeated = service.sync_project(&edited).unwrap();
    let closed = service.sync_project(&disk).unwrap();
    assert_eq!(first.view().analysis.text(file), Some("Scriptname Root\n"));
    assert_eq!(live.view().analysis.text(file), Some("Scriptname Other\n"));
    assert!(matches!(
        live.view().issues.as_slice(),
        [SourceIssue::NameMismatch { .. }]
    ));
    assert_eq!(
        repeated.view().analysis.revision(file),
        live.view().analysis.revision(file)
    );
    assert_eq!(closed.view().analysis.text(file), Some("Scriptname Root\n"));
    assert_eq!(closed.view().issues, [] as [SourceIssue; 0]);
}
