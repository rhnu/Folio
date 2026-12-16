//! All semantic editor queries run against one cancellable immutable snapshot.
use folio_hir::Symbol;
use folio_source::{SourceSpan, TextRange};

use super::{
    Arc, BTreeMap, BTreeSet, FileId, Instant, LspError, Mutex, Ordering, PositionEncoding, Server,
    Value, documents::OpenUris, json, presentation, project::EditorProject, requests, scheduling,
    send, settings, uri_to_path,
};
use crate::protocol::{parse_position, range_json};

mod completions;
mod features;
mod navigation;
pub(super) use completions::CompletionCache;

#[derive(Clone)]
pub(super) struct QueryContext {
    project_id: String,
    project: EditorProject,
    opened: OpenUris,
    versions: BTreeMap<FileId, i32>,
    encoding: PositionEncoding,
    generation: u64,
    settings: settings::EditorSettings,
    markdown: bool,
    commands: bool,
    virtual_documents: bool,
    completions: CompletionCache,
}

pub(super) type QueryResult = Result<Value, (i32, String)>;

/// Retains the original arrival time while the matching project snapshot is loading.
pub(super) struct DeferredQuery {
    id: Value,
    method: String,
    params: Value,
    generation: u64,
    received: Instant,
}

/// Only interchangeable automatic requests may supersede each other while waiting.
fn query_meta(
    project: &str,
    id: &str,
    generation: u64,
    method: &str,
    params: &Value,
) -> scheduling::QueryMeta {
    let interactive = matches!(
        method,
        "textDocument/completion"
            | "completionItem/resolve"
            | "textDocument/hover"
            | "textDocument/signatureHelp"
            | "textDocument/definition"
            | "textDocument/declaration"
            | "textDocument/documentSymbol"
            | "textDocument/documentHighlight"
    );
    let coalesce_key = matches!(
        method,
        "textDocument/semanticTokens/full" | "textDocument/codeLens" | "textDocument/inlayHint"
    )
    .then(|| format!("{method}:{params}"));
    scheduling::QueryMeta {
        project: project.to_owned(),
        id: id.into(),
        generation,
        interactive,
        coalesce_key,
    }
}

/// Move large result arrays directly into the envelope without copying every location.
fn query_response(id: &Value, result: QueryResult) -> Value {
    let mut response = json!({"jsonrpc":"2.0","id":id});
    match result {
        Ok(value) => response["result"] = value,
        Err((code, message)) => response["error"] = json!({"code":code,"message":message}),
    }
    response
}

/// Retire bookkeeping before making a response visible: clients may then reuse its id.
fn finish_request(
    pending: &Mutex<BTreeSet<String>>,
    cancelled: &Mutex<BTreeSet<String>>,
    key: &str,
    publish: impl FnOnce() -> Result<(), LspError>,
) -> Result<(), LspError> {
    if let Ok(mut items) = pending.lock() {
        items.remove(key);
        if let Ok(mut items) = cancelled.lock() {
            items.remove(key);
        }
    }
    publish()
}

impl Server {
    pub(super) fn editor_request(
        &mut self,
        id: Value,
        method: &str,
        params: &Value,
        received: Instant,
    ) -> Result<(), LspError> {
        if let Some(revision) = params["folioGeneration"].as_u64()
            && (params["folioProject"].as_str() != Some(self.project_id.as_str())
                || revision != self.generation.load(Ordering::SeqCst))
        {
            return self.error(
                &id,
                -32801,
                "navigation belongs to an obsolete project snapshot",
            );
        }
        if self.shutdown {
            return self.error(&id, -32800, "server is shutting down");
        }
        if self.loading {
            if matches!(method, "completionItem/resolve" | "codeLens/resolve") {
                return self.error(&id, -32801, "project snapshot changed; request a new item");
            }
            if matches!(
                method,
                "textDocument/semanticTokens/full"
                    | "textDocument/codeLens"
                    | "textDocument/inlayHint"
            ) {
                return self.reply(&id, &empty_answer(method));
            }
            // Outlines have no standard refresh notification. Keep their request,
            // along with interactive queries, until the matching snapshot is ready.
            if self.deferred.len() >= 64 {
                return self.error(&id, -32800, "loading query queue is full");
            }
            self.pending
                .lock()
                .map_err(|_poisoned| LspError::Protocol("pending lock poisoned".into()))?
                .insert(id.to_string());
            self.deferred.push_back(DeferredQuery {
                id,
                method: method.to_owned(),
                params: params.clone(),
                generation: self.generation.load(Ordering::SeqCst),
                received,
            });
            return Ok(());
        }
        self.enqueue_query(id, method, params, received, 0)
    }

