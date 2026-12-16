//! Buffer ownership is stable through edits. Reconsider it on manifest or provider changes.
use super::{
    Arc, BTreeSet, LspError, PathBuf, Value, Workspace, canonical_or_parent, file_uri_path, io,
    json, parse_range, send, uri_to_path,
};

impl Workspace {
    pub(super) fn open(&mut self, params: &Value) -> Result<(), LspError> {
        let doc = &params["textDocument"];
        if let (Some(uri), Some(version), Some(text)) = (
            doc["uri"].as_str(),
            doc["version"].as_i64(),
            doc["text"].as_str(),
        ) && let Ok(version) = i32::try_from(version)
            && let Some(path) =
                self.documents
                    .open(uri, version, Arc::from(text), canonical_or_parent)
        {
            let count = self.projects.len();
            self.bind(uri, &path)?;
            if self.projects.len() != count && self.owners.len() > 1 {
                self.rebind_all()?;
            }
        }
        Ok(())
    }

    pub(super) fn change(&mut self, params: &Value) -> Result<(), LspError> {
        let doc = &params["textDocument"];
        let (Some(uri), Some(version), Some(changes)) = (
            doc["uri"].as_str(),
            doc["version"].as_i64(),
            params["contentChanges"].as_array(),
        ) else {
            return Ok(());
        };
        let Some(parsed) = changes
            .iter()
            .map(|change| {
                let range = if let Some(range) = change.get("range") {
                    Some(parse_range(range)?)
                } else {
                    None
                };
                Some((range, change["text"].as_str()?.to_owned()))
            })
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(());
        };
        let Ok(version) = i32::try_from(version) else {
            return Ok(());
        };
        match self.documents.change(uri, version, &parsed, self.encoding) {
            Ok(path) => {
                let (_, text) = self
                    .documents
                    .files
                    .buffer(&path)
                    .expect("updated live document");
                self.index.edit(&path);
                for project in self
                    .projects
                    .values_mut()
                    .filter(|p| p.documents.files.is_open(&path))
                {
                    project
                        .documents
                        .files
                        .open(&path, version, Arc::clone(&text))
                        .expect("project received a newer buffer");
                    project.update_document(&path)?;
                }
            },
            Err(error) => tracing::warn!(?error, uri, "ignored document change"),
        }
        Ok(())
    }

    pub(super) fn close(&mut self, params: &Value) -> Result<(), LspError> {
        let Some(uri) = params["textDocument"]["uri"].as_str() else {
            return Ok(());
        };
        let Some(path) = self.documents.opened.path(uri).cloned() else {
            return Ok(());
        };
        self.documents.close(uri).expect("known live buffer");
        self.documents.files.remove_disk(&path);
        self.index.edit(&path);
        self.owners.remove(&path);
        for project in self
            .projects
            .values_mut()
            .filter(|p| p.documents.files.is_open(&path))
        {
            project.detach(uri, &path)?;
        }
        Ok(())
    }

    pub(super) fn rebind_all(&mut self) -> Result<(), LspError> {
        let opened = self.documents.opened.clone();
        for (uri, path) in opened.entries() {
            self.bind(uri, path)?;
        }
        Ok(())
    }

    fn bind(&mut self, uri: &str, path: &PathBuf) -> Result<(), LspError> {
        let root = self.discovery.owner(path, self.default_project.as_deref());
        let mut owner = match root {
            Some(manifest) => Some(self.ensure_project(manifest)?),
            None => None,
        };
        let (version, text) = self
            .documents
            .files
            .buffer(path)
            .expect("routing live buffer");
        for (id, project) in &mut self.projects {
            let is_root = owner.as_ref() == Some(id);
            let dependency = project
                .manifest_path
                .as_ref()
                .is_some_and(|manifest| self.discovery.dependency(manifest, path))
                && project
                    .project
                    .as_ref()
                    .is_none_or(|p| p.documents.external_paths.contains_key(path));
            let attached = project.documents.files.is_open(path);
            if is_root || dependency {
                if owner.is_none() {
                    owner = Some(id.clone());
                }
                if !attached
                    && project
                        .documents
                        .open(uri, version, Arc::clone(&text), |_| Some(path.clone()))
                        .is_some()
                {
                    project.update_document(path)?;
                }
            } else if attached {
                project.detach(uri, path)?;
            }
        }
        if self.owners.get(path) != Some(&owner) {
            if self.multi {
                send(
                    &self.output,
                    &json!({"jsonrpc":"2.0","method":"folio/ownership","params":{"uri":uri,"project":owner}}),
                )?;
            }
            self.index.edit(path);
            self.owners.insert(path.clone(), owner);
        }
        Ok(())
    }

    pub(super) fn inputs_changed<'a>(
        &mut self,
        uris: impl Iterator<Item = &'a str>,
    ) -> Result<(), LspError> {
        let mut paths = BTreeSet::new();
        let mut manifests = BTreeSet::new();
        for uri in uris {
            if let Some(original) = self.documents.opened.path(uri) {
                paths.insert(original.clone());
            }
            if let Some(path) = uri_to_path(uri).or_else(|| file_uri_path(uri)) {
                if path.file_name().is_some_and(|n| n == io::MANIFEST_FILE) {
                    manifests.insert(path);
                } else {
                    paths.insert(path);
                }
            }
        }
        let mut rebind = false;
        for manifest in manifests {
            if !self.discovery.changed(&manifest) {
                // An unopened mod may only have been seen by workspace symbol discovery.
                if !manifest.exists() {
                    self.index.manifest_changed(&manifest);
                }
                continue;
            }
            self.index.manifest_changed(&manifest);
            rebind = true;
            let id = super::project_id(&manifest);
            if self.multi && !manifest.exists() {
                if let Some(mut server) = self.projects.remove(&id) {
                    server.stop(true)?;
                    self.refresh.watches = true;
                    self.refresh.all();
                    self.retired.insert(
                        id,
                        server.generation.load(std::sync::atomic::Ordering::SeqCst),
                    );
                }
            } else if let Some(project) = self.projects.get_mut(&id) {
                project.reload_report(true)?;
            }
        }
        for path in &paths {
            self.index.invalidate(path);
        }
        if !paths.is_empty() {
            for project in self.projects.values_mut() {
                project.inputs_changed(&paths)?;
            }
        }
        if rebind {
            self.rebind_all()?;
        }
        Ok(())
    }
}
