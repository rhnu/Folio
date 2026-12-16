//! Filesystem adapters for one root and four parallel declaration inputs.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use folio_format_declarations::{DeclarationBundle, decode};
use folio_profiles::PapyrusDialect;
use folio_project_model::{
    DependencyKind, LoadedDependency, LoadedRoot, SourceEncoding, SourceFile, SourceId,
};
use tracing::{info, instrument};

use crate::{graph, manifest};

mod dependencies;
mod editor_cache;
mod project;
mod repo;
mod scan;
mod watch;
pub use dependencies::{LoadCache, SharedDeclarations, generate_psc_directory};
use dependencies::{LoadedDependencies, load_dependencies};
pub use project::ResolvedProject;
pub use repo::{FolioHome, RepoEntry, publish_declaration};
pub use scan::{
    InputSnapshot, SnapshotEntry, SnapshotEntryKind, decode_source, relative_portable,
    verify_snapshots,
};
use scan::{canonical_file, collect_sources, io, path_key, read_bytes};
pub use watch::WatchPlan;

pub const MANIFEST_FILE: &str = "folio.toml";

/// Every dependency occurrence owns a declaration projection; root sources are separate.
#[derive(Clone)]
pub struct LoadedProject {
    pub root_key: String,
    pub root: LoadedRoot,
    pub dependencies: Vec<LoadedDependency>,
    pub declaration_bundles: BTreeMap<String, Arc<DeclarationBundle>>,
    pub source_inputs: Vec<LoadedSourceInput>,
    pub input_snapshots: Vec<InputSnapshot>,
    pub watch_plan: WatchPlan,
    pub folio_home: FolioHome,
}

#[derive(Clone)]
pub struct LoadedSourceInput {
    pub package_key: String,
    pub canonical_path: PathBuf,
    pub display_path: String,
    pub script_candidate: String,
    pub text: Arc<str>,
}

pub struct RootSources {
    pub package_name: String,
    pub dialect: PapyrusDialect,
    pub inputs: Vec<LoadedSourceInput>,
}

/// The syntax tools and compiler share one manifest reader, including BOM handling.
fn read_manifest(
    path: &Path,
    snapshots: &mut Vec<InputSnapshot>,
) -> Result<folio_project_model::Manifest, LoadError> {
    let bytes = read_bytes(path, snapshots)?;
    let text = std::str::from_utf8(&bytes).map_err(|cause| LoadError::SourceDeclarations {
        path: path.to_owned(),
        reason: format!("manifest is not UTF-8: {cause}"),
    })?;
    manifest::parse(MANIFEST_FILE, text.strip_prefix('\u{feff}').unwrap_or(text))
        .map_err(LoadError::Manifest)
}

/// Read an explicit project's syntax settings without loading SDKs or scanning source files.
///
/// # Errors
/// Reports an invalid manifest or a missing explicit project.
pub fn manifest_dialect(path: &Path) -> Result<PapyrusDialect, LoadError> {
    Ok(editor_manifest(path)?.compilation.dialect)
}

/// Read a candidate's source root, extensions and dialect without loading its inputs.
///
/// # Errors
/// Reports a missing, unreadable or invalid explicit manifest.
pub fn editor_manifest(path: &Path) -> Result<folio_project_model::Manifest, LoadError> {
    let path = discover(Path::new("."), Some(path))?;
    read_manifest(&path, &mut Vec::new())
}

/// Load only editable sources for tools that do not require dependency APIs.
///
/// # Errors
/// Returns an error if discovery, manifest parsing, path validation, source scanning, or decoding fails.
///
/// # Panics
/// Panics if a canonical manifest path has no parent directory.
#[instrument(name = "project.load_root_sources", skip_all, fields(phase = "load"))]
pub fn load_root_sources(start: &Path, explicit: Option<&Path>) -> Result<RootSources, LoadError> {
    let path = discover(start, explicit)?;
    let base = path.parent().expect("canonical manifest has parent");
    let key = path_key(&path)?;
    let manifest = read_manifest(&path, &mut Vec::new())?;
    validate_workspace_directory(base, &manifest.source_path.value, true)?;
    let (_, inputs) = collect_sources(
        base,
        &manifest.source_path.value,
        &manifest.extensions,
        &key,
        SourceEncoding::Utf8,
        &mut Vec::new(),
    )?;
    info!(
        sources = inputs.len(),
        "loaded root sources for syntax tool"
    );
    Ok(RootSources {
        package_name: manifest.name,
        dialect: manifest.compilation.dialect,
        inputs,
    })
}

