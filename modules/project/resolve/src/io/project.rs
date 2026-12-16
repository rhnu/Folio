//! Immutable provider selections and source buffers for one project revision.
use std::{borrow::Cow, sync::Mutex};

use folio_declaration_tools::{GenerationOptions, SourceInput, generate};
use folio_format_declarations::semantic_digest;
use folio_project_model::{CompilationContext, Metadata, ScriptProvider};

use super::{
    Arc, BTreeMap, BTreeSet, DependencyKind, InputSnapshot, LoadError, LoadedProject,
    LoadedSourceInput, Path, PathBuf, SourceFile, SourceId, decode_source,
    dependencies::declared_scripts, graph, relative_portable,
};

mod refresh;

/// The project, declaration environment and source buffers which produced these selections.
/// A text-only root edit shares the disk load and the entire provider graph.
#[derive(Clone)]
pub struct ResolvedProject {
    disk: Arc<Selection>,
    current: Arc<Selection>,
    overlays: Arc<BTreeMap<PathBuf, Arc<str>>>,
    dependency_texts: Arc<DependencyTexts>,
}

/// One physical file may be included multiple times with different encodings.
#[derive(Default)]
struct DependencyTexts {
    by_occurrence: Mutex<BTreeMap<usize, BTreeMap<PathBuf, Arc<str>>>>,
}

struct Selection {
    loaded: LoadedProject,
    metadata: Arc<Metadata>,
    roots: Arc<BTreeMap<PathBuf, usize>>,
}

impl Selection {
    fn new(loaded: LoadedProject) -> Result<Self, LoadError> {
        let metadata = graph::resolve(&loaded.root, &loaded.dependencies)
            .map_err(|cause| LoadError::Resolve(Box::new(cause)))?;
        let roots = loaded
            .source_inputs
            .iter()
            .enumerate()
            .map(|(index, source)| (source.canonical_path.clone(), index))
            .collect();
        Ok(Self {
            roots: Arc::new(roots),
            loaded,
            metadata: Arc::new(metadata),
        })
    }
}

impl LoadedProject {
    /// Select complete scripts after all root and API inputs have been collected.
    ///
    /// # Errors
    /// Reports inconsistent inputs, script conflicts and incompatible declarations.
    pub fn resolve(self) -> Result<ResolvedProject, LoadError> {
        let disk = Arc::new(Selection::new(self)?);
        Ok(ResolvedProject {
            current: Arc::clone(&disk),
            disk,
            overlays: Arc::default(),
            dependency_texts: Arc::default(),
        })
    }
}

impl ResolvedProject {
    #[must_use]
    pub fn shares_disk_with(&self, other: &Self) -> bool { Arc::ptr_eq(&self.disk, &other.disk) }

    /// Disk sources exclude unsaved files introduced solely by a live buffer.
    #[must_use]
    pub fn disk_sources(&self) -> &[LoadedSourceInput] { &self.disk.loaded.source_inputs }

    #[must_use]
    pub fn disk_source(&self, path: &Path) -> Option<&LoadedSourceInput> {
        Some(&self.disk_sources()[*self.disk.roots.get(path)?])
    }

    /// Current root text, including buffers that introduced a new source.
    #[must_use]
    pub fn root_text(&self, path: &Path) -> Option<&Arc<str>> {
        let index = *self.current.roots.get(path)?;
        Some(self.source_text(&self.loaded().source_inputs[index]))
    }

    fn ordinary_root(&self, path: &Path) -> bool {
        self.disk.roots.contains_key(path)
            && !self
                .disk
                .loaded
                .dependencies
                .iter()
                .any(|dependency| path.starts_with(&dependency.canonical_path))
    }

    #[must_use]
    pub fn loaded(&self) -> &LoadedProject { &self.current.loaded }

    #[must_use]
    pub fn metadata(&self) -> &Metadata { &self.current.metadata }

    #[must_use]
    pub fn context(&self) -> &CompilationContext { &self.loaded().root.manifest.compilation }

    /// Editor buffers have priority over disk text for this generation only.
    #[must_use]
    pub fn source_text<'a>(&'a self, source: &'a LoadedSourceInput) -> &'a Arc<str> {
        self.overlays
            .get(&source.canonical_path)
            .unwrap_or(&source.text)
    }