    fn enqueue_query(
        &mut self,
        id: Value,
        method: &str,
        params: &Value,
        received: Instant,
        loading_wait_us: u128,
    ) -> Result<(), LspError> {
        let context_started = Instant::now();
        let Some(mut context) = self.query_context(method) else {
            return self.reply(&id, &empty_answer(method));
        };
        let method = method.to_owned();
        let params = params.clone();
        let generation = Arc::clone(&self.generation);
        let cancelled = Arc::clone(&self.cancelled);
        let pending = Arc::clone(&self.pending);
        let output = Arc::clone(&self.output);
        let publication = Arc::clone(&self.publication);
        let key = id.to_string();
        pending
            .lock()
            .map_err(|_poisoned| LspError::Protocol("pending lock poisoned".into()))?
            .insert(key.clone());
        let rejected_id = id.clone();
        let rejected_key = key.clone();
        let meta = query_meta(&self.project_id, &key, context.generation, &method, &params);
        let cancelled_id = id.clone();
        let cancelled_key = key.clone();
        let cancelled_method = method.clone();
        let cancelled_output = Arc::clone(&output);
        let cancelled_pending = Arc::clone(&pending);
        let cancelled_items = Arc::clone(&cancelled);
        let context_us = context_started.elapsed().as_micros();
        let queued = Instant::now();
        let accepted = self.queries.submit(meta, move || {
            let started = Instant::now();
            let queue_wait_us = queued.elapsed().as_micros();
            let request_generation = context.generation;
            let query_cancelled = Arc::clone(&cancelled);
            let query_key = key.clone();
            let obsolete: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                requests::request_stale(
                    request_generation,
                    generation.load(Ordering::SeqCst),
                    query_cancelled.lock().is_ok_and(|items| items.contains(&query_key)),
                )
            });
            context.project.view = context.project.view.with_cancellation(Arc::clone(&obsolete));
            let result = context.answer_cancellable(&method, &params, &*obsolete);
            let query_us = started.elapsed().as_micros();
            let publication_started = Instant::now();
            // The handler cannot invalidate or cancel between this check and the write.
            let publication_guard = publication.lock();
            let result = if publication_guard.is_err() {
                Err((-32603, "publication state unavailable".into()))
            } else if obsolete() {
                Err((-32800, "request cancelled".into()))
            } else {
                result
            };
            let publication_wait_us = publication_started.elapsed().as_micros();
            let cancelled_response = result.as_ref().is_err_and(|error| error.0 == -32800);
            let response_started = Instant::now();
            let response = query_response(&id,result);
            if let Err(error) = finish_request(&pending, &cancelled, &key, || send(&output, &response)) {
                tracing::error!(%error, method, "failed to send editor query response");
            }
            drop(publication_guard);
            tracing::debug!(
                method,
                generation = context.generation,
                loading_wait_us,
                context_us,
                queue_wait_us,
                query_us,
                publication_wait_us,
                response_us = response_started.elapsed().as_micros(),
                elapsed_us = received.elapsed().as_micros(),
                cancelled = cancelled_response,
                "completed editor query"
            );
        }, move || {
            let response = json!({"jsonrpc":"2.0","id":cancelled_id,
                "error":{"code":-32800,"message":"queued request cancelled"}});
            if let Err(error) = finish_request(&cancelled_pending, &cancelled_items, &cancelled_key,
                || send(&cancelled_output, &response)) {
                tracing::error!(%error, method = cancelled_method, "failed to send query cancellation");
            }
            tracing::debug!(method = cancelled_method, loading_wait_us,
                elapsed_us = received.elapsed().as_micros(), "cancelled queued editor query");
        });
        if !accepted {
            if let Ok(mut pending) = self.pending.lock() {
                pending.remove(&rejected_key);
            }
            tracing::warn!(id=%rejected_id, "editor query queue full");
            self.error(
                &rejected_id,
                -32800,
                "editor query queue is full; retry request",
            )?;
        }
        Ok(())
    }

    /// Capture all query inputs before a worker starts using the immutable generation.
    fn query_context(&self, method: &str) -> Option<QueryContext> {
        let project = self.project.as_ref()?;
        Some(QueryContext {
            project_id: self.project_id.clone(),
            project: project.clone(),
            opened: self.documents.opened.clone(),
            versions: if method == "textDocument/rename" {
                self.documents
                    .opened
                    .paths()
                    .filter_map(|path| {
                        let file = *project.documents.paths.get(path)?;
                        Some((file, self.documents.files.version(path)?))
                    })
                    .collect()
            } else {
                BTreeMap::new()
            },
            encoding: self.encoding,
            generation: self.generation.load(Ordering::SeqCst),
            settings: self.editor_settings.clone(),
            markdown: self.client.presentation.markdown,
            commands: self.client.presentation.commands,
            virtual_documents: self.client.presentation.declaration_documents,
            completions: self.completions.clone(),
        })
    }

    pub(super) fn poll_deferred(&mut self) -> Result<(), LspError> {
        for query in std::mem::take(&mut self.deferred) {
            let DeferredQuery {
                id,
                method,
                params,
                generation,
                received,
            } = query;
            let key = id.to_string();
            let cancelled = self
                .cancelled
                .lock()
                .is_ok_and(|items| items.contains(&key));
            let stale = generation != self.generation.load(Ordering::SeqCst);
            if self.loading && !cancelled && !stale && !self.shutdown {
                self.deferred.push_back(DeferredQuery {
                    id,
                    method,
                    params,
                    generation,
                    received,
                });
                continue;
            }
            if let Ok(mut items) = self.pending.lock() {
                items.remove(&key);
            }
            if let Ok(mut items) = self.cancelled.lock() {
                items.remove(&key);
            }
            if cancelled || stale || self.shutdown {
                self.error(&id, -32800, "loading query cancelled")?;
                tracing::debug!(
                    method,
                    generation,
                    elapsed_us = received.elapsed().as_micros(),
                    "cancelled deferred editor query"
                );
            } else {
                self.enqueue_query(
                    id,
                    &method,
                    &params,
                    received,
                    received.elapsed().as_micros(),
                )?;
            }
        }
        Ok(())
    }
}

