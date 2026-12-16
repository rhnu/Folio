//! Coalesced loading and publication of immutable project snapshots.
use folio_build::ProjectSnapshot;
use folio_ide::IdeSnapshot;
use folio_project_resolve::ResolvedProject;

use super::{
    Arc, BTreeMap, BTreeSet, FileId, Instant, LspError, Ordering, Path, PathBuf, Server, json,
    loading, send,
};
use crate::protocol::{path_to_uri, uri_to_path};

/// Published atomically. Every editor request uses the selected providers, paths,
/// buffers and semantic queries of this one snapshot.
#[derive(Clone)]
pub(super) struct EditorProject {
    pub resolved: ResolvedProject,
    pub view: IdeSnapshot,
    pub documents: Arc<DocumentIndex>,
}

#[derive(Default)]
pub(super) struct DocumentIndex {
    pub paths: BTreeMap<PathBuf, FileId>,
    pub uris: BTreeMap<String, FileId>,
    pub external_paths: BTreeMap<PathBuf, String>,
    pub external_uris: BTreeMap<String, String>,
}

impl EditorProject {
    pub fn new(snapshot: &ProjectSnapshot, previous: Option<&Self>) -> Self {
        let resolved = snapshot.project().clone();
        let view =
            IdeSnapshot::with_previous(Arc::clone(snapshot.view()), previous.map(|p| &p.view));
        if let Some(old) = previous
            && std::ptr::eq(resolved.metadata(), old.resolved.metadata())
            && old.documents.paths.len() == view.sources.len()
            && view
                .sources
                .iter()
                .all(|(file, source)| old.documents.paths.get(&source.canonical_path) == Some(file))
        {
            return Self {
                resolved,
                view,
                documents: Arc::clone(&old.documents),
            };
        }
        let mut documents = DocumentIndex::default();
        for (&file, source) in &view.sources {
            documents.paths.insert(source.canonical_path.clone(), file);
            documents
                .uris
                .insert(path_to_uri(&source.canonical_path), file);
        }
        for selection in &resolved.metadata().scripts {
            if let Some(path) = resolved.declaration_path(&selection.selected) {
                documents
                    .external_uris
                    .insert(path_to_uri(&path), selection.script.clone());
                documents
                    .external_paths
                    .insert(path, selection.script.clone());
            }
        }
        Self {
            resolved,
            view,
            documents: Arc::new(documents),
        }
    }

    pub fn declaration_source(&self, owner: &str) -> Option<(PathBuf, Arc<str>)> {
        match self.resolved.declaration_source(owner) {
            Ok(source) => source,
            Err(error) => {
                tracing::warn!(%error, owner, "could not read selected dependency source");
                None
            },
        }
    }
}

impl Server {
    /// Interactive queries can start while target checking and lint are still running.
    fn ready(&mut self, generation: u64, prepared: loading::Prepared) -> Result<(), LspError> {
        let next = prepared.project;
        if prepared.disk_changed {
            let disk_sources = next.resolved.disk_sources();
            let mut disk_paths = BTreeSet::new();
            for source in disk_sources {
                disk_paths.insert(source.canonical_path.clone());
                self.documents
                    .files
                    .disk_update(source.canonical_path.clone(), Arc::clone(&source.text));
            }
            self.documents.files.retain_disk_paths(&disk_paths);
        }
        let previous = self.project.as_ref();
        self.updates.routes = previous.is_none_or(|old| {
            !Arc::ptr_eq(&old.documents, &next.documents)
                && old.documents.external_paths != next.documents.external_paths
        });
        let refresh_declarations = previous
            .is_none_or(|old| !std::ptr::eq(old.resolved.metadata(), next.resolved.metadata()));
        self.format_dialect = Some(next.resolved.context().dialect);
        self.project = Some(next);
        self.loading = false;
        self.last_error = None;
        tracing::info!(project=%self.project_id,generation,"LSP project ready");
        self.status("ready", "ready", "Ready", None)?;
        self.refresh_editor(refresh_declarations)?;
        self.poll_deferred()
    }