    /// Replace all open buffers without reading disk. Only changes to provider inputs
    /// require rebuilding the selection from the original disk revision.
    ///
    /// # Errors
    /// Reports invalid new roots, missing input snapshots and invalid unsaved dependency APIs.
    pub fn with_overlays(&self, buffers: BTreeMap<PathBuf, Arc<str>>) -> Result<Self, LoadError> {
        // Unrelated edits must not regenerate the same live PSC dependencies.
        if buffers.iter().all(|(path, text)| {
            self.overlays
                .get(path)
                .is_some_and(|old| Arc::ptr_eq(text, old) || text == old)
                || self.ordinary_root(path)
        }) && self
            .overlays
            .keys()
            .all(|path| buffers.contains_key(path) || self.ordinary_root(path))
        {
            return Ok(Self {
                overlays: Arc::new(buffers),
                ..self.clone()
            });
        }
        let mut loaded = Cow::Borrowed(&self.disk.loaded);
        if !buffers.is_empty() {
            add_unsaved_sources(&mut loaded, &buffers)?;
            apply_dependency_overlays(&mut loaded, &buffers, &self.dependency_texts)?;
        }
        let current = match loaded {
            Cow::Borrowed(_) => Arc::clone(&self.disk),
            Cow::Owned(loaded) => Arc::new(Selection::new(loaded)?),
        };
        Ok(Self {
            disk: Arc::clone(&self.disk),
            current,
            overlays: Arc::new(buffers),
            dependency_texts: Arc::clone(&self.dependency_texts),
        })
    }

    /// Resolve direct PSC dependencies only. Historical paths in declaration files have no
    /// relationship to the source tree on this machine.
    #[must_use]
    pub fn declaration_path(&self, provider: &ScriptProvider) -> Option<PathBuf> {
        let SourceId::Dependency {
            index,
            kind: DependencyKind::Psc,
            ..
        } = provider.package.source
        else {
            return None;
        };
        let dependency = self.loaded().dependencies.get(index)?;
        let path = provider.declaration.as_ref()?.source_path.as_ref()?;
        Some(dependency.canonical_path.join(path))
    }

    /// Look up a selected dependency source in the same revision used for type checking.
    ///
    /// # Errors
    /// Reports a missing or undecodable direct PSC snapshot.
    pub fn declaration_source(
        &self,
        owner: &str,
    ) -> Result<Option<(PathBuf, Arc<str>)>, LoadError> {
        let Some((path, index)) = self.dependency_location(owner) else {
            return Ok(None);
        };
        let text = match self.overlays.get(&path) {
            Some(text) => Arc::clone(text),
            None => self.dependency_texts.get(&self.disk.loaded, index, &path)?,
        };
        Ok(Some((path, text)))
    }

    fn dependency_location(&self, owner: &str) -> Option<(PathBuf, usize)> {
        let scripts = &self.metadata().scripts;
        let name = owner.to_ascii_lowercase();
        let position = scripts
            .binary_search_by(|entry| entry.script.cmp(&name))
            .ok()?;
        let provider = &scripts[position].selected;
        let SourceId::Dependency { index, .. } = provider.package.source else {
            return None;
        };
        Some((self.declaration_path(provider)?, index))
    }

    /// Check both the disk snapshot and the live declaration when closing a PSC buffer.
    /// A saved overlay can match the file while the retained disk revision is still older.
    #[must_use]
    pub fn dependency_matches_disk(&self, owner: &str) -> bool {
        let Some((path, index)) = self.dependency_location(owner) else {
            return false;
        };
        let loaded = &self.disk.loaded;
        let snapshot = loaded.input_snapshots.iter().find(|s| {
            matches!(s,
            InputSnapshot::File {path: p,..} if p == &path)
        });
        snapshot.is_some_and(|s| super::verify_snapshots(std::slice::from_ref(s)).is_ok())
            && self.overlays.get(&path).is_none_or(|text| {
                self.dependency_texts
                    .get(loaded, index, &path)
                    .is_ok_and(|disk| disk == *text)
            })
    }
}

fn add_unsaved_sources(
    loaded: &mut Cow<'_, LoadedProject>,
    buffers: &BTreeMap<PathBuf, Arc<str>>,
) -> Result<(), LoadError> {
    let Some(base) = Path::new(&loaded.root_key).parent() else {
        return Err(LoadError::InvalidPath {
            path: PathBuf::from(&loaded.root_key),
            reason: "manifest has no parent directory",
        });
    };
    let base = base.to_owned();
    let manifest = &loaded.root.manifest;
    let declared = base.join(&manifest.source_path.value);
    let directory = loaded
        .input_snapshots
        .iter()
        .find_map(|snapshot| match snapshot {
            InputSnapshot::Resolution {
                path,
                canonical_path,
            } if path == &declared => Some(canonical_path.clone()),
            _ => None,
        })
        .unwrap_or(declared);
    let disk = loaded
        .source_inputs
        .iter()
        .map(|input| input.canonical_path.clone())
        .collect::<BTreeSet<_>>();
    for (path, text) in buffers {
        if disk.contains(path) || !path.starts_with(&directory) {
            continue;
        }
        let manifest = &loaded.root.manifest;
        if !path.extension().is_some_and(|extension| {
            manifest
                .extensions
                .iter()
                .any(|item| extension.eq_ignore_ascii_case(item))
        }) {
            continue;
        }
        let relative = relative_portable(&directory, path)?;
        let display = format!("{}/{relative}", manifest.source_path.value);
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| LoadError::InvalidPath {
                path: path.clone(),
                reason: "invalid script name",
            })?;
        tracing::debug!(path = %path.display(), "added unsaved project source");
        let loaded = loaded.to_mut();
        loaded.root.source_files.push(SourceFile {
            path: display.clone(),
            display_path: display.clone(),
            script_candidate: name.to_owned(),
        });
        loaded.source_inputs.push(LoadedSourceInput {
            package_key: loaded.root_key.clone(),
            canonical_path: path.clone(),
            display_path: display,
            script_candidate: name.to_owned(),
            text: Arc::clone(text),
        });
    }
    Ok(())
}

