//! Disposable editor indices bound to one immutable semantic project snapshot.
use std::{
    collections::{BTreeMap, HashMap},
    ops::Deref,
    sync::{Arc, Mutex, OnceLock},
};

use folio_build::ProjectAnalysisView;
use folio_hir::{Symbol, SymbolKey};
use folio_source::{FileId, LineIndex, SourceSpan};

use crate::{DeclarationDocument, Outline, PositionIndex, navigation::SymbolOccurrence};

mod hierarchy;
pub(crate) use hierarchy::HierarchyIndex;

type DeclarationIndex = HashMap<SymbolKey, Vec<SourceSpan>>;
type ApiDocuments = Mutex<HashMap<String, Arc<DeclarationDocument>>>;

#[derive(Default)]
struct SyntaxCache {
    lines: OnceLock<Arc<LineIndex>>,
    outline: OnceLock<Arc<Outline>>,
}

struct QueryCache {
    syntax: BTreeMap<FileId, Arc<SyntaxCache>>,
    api: Arc<ApiDocuments>,
    psc: Mutex<HashMap<(String, folio_papyrus::PapyrusDialect), Arc<DeclarationDocument>>>,
    occurrences: BTreeMap<FileId, OnceLock<Vec<SymbolOccurrence>>>,
    declarations: OnceLock<DeclarationIndex>,
    references: OnceLock<HashMap<SymbolKey, Vec<SymbolOccurrence>>>,
    hierarchy: OnceLock<HierarchyIndex>,
}

/// Shares lazy query indices across requests over precisely the same analysis inputs.
/// A request cancellation predicate belongs to its clone, never to the shared cache.
#[derive(Clone)]
pub struct IdeSnapshot {
    project: Arc<ProjectAnalysisView>,
    cache: Arc<QueryCache>,
    cancelled: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl IdeSnapshot {
    pub fn new(project: Arc<ProjectAnalysisView>) -> Self { Self::with_previous(project, None) }

    /// Share only indices whose immutable inputs survived the update. File IDs
    /// and revision numbers alone can repeat across different projects.
    pub fn with_previous(project: Arc<ProjectAnalysisView>, previous: Option<&Self>) -> Self {
        let syntax = project
            .analysis
            .file_ids()
            .map(|file| {
                let cache = previous.and_then(|old| {
                    let before = old.analysis.parse(file)?;
                    let after = project.analysis.parse(file)?;
                    Arc::ptr_eq(&before, &after).then(|| Arc::clone(&old.cache.syntax[&file]))
                });
                (file, cache.unwrap_or_default())
            })
            .collect();
        let api = previous
            .filter(|old| {
                std::ptr::eq(
                    old.analysis.external_declarations(),
                    project.analysis.external_declarations(),
                )
            })
            .map_or_default(|old| Arc::clone(&old.cache.api));
        let occurrences = project
            .analysis
            .file_ids()
            .map(|file| (file, OnceLock::new()))
            .collect();
        Self {
            project,
            cache: Arc::new(QueryCache {
                syntax,
                api,
                psc: Mutex::default(),
                occurrences,
                declarations: OnceLock::new(),
                references: OnceLock::new(),
                hierarchy: OnceLock::new(),
            }),
            cancelled: Arc::new(|| false),
        }
    }

    /// Adds cooperative cancellation while keeping every completed immutable index shared.
    #[must_use]
    pub fn with_cancellation(&self, cancelled: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        Self {
            cancelled,
            ..self.clone()
        }
    }

    pub fn is_cancelled(&self) -> bool { (self.cancelled)() }

    pub fn positions(&self, file: FileId) -> Option<PositionIndex<'_>> {
        let text = self.analysis.text(file)?;
        let lines = self.cache.syntax.get(&file)?.lines.get_or_init(|| {
            Arc::new(self.sources.get(&file).map_or_else(
                || LineIndex::new(text),
                |source| LineIndex::from_arc(Arc::clone(&source.text)),
            ))
        });
        Some(PositionIndex {
            text,
            lines: Arc::clone(lines),
        })
    }

    /// The caller has checked that the outline describes this exact text and dialect.
    pub fn seed_outline(&self, file: FileId, outline: Arc<Outline>) {
        if let Some(cache) = self.cache.syntax.get(&file) {
            drop(cache.outline.set(outline));
        }
    }

    pub fn outline(&self, file: FileId) -> Option<Arc<Outline>> { self.outline_ref(file).cloned() }

    pub(crate) fn outline_ref(&self, file: FileId) -> Option<&Arc<Outline>> {
        let cell = &self.cache.syntax.get(&file)?.outline;
        cached(self, cell, || {
            let parse = self.analysis.parse(file)?;
            Some(Arc::new(Outline::new(crate::symbols::outline(
                &parse.syntax(),
            ))))
        })
    }

