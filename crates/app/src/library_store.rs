use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui_kit::*;
use snowcase_core::{RootId, StoreError};
use snowcase_core::ingest::names::CodePage;
use snowcase_core::ingest::scan::{read_root, readable};
use snowcase_core::ingest::project::{ReadError, read_project};
use snowcase_core::library::{Library, Outcome, changed_projects, check_loose, comparable, finish_export, ScanReport, Work, run};
use snowcase_core::snapshot::Snapshot;

use crate::utils::recycle::{Recycle, recycle_bin};
use crate::utils::unity::{Import, unity};

mod cleanup;
mod lookup;
mod purchases;
mod tidy;
mod unity;
mod watch;

pub use lookup::{BoothAccess, Halt};
pub use purchases::{Account, SyncNote};

type Job = Box<dyn FnOnce(&mut Library) + Send>;

const BATCH: usize = 32;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Files,
    Packages,
    Projects,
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
    stop: Arc<AtomicBool>,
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
    everything: bool,
    last: Option<Instant>,
    unsupported: Vec<String>,
    unity_projects: Vec<String>,
    offline: Vec<(RootId, PathBuf)>,
    again: bool,
    waiting: Vec<PathBuf>,
}

pub struct LibraryChanged;

impl EventEmitter<LibraryChanged> for LibraryStore {}

pub struct LibraryStore {
    snapshot: Option<Arc<Snapshot>>,
    home: Option<PathBuf>,
    scanning: Scanning,
    error: Option<StoreError>,
    jobs: Option<mpsc::UnboundedSender<Job>>,
    pending: usize,
    sent: u64,
    shown: u64,
    background: Background,
    lookups: lookup::Lookups,
    sync: purchases::PurchaseSync,
    watching: watch::Watching,
    tidying: tidy::Tidying,
    cleaning: cleanup::Cleaning,
    recycle: Option<Recycle>,
    unity: Option<Import>,
    importing: bool,
    epoch: u64,
    restoring: bool,
    _writer: Option<Task<()>>,
}

impl LibraryStore {
    pub fn new(library: Result<Library, StoreError>, cx: &mut Context<Self>) -> Self {
        let mut store = Self {
            snapshot: None,
            home: None,
            scanning: Scanning::default(),
            error: None,
            jobs: None,
            pending: 0,
            sent: 0,
            shown: 0,
            background: Background::default(),
            lookups: lookup::Lookups::default(),
            sync: purchases::PurchaseSync::default(),
            watching: watch::Watching::default(),
            tidying: tidy::Tidying::default(),
            cleaning: cleanup::Cleaning::default(),
            recycle: recycle_bin(),
            unity: unity(),
            importing: false,
            epoch: 0,
            restoring: false,
            _writer: None,
        };
        match library {
            Ok(library) => store.hold(library, cx),
            Err(error) => store.error = Some(error),
        }
        store
    }

    fn hold(&mut self, mut library: Library, cx: &mut Context<Self>) {
        self.snapshot = Some(library.snapshot());
        self.error = None;
        let (jobs, mut queue) = mpsc::unbounded::<Job>();
        self.jobs = Some(jobs);
        self._writer = Some(cx.background_spawn(async move {
            library.check_thumbs();
            library.refresh_uses();
            while let Some(job) = queue.next().await {
                job(&mut library);
            }
        }));
    }

    pub fn set_home(&mut self, dir: PathBuf) {
        self.home = Some(dir);
    }

    pub fn library_dir(&self) -> Option<PathBuf> {
        self.snapshot().map(Snapshot::library_dir).or_else(|| self.home.clone())
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_deref()
    }

