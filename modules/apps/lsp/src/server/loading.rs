//! A single cancellable project worker owns disk caches and the mutable analysis host.
use std::sync::mpsc::{self, Receiver, Sender};

use folio_build::{ProjectAnalysis, check::check_target, execute::BuildError};
use folio_diagnostics::Diagnostic;
use folio_lint::{LintConfig, lint_script};
use folio_papyrus::PapyrusDialect;
use folio_project_resolve::{
    ResolvedProject,
    io::{LoadCache, LoadProgress, LoadedSourceInput, WatchPlan},
};

use super::{
    Arc, AtomicU64, BTreeMap, FolioHome, Instant, LspError, Ordering, PathBuf,
    project::EditorProject,
};

pub(super) struct Job {
    pub generation: u64,
    pub refresh_disk: bool,
    pub overlays: BTreeMap<PathBuf, Arc<str>>,
}

pub(super) struct Prepared {
    pub project: EditorProject,
    pub disk_sources: Vec<LoadedSourceInput>,
    pub diagnostics: Vec<Diagnostic>,
}

pub(super) enum Event {
    Watches(u64, WatchPlan, Option<PapyrusDialect>),
    Progress(u64, &'static str, String, usize, usize),
    Finished(u64, Result<Option<Prepared>, String>),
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
                    cache: LoadCache::default(),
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
    project: ProjectAnalysis,
}

impl Worker {
    /// Refresh disk inputs atomically with respect to the current generation.
    fn refresh_disk(&mut self, job: &Job, obsolete: &impl Fn() -> bool) -> Result<bool, String> {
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
                        Event::Watches(job.generation, plan.clone(), dialect)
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
                !obsolete()
            },
        );
        if obsolete() {
            return Ok(false);
        }
        self.disk = Some(
            loaded
                .and_then(folio_project_resolve::LoadedProject::resolve)
                .map_err(|error| error.to_string())?,
        );
        Ok(true)
    }

    fn prepare(&mut self, job: Job) -> Result<Option<Prepared>, String> {
        let started = Instant::now();
        let current = Arc::clone(&self.generation);
        let obsolete = || current.load(Ordering::SeqCst) != job.generation;
        if obsolete() {
            return Ok(None);
        }
        if (job.refresh_disk || self.disk.is_none()) && !self.refresh_disk(&job, &obsolete)? {
            return Ok(None);
        }
        if obsolete() {
            return Ok(None);
        }
        let load_us = started.elapsed().as_micros();
        let projection_started = Instant::now();
        let disk = self.disk.as_ref().expect("loaded project");
        let disk_sources = disk.loaded().source_inputs.clone();
        let resolved = disk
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
        let mut diagnostics = match check_target(&snapshot, &obsolete) {
            Ok(diagnostics) => diagnostics,
            Err(BuildError::Cancelled) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let analysis_us = analysis_started.elapsed().as_micros();
        let diagnostics_started = Instant::now();
        let lint = LintConfig::from_rules(&resolved.loaded().root.manifest.lint_rules)
            .map_err(|error| error.to_string())?;
        let view = snapshot.view();
        for (&file, source) in &view.sources {
            if obsolete() {
                return Ok(None);
            }
            if source.package_key == resolved.loaded().root_key
                && let Some(script) = view.analysis.hir(file)
            {
                diagnostics.extend(lint_script(&script, &lint));
            }
        }
        let project = EditorProject::new(&snapshot);
        report_progress(
            &self.events,
            Event::Progress(
                job.generation,
                "analysis",
                "Project analysis complete".into(),
                files,
                files,
            ),
        );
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
        Ok(Some(Prepared {
            project,
            disk_sources,
            diagnostics,
        }))
    }
}

/// Advisory worker events can be dropped after the session receiver closes.
fn report_progress(sender: &Sender<Event>, event: Event) {
    if let Err(error) = sender.send(event) {
        tracing::debug!(%error, "discarded project progress after session closed");
    }
}
