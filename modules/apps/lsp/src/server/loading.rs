//! A single cancellable project worker owns disk caches and the mutable analysis host.
use std::sync::mpsc::{self, Receiver, Sender};

use folio_build::{ProjectAnalysis, execute::BuildError};
use folio_diagnostics::Diagnostic;
use folio_lint::{LintConfig, lint_script};
use folio_papyrus::PapyrusDialect;
use folio_project_resolve::{
    ResolvedProject,
    io::{LoadCache, LoadProgress, WatchPlan},
};

use super::{
    Arc, AtomicU64, BTreeMap, FolioHome, Instant, LspError, Ordering, PathBuf,
    project::EditorProject,
};

pub(super) struct Job {
    pub generation: u64,
    pub disk_epoch: u64,
    pub paths: std::collections::BTreeSet<PathBuf>,
    pub previous: Option<EditorProject>,
    pub outlines: super::symbols::Cache,
    pub overlays: BTreeMap<PathBuf, Arc<str>>,
}

pub(super) struct Prepared {
    pub project: EditorProject,
    pub disk_changed: bool,
}

pub(super) enum Event {
    Watches(u64, WatchPlan, Option<PapyrusDialect>),
    Progress(u64, &'static str, String, usize, usize),
    Ready(u64, Box<Prepared>),
    Finished(u64, Result<Option<Vec<Diagnostic>>, String>),
}

pub(super) struct Loader {
    jobs: Sender<Job>,
    pub events: Receiver<Event>,
}

impl Loader {
    pub fn new(
        cwd: PathBuf,
        manifest: Option<PathBuf>,
        home: FolioHome,
        generation: Arc<AtomicU64>,
        shared: folio_project_resolve::io::SharedDeclarations,
    ) -> Self {
        let (jobs, incoming) = mpsc::channel::<Job>();
        let (events, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("folio-project".into())
            .spawn(move || {
                let mut worker = Worker {
                    cwd,
                    manifest,
                    home,
                    generation,
                    events,
                    cache: LoadCache::for_editor(shared),
                    disk_epoch: 0,
                    checks: folio_build::check::TargetCheckCache::default(),
                    lint: LintCache::default(),
                    disk: None,
                    project: ProjectAnalysis::new(),
                };
                while let Ok(job) = incoming.recv() {
                    let revision = job.generation;
                    let result = worker.prepare(job);
                    if worker
                        .events
                        .send(Event::Finished(revision, result))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("start project worker");
        Self {
            jobs,
            events: results,
        }
    }

    pub fn submit(&self, job: Job) -> Result<(), LspError> {
        self.jobs
            .send(job)
            .map_err(|_poisoned| LspError::Protocol("project worker stopped".into()))
    }
}

struct Worker {
    cwd: PathBuf,
    manifest: Option<PathBuf>,
    home: FolioHome,
    generation: Arc<AtomicU64>,
    events: Sender<Event>,
    cache: LoadCache,
    disk: Option<ResolvedProject>,
    disk_epoch: u64,
    checks: folio_build::check::TargetCheckCache,
    lint: LintCache,
    project: ProjectAnalysis,
}

impl Worker {
    /// Refresh disk inputs atomically with respect to the current generation.
    fn refresh_disk(&mut self, job: &Job) -> Result<(), String> {
        if self.disk_epoch == job.disk_epoch
            && let Some(disk) = self.disk.take()
        {
            if job.paths.is_empty() {
                self.disk = Some(disk);
                return Ok(());
            }
            if let Some(updated) = disk
                .refresh_sources(&job.paths)
                .map_err(|error| error.to_string())?
            {
                self.disk = Some(updated);
                return Ok(());
            }
        }
        // A failed or cancelled refresh must never make later buffer edits use old disk inputs.
        self.disk = None;
        let events = &self.events;
        let loaded = folio_project_resolve::io::load_cached_with_home(
            &self.cwd,
            self.manifest.as_deref(),
            &self.home,
            &mut self.cache,
            &mut |progress| {
                let event = match progress {
                    LoadProgress::Watches { plan, dialect } => {
                        Event::Watches(job.disk_epoch, plan.clone(), dialect)
                    },
                    LoadProgress::Dependency {
                        completed,
                        total,
                        name,
                    } => Event::Progress(
                        job.generation,
                        "dependencies",
                        if name.is_empty() {
                            "Dependencies loaded".into()
                        } else {
                            format!("Loading dependencies: {name}")
                        },
                        completed,
                        total,
                    ),
                };
                report_progress(events, event);
                true
            },
        );
        self.disk = Some(
            loaded
                .and_then(folio_project_resolve::LoadedProject::resolve)
                .map_err(|error| error.to_string())?,
        );
        self.disk_epoch = job.disk_epoch;
        Ok(())
    }

    fn prepare(&mut self, job: Job) -> Result<Option<Vec<Diagnostic>>, String> {
        let started = Instant::now();
        let current = Arc::clone(&self.generation);
        let obsolete = || current.load(Ordering::SeqCst) != job.generation;
        // Edits can supersede the analysis without invalidating an SDK decode in progress.
        self.refresh_disk(&job)?;
        if obsolete() {
            return Ok(None);
        }
        let load_us = started.elapsed().as_micros();
        let projection_started = Instant::now();
        let disk = self.disk.as_ref().expect("loaded project");
        let previous = job
            .previous
            .as_ref()
            .filter(|prior| prior.resolved.shares_disk_with(disk));
        let disk_changed = previous.is_none();
        let resolved = previous
            .map_or(disk, |prior| &prior.resolved)
            .with_overlays(job.overlays)
            .map_err(|error| error.to_string())?;
        if obsolete() {
            return Ok(None);
        }
        let files = resolved.loaded().source_inputs.len();
        report_progress(
            &self.events,
            Event::Progress(
                job.generation,
                "analysis",
                "Analyzing project sources".into(),
                0,
                files,
            ),
        );
        let snapshot = self
            .project
            .sync_project(&resolved)
            .map_err(|error| error.to_string())?;
        let projection_us = projection_started.elapsed().as_micros();
        let analysis_started = Instant::now();
        if snapshot
            .view()
            .analysis
            .try_warm_semantics(obsolete)
            .is_err()
            || obsolete()
        {
            return Ok(None);
        }
        let project = EditorProject::new(&snapshot, job.previous.as_ref());
        if obsolete() {
            return Ok(None);
        }
        report_progress(
            &self.events,
            Event::Ready(
                job.generation,
                Box::new(Prepared {
                    project,
                    disk_changed,
                }),
            ),
        );
        let analysis_us = analysis_started.elapsed().as_micros();
        if disk_changed {
            job.outlines.confirm(&self.home, disk);
        }
        let diagnostics_started = Instant::now();
        let mut diagnostics = match self.checks.check(&snapshot, &obsolete) {
            Ok(diagnostics) => diagnostics,
            Err(BuildError::Cancelled) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        if !self.lint.append(&snapshot, &obsolete, &mut diagnostics)? {
            return Ok(None);
        }
        tracing::debug!(
            generation = job.generation,
            files,
            load_us,
            projection_us,
            analysis_us,
            diagnostics_us = diagnostics_started.elapsed().as_micros(),
            elapsed_us = started.elapsed().as_micros(),
            "prepared LSP project snapshot"
        );
        Ok(Some(diagnostics))
    }
}

/// Advisory worker events can be dropped after the session receiver closes.
fn report_progress(sender: &Sender<Event>, event: Event) {
    if let Err(error) = sender.send(event) {
        tracing::debug!(%error, "discarded project progress after session closed");
    }
}

/// Completed HIR objects are shared only for sources whose bindings are still valid.
#[derive(Default)]
struct LintCache {
    rules: BTreeMap<String, String>,
    files: BTreeMap<folio_source::FileId, (Arc<folio_hir::Script>, Vec<Diagnostic>)>,
}

impl LintCache {
    fn append(
        &mut self,
        snapshot: &folio_build::ProjectSnapshot,
        obsolete: &dyn Fn() -> bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<bool, String> {
        let rules = &snapshot.project().loaded().root.manifest.lint_rules;
        if &self.rules != rules {
            self.rules.clone_from(rules);
            self.files.clear();
        }
        let lint = LintConfig::from_rules(rules).map_err(|error| error.to_string())?;
        let view = snapshot.view();
        self.files.retain(|file, _| view.sources.contains_key(file));
        for &file in view.sources.keys() {
            if obsolete() {
                return Ok(false);
            }
            if let Some(script) = view.analysis.hir(file) {
                diagnostics.extend(self.issues(file, script, &lint).iter().cloned());
            }
        }
        Ok(true)
    }

    fn issues(
        &mut self,
        file: folio_source::FileId,
        script: Arc<folio_hir::Script>,
        config: &LintConfig,
    ) -> &[Diagnostic] {
        if self
            .files
            .get(&file)
            .is_none_or(|(prior, _)| !Arc::ptr_eq(prior, &script))
        {
            let issues = lint_script(&script, config);
            self.files.insert(file, (script, issues));
        }
        &self.files[&file].1
    }
}