impl DependencyTexts {
    /// Buffers are handled by the caller and never enter the disk cache.
    fn get(
        &self,
        loaded: &LoadedProject,
        index: usize,
        path: &Path,
    ) -> Result<Arc<str>, LoadError> {
        let mut cache = self.by_occurrence.lock().expect("PSC text cache poisoned");
        let texts = cache.entry(index).or_default();
        if let Some(text) = texts.get(path) {
            return Ok(Arc::clone(text));
        }
        let bytes = loaded
            .input_snapshots
            .iter()
            .find_map(|snapshot| match snapshot {
                InputSnapshot::File {
                    path: candidate,
                    bytes,
                } if candidate == path => Some(bytes),
                _ => None,
            })
            .ok_or_else(|| LoadError::InputChanged(path.to_owned()))?;
        let encoding = loaded.root.manifest.dependencies[index].encoding;
        let text = decode_source(bytes, encoding)
            .map(Arc::from)
            .map_err(|reason| LoadError::SourceDeclarations {
                path: path.to_owned(),
                reason,
            })?;
        texts.insert(path.to_owned(), Arc::clone(&text));
        Ok(text)
    }
}

/// Regenerate only changed PSC providers. A documentation-only edit still updates navigation.
fn apply_dependency_overlays(
    loaded: &mut Cow<'_, LoadedProject>,
    buffers: &BTreeMap<PathBuf, Arc<str>>,
    texts: &DependencyTexts,
) -> Result<(), LoadError> {
    for index in 0..loaded.dependencies.len() {
        let dependency = &loaded.dependencies[index];
        if dependency.kind != DependencyKind::Psc {
            continue;
        }
        let original = loaded
            .declaration_bundles
            .get(&dependency.source_key)
            .ok_or_else(|| LoadError::InputChanged(dependency.canonical_path.clone()))?;
        if !buffers
            .keys()
            .any(|path| path.starts_with(&dependency.canonical_path))
        {
            continue;
        }
        let mut inputs = Vec::new();
        for script in &original.scripts {
            let Some(source) = script.source.as_ref() else {
                return Err(LoadError::InvalidPath {
                    path: dependency.canonical_path.clone(),
                    reason: "PSC dependency has no source mapping",
                });
            };
            let path = dependency.canonical_path.join(&source.path);
            if let Some(text) = buffers.get(&path)
                && *text != texts.get(loaded, index, &path)?
            {
                inputs.push(SourceInput {
                    path: &source.path,
                    text,
                });
            }
        }
        if inputs.is_empty() {
            continue;
        }
        let edits = generate(
            GenerationOptions {
                source: &original.origin.source,
                dialect: loaded.root.manifest.compilation.dialect,
            },
            &inputs,
        )
        .map_err(|cause| LoadError::PscDeclarations {
            path: dependency.canonical_path.clone(),
            cause,
        })?;
        // Extraction enforces the filename and sorts scripts by case-insensitive name.
        // An edit can replace only an existing script, never introduce a second provider.
        let mut bundle = Cow::Borrowed(original.as_ref());
        for script in edits.scripts {
            let name = script.name.to_ascii_lowercase();
            let position = original
                .scripts
                .binary_search_by_key(&name, |entry| entry.name.to_ascii_lowercase())
                .map_err(|_insertion_index| {
                    LoadError::InputChanged(dependency.canonical_path.clone())
                })?;
            if script != original.scripts[position] {
                bundle.to_mut().scripts[position] = script;
            }
        }
        let Cow::Owned(mut bundle) = bundle else {
            continue;
        };
        // The disk directory digest does not describe this transient mixture of disk and buffers.
        bundle.origin.input_digest = None;
        folio_format_declarations::validate(&bundle).map_err(|cause| LoadError::Declaration {
            path: dependency.canonical_path.clone(),
            cause,
        })?;
        let loaded = loaded.to_mut();
        let dependency = &mut loaded.dependencies[index];
        if let SourceId::Dependency { digest, .. } = &mut dependency.source_id {
            *digest = semantic_digest(&bundle);
        }
        dependency.scripts = declared_scripts(&bundle, &dependency.declared_path, None);
        tracing::debug!(dependency=%dependency.name,scripts=bundle.scripts.len(),"projected unsaved PSC dependency declarations");
        loaded
            .declaration_bundles
            .insert(dependency.source_key.clone(), Arc::new(bundle));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
