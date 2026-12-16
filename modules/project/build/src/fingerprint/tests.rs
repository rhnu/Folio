use std::{collections::BTreeMap, sync::Arc};

use super::command_fingerprint;
use crate::tests::support;

#[test]
fn only_selected_dependency_apis_affect_artifact_identity() {
    let key = |changed: Option<&str>| {
        let mut loaded = support::fixture("ScriptName Sky\n", "Sky");
        let mut bundle = support::declarations();
        if let Some(name) = changed {
            let script = bundle
                .scripts
                .iter_mut()
                .find(|script| script.name == name)
                .unwrap();
            script.parent = Some("Base".into());
        }
        support::add_declarations(&mut loaded, "api", bundle);
        command_fingerprint(&loaded.resolve().unwrap(), "compiler", &[])
    };
    let original = key(None);
    assert_eq!(original, key(Some("Sky")));
    assert_ne!(original, key(Some("Actor")));
}

#[test]
fn identity_follows_the_revision_and_target_limits() {
    let loaded = support::fixture("ScriptName Sky\n", "Sky");
    let path = loaded.source_inputs[0].canonical_path.clone();
    let disk = loaded.clone().resolve().unwrap();
    let original = command_fingerprint(&disk, "compiler", &[]);
    let updated = disk
        .with_overlays(BTreeMap::from([(
            path,
            Arc::from("ScriptName Sky\nInt value = 1\n"),
        )]))
        .unwrap();
    assert_ne!(original, command_fingerprint(&updated, "compiler", &[]));
    assert_eq!(original, command_fingerprint(&disk, "compiler", &[]));

    let mut changed = loaded;
    changed.root.manifest.compilation.target.max_array_length = 64;
    assert_ne!(
        original,
        command_fingerprint(&changed.resolve().unwrap(), "compiler", &[])
    );
}
