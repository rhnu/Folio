//! One connection multiplexes independent project generations, buffers and SDK views.
use folio_project_resolve::io::{self, SharedDeclarations};

use super::{
    Arc, BTreeMap, BTreeSet, FolioHome, Instant, LspError, Output, Path, PathBuf, PositionEncoding,
    Server, Value, canonical_or_parent, capabilities, documents::SessionDocuments, editor, json,
    negotiate_encoding, parse_range, presentation, scheduling, send, settings, symbols,
    uri_to_path,
};
use crate::protocol::file_uri_path;

mod discovery;
mod events;
mod refresh;
use discovery::{Discovery, project_id};

pub(crate) struct Workspace {
    pub(super) cwd: PathBuf,
    explicit: Option<PathBuf>,
    default_project: Option<PathBuf>,
    multi: bool,
    pub(super) output: Output,
    pub(super) home: FolioHome,
    pub(super) encoding: PositionEncoding,
    pub(super) client: capabilities::Client,
    pub(super) editor_settings: settings::EditorSettings,
    pub(super) queries: Arc<scheduling::QueryPool>,
    pub(super) shared: SharedDeclarations,
    discovery: Discovery,
    pub(super) retired: BTreeMap<String, u64>,
    projects: BTreeMap<String, Server>,
    documents: SessionDocuments,
    owners: BTreeMap<PathBuf, Option<String>>,
    pub(super) index: symbols::Index,
    shutdown: bool,
    refresh: refresh::Updates,
}

impl Workspace {
    pub(crate) fn new(
        cwd: PathBuf,
        explicit: Option<PathBuf>,
        output: Output,
        home: FolioHome,
    ) -> Self {
        Self {
            cwd,
            explicit,
            output,
            home,
            default_project: None,
            multi: false,
            encoding: PositionEncoding::Utf16,
            client: capabilities::Client::default(),
            editor_settings: settings::EditorSettings::default(),
            queries: Arc::new(scheduling::QueryPool::new()),
            shared: SharedDeclarations::default(),
            discovery: Discovery::default(),
            retired: BTreeMap::new(),
            projects: BTreeMap::new(),
            documents: SessionDocuments::default(),
            owners: BTreeMap::new(),
            index: symbols::Index::default(),
            shutdown: false,
            refresh: refresh::Updates::default(),
        }
    }

    fn initialize(&mut self, params: &Value, id: Option<&Value>) -> Result<(), LspError> {
        self.encoding = negotiate_encoding(params);
        self.client = capabilities::Client::read(params);
        self.editor_settings = settings::EditorSettings::read(&params["initializationOptions"]);
        let options = &params["initializationOptions"]["folio"];
        self.multi = options["multiProject"].as_bool() == Some(true);
        self.discovery = Discovery::new(options);
        if self.explicit.is_none()
            && let Some(root) = params["rootUri"]
                .as_str()
                .and_then(uri_to_path)
                .or_else(|| params["rootPath"].as_str().map(PathBuf::from))
        {
            self.cwd = root;
        }
        if let Some(id) = id {
            capabilities::initialize(&self.output, self.encoding, id)?;
        }
        Ok(())
    }

    fn start(&mut self) -> Result<(), LspError> {
        if !self.multi {
            let manifest =
                io::discover(&self.cwd, self.explicit.as_deref()).unwrap_or_else(|error| {
                    tracing::debug!(?error, "retaining the requested manifest for recovery");
                    self.explicit
                        .clone()
                        .unwrap_or_else(|| self.cwd.join(io::MANIFEST_FILE))
                });
            self.default_project = Some(manifest.clone());
            self.ensure_project(manifest)?;
        }
        Ok(())
    }

    fn ensure_project(&mut self, manifest: PathBuf) -> Result<String, LspError> {
        let id = project_id(&manifest);
        if !self.projects.contains_key(&id) {
            self.discovery.register(&manifest);
            let mut project = Server::new(self, manifest, &id);
            project.reload_report(true)?;
            self.projects.insert(id.clone(), project);
        }
        Ok(id)
    }

    pub(crate) fn poll_background(&mut self) -> Result<bool, LspError> {
        let mut rebind = false;
        for project in self.projects.values_mut() {
            project.poll_background()?;
            rebind |= std::mem::take(&mut project.updates.routes);
            self.refresh.watches |= std::mem::take(&mut project.updates.watches);
            if std::mem::take(&mut project.updates.refresh) {
                self.refresh.all();
            }
        }
        if rebind && !self.shutdown {
            self.rebind_all()?;
        }
        if !self.shutdown {
            self.flush_updates()?;
        }
        Ok(self.projects.values().any(|p| p.reload.busy()))
    }

