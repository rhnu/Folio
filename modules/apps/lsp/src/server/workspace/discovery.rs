//! Discover ancestors only for opened sources, caching misses as well as hits.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use folio_papyrus::PapyrusDialect;
use folio_project_model::{DependencyKind, Manifest};
use folio_project_resolve::io::{MANIFEST_FILE, editor_manifest};
use serde_json::Value;

use crate::protocol::{canonical_or_parent, uri_to_path};

#[derive(Default)]
pub(super) struct Discovery {
    pub folders: Vec<PathBuf>,
    overrides: BTreeMap<PathBuf, PathBuf>,
    ancestors: BTreeMap<PathBuf, Option<PathBuf>>,
    manifests: BTreeMap<PathBuf, Option<Layout>>,
}

#[derive(Clone, PartialEq, Eq)]
struct Layout {
    manifest: Manifest,
    source: PathBuf,
    dependencies: Vec<PathBuf>,
}

impl Layout {
    fn read(path: &Path) -> Option<Self> {
        let base = path.parent()?;
        let manifest = editor_manifest(path)
            .map_err(|error| {
                tracing::debug!(?error, ?path, "manifest unavailable for editor discovery");
            })
            .ok()?;
        let source = base.join(&manifest.source_path.value);
        let source = canonical_or_parent(&source)
            .filter(|actual| actual.starts_with(base))
            .unwrap_or(source);
        let dependencies = manifest
            .dependencies
            .iter()
            .filter(|d| d.kind == DependencyKind::Psc)
            .filter_map(|d| canonical_or_parent(&base.join(&d.path.value)))
            .collect();
        Some(Self {
            manifest,
            source,
            dependencies,
        })
    }

    fn contains(&self, path: &Path) -> bool {
        path.starts_with(&self.source)
            && path.extension().is_some_and(|ext| {
                self.manifest
                    .extensions
                    .iter()
                    .any(|e| ext.eq_ignore_ascii_case(e))
            })
    }
}

impl Discovery {
    pub fn new(options: &Value) -> Self {
        let mut folders: Vec<_> = options["folders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| uri_to_path(v.as_str()?))
            .collect();
        folders.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        let overrides = options["manifests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some((
                    uri_to_path(item["folder"].as_str()?)?,
                    uri_to_path(item["manifest"].as_str()?)?,
                ))
            })
            .collect();
        Self {
            folders,
            overrides,
            ..Self::default()
        }
    }

    fn find(&mut self, file: &Path) -> Option<PathBuf> {
        let folder = self.folders.iter().find(|root| file.starts_with(root));
        if let Some(explicit) = folder.and_then(|root| self.overrides.get(root)) {
            return Some(explicit.clone());
        }
        let mut visited = Vec::new();
        let mut found = None;
        for dir in file.parent()?.ancestors() {
            if folder.is_some()
                && let Some(cached) = self.ancestors.get(dir)
            {
                found.clone_from(cached);
                break;
            }
            if folder.is_some() {
                visited.push(dir.to_owned());
            }
            let candidate = dir.join(MANIFEST_FILE);
            match candidate.try_exists() {
                Ok(true) => {
                    found = Some(candidate);
                    break;
                },
                Err(error) => {
                    tracing::warn!(?candidate, ?error, "cannot inspect candidate manifest");
                    return None;
                },
                Ok(false) => {},
            }
            if folder.is_some_and(|root| root == dir) {
                break;
            }
        }
        for path in visited {
            self.ancestors.insert(path, found.clone());
        }
        found
    }

    pub fn register(&mut self, path: &Path) {
        self.manifests
            .entry(path.to_owned())
            .or_insert_with(|| Layout::read(path));
    }

    pub fn changed(&mut self, path: &Path) -> bool {
        let latest = if path.exists() {
            Some(Layout::read(path))
        } else {
            None
        };
        self.ancestors
            .retain(|dir, _| !path.parent().is_some_and(|p| dir.starts_with(p)));
        match latest {
            Some(layout) => {
                let changed = layout.is_none() || self.manifests.get(path) != Some(&layout);
                self.manifests.insert(path.to_owned(), layout);
                changed
            },
            None => self.manifests.remove(path).is_some(),
        }
    }

    pub fn owner(&mut self, path: &Path, explicit: Option<&Path>) -> Option<PathBuf> {
        let manifest = match explicit {
            Some(p) => p.to_owned(),
            None => self.find(path)?,
        };
        self.register(&manifest);
        // A broken manifest owns its own error, never silently inherit a parent's SDK.
        self.manifests[&manifest]
            .as_ref()
            .is_none_or(|layout| layout.contains(path))
            .then_some(manifest)
    }

    pub fn source(&self, manifest: &Path, path: &Path) -> Option<PapyrusDialect> {
        let layout = self.manifests.get(manifest)?.as_ref()?;
        layout
            .contains(path)
            .then_some(layout.manifest.compilation.dialect)
    }

    pub fn dependency(&self, manifest: &Path, path: &Path) -> bool {
        self.manifests
            .get(manifest)
            .and_then(Option::as_ref)
            .is_some_and(|layout| {
                layout
                    .dependencies
                    .iter()
                    .any(|root| path.starts_with(root))
            })
    }
}

pub(super) fn project_id(path: &Path) -> String {
    blake3::hash(path.as_os_str().as_encoded_bytes()).to_hex()[..32].to_owned()
}

#[cfg(test)]
mod tests;
