//! Declaration loading, physical snapshot reuse, and extraction from source directories.
use folio_declaration_tools::{GenerationOptions, PexInput, SourceInput, extract_pex, generate};
use folio_format_declarations::{DeclarationBundle, decode, semantic_digest};
use folio_project_model::{DeclarationLocation, DeclaredScript, DependencySpec};
use tracing::debug;

use super::{
    Arc, BTreeMap, DependencyKind, FolioHome, InputSnapshot, LoadError, LoadProgress,
    LoadedDependency, LoadedSourceInput, PapyrusDialect, Path, SourceEncoding, SourceId,
    canonical_file, collect_sources, read_bytes, scan, verify_snapshots,
};

/// Session-owned dependency projections, validated against exact input snapshots before reuse.
#[derive(Default)]
pub struct LoadCache {
    dependencies: BTreeMap<usize, CachedDependency>,
}

struct CachedDependency {
    encoding: SourceEncoding,
    dialect: PapyrusDialect,
    dependency: LoadedDependency,
    bundle: Arc<DeclarationBundle>,
    snapshots: Vec<InputSnapshot>,
}

impl LoadCache {
    /// A projection is reusable only for the same decoding policy and verified raw inputs.
    /// The alias and manifest positions always come from the latest manifest.
    fn reuse(
        &self,
        index: usize,
        specification: &DependencySpec,
        path: &Path,
        dialect: PapyrusDialect,
        snapshots: &mut Vec<InputSnapshot>,
    ) -> Option<(LoadedDependency, Arc<DeclarationBundle>)> {
        let cached = self.dependencies.get(&index)?;
        if cached.dialect != dialect
            || cached.encoding != specification.encoding
            || cached.dependency.kind != specification.kind
            || cached.dependency.declared_path != specification.path.value
            || cached.dependency.canonical_path != path
            || verify_snapshots(&cached.snapshots).is_err()
        {
            return None;
        }
        snapshots.extend(cached.snapshots.iter().cloned());
        let mut dependency = cached.dependency.clone();
        dependency.name.clone_from(&specification.name.value);
        dependency.declaration.clone_from(&specification.path.span);
        debug!(dependency = %specification.name.value, "reused verified dependency projection");
        Some((dependency, Arc::clone(&cached.bundle)))
    }
}

/// Cached dependency projections collected for one coherent manifest snapshot.
pub(super) struct LoadedDependencies {
    pub dependencies: Vec<LoadedDependency>,
    pub bundles: BTreeMap<String, Arc<DeclarationBundle>>,
}

