//! Stable semantic build identity, separate from the loader's physical snapshot.

use folio_project_model::SourceId;
use folio_project_resolve::ResolvedProject;

/// Bump when key inputs or cache representation change.
pub const CACHE_SCHEMA: u32 = 8;

/// Use a logical script key and byte range. File IDs belong to a single analysis view.
#[derive(serde::Serialize)]
pub struct DecisionKey<'a> {
    pub script: &'a str,
    pub selection: folio_profiles::Selection,
    pub range: std::ops::Range<usize>,
}

impl<'a> DecisionKey<'a> {
    pub fn new(script: &'a str, decision: &folio_mir::Decision) -> Self {
        let span = decision.source.range;
        Self {
            script,
            selection: decision.selection,
            range: span.start..span.end,
        }
    }
}

/// Logical provider identity excludes host paths, carrier bytes and provenance.
fn occurrence(source: &SourceId) -> Option<usize> {
    match source {
        SourceId::Project => None,
        SourceId::Dependency { index, .. } => Some(*index),
    }
}

/// Hash semantic inputs, dependency occurrences and selected whole-script APIs.
/// Physical input changes are checked independently before publishing artifacts.
///
/// # Panics
/// Panics if a loaded dependency lacks its declaration bundle or fingerprint inputs cannot be serialized.
#[must_use]
pub fn command_fingerprint(
    project: &ResolvedProject,
    compiler_identity: &str,
    target_decisions: &[DecisionKey<'_>],
) -> String {
    let loaded = project.loaded();
    let root = &loaded.root.manifest;
    let context = project.context();
    let mut sources = loaded
        .source_inputs
        .iter()
        .map(|input| {
            (
                &input.display_path,
                blake3::hash(project.source_text(input).as_bytes())
                    .to_hex()
                    .to_string(),
            )
        })
        .collect::<Vec<_>>();
    sources.sort_by(|left, right| left.0.cmp(right.0));

    let selected = crate::selected_declaration_names(project);
    let declarations = loaded
        .dependencies
        .iter()
        .enumerate()
        .map(|(index, dependency)| {
            let digest = selected.get(&index).map(|names| {
                let bundle = loaded
                    .declaration_bundles
                    .get(&dependency.source_key)
                    .expect("selected declaration inputs were validated during projection");
                folio_format_declarations::selected_semantic_digest(bundle, |script| {
                    names.contains(script.name.to_ascii_lowercase().as_str())
                })
            });
            (&dependency.name, dependency.kind, digest)
        })
        .collect::<Vec<_>>();
    let selections = project
        .metadata()
        .scripts
        .iter()
        .map(|selection| {
            (
                &selection.script,
                occurrence(&selection.selected.package.source),
                &selection.selected.source_path,
            )
        })
        .collect::<Vec<_>>();
    let format = folio_backend_pex::format_for(context.target.abi);
    let version = format.pex_version();
    let settings = (
        &root.name,
        &root.version,
        &root.source_path.value,
        context.dialect.as_str(),
        context.target,
        (format.pex_game_id(), version.major(), version.minor()),
        &context.user_flags,
        context.fill_missing_arguments,
        &context.build,
    );
    let payload = serde_json::to_vec(&(
        CACHE_SCHEMA,
        env!("CARGO_PKG_VERSION"),
        compiler_identity,
        settings,
        sources,
        declarations,
        selections,
        target_decisions,
    ))
    .expect("build key inputs are serializable");
    blake3::hash(&payload).to_hex().to_string()
}

/// A unit key includes its logical identity even when its command inputs match.
///
/// # Panics
/// Panics if the build unit identity cannot be serialized.
#[must_use]
pub fn unit_fingerprint(command: &str, unit: &super::plan::BuildUnit) -> String {
    let identity = serde_json::to_vec(&(command, unit)).expect("build unit is serializable");
    blake3::hash(&identity).to_hex().to_string()
}

#[cfg(test)]
mod tests;
