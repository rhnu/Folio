//! The URI owning an open buffer stays bound to its original path until didClose.
use std::borrow::Cow;

use folio_ide::{Documents, EditError, Range};

use super::{Arc, BTreeMap, Path, PathBuf, PositionEncoding};
use crate::protocol::{file_uri_path, path_to_uri, uri_to_path};

#[derive(Default)]
pub(super) struct SessionDocuments {
    pub files: Documents,
    pub opened: OpenUris,
}

/// Queries share the current associations. Changes to text and versions stay in Documents.
#[derive(Clone, Default)]
pub(super) struct OpenUris(Arc<BTreeMap<PathBuf, OpenUri>>);

#[derive(Clone)]
struct OpenUri {
    uri: String,
    path: PathBuf,
}

impl OpenUris {
    pub fn path(&self, uri: &str) -> Option<&PathBuf> {
        Some(&self.0.get(&file_uri_path(uri)?)?.path)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &PathBuf)> {
        self.0.values().map(|open| (open.uri.as_str(), &open.path))
    }

    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> { self.0.values().map(|open| &open.path) }

    pub fn resolve(&self, uri: &str) -> Option<PathBuf> {
        self.path(uri).cloned().or_else(|| uri_to_path(uri))
    }

    /// Never send edits or diagnostics for a new disk file under another buffer's URI.
    pub fn uri(&self, path: &Path) -> Option<Cow<'_, str>> {
        if let Some(open) = self.0.values().find(|open| open.path == path) {
            return Some(Cow::Borrowed(&open.uri));
        }
        let uri = path_to_uri(path);
        (self.0.is_empty() || self.path(&uri).is_none()).then_some(Cow::Owned(uri))
    }
}

impl SessionDocuments {
    pub fn open(
        &mut self,
        uri: &str,
        version: i32,
        text: Arc<str>,
        resolve: impl FnOnce(&Path) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        let key = file_uri_path(uri)?;
        if self.opened.0.contains_key(&key) {
            tracing::warn!(uri, "ignored duplicate document open");
            return None;
        }
        let path = resolve(&key)?;
        if self.files.version(&path).is_some() {
            tracing::warn!(uri, "ignored document already open under another URI");
            return None;
        }
        if let Err(error) = self.files.open(&path, version, text) {
            tracing::warn!(?error, uri, "ignored document open");
            return None;
        }
        Arc::make_mut(&mut self.opened.0).insert(
            key,
            OpenUri {
                uri: uri.to_owned(),
                path: path.clone(),
            },
        );
        Some(path)
    }

    pub fn change(
        &mut self,
        uri: &str,
        version: i32,
        changes: &[(Option<Range>, String)],
        encoding: PositionEncoding,
    ) -> Result<PathBuf, EditError> {
        let path = self.opened.path(uri).ok_or(EditError::NotOpen)?;
        self.files.change(path, version, changes, encoding)?;
        Ok(path.clone())
    }

    pub fn close(&mut self, uri: &str) -> Result<(), EditError> {
        let key = file_uri_path(uri).ok_or(EditError::UnknownDocument)?;
        let open = self.opened.0.get(&key).ok_or(EditError::NotOpen)?;
        self.files.close(&open.path)?;
        Arc::make_mut(&mut self.opened.0).remove(&key);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