    fn finish_loading(
        &mut self,
        generation: u64,
        result: Result<Option<Vec<folio_diagnostics::Diagnostic>>, String>,
    ) -> Result<(), LspError> {
        self.reload.finish();
        if generation != self.generation.load(Ordering::SeqCst) || self.shutdown {
            return Ok(());
        }
        match result {
            Ok(Some(diagnostics)) => {
                let project = self
                    .project
                    .as_ref()
                    .expect("published before diagnostics")
                    .clone();
                self.publish(&project.view, generation, diagnostics)?;
            },
            Ok(None) => {},
            Err(message) => {
                self.loading = false;
                self.clear_view()?;
                self.poll_deferred()?;
                tracing::error!(project=%self.project_id,generation,%message,"LSP project analysis unavailable");
                self.status("error", "failed", &message, None)?;
                if self.last_error.as_ref() != Some(&message) {
                    send(
                        &self.output,
                        &json!({"jsonrpc":"2.0","method":"window/showMessage","params":{"type":1,"message":message}}),
                    )?;
                    self.last_error = Some(message);
                }
            },
        }
        Ok(())
    }

    pub(super) fn reload_report(&mut self, refresh_disk: bool) -> Result<(), LspError> {
        if self.shutdown {
            return Ok(());
        }
        self.advance_generation()?;
        self.reload.request(refresh_disk, Instant::now());
        if refresh_disk {
            self.changed_paths.clear();
            self.format_dialect = None;
        }
        self.loading = true;
        self.completions.clear();
        self.status("loading", "queued", "Loading project", None)
    }

    pub(super) fn update_document(&mut self, path: &PathBuf) -> Result<(), LspError> {
        if !self.loading
            && let Some(project) = self.project.as_ref()
        {
            if let Some(file) = project.documents.paths.get(path)
                && project.view.analysis.text(*file) == self.documents.files.text(path)
            {
                return self.rebind_diagnostics(path, &path_to_uri(path));
            }
            if let Some(owner) = project.documents.external_paths.get(path)
                && let Some((_, text)) = project.declaration_source(owner)
                && self.documents.files.text(path) == Some(text.as_ref())
            {
                return Ok(());
            }
        }
        // A queued job takes the current buffer map when it starts.
        if self.loading && self.reload.queued() && self.deferred.is_empty() {
            return Ok(());
        }
        self.reload_report(false)
    }

    pub(super) fn detach(&mut self, uri: &str, path: &PathBuf) -> Result<(), LspError> {
        self.documents
            .close(uri)
            .expect("detaching a routed open document");
        if !self.loading
            && self.project.as_ref().is_some_and(|p| {
                !p.documents.paths.contains_key(path)
                    && !p.documents.external_paths.contains_key(path)
            })
        {
            return Ok(());
        }
        self.rebind_diagnostics(path, uri)?;
        if uri_to_path(uri).as_ref() != Some(path) {
            return self.reload_report(true);
        }
        self.source_notification(path)
    }

    /// Verify just the affected root, including an unwatched disk edit on close.
    /// With an open overlay the disk revision is not observable until close.
    fn source_notification(&mut self, path: &PathBuf) -> Result<(), LspError> {
        let Some(project) = self.project.as_ref() else {
            return self.reload_report(true);
        };
        let Some(file) = project.documents.paths.get(path) else {
            if let Some(owner) = project.documents.external_paths.get(path)
                && !self.loading
                && project.resolved.dependency_matches_disk(owner)
            {
                return Ok(());
            }
            return self.reload_report(true);
        };
        if !path.is_file() {
            return self.reload_report(true);
        }
        if self.documents.files.is_open(path) {
            // A subsequent discarded edit must restore the newly saved bytes.
            self.changed_paths.insert(path.clone());
            return Ok(());
        }
        if !self.loading
            && let Some(text) = project.view.analysis.text(*file)
            && disk_matches(path, text)
        {
            if self.documents.files.text(path) != Some(text) {
                self.changed_paths.insert(path.clone());
            }
            return Ok(());
        }
        self.changed_paths.insert(path.clone());
        self.reload_report(false)
    }

    pub(super) fn inputs_changed(&mut self, paths: &BTreeSet<PathBuf>) -> Result<(), LspError> {
        for path in paths {
            if self
                .watchers_plan
                .as_ref()
                .is_some_and(|plan| !relevant_path(path, plan))
            {
                continue;
            }
            if self.project.as_ref().is_some_and(|p| {
                p.documents.paths.contains_key(path)
                    || p.documents.external_paths.contains_key(path)
            }) {
                self.source_notification(path)?;
            } else {
                return self.reload_report(true);
            }
        }
        Ok(())
    }

    fn manifest_uri(&self) -> String { self.manifest_path.as_deref().map_or_default(path_to_uri) }

