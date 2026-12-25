use std::path::PathBuf;
use std::sync::Arc;

use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui_kit::*;
use snowcase_core::StoreError;
use snowcase_core::library::Library;
use snowcase_core::snapshot::Snapshot;

use crate::platform::recycle::{Recycle, recycle_bin};
use crate::platform::unity::{Import, unity};

mod background;
mod backup;
mod cleanup;
mod lookup;
mod purchases;
mod scan;
mod tidy;
mod unity;
mod watch;
mod web;

pub use background::{BackgroundPhase, Stage};
pub use cleanup::CleaningPhase;
pub use lookup::{BoothAccess, LookupPhase};
pub use purchases::SyncNote;

type Job = Box<dyn FnOnce(&mut Library) + Send>;

pub struct LibraryChanged;

impl EventEmitter<LibraryChanged> for LibraryStore {}

pub struct LibraryStore {
    snapshot: Option<Arc<Snapshot>>,
    home: Option<PathBuf>,
    scanning: scan::Scanning,
    error: Option<StoreError>,
    jobs: Option<mpsc::UnboundedSender<Job>>,
    pending: usize,
    sent: u64,
    shown: u64,
    background: background::Background,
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
            scanning: scan::Scanning::default(),
            error: None,
            jobs: None,
            pending: 0,
            sent: 0,
            shown: 0,
            background: background::Background::default(),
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

    pub fn settled(&mut self, cx: &mut Context<Self>) -> Task<Option<()>> {
        self.write(cx, |_| Ok(()))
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

#[cfg(test)]
mod tests;