/// Resolve dependency paths and reuse only physically verified cached projections.
pub(super) fn load_dependencies(
    manifest: &folio_project_model::Manifest,
    base: &Path,
    home: &FolioHome,
    cache: &mut LoadCache,
    snapshots: &mut Vec<InputSnapshot>,
    progress: &mut dyn FnMut(LoadProgress<'_>) -> bool,
) -> Result<LoadedDependencies, LoadError> {
    let mut dependencies = Vec::new();
    let mut bundles = BTreeMap::new();
    cache
        .dependencies
        .retain(|index, _| *index < manifest.dependencies.len());
    for (index, specification) in manifest.dependencies.iter().enumerate() {
        if !progress(LoadProgress::Dependency {
            completed: index,
            total: manifest.dependencies.len(),
            name: &specification.name.value,
        }) {
            return Err(LoadError::Cancelled);
        }
        if specification.kind == DependencyKind::Pex && !manifest.experimental_pex_dependencies {
            return Err(LoadError::ExperimentalDependency {
                name: specification.name.value.clone(),
            });
        }
        let declared = &specification.path.value;
        let canonical_path = if specification.kind == DependencyKind::Repo {
            home.locate(declared, snapshots)?
        } else {
            let path = base.join(declared);
            let canonical_path = canonical_file(&path)?;
            snapshots.push(InputSnapshot::Resolution {
                path,
                canonical_path: canonical_path.clone(),
            });
            canonical_path
        };
        let source_key = format!("dependency:{index}");
        let dialect = manifest.compilation.dialect;
        if let Some((dependency, bundle)) =
            cache.reuse(index, specification, &canonical_path, dialect, snapshots)
        {
            dependencies.push(dependency);
            bundles.insert(source_key, bundle);
            continue;
        }
        let snapshot_start = snapshots.len();
        // The relative host path may traverse parents; provenance remains a portable label.
        let source_label = format!("dependency/{index}");
        let (bundle, pex_paths) = read_dependency_bundle(
            specification,
            &canonical_path,
            &source_key,
            &source_label,
            dialect,
            snapshots,
        )?;
        let carrier = if specification.kind == DependencyKind::Repo {
            format!("repo:{declared}")
        } else {
            declared.clone()
        };
        let scripts = declared_scripts(&bundle, &carrier, pex_paths.as_deref());
        let source_id = SourceId::Dependency {
            index,
            kind: specification.kind,
            path: declared.clone(),
            digest: semantic_digest(&bundle),
        };
        debug!(name = %specification.name.value, kind = ?specification.kind, script_count = bundle.scripts.len(), "normalized dependency declarations");
        let dependency = LoadedDependency {
            source_key: source_key.clone(),
            source_id,
            kind: specification.kind,
            name: specification.name.value.clone(),
            declared_path: declared.clone(),
            canonical_path,
            declaration: specification.path.span.clone(),
            profile: bundle.profile.clone(),
            scripts,
        };
        let bundle = Arc::new(bundle);
        cache.dependencies.insert(
            index,
            CachedDependency {
                encoding: specification.encoding,
                dialect,
                dependency: dependency.clone(),
                bundle: Arc::clone(&bundle),
                snapshots: snapshots[snapshot_start..].to_vec(),
            },
        );
        dependencies.push(dependency);
        bundles.insert(source_key, bundle);
    }
    if !progress(LoadProgress::Dependency {
        completed: manifest.dependencies.len(),
        total: manifest.dependencies.len(),
        name: "",
    }) {
        return Err(LoadError::Cancelled);
    }
    Ok(LoadedDependencies {
        dependencies,
        bundles,
    })
}

/// Keep carrier provenance separate from navigable root source locations.
pub(super) fn declared_scripts(
    bundle: &DeclarationBundle,
    carrier: &str,
    pex_paths: Option<&[String]>,
) -> Vec<DeclaredScript> {
    bundle
        .scripts
        .iter()
        .enumerate()
        .map(|(index, script)| DeclaredScript {
            name: script.name.clone(),
            location: DeclarationLocation {
                carrier_path: pex_paths.map_or_else(
                    || carrier.to_owned(),
                    |paths| format!("{carrier}/{}", paths[index]),
                ),
                script_name: script.name.to_ascii_lowercase(),
                source_path: script.source.as_ref().map(|source| source.path.clone()),
                line: script.source.as_ref().map(|source| source.line),
                column: script.source.as_ref().map(|source| source.column),
            },
        })
        .collect()
}

/// Read the selected declaration carrier without changing provider precedence.
fn read_dependency_bundle(
    specification: &DependencySpec,
    canonical_path: &Path,
    source_key: &str,
    source_label: &str,
    dialect: PapyrusDialect,
    snapshots: &mut Vec<InputSnapshot>,
) -> Result<(DeclarationBundle, Option<Vec<String>>), LoadError> {
    let (bundle, pex_paths) = match specification.kind {
        DependencyKind::Psc => {
            let (_, inputs) = collect_sources(
                canonical_path,
                "",
                &["psc".into()],
                source_key,
                specification.encoding,
                snapshots,
            )?;
            if inputs.is_empty() {
                return Err(LoadError::InvalidPath {
                    path: canonical_path.to_owned(),
                    reason: "PSC dependency contains no scripts",
                });
            }
            let bundle = psc_declarations(source_label, dialect, &inputs).map_err(|cause| {
                LoadError::PscDeclarations {
                    path: canonical_path.to_owned(),
                    cause,
                }
            })?;
            (bundle, None)
        },
        DependencyKind::Pex => {
            let files = scan::collect_files(canonical_path, &["pex".into()], snapshots)?;
            let mut binary_inputs = Vec::new();
            for (relative, path) in files {
                binary_inputs.push((relative, read_bytes(&path, snapshots)?));
            }
            let inputs = binary_inputs
                .iter()
                .map(|(path, bytes)| PexInput { path, bytes })
                .collect::<Vec<_>>();
            let extracted = extract_pex(
                GenerationOptions {
                    source: source_label,
                    dialect,
                },
                &inputs,
            )
            .map_err(|cause| LoadError::PexDeclarations {
                path: canonical_path.to_owned(),
                cause,
            })?;
            (extracted.bundle, Some(extracted.paths))
        },
        DependencyKind::Decl | DependencyKind::Repo => {
            if !canonical_path.is_file() {
                return Err(LoadError::InvalidPath {
                    path: canonical_path.to_owned(),
                    reason: "declaration dependency is not a file",
                });
            }
            let bytes = read_bytes(canonical_path, snapshots)?;
            let bundle = decode(&bytes).map_err(|cause| LoadError::Declaration {
                path: canonical_path.to_owned(),
                cause,
            })?;
            (bundle, None)
        },
    };
    Ok((bundle, pex_paths))
}

/// Read, extract, and recheck the original PSC directory as one operation.
///
/// # Errors
/// Returns an error for unsafe or unreadable inputs, invalid source declarations, or duplicate script identities.
pub fn generate_psc_directory(
    root: &Path,
    source: &str,
    dialect: PapyrusDialect,
    encoding: SourceEncoding,
) -> Result<DeclarationBundle, LoadError> {
    let mut snapshots = Vec::new();
    let (_, inputs) = collect_sources(
        root,
        "",
        &["psc".into()],
        "generation",
        encoding,
        &mut snapshots,
    )?;
    if inputs.is_empty() {
        return Err(LoadError::InvalidPath {
            path: root.to_owned(),
            reason: "PSC source directory contains no scripts",
        });
    }
    let bundle =
        psc_declarations(source, dialect, &inputs).map_err(|cause| LoadError::PscDeclarations {
            path: root.to_owned(),
            cause,
        })?;
    verify_snapshots(&snapshots)?;
    Ok(bundle)
}

fn psc_declarations(
    source: &str,
    dialect: PapyrusDialect,
    inputs: &[LoadedSourceInput],
) -> Result<DeclarationBundle, folio_declaration_tools::GenerationError> {
    let sources = inputs
        .iter()
        .map(|input| SourceInput {
            path: &input.display_path,
            text: &input.text,
        })
        .collect::<Vec<_>>();
    generate(GenerationOptions { source, dialect }, &sources)
}