    pub fn shared_snapshot(&self) -> Option<Arc<Snapshot>> {
        self.snapshot.clone()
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

    pub fn is_scanning_everything(&self) -> bool {
        self.scanning.running && self.scanning.everything
    }

    pub fn last_scan(&self) -> Option<Instant> {
        self.scanning.last
    }

    pub fn unsupported(&self) -> &[String] {
        &self.scanning.unsupported
    }

    pub fn is_unsupported(&self, path: &str) -> bool {
        let path = comparable(path);
        self.scanning.unsupported.iter().any(|known| comparable(known) == path)
    }

    pub fn is_offline(&self, root: RootId) -> bool {
        self.scanning.offline.iter().any(|(id, _)| *id == root)
    }

    pub fn scan(&mut self, new_root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.scan_some(new_root, None, cx);
    }

    fn scan_some(&mut self, new_root: Option<PathBuf>, only: Option<HashSet<RootId>>, cx: &mut Context<Self>) {
        let has_roots = self.snapshot().is_some_and(|library| !library.roots().is_empty());
        if self.scanning.running {
            self.scanning.again = true;
            self.scanning.waiting.extend(new_root);
            return;
        }
        let everything = only.is_none();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX));
        self.change(cx, move |library| library.back_up_if_due(now)).detach();
        self.check_loose(cx);
        if new_root.is_none() && !has_roots {
            return;
        }
        self.scanning.running = true;
        self.scanning.everything = everything;
        cx.notify();
        let code_page = system_code_page();
        let prepared = self.change(cx, move |library| {
            let roots: Vec<(RootId, PathBuf)> = library
                .roots()
                .iter()
                .filter(|(root, _)| only.as_ref().is_none_or(|only| only.contains(&root.id)))
                .map(|(root, _)| (root.id, PathBuf::from(&root.path)))
                .collect();
            let shops: HashMap<PathBuf, HashSet<String>> = roots.iter().map(|(_, root)| (root.clone(), library.shop_folders(root))).collect();
            Ok((roots, library.archive_cache(), shops))
        });
        cx.spawn(async move |this, cx| {
            let mut report = None;
            let mut checked: Vec<PathBuf> = Vec::new();
            if let Some((known, cache, shops)) = prepared.await {
                let listed: Vec<PathBuf> = known.iter().map(|(_, root)| root.clone()).collect();
                let asked: HashSet<RootId> = known.iter().map(|(root, _)| *root).collect();
                let (roots, offline) = cx
                    .background_spawn(async move {
                        let (online, offline): (Vec<_>, Vec<_>) = known.into_iter().partition(|(_, root)| readable(root));
                        let mut roots: Vec<PathBuf> = online.into_iter().map(|(_, root)| root).collect();
                        roots.extend(new_root.filter(|root| !roots.contains(root) && readable(root)));
                        (roots, offline)
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.scanning.offline.retain(|(root, _)| !everything && !asked.contains(root));
                    this.scanning.offline.extend(offline);
                    cx.notify();
                })
                .ok();
                checked = roots.clone();
                let watched = this.update(cx, |this, cx| {
                    let known = this.snapshot().map(|library| library.root_paths()).unwrap_or_default();
                    let online = known.into_iter().filter(|(_, path)| roots.contains(path)).collect();
                    this.watch_roots(online, everything, cx)
                });
                if let Ok(watched) = watched {
                    watched.await;
                }
                let scans = cx
                    .background_spawn(async move {
                        roots
                            .iter()
                            .map(|root| read_root(root, code_page, &cache, shops.get(root).unwrap_or(&HashSet::new())))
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
                            if removed || !listed.contains(&root) && library.overlaps_root(&root, None) {
                                continue;
                            }
                            report.absorb(&root, library.apply_scan(scan)?);
                        }
                        Ok(report)
                    })
                });
                if let Ok(applied) = applied {
                    report = applied.await;
                }
            }
            this.update(cx, |this, cx| {
                this.scanning.running = false;
                if everything {
                    this.scanning.last = Some(cx.background_executor().now());
                }
                if let Some(report) = report {
                    let kept = |path: &String| !everything && !checked.iter().any(|root| Path::new(path).starts_with(root));
                    this.scanning.unsupported.retain(kept);
                    this.scanning.unsupported.extend(report.unsupported);
                    this.scanning.unity_projects.retain(kept);
                    this.scanning.unity_projects.extend(report.unity_projects);
                }
                this.watch_new_roots(cx);
                cx.notify();
                if std::mem::take(&mut this.scanning.again) {
                    let next = (!this.scanning.waiting.is_empty()).then(|| this.scanning.waiting.remove(0));
                    let more = std::mem::take(&mut this.scanning.waiting);
                    this.scan(next, cx);
                    this.scanning.again = !more.is_empty();
                    this.scanning.waiting = more;
                    return;
                }
                if this.start_queued_cleaning(cx) {
                    return;
                }
                this.start_background(cx);
                this.start_lookup(cx);
            })
            .ok();
        })
        .detach();
    }

    fn check_loose(&mut self, cx: &mut Context<Self>) {
        let loose = self.snapshot().map(Snapshot::loose_files).unwrap_or_default();
        if loose.is_empty() {
            return;
        }
        let epoch = self.epoch;
        let checked = cx.background_spawn(async move { check_loose(loose) });
        cx.spawn(async move |this, cx| {
            let checked = checked.await;
            if !checked.is_empty() {
                this.update(cx, |this, cx| {
                    this.change_unless_restored(epoch, move |library| library.mark_loose(&checked), cx).detach();
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn restore(&mut self, source: PathBuf, cx: &mut Context<Self>) -> Task<Result<(), StoreError>> {
        if self.jobs.is_none() {
            return self.open_from_backup(source, cx);
        }
        self.background = Background::default();
        self.lookups.forget_progress();
        self.cleaning.queued.clear();
        let restored = self.write(cx, move |library| Ok(library.restore(&source)));
        self.restoring = true;
        cx.spawn(async move |this, cx| {
            let restored = restored.await.unwrap_or(Err(StoreError::NotABackup));
            this.update(cx, |this, cx| {
                this.restoring = false;
                this.epoch += 1;
                this.scan(None, cx);
                if !this.scanning.running {
                    this.start_background(cx);
                }
            })
            .ok();
            restored
        })
    }

    fn open_from_backup(&mut self, source: PathBuf, cx: &mut Context<Self>) -> Task<Result<(), StoreError>> {
        let Some(home) = self.home.clone() else {
            return Task::ready(Err(StoreError::NotABackup));
        };
        let opened = cx.background_spawn(async move { Library::open_from_backup(&home, &source) });
        cx.spawn(async move |this, cx| {
            let library = opened.await?;
            this.update(cx, |this, cx| {
                this.hold(library, cx);
                cx.emit(LibraryChanged);
                this.scan(None, cx);
                cx.notify();
            })
            .ok();
            Ok(())
        })
    }

    pub fn settled(&mut self, cx: &mut Context<Self>) -> Task<Option<()>> {
        self.write(cx, |_| Ok(()))
    }

    pub fn export(&mut self, target: PathBuf, cx: &mut Context<Self>) -> Task<Result<(), StoreError>> {
        let started = self.change(cx, |library| Ok(library.start_export()));
        cx.background_spawn(async move {
            let export = started.await.unwrap_or(Err(StoreError::NotABackup))?;
            Ok(finish_export(&export, &target)?)
        })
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
                    if run_stage(&this, cx, Stage::Packages, packages).await {
                        read_projects(&this, cx).await;
                    }
                }
            }
            finish(&this, cx);
        });
        self.background.task = Some(task);
    }

    pub fn pause_background(&mut self, cx: &mut Context<Self>) {
        if self.background.progress.running {
            self.background.progress.paused = true;
            self.background.stop.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    pub fn resume_background(&mut self, cx: &mut Context<Self>) {
        let progress = &mut self.background.progress;
        if progress.paused {
            progress.since = Some((cx.background_executor().now(), progress.bytes_done));
        }
        progress.paused = false;
        self.background.stop.store(false, Ordering::Relaxed);
        if let Some(wake) = self.background.wake.take() {
            wake.send(()).ok();
        }
        cx.notify();
    }

    pub fn cancel_background(&mut self, cx: &mut Context<Self>) {
        self.background.cancelled = true;
        self.background.again = false;
        self.resume_background(cx);
        self.background.stop.store(true, Ordering::Relaxed);
    }

    pub fn change<T, F>(&mut self, cx: &mut Context<Self>, change: F) -> Task<Option<T>>
    where
        T: Send + 'static,
        F: FnOnce(&mut Library) -> Result<T, StoreError> + Send + 'static,
    {
        if self.restoring {
            return Task::ready(None);
        }
        self.write(cx, change)
    }

    pub fn change_unless_restored<T: Send + 'static>(
        &mut self,
        epoch: u64,
        write: impl FnOnce(&mut Library) -> Result<T, StoreError> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<T>> {
        if epoch != self.epoch {
            return Task::ready(None);
        }
        self.change(cx, write)
    }

    fn write<T, F>(&mut self, cx: &mut Context<Self>, change: F) -> Task<Option<T>>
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

fn next_step(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, stage: Stage) -> Step {
    this.update(cx, |this, _| {
        let background = &mut this.background;
        if background.cancelled {
            Step::Stop
        } else if background.progress.paused {
            let (wake, waiting) = oneshot::channel();
            background.wake = Some(wake);
            Step::Wait(waiting)
        } else if stage != Stage::Files && background.again {
            Step::Stop
        } else {
            Step::Go
        }
    })
    .unwrap_or(Step::Stop)
}

async fn read_projects(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp) {
    let listed = this.update(cx, |this, cx| this.change(cx, |library| Ok(library.known_projects())));
    let Ok(listed) = listed else {
        return;
    };
    let known = listed.await.unwrap_or_default();
    if known.is_empty() {
        return;
    }
    let changes = cx.background_spawn(async move { changed_projects(known) }).await;
    let changed = changes.changed.clone();
    let noted = this.update(cx, |this, cx| this.change(cx, move |library| library.note_project_changes(&changes)));
    if let Ok(noted) = noted {
        noted.await;
    }
    if changed.is_empty() {
        return;
    }
    this.update(cx, |this, cx| {
        let progress = &mut this.background.progress;
        progress.stage = Stage::Projects;
        progress.done = 0;
        progress.total = changed.len();
        cx.notify();
    })
    .ok();
    let mut left = VecDeque::from(changed);
    while let Some(project) = left.pop_front() {
        match next_step(this, cx, Stage::Projects) {
            Step::Go => {}
            Step::Wait(waiting) => {
                waiting.await.ok();
                left.push_front(project);
                continue;
            }
            Step::Stop => break,
        }
        let stop = this.update(cx, |this, _| this.background.stop.clone()).unwrap_or_default();
        let path = project.clone();
        let read = cx.background_spawn(async move { read_project(&path, &stop) }).await;
        if matches!(read, Err(ReadError::Stopped)) {
            left.push_front(project);
            continue;
        }
        let saved = this.update(cx, |this, cx| {
            let progress = &mut this.background.progress;
            progress.done += 1;
            match read {
                Ok(scan) => Some(this.change(cx, move |library| library.save_project_scan(scan))),
                Err(ReadError::Unreadable(error)) => {
                    progress.failures.push((project.to_string_lossy().into_owned(), error));
                    None
                }
                Err(ReadError::Stopped) => None,
            }
        });
        if let Ok(Some(saved)) = saved {
            saved.await;
        }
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
            match next_step(this, cx, stage) {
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
        let again = this.background.again;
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
