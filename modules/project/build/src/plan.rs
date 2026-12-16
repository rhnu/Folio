//! Deterministic project planning before semantic and target-specific work.

use folio_project_model::PackageId;
use folio_project_resolve::ResolvedProject;
use serde::Serialize;

/// A package, target and profile have one logical build identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BuildUnit {
    pub id: String,
    pub package: PackageId,
    pub target: String,
    pub profile: String,
    pub format: String,
    pub scripts: Vec<PlannedScript>,
}

/// A selected source provider, with its portable package-relative provenance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedScript {
    pub script: String,
    pub source_path: String,
    pub package: PackageId,
    pub artifact_path: String,
}

/// The resolved package graph projected into serial build tasks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectPlan {
    pub schema: u32,
    pub root: PackageId,
    pub output: String,
    pub units: Vec<BuildUnit>,
    pub external_requirements: Vec<folio_project_model::ExternalRequirement>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    MissingSource(String),
    InvalidArtifact(String),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingSource(script) => write!(f, "selected script {script} has no source path"),
            Self::InvalidArtifact(path) => {
                write!(f, "artifact name cannot be represented safely: {path}")
            },
        }
    }
}

impl std::error::Error for PlanError {}

/// Plan only resolver-selected scripts owned by the current workspace.
///
/// # Errors
/// Returns an error for invalid selection or unsafe artifact paths.
///
/// # Panics
/// Panics if the build identity cannot be serialized.
pub fn project_plan(project: &ResolvedProject) -> Result<ProjectPlan, PlanError> {
    let metadata = project.metadata();
    let context = project.context();
    let target = context.target;
    let package = &metadata.root;
    let mut scripts = Vec::new();
    for selection in &metadata.scripts {
        let provider = &selection.selected;
        if provider.package != *package {
            continue;
        }
        let path = provider
            .source_path
            .as_ref()
            .ok_or_else(|| PlanError::MissingSource(selection.script.clone()))?;
        // Lookup keys are case-folded. Output names keep the selected root file's spelling.
        let artifact_path = format!("{}.pex", provider.script);
        if !super::output::safe_artifact_name(&artifact_path) {
            return Err(PlanError::InvalidArtifact(artifact_path));
        }
        scripts.push(PlannedScript {
            script: selection.script.clone(),
            source_path: path.clone(),
            package: package.clone(),
            artifact_path,
        });
    }
    // Resolver selections are unique and sorted by script key. The manifest has one root.
    let version = folio_backend_pex::format_for(target.abi).pex_version();
    let identity = serde_json::to_vec(&(package, target.id(), &context.build.profile))
        .expect("build identity is serializable");
    let unit = BuildUnit {
        id: blake3::hash(&identity).to_hex().to_string(),
        package: package.clone(),
        target: target.id().to_owned(),
        profile: context.build.profile.clone(),
        format: format!(
            "pex-{}.{}-{}",
            version.major(),
            version.minor(),
            target.id()
        ),
        scripts,
    };
    Ok(ProjectPlan {
        schema: 4,
        root: package.clone(),
        output: metadata.output.clone(),
        units: vec![unit],
        external_requirements: metadata.external_requirements.clone(),
    })
}

#[cfg(test)]
mod tests;
