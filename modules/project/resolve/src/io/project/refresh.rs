//! Targeted disk refreshes for existing editor source files.
use std::{fs, io::ErrorKind};

use folio_project_model::SourceEncoding;

use super::{
    Arc, BTreeMap, BTreeSet, InputSnapshot, LoadError, Path, PathBuf, ResolvedProject, Selection,
    decode_source,
};
use crate::io::{canonical_file, io, is_link, validate_workspace_directory, verify_snapshots};

impl ResolvedProject {
    /// Update only already-selected root files of a disk revision. The editor reports all
    /// changed paths in the batch, then reapplies its open buffers to the returned revision.
    /// A structural change, unexpected path or redirected source requires a full reload.
    ///
    /// # Errors
    /// Reports failures reading or decoding an existing input.
    pub fn refresh_sources(&self, paths: &BTreeSet<PathBuf>) -> Result<Option<Self>, LoadError> {
        if !self.overlays.is_empty() || !self.only_root_files(paths) {
            return Ok(None);
        }
        match self.refresh_files(paths) {
            Err(LoadError::InputChanged(_) | LoadError::InvalidPath { .. }) => Ok(None),
            Err(LoadError::Io { cause, .. })
                if matches!(cause.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                Ok(None)
            },
            result => result,
        }
    }

    /// A directory dependency can overlap the root. Its API must then be regenerated too.
    fn only_root_files(&self, paths: &BTreeSet<PathBuf>) -> bool {
        let loaded = self.loaded();
        paths.iter().all(|path| {
            loaded
                .source_inputs
                .iter()
                .any(|source| &source.canonical_path == path)
                && !loaded
                    .dependencies
                    .iter()
                    .any(|dependency| path.starts_with(&dependency.canonical_path))
        })
    }

    fn refresh_files(&self, paths: &BTreeSet<PathBuf>) -> Result<Option<Self>, LoadError> {
        let loaded = self.loaded();
        let manifest = Path::new(&loaded.root_key);
        let Some(base) = manifest.parent() else {
            return Ok(None);
        };
        let source = &loaded.root.manifest.source_path.value;
        validate_workspace_directory(base, source, true)?;
        let directory = base.join(source);
        let mut replacements = BTreeMap::new();
        for path in paths {
            let metadata =
                fs::symlink_metadata(path).map_err(|cause| io("inspect source", path, cause))?;
            if !metadata.is_file() || is_link(&metadata) || canonical_file(path)? != *path {
                return Ok(None);
            }
            let bytes = fs::read(path).map_err(|cause| io("read source", path, cause))?;
            replacements.insert(path.clone(), Arc::from(bytes));
        }
        // Recheck the manifest and the complete chain of source directory memberships.
        // A new script, removed directory or replaced symlink invalidates the selection.
        for snapshot in &loaded.input_snapshots {
            let relevant = match snapshot {
                InputSnapshot::File { path, .. } => path == manifest,
                InputSnapshot::Resolution { path, .. } => path == &directory,
                InputSnapshot::Directory { path, .. } => {
                    paths.iter().any(|changed| changed.starts_with(path))
                },
                InputSnapshot::Probe { .. } => false,
            };
            if relevant {
                verify_snapshots(std::slice::from_ref(snapshot))?;
            }
        }
        let updated = self.with_source_bytes(replacements)?;
        if let Some(revision) = &updated
            && !Arc::ptr_eq(&self.disk, &revision.disk)
        {
            for snapshot in &revision.loaded().input_snapshots {
                if let InputSnapshot::File { path, .. } = snapshot
                    && paths.contains(path)
                {
                    verify_snapshots(std::slice::from_ref(snapshot))?;
                }
            }
        }
        Ok(updated)
    }

    /// The resolver selects by filename. Replacing text preserves the entire provider graph.
    fn with_source_bytes(
        &self,
        mut replacements: BTreeMap<PathBuf, Arc<[u8]>>,
    ) -> Result<Option<Self>, LoadError> {
        let mut changed = Vec::new();
        for (index, snapshot) in self.loaded().input_snapshots.iter().enumerate() {
            if let InputSnapshot::File { path, bytes } = snapshot
                && let Some(replacement) = replacements.remove(path)
                && &replacement != bytes
            {
                changed.push((index, path, replacement));
            }
        }
        if !replacements.is_empty() {
            return Ok(None);
        }
        if changed.is_empty() {
            return Ok(Some(self.clone()));
        }
        let mut loaded = self.loaded().clone();
        for (index, path, bytes) in changed {
            let Some(source) = loaded
                .source_inputs
                .iter_mut()
                .find(|source| &source.canonical_path == path)
            else {
                return Ok(None);
            };
            source.text = decode_source(&bytes, SourceEncoding::Utf8)
                .map_err(|reason| LoadError::SourceDeclarations {
                    path: path.clone(),
                    reason,
                })?
                .into();
            loaded.input_snapshots[index] = InputSnapshot::File {
                path: path.clone(),
                bytes,
            };
        }
        let disk = Arc::new(Selection {
            loaded,
            metadata: Arc::clone(&self.disk.metadata),
        });
        Ok(Some(Self {
            current: Arc::clone(&disk),
            disk,
            overlays: Arc::default(),
            dependency_texts: Arc::clone(&self.dependency_texts),
        }))
    }
}

#[cfg(test)]
mod tests;
