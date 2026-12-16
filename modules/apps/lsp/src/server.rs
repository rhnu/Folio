//! Project-local analysis and request state within a workspace connection.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use folio_ide::PositionEncoding;
use folio_papyrus::PapyrusDialect;
use folio_project_model::Metadata;
use folio_project_resolve::io::FolioHome;
use folio_source::FileId;
use serde_json::{Value, json};

use super::{
    LspError,
    protocol::{Output, canonical_or_parent, negotiate_encoding, parse_range, send, uri_to_path},
};

mod capabilities;
mod diagnostics;
mod documents;
mod editor;
mod loading;
mod presentation;
mod project;
mod requests;
mod scheduling;
mod settings;
mod symbols;
mod workspace;
pub(super) use workspace::Workspace;

/// Changes for the workspace to drain together after polling all projects.
#[derive(Default)]
struct ProjectUpdates {
    routes: bool,
    watches: bool,
    refresh: bool,
}

/// Session inputs and publication state shared by handlers and navigation workers.
pub(super) struct Server {
    project_id: String,
    shared: folio_project_resolve::io::SharedDeclarations,
    outlines: symbols::Cache,
    disk_epoch: u64,
    changed_paths: BTreeSet<PathBuf>,
    watchers_plan: Option<folio_project_resolve::io::WatchPlan>,
    updates: ProjectUpdates,
    cwd: PathBuf,
    home: FolioHome,
    manifest_path: Option<PathBuf>,
    output: Output,
    documents: documents::SessionDocuments,
    project: Option<project::EditorProject>,
    format_dialect: Option<PapyrusDialect>,
    loader: Option<loading::Loader>,
    loading: bool,
    reload: scheduling::ReloadSchedule,
    queries: Arc<scheduling::QueryPool>,
    completions: editor::CompletionCache,
    deferred: VecDeque<editor::DeferredQuery>,
    diagnostics: BTreeMap<String, (Option<i32>, Vec<Value>)>,
    diagnostics_generation: u64,
    project_message: Option<String>,
    last_error: Option<String>,
    encoding: PositionEncoding,
    generation: Arc<AtomicU64>,
    publication: Arc<Mutex<()>>,
    cancelled: Arc<Mutex<BTreeSet<String>>>,
    pending: Arc<Mutex<BTreeSet<String>>>,
    client: capabilities::Client,
    shutdown: bool,
    editor_settings: settings::EditorSettings,
}

impl Server {
    fn new(workspace: &Workspace, manifest: PathBuf, project_id: &str) -> Self {
        Self {
            project_id: project_id.to_owned(),
            shared: workspace.shared.clone(),
            outlines: workspace.index.cache.clone(),
            disk_epoch: 0,
            changed_paths: BTreeSet::new(),
            watchers_plan: None,
            updates: ProjectUpdates::default(),
            cwd: workspace.cwd.clone(),
            home: workspace.home.clone(),
            manifest_path: Some(manifest),
            output: Arc::clone(&workspace.output),
            documents: documents::SessionDocuments::default(),
            project: None,
            format_dialect: None,
            loader: None,
            loading: false,
            reload: scheduling::ReloadSchedule::default(),
            queries: Arc::clone(&workspace.queries),
            completions: editor::CompletionCache::default(),
            deferred: VecDeque::new(),
            diagnostics: BTreeMap::new(),
            diagnostics_generation: 0,
            project_message: None,
            last_error: None,
            encoding: workspace.encoding,
            generation: Arc::new(AtomicU64::new(
                workspace.retired.get(project_id).copied().unwrap_or(0),
            )),
            publication: Arc::new(Mutex::new(())),
            cancelled: Arc::new(Mutex::new(BTreeSet::new())),
            pending: Arc::new(Mutex::new(BTreeSet::new())),
            client: workspace.client.clone(),
            shutdown: false,
            editor_settings: workspace.editor_settings.clone(),
        }
    }

    /// Handle the $/cancelRequest protocol message.
    fn cancel_request(&mut self, params: &Value) -> Result<(), LspError> {
        let publication = self
            .publication
            .lock()
            .map_err(|_poisoned| LspError::Protocol("publication lock poisoned".into()))?;
        if let Some(id) = params.get("id") {
            let key = id.to_string();
            let pending = self
                .pending
                .lock()
                .map_err(|_poisoned| LspError::Protocol("pending lock poisoned".into()))?;
            if pending.contains(&key) {
                let mut cancelled = self
                    .cancelled
                    .lock()
                    .map_err(|_poisoned| LspError::Protocol("cancellation lock poisoned".into()))?;
                cancelled.insert(key);
                tracing::debug!(id = %id, "LSP request cancelled");
            }
        }
        drop(publication);
        Ok(())
    }

    fn reply(&self, id: &Value, result: &Value) -> Result<(), LspError> {
        send(
            &self.output,
            &json!({"jsonrpc":"2.0","id":id,"result":result}),
        )
    }

    /// Invalidation and final worker publication share a barrier to close the stale-send race.
    fn advance_generation(&self) -> Result<u64, LspError> {
        let publication = self
            .publication
            .lock()
            .map_err(|_poisoned| LspError::Protocol("publication lock poisoned".into()))?;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        drop(publication);
        self.queries.retain_generation(&self.project_id, generation);
        Ok(generation)
    }

    fn error(&self, id: &Value, code: i32, message: &str) -> Result<(), LspError> {
        send(
            &self.output,
            &json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}),
        )
    }
}