    pub(crate) fn api_document(&self, name: &str) -> Option<Arc<DeclarationDocument>> {
        let script = self.analysis.external_script(name)?;
        let api = &self.cache.api;
        if let Some(document) = api.lock().expect("API cache lock").get(&script.name) {
            return Some(Arc::clone(document));
        }
        let document = Arc::new(crate::presentation::render_document(script));
        let mut documents = api.lock().expect("API cache lock");
        Some(Arc::clone(
            documents.entry(script.name.clone()).or_insert(document),
        ))
    }

    /// Index each selected dependency lazily. Navigation needs the exact source
    /// buffer, since comments can move a declaration without changing its API.
    ///
    /// # Panics
    /// Panics if another thread panicked while accessing this snapshot's PSC cache.
    pub fn psc_document(
        &self,
        owner: &str,
        text: Arc<str>,
        dialect: folio_papyrus::PapyrusDialect,
    ) -> Arc<DeclarationDocument> {
        let key = (owner.to_ascii_lowercase(), dialect);
        let cache = &self.cache.psc;
        if let Some(document) = cache.lock().expect("PSC cache lock").get(&key)
            && (Arc::ptr_eq(&document.text, &text) || document.text == text)
        {
            return Arc::clone(document);
        }
        let document = Arc::new(crate::external::psc_document(text, dialect));
        cache
            .lock()
            .expect("PSC cache lock")
            .insert(key, Arc::clone(&document));
        document
    }

    fn declarations(&self) -> Option<&DeclarationIndex> {
        cached(self, &self.cache.declarations, || {
            let mut index = DeclarationIndex::default();
            for file in self.analysis.file_ids() {
                if self.is_cancelled() {
                    return None;
                }
                let Some(script) = self.analysis.hir(file) else {
                    continue;
                };
                if let Some(name) = &script.name {
                    index
                        .entry(SymbolKey::new(&Symbol::Script(name.text.clone())))
                        .or_default()
                        .push(name.span);
                }
                for item in &script.declarations {
                    index
                        .entry(SymbolKey::new(&item.symbol))
                        .or_default()
                        .push(item.span);
                }
            }
            for spans in index.values_mut() {
                spans.sort_by_key(|span| (span.file, span.range.start));
                spans.dedup();
            }
            tracing::debug!(symbols = index.len(), "editor declaration index ready");
            Some(index)
        })
    }

    pub(crate) fn definitions(&self, symbol: &Symbol) -> Option<&[SourceSpan]> {
        let index = self.declarations()?;
        Some(
            index
                .get(&SymbolKey::new(symbol))
                .map_or(&[], Vec::as_slice),
        )
    }

    pub(crate) fn script_definition(&self, name: &str) -> Option<SourceSpan> {
        self.definitions(&Symbol::Script(name.into()))?
            .first()
            .copied()
    }

    pub(crate) fn occurrences(&self, file: FileId) -> Option<&[SymbolOccurrence]> {
        let cell = self.cache.occurrences.get(&file)?;
        cached(self, cell, || {
            crate::navigation::collect_occurrences(self, file)
        })
        .map(Vec::as_slice)
    }

    pub(crate) fn references(&self, symbol: &Symbol) -> Option<&[SymbolOccurrence]> {
        let index = cached(self, &self.cache.references, || {
            let mut index = HashMap::<SymbolKey, Vec<SymbolOccurrence>>::new();
            for file in self.analysis.file_ids() {
                if self.is_cancelled() {
                    return None;
                }
                for occurrence in self.occurrences(file)? {
                    index
                        .entry(SymbolKey::new(&occurrence.symbol))
                        .or_default()
                        .push(occurrence.clone());
                }
            }
            tracing::debug!(symbols = index.len(), "editor reference index ready");
            Some(index)
        })?;
        Some(
            index
                .get(&SymbolKey::new(symbol))
                .map_or(&[], Vec::as_slice),
        )
    }

    pub(crate) fn hierarchy(&self) -> Option<&HierarchyIndex> {
        cached(self, &self.cache.hierarchy, || HierarchyIndex::build(self))
    }
}

/// Build outside the cell: interruption never commits an incomplete index, and
/// simultaneous requests may finish independently without holding a shared mutex.
fn cached<'a, T>(
    view: &IdeSnapshot,
    cell: &'a OnceLock<T>,
    build: impl FnOnce() -> Option<T>,
) -> Option<&'a T> {
    if view.is_cancelled() {
        return None;
    }
    if let Some(value) = cell.get() {
        return Some(value);
    }
    let value = build()?;
    if view.is_cancelled() {
        return None;
    }
    drop(cell.set(value));
    cell.get()
}

impl From<ProjectAnalysisView> for IdeSnapshot {
    fn from(project: ProjectAnalysisView) -> Self { Self::new(Arc::new(project)) }
}

impl Deref for IdeSnapshot {
    type Target = ProjectAnalysisView;

    fn deref(&self) -> &Self::Target { &self.project }
}

#[cfg(test)]
mod tests;
