//! Cancellable semantic and target checks shared by CLI, build and editor queries.
use std::collections::{BTreeMap, BTreeSet};

use folio_diagnostics::{Diagnostic, Severity};
use folio_source::FileId;

use crate::{
    ProjectSnapshot,
    execute::BuildError,
    plan::{ProjectPlan, project_plan},
};

/// Collect all diagnostics without encoding PEX or retaining lowered scripts.
///
/// # Errors
/// Returns an error for cancellation, invalid project plans and missing source identities.
pub fn check_target(
    snapshot: &ProjectSnapshot,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Diagnostic>, BuildError> {
    analyze(snapshot, cancelled, |_, _, _| {}).map(|(_, diagnostics)| diagnostics)
}

/// Builds retain valid MIR through the visitor. A check drops each script before the next.
/// Never lower a partial HIR. An unrelated source error need not hide target problems elsewhere.
pub(crate) fn analyze(
    snapshot: &ProjectSnapshot,
    cancelled: &dyn Fn() -> bool,
    mut lowered: impl FnMut(&str, FileId, folio_mir::Script),
) -> Result<(ProjectPlan, Vec<Diagnostic>), BuildError> {
    let project = snapshot.project();
    let context = project.context();
    let view = snapshot.view();
    tracing::debug!(
        target = context.target.id(),
        dialect = context.dialect.as_str(),
        fill_missing_arguments = context.fill_missing_arguments,
        debug_info = context.build.debug_info,
        "selected compilation policies"
    );
    if cancelled() {
        return Err(BuildError::Cancelled);
    }
    view.analysis
        .try_warm_semantics(cancelled)
        .map_err(|_cancelled| BuildError::Cancelled)?;
    let plan = project_plan(project).map_err(BuildError::Plan)?;
    let mut diagnostics = view.diagnostics();
    let mut invalid = BTreeSet::new();
    for issue in diagnostics
        .iter()
        .filter(|issue| issue.severity == Severity::Error)
    {
        let Some(location) = issue.primary else {
            // An invalid declaration environment compromises every root's bindings.
            return Ok((plan, diagnostics));
        };
        invalid.insert(location.file);
    }
    let files = view
        .sources
        .iter()
        .map(|(file, source)| (source.display_path.as_str(), *file))
        .collect::<BTreeMap<_, _>>();
    for script in plan.units.iter().flat_map(|unit| &unit.scripts) {
        if cancelled() {
            return Err(BuildError::Cancelled);
        }
        let file = *files
            .get(script.source_path.as_str())
            .ok_or_else(|| BuildError::MissingSemantic(script.script.clone()))?;
        if invalid.contains(&file) {
            continue;
        }
        let hir = view
            .analysis
            .hir(file)
            .ok_or_else(|| BuildError::MissingSemantic(script.script.clone()))?;
        match folio_lowering::try_lower_script(&hir, context.target, &context.user_flags, cancelled)
        {
            Ok(mir) => lowered(&script.script, file, mir),
            Err(folio_lowering::LoweringError::Rejected(mut issues)) => {
                diagnostics.append(&mut issues);
            },
            Err(folio_lowering::LoweringError::Cancelled) => return Err(BuildError::Cancelled),
        }
    }
    if cancelled() {
        return Err(BuildError::Cancelled);
    }
    crate::sort_diagnostics(&mut diagnostics);
    Ok((plan, diagnostics))
}

#[cfg(test)]
mod tests;
