use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui_kit::*;
use snowcase_core::{RootId, StoreError};
use snowcase_core::ingest::names::CodePage;
use snowcase_core::ingest::scan::{read_root, readable};
use snowcase_core::library::{Library, Outcome, ScanReport, Work, run};
use snowcase_core::snapshot::Snapshot;

mod lookup;

pub use lookup::{BoothAccess, Halt};

type Job = Box<dyn FnOnce(&mut Library) + Send>;

const BATCH: usize = 32;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Files,
    Packages,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    pub since: Option<(Instant, u64)>,
    pub done: usize,
    pub total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub failures: Vec<(String, String)>,
    pub paused: bool,
    pub running: bool,
}

#[derive(Default)]
struct Background {
    progress: Progress,
    cancelled: bool,
    again: bool,
    wake: Option<oneshot::Sender<()>>,
    task: Option<Task<()>>,
}

enum Step {
    Go,
    Wait(oneshot::Receiver<()>),
    Stop,
}

#[derive(Default)]
struct Scanning {
    running: bool,
    last: Option<Instant>,
    unsupported: Vec<String>,
    offline: Vec<(RootId, PathBuf)>,
}

pub struct LibraryChanged;

impl EventEmitter<LibraryChanged> for LibraryStore {}

pub struct LibraryStore {
    snapshot: Option<Arc<Snapshot>>,
    scanning: Scanning,
    error: Option<StoreError>,
    jobs: Option<mpsc::UnboundedSender<Job>>,
    pending: usize,
    sent: u64,
    shown: u64,
    background: Background,
    lookups: lookup::Lookups,
    _writer: Option<Task<()>>,
}

impl LibraryStore {
    pub fn new(library: Result<Library, StoreError>, cx: &mut Context<Self>) -> Self {
        match library {
            Ok(mut library) => {
                let snapshot = library.snapshot();
                let (jobs, mut queue) = mpsc::unbounded::<Job>();
                let writer = cx.background_spawn(async move {
                    library.check_thumbs();
                    while let Some(job) = queue.next().await {
                        job(&mut library);
                    }
                });
                Self {
                    snapshot: Some(snapshot),
                    scanning: Scanning::default(),
                    error: None,
                    jobs: Some(jobs),
                    pending: 0,
                    sent: 0,
                    shown: 0,
                    background: Background::default(),
                    lookups: lookup::Lookups::default(),
                    _writer: Some(writer),
                }
            }
            Err(error) => Self {
                snapshot: None,
                scanning: Scanning::default(),
                error: Some(error),
                jobs: None,
                pending: 0,
                sent: 0,
                shown: 0,
                background: Background::default(),
                lookups: lookup::Lookups::default(),
                _writer: None,
            },
        }
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_deref()
    }

    pub fn error(&self) -> Option<&StoreError> {
        self.error.as_ref()
    }

    pub fn is_busy(&self) -> bool {
        self.pending > 0
    }

    pub fn progress(&self) -> &Progress {
        &self.background.progress
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.running
    }

    pub fn last_scan(&self) -> Option<Instant> {
        self.scanning.last
    }

    pub fn unsupported(&self) -> &[String] {
        &self.scanning.unsupported
    }

    pub fn is_offline(&self, root: RootId) -> bool {
        self.scanning.offline.iter().any(|(id, _)| *id == root)
    }