    pub(crate) fn handle(&mut self, message: &Value) -> Result<bool, LspError> {
        let started = Instant::now();
        let Some(method) = message["method"].as_str() else {
            if let Some(error) = message.get("error") {
                tracing::warn!(id=?message.get("id"),%error,"LSP client request failed");
            }
            return Ok(false);
        };
        let params = &message["params"];
        let id = message.get("id");
        match method {
            "exit" => return Ok(true),
            "shutdown" => {
                self.shutdown = true;
                self.index.cancel_all();
                for project in self.projects.values_mut() {
                    project.stop(false)?;
                }
                if let Some(id) = id {
                    self.reply(id, &Value::Null)?;
                }
            },
            _ if self.shutdown => {
                if let Some(id) = id {
                    self.error(id, -32600, "server is shutting down")?;
                }
            },
            "initialize" => self.initialize(params, id)?,
            "initialized" => self.start()?,
            "$/cancelRequest" => {
                self.index.cancel(&params["id"]);
                for project in self.projects.values_mut() {
                    project.cancel_request(params)?;
                }
                self.queries.cancel(&params["id"].to_string());
            },
            "textDocument/didOpen" => self.open(params)?,
            "textDocument/didChange" => self.change(params)?,
            "textDocument/didClose" => self.close(params)?,
            "textDocument/didSave" => {
                self.inputs_changed(params["textDocument"]["uri"].as_str().into_iter())?;
            },
            "workspace/didChangeWatchedFiles" => self.inputs_changed(
                params["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["uri"].as_str()),
            )?,
            "folio/manifestsChanged" => self.inputs_changed(uris(params))?,
            "folio/workspaceManifests" => self.index.discover(
                uris(params)
                    .filter_map(uri_to_path)
                    .filter(|p| p.file_name().is_some_and(|n| n == io::MANIFEST_FILE)),
            ),
            "folio/symbolFilesChanged" => {
                for path in uris(params).filter_map(uri_to_path) {
                    self.index.invalidate(&path);
                }
            },
            "workspace/didChangeConfiguration" => {
                let settings = settings::EditorSettings::read(&params["settings"]);
                if settings != self.editor_settings {
                    self.refresh.features.code_lens |=
                        self.editor_settings.lenses != settings.lenses;
                    self.refresh.features.inlay_hint |=
                        self.editor_settings.parameter_names != settings.parameter_names;
                    for project in self.projects.values_mut() {
                        project.editor_settings = settings.clone();
                    }
                    self.editor_settings = settings;
                }
            },
            "workspace/symbol" => {
                if let Some(id) = id {
                    self.index.search(
                        id,
                        params["query"].as_str().unwrap_or(""),
                        &self.projects,
                        |manifest, path| self.discovery.source(manifest, path).is_some(),
                        self.transport(),
                    );
                }
            },
            _ => {
                if let Some(id) = id {
                    self.request(id, method, params, started)?;
                }
            },
        }
        tracing::debug!(
            method,
            elapsed_us = started.elapsed().as_micros(),
            "handled LSP message"
        );
        Ok(false)
    }

    fn transport(&self) -> symbols::Transport {
        symbols::Transport {
            pool: Arc::clone(&self.queries),
            output: Arc::clone(&self.output),
            home: self.home.clone(),
            encoding: self.encoding,
        }
    }

    fn request(
        &mut self,
        id: &Value,
        method: &str,
        params: &Value,
        received: Instant,
    ) -> Result<(), LspError> {
        match method {
            "textDocument/hover"
            | "textDocument/definition"
            | "textDocument/declaration"
            | "textDocument/implementation"
            | "textDocument/references"
            | "textDocument/documentHighlight"
            | "textDocument/completion"
            | "completionItem/resolve"
            | "textDocument/codeLens"
            | "codeLens/resolve"
            | "textDocument/inlayHint"
            | "textDocument/prepareRename"
            | "textDocument/rename"
            | "folio/declarationContent"
            | "textDocument/signatureHelp"
            | "textDocument/documentSymbol"
            | "textDocument/semanticTokens/full"
            | "textDocument/formatting" => {},
            _ => return self.error(id, -32601, "method not found"),
        }
        let uri = params["textDocument"]["uri"]
            .as_str()
            .or_else(|| params["uri"].as_str())
            .unwrap_or("");
        let path = self.documents.opened.resolve(uri);
        let project_id = if matches!(method, "completionItem/resolve" | "codeLens/resolve") {
            params["data"]["project"].as_str().map(str::to_owned)
        } else if let Some(owner) = presentation::virtual_project(uri) {
            Some(owner.to_owned())
        } else {
            path.as_ref().and_then(|p| self.owner_for_query(p))
        };
        let Some(project) = project_id.as_ref().and_then(|key| self.projects.get(key)) else {
            if matches!(method, "completionItem/resolve" | "codeLens/resolve")
                || params.get("folioProject").is_some()
            {
                return self.error(id, -32801, "project is no longer active");
            }
            return self.reply(id, &editor::empty_answer(method));
        };
        if method == "textDocument/formatting" {
            return project.format_document(id, params);
        }
        if method == "textDocument/documentSymbol"
            && let Some(path) = path.as_ref()
            && let Some(manifest) = project.manifest_path.as_ref()
            && let Some(dialect) = self.discovery.source(manifest, path)
            && let Some((_, text)) = self.documents.files.buffer(path)
        {
            self.index
                .document(id, path, text, dialect, project, self.transport());
            return Ok(());
        }
        self.projects
            .get_mut(&project.project_id.clone())
            .expect("routed active project")
            .editor_request(id.clone(), method, params, received)
    }

    fn owner_for_query(&self, path: &Path) -> Option<String> {
        if let Some(owner) = self.owners.get(path) {
            return owner.clone();
        }
        self.projects
            .iter()
            .find(|(_, project)| {
                project
                    .manifest_path
                    .as_ref()
                    .is_some_and(|manifest| self.discovery.source(manifest, path).is_some())
                    || project
                        .project
                        .as_ref()
                        .is_some_and(|p| p.documents.external_paths.contains_key(path))
            })
            .map(|(id, _)| id.clone())
    }

    fn reply(&self, id: &Value, result: &Value) -> Result<(), LspError> {
        send(
            &self.output,
            &json!({"jsonrpc":"2.0","id":id,"result":result}),
        )
    }

    fn error(&self, id: &Value, code: i32, message: &str) -> Result<(), LspError> {
        send(
            &self.output,
            &json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}),
        )
    }
}

fn uris(params: &Value) -> impl Iterator<Item = &str> {
    params["uris"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}