impl QueryContext {
    /// Published snapshots already contain complete semantic results.
    fn answer_cancellable(
        &self,
        method: &str,
        params: &Value,
        obsolete: &dyn Fn() -> bool,
    ) -> QueryResult {
        if obsolete() {
            Err((-32800, "request cancelled".into()))
        } else {
            self.answer(method, params)
        }
    }

    fn answer(&self, method: &str, params: &Value) -> QueryResult {
        match method {
            "textDocument/hover"
            | "textDocument/definition"
            | "textDocument/declaration"
            | "textDocument/references"
            | "textDocument/implementation"
            | "textDocument/documentHighlight"
            | "folio/declarationContent" => self.navigation(method, params),
            _ => self.features(method, params),
        }
    }

    fn file(&self, uri: &str) -> Option<FileId> {
        if let Some(path) = self.opened.path(uri) {
            return self.project.documents.paths.get(path).copied();
        }
        if let Some(file) = self.project.documents.uris.get(uri) {
            return Some(*file);
        }
        // Selected dependency snapshots have no root FileId. Resolve their exact URIs
        // without consulting a filesystem that may have changed since this generation.
        if self.project.documents.external_uris.contains_key(uri)
            || presentation::virtual_owner(uri).is_some()
        {
            return None;
        }
        self.project
            .documents
            .paths
            .get(&uri_to_path(uri)?)
            .copied()
    }

    fn at(&self, params: &Value) -> Option<(FileId, usize)> {
        let file = self.file(params["textDocument"]["uri"].as_str()?)?;
        let byte = self
            .project
            .view
            .positions(file)?
            .offset(parse_position(&params["position"])?, self.encoding)?;
        Some((file, byte))
    }

    fn source_location(&self, span: SourceSpan) -> Option<Value> {
        let source = self.project.view.sources.get(&span.file)?;
        let uri = self.opened.uri(&source.canonical_path)?;
        let range = self
            .project
            .view
            .positions(span.file)?
            .range(span.range, self.encoding)?;
        Some(json!({"uri":uri,"range":range_json(range)}))
    }

    fn locations(&self, spans: &[SourceSpan]) -> Vec<Value> {
        spans
            .iter()
            .filter_map(|span| self.source_location(*span))
            .collect()
    }

    fn document_source(&self, uri: &str) -> Option<Arc<str>> {
        if let Some(owner) = presentation::virtual_owner(uri) {
            return self.declaration_text(&owner).map(Arc::from);
        }
        let documents = &self.project.documents;
        let owner = if let Some(path) = self.opened.path(uri) {
            documents.external_paths.get(path)?
        } else {
            documents
                .external_uris
                .get(uri)
                .or_else(|| documents.external_paths.get(&uri_to_path(uri)?))?
        };
        Some(self.project.declaration_source(owner)?.1)
    }

    fn occurrence(&self, params: &Value) -> Option<Symbol> {
        if let Some((file, byte)) = self.at(params) {
            let occurrence = folio_ide::symbol_at(&self.project.view, file, byte)?;
            return Some(occurrence.symbol);
        }
        let uri = params["textDocument"]["uri"].as_str()?;
        let text = self.document_source(uri)?;
        let byte = folio_ide::offset(&text, parse_position(&params["position"])?, self.encoding)?;
        self.external_symbol(uri, &text, byte)
    }

    fn external_symbol(&self, uri: &str, text: &str, byte: usize) -> Option<Symbol> {
        if let Some(owner) = presentation::virtual_owner(uri) {
            let document = folio_ide::declaration_document(&self.project.view, &owner)?;
            let prefix = text.len().checked_sub(document.text.len())?;
            if let Some((symbol, _)) = document
                .declarations
                .iter()
                .find(|(_, range)| range.start + prefix <= byte && byte < range.end + prefix)
            {
                return Some(symbol.clone());
            }
        }
        folio_ide::external_declaration_symbol(text, byte, self.project.resolved.context().dialect)
    }
}

/// Unsupported documents and an unavailable project still receive valid result shapes.
pub(super) fn empty_answer(method: &str) -> Value {
    match method {
        "textDocument/semanticTokens/full" => json!({"data":[]}),
        "textDocument/documentSymbol"
        | "textDocument/codeLens"
        | "textDocument/inlayHint"
        | "textDocument/references"
        | "textDocument/implementation"
        | "textDocument/documentHighlight"
        | "workspace/symbol"
        | "textDocument/completion" => json!([]),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests;
