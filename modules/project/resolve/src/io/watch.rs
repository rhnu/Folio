//! Watch inputs are planned before decoding any dependency carrier.

use super::{BTreeSet, DependencyKind, FolioHome, Path, PathBuf, discover, fs, repo};

#[derive(Clone, Debug, Default)]
pub struct WatchPlan {
    pub files: Vec<PathBuf>,
    /// Existing directories watched recursively, including ancestors of missing inputs.
    pub directories: Vec<PathBuf>,
}

/// Retain recovery watches even when discovery or parsing failed.
pub(super) fn unavailable(start: &Path, explicit: Option<&Path>) -> WatchPlan {
    let mut files = BTreeSet::new();
    let mut directories = BTreeSet::new();
    if let Some(path) = discover(start, explicit)
        .ok()
        .or_else(|| explicit.map(absolute))
    {
        add_file(&path, &mut files, &mut directories);
    } else {
        add_directory(start, &mut directories);
    }
    WatchPlan {
        files: files.into_iter().collect(),
        directories: directories.into_iter().collect(),
    }
}

pub(super) fn for_manifest(
    path: &Path,
    base: &Path,
    manifest: &folio_project_model::Manifest,
    home: &FolioHome,
) -> WatchPlan {
    let mut files = BTreeSet::from([path.to_owned()]);
    let mut directories = BTreeSet::new();
    let source_root = base.join(&manifest.source_path.value);
    add_file(&source_root, &mut files, &mut directories);
    add_directory(&source_root, &mut directories);
    for dependency in &manifest.dependencies {
        match dependency.kind {
            DependencyKind::Psc | DependencyKind::Pex => {
                let path = base.join(&dependency.path.value);
                add_file(&path, &mut files, &mut directories);
                add_directory(&path, &mut directories);
            },
            DependencyKind::Decl => add_file(
                &base.join(&dependency.path.value),
                &mut files,
                &mut directories,
            ),
            DependencyKind::Repo => {
                for candidate in repo::repo_candidates(&home.repo(), &dependency.path.value) {
                    add_file(&candidate, &mut files, &mut directories);
                }
            },
        }
    }
    WatchPlan {
        files: files.into_iter().collect(),
        directories: directories.into_iter().collect(),
    }
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

fn add_file(path: &Path, files: &mut BTreeSet<PathBuf>, directories: &mut BTreeSet<PathBuf>) {
    let declared = absolute(path);
    files.insert(declared.clone());
    if let Ok(actual) = fs::canonicalize(path) {
        files.insert(actual);
    }
    // A link can be replaced without changing its old target; watch the alias itself.
    for ancestor in declared.ancestors() {
        if fs::symlink_metadata(ancestor).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
            files.insert(ancestor.to_owned());
        }
    }
    if let Some(parent) = path.parent()
        && !parent.is_dir()
    {
        add_directory(parent, directories);
    }
}

fn add_directory(path: &Path, directories: &mut BTreeSet<PathBuf>) {
    let path = absolute(path);
    for ancestor in path.ancestors() {
        if ancestor.is_dir() {
            directories.insert(fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_owned()));
            break;
        }
    }
}
