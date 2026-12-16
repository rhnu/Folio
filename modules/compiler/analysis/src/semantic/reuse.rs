//! Reuse only completed, successful files from one preceding analysis generation.
use super::{
    Analysis, AnalysisCancelled, AnalysisView, AnalyzedFile, Arc, BTreeMap, BTreeSet, Declaration,
    FileAnalysis, FileId, ScriptInfo, Severity, Symbol, Type, WorkingAnalysis, World, key,
};

impl AnalysisView {
    fn completed(&self) -> Option<&Analysis> { self.previous.as_ref()?.get() }

    /// A file revision includes the dialect and text. Project policy changes discard the baseline.
    fn unchanged(&self, file: FileId) -> Option<&AnalyzedFile> {
        let old = self.completed()?.file(file)?;
        (self.revision(file) == Some(old.revision)
            && old
                .diagnostics
                .iter()
                .all(|issue| issue.severity != Severity::Error))
        .then_some(old)
    }
}

/// Skip declaration extraction for untouched sources, including in projects with a broken caller.
/// Only source declarations enter this phase. Inherited facts are populated from the new world.
pub(super) fn reuse_declarations(
    view: &AnalysisView,
    file: FileId,
    script_key: &str,
    result: &mut FileAnalysis,
    info: &mut Arc<ScriptInfo>,
) -> bool {
    let Some(old) = view.unchanged(file) else {
        return false;
    };
    let Some(prior) = view
        .completed()
        .and_then(|analysis| analysis.world.scripts.get(script_key))
    else {
        return false;
    };
    if prior
        .definition
        .is_none_or(|definition| definition.file != file)
    {
        return false;
    }
    *info = Arc::clone(prior);
    result.script.members.clone_from(&old.script.members);
    result.script.states.clone_from(&old.script.states);
    result.script.declarations.extend(
        old.script
            .declarations
            .iter()
            .filter(|item| {
                matches!(
                    item.symbol,
                    Symbol::Member { .. }
                        | Symbol::StateMember { .. }
                        | Symbol::PropertyAccessor { .. }
                )
            })
            .cloned(),
    );
    true
}

/// Reuse depends on successful name resolution, including implicit receivers and imported globals.
/// A new script name may shadow an import. Changed inheritance can alter type relations and casts.
pub(super) fn reusable_files(
    view: &AnalysisView,
    analysis: &WorkingAnalysis,
    world: &mut World,
    roots: &BTreeMap<FileId, String>,
    cancelled: &dyn Fn() -> bool,
) -> Result<BTreeMap<FileId, AnalyzedFile>, AnalysisCancelled> {
    let mut reusable = BTreeMap::new();
    let Some(previous) = view.completed() else {
        return Ok(reusable);
    };
    if roots != &previous.roots {
        return Ok(reusable);
    }
    let mut changed = BTreeSet::new();
    for (&file, name) in roots {
        if cancelled() {
            return Err(AnalysisCancelled);
        }
        let prior = &previous.world.scripts[name];
        let current = world
            .scripts
            .get_mut(name)
            .expect("selected source has a signature");
        if Arc::ptr_eq(prior, current) {
            continue;
        }
        if prior.parent != current.parent || prior.dialect != current.dialect {
            return Ok(reusable);
        }
        let old = &previous.files[&file].script;
        let new = &analysis.files[&file].script;
        // Include locations, defaults, flags and property forms. Stale definitions are observable in the IDE.
        if prior == current
            && old.members == new.members
            && old.states == new.states
            && old.flags == new.flags
        {
            *current = Arc::clone(prior);
        } else {
            changed.insert(name.as_str());
        }
    }
    for (&file, name) in roots {
        if cancelled() {
            return Err(AnalysisCancelled);
        }
        let Some(old) = view.unchanged(file) else {
            continue;
        };
        if analysis.files[&file]
            .diagnostics
            .iter()
            .any(|issue| issue.severity == Severity::Error)
        {
            continue;
        }
        if !changed.is_empty()
            && depends_on_change(view, world, file, name, old, &changed, cancelled)?
        {
            continue;
        }
        reusable.insert(file, old.clone());
    }
    tracing::debug!(
        reused = reusable.len(),
        signatures_changed = changed.len(),
        "selected unchanged source bodies"
    );
    Ok(reusable)
}

fn depends_on_change(
    view: &AnalysisView,
    world: &World,
    file: FileId,
    current: &str,
    old: &AnalyzedFile,
    changed: &BTreeSet<&str>,
    cancelled: &dyn Fn() -> bool,
) -> Result<bool, AnalysisCancelled> {
    let mut visited = BTreeSet::new();
    let mut changed_lineage = |name: &str| {
        let mut name = key(name);
        while visited.insert(name.clone()) {
            if changed.contains(name.as_str()) {
                return true;
            }
            let Some(parent) = world
                .scripts
                .get(&name)
                .and_then(|script| script.parent.as_deref())
            else {
                break;
            };
            name = key(parent);
        }
        false
    };
    if changed_lineage(current) {
        return Ok(true);
    }
    if let Some(declarations) = view.declarations(file) {
        for declaration in declarations.iter() {
            if let Declaration::Import { name } = declaration
                && changed_lineage(name)
            {
                return Ok(true);
            }
        }
    }
    for (index, (_, expr)) in old.script.expressions().enumerate() {
        if index.is_multiple_of(128) && cancelled() {
            return Err(AnalysisCancelled);
        }
        if let Type::Script(name) = &expr.ty
            && changed_lineage(name)
        {
            return Ok(true);
        }
        if let Some(
            Symbol::Member { script, .. }
            | Symbol::StateMember { script, .. }
            | Symbol::Script(script),
        ) = expr.binding.as_ref().map(|binding| &binding.symbol)
            && changed_lineage(script)
        {
            return Ok(true);
        }
    }
    Ok(false)
}
