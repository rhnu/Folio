//! Dynamic watch registrations and refresh requests are workspace-wide.
use super::{BTreeSet, LspError, Value, Workspace, json, send};
use crate::protocol::path_to_uri;

#[derive(Default)]
pub(super) struct Updates {
    pub watches: bool,
    pub features: super::capabilities::Refresh,
    serial: u64,
    registered: Option<Value>,
}

impl Updates {
    pub fn all(&mut self) {
        self.features.semantic_tokens = true;
        self.features.code_lens = true;
        self.features.inlay_hint = true;
    }
}

impl Workspace {
    pub(super) fn flush_updates(&mut self) -> Result<(), LspError> {
        if std::mem::take(&mut self.refresh.watches) && self.client.dynamic_watches {
            self.register_watches()?;
        }
        let capabilities = &self.client.refresh;
        for (pending, supported, feature) in [
            (
                &mut self.refresh.features.semantic_tokens,
                capabilities.semantic_tokens,
                "semanticTokens",
            ),
            (
                &mut self.refresh.features.code_lens,
                capabilities.code_lens,
                "codeLens",
            ),
            (
                &mut self.refresh.features.inlay_hint,
                capabilities.inlay_hint,
                "inlayHint",
            ),
        ] {
            if std::mem::take(pending) && supported {
                self.refresh.serial += 1;
                send(
                    &self.output,
                    &json!({"jsonrpc":"2.0","id":format!("folio/refresh/{feature}/{}",self.refresh.serial),"method":format!("workspace/{feature}/refresh")}),
                )?;
            }
        }
        Ok(())
    }

    /// Multiple Mods frequently select exactly the same CK and SKSE carriers.
    fn register_watches(&mut self) -> Result<(), LspError> {
        let mut patterns = BTreeSet::new();
        for plan in self
            .projects
            .values()
            .filter_map(|p| p.watchers_plan.as_ref())
        {
            for directory in &plan.directories {
                patterns.insert((path_to_uri(directory), String::from("**/*")));
            }
            for file in &plan.files {
                if let (Some(parent), Some(name)) = (file.parent(), file.file_name())
                    && parent.is_dir()
                {
                    patterns.insert((path_to_uri(parent), name.to_string_lossy().into_owned()));
                }
            }
        }
        let watchers=Value::Array(patterns.into_iter().map(|(base,pattern)|json!({"globPattern":{"baseUri":base,"pattern":pattern},"kind":7})).collect());
        if self.refresh.registered.as_ref() == Some(&watchers) {
            return Ok(());
        }
        self.refresh.serial += 1;
        let serial = self.refresh.serial;
        if self.refresh.registered.take().is_some() {
            send(
                &self.output,
                &json!({"jsonrpc":"2.0","id":format!("folio/watch/unregister/{serial}"),"method":"client/unregisterCapability","params":{"unregisterations":[{"id":"folio-project-files","method":"workspace/didChangeWatchedFiles"}]}}),
            )?;
        }
        if watchers.as_array().is_some_and(|items| !items.is_empty()) {
            send(
                &self.output,
                &json!({"jsonrpc":"2.0","id":format!("folio/watch/register/{serial}"),"method":"client/registerCapability","params":{"registrations":[{"id":"folio-project-files","method":"workspace/didChangeWatchedFiles","registerOptions":{"watchers":watchers}}]}}),
            )?;
            self.refresh.registered = Some(watchers);
        }
        Ok(())
    }
}