    pub(super) fn stop(&mut self, removed: bool) -> Result<(), LspError> {
        self.shutdown = true;
        self.advance_generation()?;
        if removed {
            self.clear_view()?;
            send(
                &self.output,
                &json!({"jsonrpc":"2.0","method":"folio/projectRemoved","params":{"project":self.project_id}}),
            )?;
        }
        Ok(())
    }

    fn status(
        &self,
        state: &str,
        phase: &str,
        message: &str,
        progress: Option<(usize, usize)>,
    ) -> Result<(), LspError> {
        if self.client.status {
            let mut params = json!({"project":self.project_id,"manifest":self.manifest_uri(),"state":state,"phase":phase,"message":message,"generation":self.generation.load(Ordering::SeqCst)});
            if let Some((completed, total)) = progress {
                params["completed"] = json!(completed);
                params["total"] = json!(total);
            }
            send(
                &self.output,
                &json!({"jsonrpc":"2.0","method":"folio/status","params":params}),
            )?;
        }
        Ok(())
    }

    /// Called by the protocol event loop even when no client messages arrive.
    pub(crate) fn poll_background(&mut self) -> Result<(), LspError> {
        while let Some(event) = self
            .loader
            .as_ref()
            .and_then(|loader| loader.events.try_recv().ok())
        {
            match event {
                loading::Event::Watches(epoch, plan, dialect)
                    if epoch == self.reload.disk_epoch() && !self.shutdown =>
                {
                    self.format_dialect = dialect;
                    self.updates.watches = true;
                    self.watchers_plan = Some(plan);
                },
                loading::Event::Progress(generation, phase, message, done, total)
                    if generation == self.generation.load(Ordering::SeqCst) && !self.shutdown =>
                {
                    self.status("loading", phase, &message, Some((done, total)))?;
                },
                loading::Event::Ready(generation, prepared)
                    if generation == self.generation.load(Ordering::SeqCst) && !self.shutdown =>
                {
                    self.ready(generation, *prepared)?;
                },
                loading::Event::Finished(generation, result) => {
                    self.finish_loading(generation, result)?;
                },
                _ => {},
            }
        }
        if !self.shutdown
            && let Some(disk_epoch) = self.reload.take_due(Instant::now())
        {
            if self.loader.is_none() {
                self.loader = Some(loading::Loader::new(
                    self.cwd.clone(),
                    self.manifest_path.clone(),
                    self.home.clone(),
                    Arc::clone(&self.generation),
                    self.shared.clone(),
                ));
            }
            let job = loading::Job {
                generation: self.generation.load(Ordering::SeqCst),
                disk_epoch,
                paths: std::mem::take(&mut self.changed_paths),
                previous: self.project.clone(),
                outlines: self.outlines.clone(),
                overlays: self
                    .documents
                    .files
                    .overlays()
                    .map(|(path, text)| (path.clone(), Arc::clone(text)))
                    .collect(),
            };
            self.loader
                .as_ref()
                .expect("loader initialized before submitting a job")
                .submit(job)?;
        }
        Ok(())
    }

    /// Refresh optional client UI only after its backing snapshot has been published.
    pub(super) fn refresh_editor(&mut self, declarations: bool) -> Result<(), LspError> {
        if self.shutdown {
            return Ok(());
        }
        let generation = self.generation.load(Ordering::SeqCst);
        if declarations && self.client.presentation.declaration_documents {
            send(
                &self.output,
                &json!({"jsonrpc":"2.0","method":"folio/projectChanged","params":{"project":self.project_id,"manifest":self.manifest_uri(),"generation":generation}}),
            )?;
        }
        self.updates.refresh = true;
        Ok(())
    }
}

fn disk_matches(path: &Path, text: &str) -> bool {
    std::fs::read_to_string(path)
        .is_ok_and(|bytes| bytes.strip_prefix('\u{feff}').unwrap_or(&bytes) == text)
}

fn relevant_path(path: &Path, plan: &folio_project_resolve::io::WatchPlan) -> bool {
    if plan
        .files
        .iter()
        .any(|file| path == file || file.starts_with(path))
    {
        return true;
    }
    let source = path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("psc") || extension.eq_ignore_ascii_case("pex")
    });
    plan.directories.iter().any(|directory| {
        directory.starts_with(path)
            || (path.starts_with(directory) && (source || path.extension().is_none()))
    })
}

#[cfg(test)]
mod tests;