#[derive(Debug)]
pub enum LoadError {
    NotFound(PathBuf),
    Io {
        operation: &'static str,
        path: PathBuf,
        cause: std::io::Error,
    },
    Manifest(manifest::ManifestError),
    Declaration {
        path: PathBuf,
        cause: folio_format_declarations::DecodeError,
    },
    SourceDeclarations {
        path: PathBuf,
        reason: String,
    },
    PscDeclarations {
        path: PathBuf,
        cause: folio_declaration_tools::GenerationError,
    },
    PexDeclarations {
        path: PathBuf,
        cause: folio_declaration_tools::GenerationError,
    },
    ExperimentalDependency {
        name: String,
    },
    RepoMissing {
        repo: PathBuf,
        key: String,
        candidates: Vec<PathBuf>,
    },
    RepoAmbiguous {
        key: String,
        candidates: Vec<PathBuf>,
    },
    InputChanged(PathBuf),
    Cancelled,
    Resolve(Box<graph::ResolveError>),
    InvalidPath {
        path: PathBuf,
        reason: &'static str,
    },
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(path) => write!(f, "no {MANIFEST_FILE} found from {}", path.display()),
            Self::Io {
                operation,
                path,
                cause,
            } => write!(f, "{operation} {}: {cause}", path.display()),
            Self::Manifest(cause) => write!(f, "{cause}"),
            Self::Declaration { path, cause } => write!(f, "{}: {cause}", path.display()),
            Self::PscDeclarations { path, cause } | Self::PexDeclarations { path, cause } => {
                write!(f, "{}: {cause}", path.display())
            },
            Self::SourceDeclarations { path, reason } => {
                write!(f, "{}: {reason}", path.display())
            },
            Self::ExperimentalDependency { name } => write!(
                f,
                "PEX dependency {name} requires [experimental] pex-dependencies = true"
            ),
            Self::RepoMissing {
                repo,
                key,
                candidates,
            } => {
                write!(
                    f,
                    "repository declaration {key} not found in {}; tried",
                    repo.display()
                )?;
                for candidate in candidates {
                    write!(f, " {}", candidate.display())?;
                }
                Ok(())
            },
            Self::RepoAmbiguous { key, candidates } => {
                write!(
                    f,
                    "repository declaration {key} is ambiguous; specify .json or .fdecl explicitly:"
                )?;
                for candidate in candidates {
                    write!(f, " {}", candidate.display())?;
                }
                Ok(())
            },
            Self::InputChanged(path) => {
                write!(f, "input changed during operation: {}", path.display())
            },
            Self::Cancelled => write!(f, "project loading cancelled"),
            Self::Resolve(cause) => write!(f, "{cause}"),
            Self::InvalidPath { path, reason } => write!(f, "{}: {reason}", path.display()),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { cause, .. } => Some(cause),
            Self::Manifest(cause) => Some(cause),
            Self::Declaration { cause, .. } => Some(cause),
            Self::PscDeclarations { cause, .. } | Self::PexDeclarations { cause, .. } => {
                Some(cause)
            },
            Self::Resolve(cause) => Some(cause.as_ref()),
            _ => None,
        }
    }
}

