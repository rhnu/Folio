//! Publish diagnostics from one coherent project generation.
use folio_diagnostics::Severity;
use folio_ide::IdeSnapshot;

use super::{BTreeMap, Instant, LspError, Ordering, PathBuf, Server, Value, json, send};
use crate::protocol::range_json;

impl Server {
    pub(super) fn send_diagnostics(
        &self,
        uri: &str,
        version: Option<i32>,
        diagnostics: &[Value],
    ) -> Result<(), LspError> {
        send(
            &self.output,
            &json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{
                "uri":uri,"version":version,"diagnostics":diagnostics}}),
        )
    }

    /// URI spelling and open-document versions belong to presentation, not analysis.
    pub(super) fn rebind_diagnostics(
        &mut self,
        path: &PathBuf,
        prior: &str,
    ) -> Result<(), LspError> {
        if self.diagnostics_generation != self.generation.load(Ordering::SeqCst) {
            return Ok(());
        }
        let Some(uri) = self
            .documents
            .opened
            .uri(path)
            .map(std::borrow::Cow::into_owned)
        else {
            return Ok(());
        };
        let version = self.documents.files.version(path);
        if let Some((_, values)) = self.diagnostics.remove(prior) {
            if uri != prior {
                self.send_diagnostics(prior, None, &[])?;
            }
            self.send_diagnostics(&uri, version, &values)?;
            self.diagnostics.insert(uri, (version, values));
        }
        Ok(())
    }

    pub(super) fn clear_view(&mut self) -> Result<(), LspError> {
        self.project = None;
        self.project_message = None;
        for uri in self.diagnostics.keys() {
            self.send_diagnostics(uri, None, &[])?;
        }
        self.diagnostics.clear();
        self.refresh_editor(true)?;
        Ok(())
    }

    pub(super) fn publish(
        &mut self,
        view: &IdeSnapshot,
        generation: u64,
        diagnostics: Vec<folio_diagnostics::Diagnostic>,
    ) -> Result<(), LspError> {
        let started = Instant::now();
        let mut project_messages = Vec::new();
        let mut grouped = view
            .sources
            .keys()
            .map(|&file| (file, Vec::new()))
            .collect::<BTreeMap<_, _>>();
        tracing::debug!(
            generation,
            elapsed_us = started.elapsed().as_micros(),
            phase = "diagnostics",
            "LSP project phase complete"
        );
        let started = Instant::now();
        for diagnostic in diagnostics {
            let Some(span) = diagnostic.primary else {
                project_messages.push(format!("{}: {}", diagnostic.code, diagnostic.message));
                continue;
            };
            let Some(values) = grouped.get_mut(&span.file) else {
                continue;
            };
            let Some(range) = view
                .positions(span.file)
                .and_then(|positions| positions.range(span.range, self.encoding))
            else {
                continue;
            };
            let severity = match diagnostic.severity {
                Severity::Error => 1,
                Severity::Warning => 2,
                Severity::Info => 3,
            };
            values.push(json!({"range": range_json(range), "severity":severity,"code":diagnostic.code,"source":"folio","message":diagnostic.message}));
        }
        let current = grouped
            .into_iter()
            .filter_map(|(file, values)| {
                let path = &view.sources[&file].canonical_path;
                let uri = self.documents.opened.uri(path)?.into_owned();
                Some((uri, (self.documents.files.version(path), values)))
            })
            .collect::<BTreeMap<_, _>>();
        // Clear old aliases first. Clients may normalize both spellings to one editor.
        for old in self
            .diagnostics
            .keys()
            .filter(|uri| !current.contains_key(*uri))
        {
            self.send_diagnostics(old, None, &[])?;
        }
        let mut published = BTreeMap::new();
        for (uri, (version, values)) in current {
            if self.generation.load(Ordering::SeqCst) != generation {
                return Ok(());
            }
            if self
                .diagnostics
                .get(&uri)
                .is_none_or(|(old, items)| *old != version || *items != values)
            {
                self.send_diagnostics(&uri, version, &values)?;
            }
            published.insert(uri, (version, values));
        }
        self.diagnostics = published;
        self.diagnostics_generation = generation;
        let project_message = (!project_messages.is_empty()).then(|| project_messages.join("\n"));
        if project_message != self.project_message {
            if let Some(message) = &project_message {
                send(
                    &self.output,
                    &json!({"jsonrpc":"2.0","method":"window/showMessage","params":{"type":1,"message":message}}),
                )?;
            }
            self.project_message = project_message;
        }
        tracing::debug!(
            generation,
            elapsed_us = started.elapsed().as_micros(),
            phase = "publish",
            "LSP project phase complete"
        );
        Ok(())
    }
}