    pub fn scan(&mut self, new_root: Option<PathBuf>, cx: &mut Context<Self>) {
        let has_roots = self.snapshot().is_some_and(|library| !library.roots().is_empty());
        if self.scanning.running || (new_root.is_none() && !has_roots) {
            return;
        }
        self.scanning.running = true;
        cx.notify();
        let code_page = system_code_page();
        let prepared = self.change(cx, |library| {
            let roots: Vec<(RootId, PathBuf)> =
                library.roots().iter().map(|(root, _)| (root.id, PathBuf::from(&root.path))).collect();
            Ok((roots, library.archive_cache()))
        });
        cx.spawn(async move |this, cx| {
            let mut unsupported = None;
            if let Some((known, cache)) = prepared.await {
                let listed: Vec<PathBuf> = known.iter().map(|(_, root)| root.clone()).collect();
                let (roots, offline) = cx
                    .background_spawn(async move {
                        let (online, offline): (Vec<_>, Vec<_>) = known.into_iter().partition(|(_, root)| readable(root));
                        let mut roots: Vec<PathBuf> = online.into_iter().map(|(_, root)| root).collect();
                        roots.extend(new_root.filter(|root| !roots.contains(root) && readable(root)));
                        (roots, offline)
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.scanning.offline = offline;
                    cx.notify();
                })
                .ok();
                let scans = cx
                    .background_spawn(async move {
                        roots
                            .iter()
                            .map(|root| read_root(root, code_page, &cache))
                            .collect::<Vec<_>>()
                    })
                    .await;
                let applied = this.update(cx, |this, cx| {
                    this.change(cx, move |library| {
                        let mut report = ScanReport::default();
                        for scan in scans {
                            let root = scan.root.clone();
                            let removed = listed.contains(&root)
                                && !library.roots().iter().any(|(kept, _)| Path::new(&kept.path) == root);
                            if removed {
                                continue;
                            }
                            report.absorb(&root, library.apply_scan(scan)?);
                        }
                        Ok(report.unsupported)
                    })
                });
                if let Ok(applied) = applied {
                    unsupported = applied.await;
                }
            }
            this.update(cx, |this, cx| {
                this.scanning.running = false;
                this.scanning.last = Some(cx.background_executor().now());
                if let Some(unsupported) = unsupported {
                    this.scanning.unsupported = unsupported;
                }
                this.start_background(cx);
                this.start_lookup(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn start_background(&mut self, cx: &mut Context<Self>) {
        if self.background.progress.running {
            self.background.again = true;
            return;
        }
        let listed = self.change(cx, |library| Ok(library.pending_files()));
        self.background = Background {
            progress: Progress {
                running: true,
                ..Progress::default()
            },
            ..Background::default()
        };
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let files = listed.await.unwrap_or_default();
            if run_stage(&this, cx, Stage::Files, files).await {
                let listed = this.update(cx, |this, cx| this.change(cx, |library| Ok(library.pending_contents())));
                if let Ok(listed) = listed {
                    let packages = listed.await.unwrap_or_default();
                    run_stage(&this, cx, Stage::Packages, packages).await;
                }
            }
            finish(&this, cx);
        });
        self.background.task = Some(task);
    }

    pub fn pause_background(&mut self, cx: &mut Context<Self>) {
        if self.background.progress.running {
            self.background.progress.paused = true;
            cx.notify();
        }
    }

    pub fn resume_background(&mut self, cx: &mut Context<Self>) {
        let progress = &mut self.background.progress;
        if progress.paused {
            progress.since = Some((cx.background_executor().now(), progress.bytes_done));
        }
        progress.paused = false;
        if let Some(wake) = self.background.wake.take() {
            wake.send(()).ok();
        }
        cx.notify();
    }

    pub fn cancel_background(&mut self, cx: &mut Context<Self>) {
        self.background.cancelled = true;
        self.resume_background(cx);
    }

    pub fn change<T, F>(&mut self, cx: &mut Context<Self>, change: F) -> Task<Option<T>>
    where
        T: Send + 'static,
        F: FnOnce(&mut Library) -> Result<T, StoreError> + Send + 'static,
    {
        let Some(jobs) = &self.jobs else {
            return Task::ready(None);
        };
        let (done, outcome) = oneshot::channel();
        let job: Job = Box::new(move |library| {
            let result = change(library);
            done.send((result, library.snapshot())).ok();
        });
        if jobs.unbounded_send(job).is_err() {
            return Task::ready(None);
        }
        self.pending += 1;
        self.sent += 1;
        let sequence = self.sent;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (result, snapshot) = outcome.await.ok()?;
            this.update(cx, |this, cx| {
                this.pending -= 1;
                let latest = sequence > this.shown;
                if latest {
                    this.shown = sequence;
                    let changed = this.snapshot.as_ref().is_none_or(|shown| !Arc::ptr_eq(shown, &snapshot));
                    this.snapshot = Some(snapshot);
                    this.error = None;
                    if changed {
                        cx.emit(LibraryChanged);
                    }
                }
                let value = result
                    .map_err(|error| {
                        if latest {
                            this.error = Some(error);
                        }
                    })
                    .ok();
                cx.notify();
                value
            })
            .ok()
            .flatten()
        })
    }
}

async fn run_stage(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, stage: Stage, mut work: Vec<Work>) -> bool {
    this.update(cx, |this, cx| {
        work.retain(|item| !this.scanning.offline.iter().any(|(_, root)| item.path.starts_with(root)));
        let progress = &mut this.background.progress;
        progress.stage = stage;
        progress.since = Some((cx.background_executor().now(), 0));
        progress.done = 0;
        progress.total = work.len();
        progress.bytes_done = 0;
        progress.bytes_total = work.iter().map(|item| item.bytes()).sum();
        cx.notify();
    })
    .ok();
    let mut batch: Vec<Outcome> = Vec::new();
    for item in work {
        loop {
            let step = this
                .update(cx, |this, _| {
                    let background = &mut this.background;
                    if background.cancelled || (stage == Stage::Packages && background.again) {
                        Step::Stop
                    } else if background.progress.paused {
                        let (wake, waiting) = oneshot::channel();
                        background.wake = Some(wake);
                        Step::Wait(waiting)
                    } else {
                        Step::Go
                    }
                })
                .unwrap_or(Step::Stop);
            match step {
                Step::Go => break,
                Step::Wait(waiting) => {
                    flush(this, cx, &mut batch).await;
                    waiting.await.ok();
                }
                Step::Stop => {
                    flush(this, cx, &mut batch).await;
                    return false;
                }
            }
        }
        let bytes = item.bytes();
        let outcome = cx.background_spawn(async move { run(item) }).await;
        this.update(cx, |this, cx| {
            let progress = &mut this.background.progress;
            progress.done += 1;
            progress.bytes_done += bytes;
            if let Err(error) = &outcome.result {
                progress.failures.push((outcome.work.path.to_string_lossy().into_owned(), error.clone()));
            }
            cx.notify();
        })
        .ok();
        batch.push(outcome);
        if batch.len() >= BATCH {
            flush(this, cx, &mut batch).await;
        }
    }
    flush(this, cx, &mut batch).await;
    true
}

async fn flush(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, batch: &mut Vec<Outcome>) {
    if batch.is_empty() {
        return;
    }
    let outcomes = std::mem::take(batch);
    let write = this.update(cx, |this, cx| this.change(cx, move |library| library.apply_work(&outcomes)));
    if let Ok(write) = write {
        write.await;
    }
}

fn finish(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp) {
    this.update(cx, |this, cx| {
        let progress = &mut this.background.progress;
        progress.running = false;
        progress.paused = false;
        let again = this.background.again && !this.background.cancelled;
        cx.notify();
        if again {
            this.start_background(cx);
        } else {
            this.start_lookup(cx);
        }
    })
    .ok();
}

#[cfg(windows)]
fn system_code_page() -> CodePage {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetACP() -> u32;
    }
    CodePage::from_ansi(unsafe { GetACP() })
}

#[cfg(not(windows))]
fn system_code_page() -> CodePage {
    CodePage::Other
}

#[cfg(test)]
mod tests;