/// Find the nearest manifest, or use an explicitly selected manifest.
///
/// # Errors
/// Returns an error if no manifest is found or the selected manifest cannot be safely resolved.
pub fn discover(start: &Path, explicit: Option<&Path>) -> Result<PathBuf, LoadError> {
    if let Some(path) = explicit {
        if path.file_name().is_none_or(|name| name != MANIFEST_FILE) {
            return Err(LoadError::InvalidPath {
                path: path.into(),
                reason: "manifest name must be folio.toml",
            });
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !contains_manifest(parent)? {
            return Err(LoadError::NotFound(path.into()));
        }
        return canonical_file(path);
    }
    let start = canonical_file(start)?;
    let directory = if start.is_dir() {
        start
    } else {
        start
            .parent()
            .ok_or_else(|| LoadError::InvalidPath {
                path: start.clone(),
                reason: "has no parent directory",
            })?
            .to_owned()
    };
    for directory in directory.ancestors() {
        let candidate = directory.join(MANIFEST_FILE);
        if contains_manifest(directory)? {
            return canonical_file(&candidate);
        }
    }
    Err(LoadError::NotFound(directory))
}

fn contains_manifest(directory: &Path) -> Result<bool, LoadError> {
    for entry in
        fs::read_dir(directory).map_err(|cause| io("read project directory", directory, cause))?
    {
        let entry = entry.map_err(|cause| io("read project entry", directory, cause))?;
        if entry.file_name() == MANIFEST_FILE
            && entry
                .file_type()
                .map_err(|cause| io("inspect manifest", &entry.path(), cause))?
                .is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// # Errors
/// Returns an error for invalid Folio home settings, manifest or dependency data, paths, or filesystem reads.
pub fn load(start: &Path, explicit: Option<&Path>) -> Result<LoadedProject, LoadError> {
    load_with_home(start, explicit, &FolioHome::from_env()?)
}

/// Read all dependency modes through the same normalized declaration boundary.
///
/// # Errors
/// Returns an error when project discovery, validation, source loading, or dependency loading fails.
#[instrument(name = "project.load", skip_all, fields(phase = "load"))]
pub fn load_with_home(
    start: &Path,
    explicit: Option<&Path>,
    home: &FolioHome,
) -> Result<LoadedProject, LoadError> {
    load_cached_with_home(
        start,
        explicit,
        home,
        &mut LoadCache::default(),
        &mut |_| true,
    )
}

/// The same parsed manifest supplies watch registrations and dependency decoding.
pub enum LoadProgress<'a> {
    Watches {
        plan: &'a WatchPlan,
        dialect: Option<PapyrusDialect>,
    },
    Dependency {
        completed: usize,
        total: usize,
        name: &'a str,
    },
}

/// Loads a coherent project while reusing unchanged dependency decoding and API extraction.
/// Returning false from progress cancels between dependencies; no partial project escapes.
///
/// # Errors
/// Returns an error for invalid manifests, unsafe paths, unreadable inputs, or malformed dependency declarations.
///
/// # Panics
/// Panics if a canonical manifest path has no parent directory.
pub fn load_cached_with_home(
    start: &Path,
    explicit: Option<&Path>,
    home: &FolioHome,
    cache: &mut LoadCache,
    progress: &mut dyn FnMut(LoadProgress<'_>) -> bool,
) -> Result<LoadedProject, LoadError> {
    let mut snapshots = Vec::new();
    let manifest = discover(start, explicit).and_then(|path| {
        let manifest = read_manifest(&path, &mut snapshots)?;
        Ok((path, manifest))
    });
    let (path, manifest) = manifest.inspect_err(|_| {
        let plan = watch::unavailable(start, explicit);
        progress(LoadProgress::Watches {
            plan: &plan,
            dialect: None,
        });
    })?;
    let base = path.parent().expect("canonical manifest has parent");
    let root_key = path_key(&path)?;
    let watch_plan = watch::for_manifest(&path, base, &manifest, home);
    if !progress(LoadProgress::Watches {
        plan: &watch_plan,
        dialect: Some(manifest.compilation.dialect),
    }) {
        return Err(LoadError::Cancelled);
    }
    validate_workspace_directory(base, &manifest.source_path.value, true)?;
    validate_workspace_directory(base, &manifest.output_path.value, false)?;
    let (source_files, source_inputs) = collect_sources(
        base,
        &manifest.source_path.value,
        &manifest.extensions,
        &root_key,
        SourceEncoding::Utf8,
        &mut snapshots,
    )?;
    info!(manifest = %path.display(), dependency_count = manifest.dependencies.len(), "loading root and declaration dependencies");
    let LoadedDependencies {
        dependencies,
        bundles,
    } = load_dependencies(&manifest, base, home, cache, &mut snapshots, progress)?;
    let root = LoadedRoot {
        source_key: root_key.clone(),
        source_id: SourceId::Project,
        manifest,
        source_files,
    };
    verify_snapshots(&snapshots)?;
    Ok(LoadedProject {
        root_key,
        root,
        dependencies,
        declaration_bundles: bundles,
        source_inputs,
        input_snapshots: snapshots,
        watch_plan,
        folio_home: home.clone(),
    })
}

/// Windows junctions are reparse points even when their file type is not a symlink.
fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// Root source and output directories never traverse links or non-directory components.
fn validate_workspace_directory(
    base: &Path,
    relative: &str,
    required: bool,
) -> Result<(), LoadError> {
    let mut path = base.to_owned();
    let mut missing = false;
    for component in Path::new(relative).components() {
        path.push(component.as_os_str());
        if missing {
            continue;
        }
        match fs::symlink_metadata(&path) {
            Ok(metadata) if is_link(&metadata) || !metadata.is_dir() => {
                return Err(LoadError::InvalidPath {
                    path,
                    reason: "workspace path is not a plain directory",
                });
            },
            Ok(_) => {},
            Err(cause) if cause.kind() == std::io::ErrorKind::NotFound && !required => {
                missing = true;
            },
            Err(cause) => return Err(io("inspect workspace path", &path, cause)),
        }
    }
    Ok(())
}

/// # Errors
/// Returns an error when loading or dependency resolution fails.
pub fn load_and_resolve(
    start: &Path,
    explicit: Option<&Path>,
) -> Result<ResolvedProject, LoadError> {
    load_and_resolve_with_home(start, explicit, &FolioHome::from_env()?)
}

/// # Errors
/// Returns an error when loading or dependency resolution fails.
pub fn load_and_resolve_with_home(
    start: &Path,
    explicit: Option<&Path>,
    home: &FolioHome,
) -> Result<ResolvedProject, LoadError> {
    load_with_home(start, explicit, home)?.resolve()
}
