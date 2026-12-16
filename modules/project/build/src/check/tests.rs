use std::sync::Arc;

use folio_project_model::SourceFile;
use folio_project_resolve::io::LoadedSourceInput;

use super::*;
use crate::{ProjectAnalysis, tests::support};

const TOO_LARGE: &str =
    "ScriptName Root\nFunction F()\n Int[] values = new Int[129]\nEndFunction\n";

#[test]
fn target_checks_reject_an_out_of_range_size_at_its_literal_even_with_an_invalid_sibling() {
    let mut loaded = support::fixture(TOO_LARGE, "Root");
    loaded.root.source_files.push(SourceFile {
        path: "src/Other.psc".into(),
        display_path: "src/Other.psc".into(),
        script_candidate: "Other".into(),
    });
    loaded.source_inputs.push(LoadedSourceInput {
        package_key: loaded.root_key.clone(),
        canonical_path: "C:/workspace/src/Other.psc".into(),
        display_path: "src/Other.psc".into(),
        script_candidate: "Other".into(),
        text: Arc::from("ScriptName Other\nFunction Test()\n Missing()\nEndFunction\n"),
    });
    let snapshot = ProjectAnalysis::new()
        .sync_project(&loaded.resolve().unwrap())
        .unwrap();
    let (_, diagnostics) = analyze(&snapshot, &|| false, |_, _, _| {
        panic!("invalid sources cannot emit")
    })
    .unwrap();
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect::<Vec<_>>();
    let target = errors
        .iter()
        .find(|issue| issue.code == "target.array-size")
        .unwrap()
        .primary
        .unwrap();
    let text = snapshot.view().analysis.text(target.file).unwrap();
    assert_eq!(&text[target.range.start..target.range.end], "129");
    assert_eq!(
        errors
            .iter()
            .filter(|issue| issue.code == "target.array-size")
            .count(),
        1
    );
    assert!(
        errors
            .iter()
            .any(|issue| issue.primary.is_some_and(|span| span.file != target.file))
    );
}

#[test]
fn depth_rejection_reaches_the_shared_check_without_publishing_truncated_mir() {
    let expression = format!("1{}", " + 1".repeat(129));
    let text = format!(
        "ScriptName Root\nInt Function Sample()\n Return {expression}\nEndFunction\nFunction Next() Native\n"
    );
    let project = support::fixture(&text, "Root").resolve().unwrap();
    let snapshot = ProjectAnalysis::new().sync_project(&project).unwrap();
    let (_, diagnostics) = analyze(&snapshot, &|| false, |_, _, _| {
        panic!("truncated expression emitted")
    })
    .unwrap();
    let issue = diagnostics
        .iter()
        .find(|issue| issue.code == "papyrus.syntax")
        .unwrap();
    let at = issue.primary.unwrap().range;
    assert_eq!(&text[at.start..at.end], "+");
}

#[test]
fn unsupported_remainder_reports_the_exact_operator_in_both_forms() {
    let source = "ScriptName Root\nFunction F(Float x)\n Float y = x % 2\n x %= 2.5\nEndFunction\n";
    let project = support::fixture(source, "Root").resolve().unwrap();
    let snapshot = ProjectAnalysis::new().sync_project(&project).unwrap();
    let diagnostics = check_target(&snapshot, &|| false).unwrap();
    let mut locations = diagnostics
        .iter()
        .map(|issue| {
            assert_eq!(issue.code, "target.float-remainder", "{diagnostics:?}");
            let range = issue.primary.unwrap().range;
            &source[range.start..range.end]
        })
        .collect::<Vec<_>>();
    locations.sort_unstable();
    assert_eq!(locations, ["%", "%="]);
}

#[test]
fn cancelled_check_never_publishes_partial_diagnostics_and_can_retry() {
    let project = support::fixture(TOO_LARGE, "Root").resolve().unwrap();
    let snapshot = ProjectAnalysis::new().sync_project(&project).unwrap();
    assert!(matches!(
        check_target(&snapshot, &|| true),
        Err(BuildError::Cancelled)
    ));
    let issues = check_target(&snapshot, &|| false).unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].code, "target.array-size");
}

#[test]
fn root_buffer_edits_do_not_relabel_an_older_target_check() {
    let allowed = TOO_LARGE.replace("129", "128");
    let disk = support::fixture(&allowed, "Root").resolve().unwrap();
    let buffers = BTreeMap::from([(
        disk.loaded().source_inputs[0].canonical_path.clone(),
        Arc::from(TOO_LARGE),
    )]);
    let changed = disk.with_overlays(buffers).unwrap();
    let mut analysis = ProjectAnalysis::new();
    let original = analysis.sync_project(&disk).unwrap();
    let edited = analysis.sync_project(&changed).unwrap();
    assert_eq!(
        check_target(&original, &|| false).unwrap(),
        [] as [Diagnostic; 0]
    );
    assert_eq!(
        check_target(&edited, &|| false).unwrap()[0].code,
        "target.array-size"
    );
}

#[test]
fn cached_target_issues_follow_edited_and_restored_sources() {
    let disk = support::fixture(TOO_LARGE, "Root").resolve().unwrap();
    let mut analysis = ProjectAnalysis::new();
    let mut cache = TargetCheckCache::default();
    let original = analysis.sync_project(&disk).unwrap();
    for _ in 0..2 {
        let issues = cache.check(&original, &|| false).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "target.array-size");
    }
    let buffers = BTreeMap::from([(
        disk.loaded().source_inputs[0].canonical_path.clone(),
        Arc::from(TOO_LARGE.replace("129", "128")),
    )]);
    let valid = analysis
        .sync_project(&disk.with_overlays(buffers).unwrap())
        .unwrap();
    assert!(matches!(
        cache.check(&valid, &|| true),
        Err(BuildError::Cancelled)
    ));
    assert_eq!(
        cache.check(&valid, &|| false).unwrap(),
        [] as [Diagnostic; 0]
    );
    let restored = analysis.sync_project(&disk).unwrap();
    assert_eq!(
        cache.check(&restored, &|| false).unwrap()[0].code,
        "target.array-size"
    );
}
