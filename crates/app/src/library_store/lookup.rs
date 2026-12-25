use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::channel::oneshot;
use gpui_kit::*;
use snowcase_booth::Listing;
use snowcase_core::{ItemId, StoreError};
use snowcase_core::library::{Edit, Library, Picture};
use snowcase_core::lookup::{Halt, Lookup, PageRead, Session, fetch_covers, fetch_listing, fetch_picture, take_next};

use super::LibraryStore;
use super::web::{Fetch, Online};
use crate::platform::account::{Account, stored_account};

const UNAVAILABLE: &str = "BOOTH is not available";

#[derive(Clone)]
pub struct BoothAccess {
    pub fetch: Fetch,
    pub account: Option<Arc<dyn Account>>,
    pub start: Duration,
    pub floor: Duration,
    pub pictures: Duration,
}

impl BoothAccess {
    pub fn online() -> Self {
        Self {
            fetch: Arc::new(snowcase_booth::get),
            account: stored_account(),
            start: Duration::from_secs(2),
            floor: Duration::from_millis(1500),
            pictures: Duration::from_millis(300),
        }
    }

    fn web(&self, cx: &App) -> Online {
        Online { fetch: self.fetch.clone(), executor: cx.background_executor().clone() }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LookupPhase {
    #[default]
    Idle,
    Running,
    Paused,
    Halted(Halt),
    Finished,
}

impl LookupPhase {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LookupProgress {
    pub phase: LookupPhase,
    pub done: usize,
    pub total: usize,
    pub linked: usize,
    pub pages_left: usize,
}

#[derive(Default)]
pub(super) struct Lookups {
    pub(super) access: Option<BoothAccess>,
    manual: bool,
    pub(super) progress: LookupProgress,
    pub(super) order: Vec<ItemId>,
    visible: Vec<ItemId>,
    asked: Vec<ItemId>,
    fresh: Vec<ItemId>,
    again: bool,
    failed: HashSet<ItemId>,
    unread: HashSet<u64>,
    wake: Option<oneshot::Sender<()>>,
    resume_at: Option<SystemTime>,
    task: Option<Task<()>>,
}

impl Lookups {
    pub(super) fn forget_progress(&mut self) {
        self.task = None;
        self.wake = None;
        self.again = false;
        self.failed.clear();
        self.unread.clear();
        self.progress = LookupProgress::default();
    }
}

impl LibraryStore {
    pub fn set_booth(&mut self, access: BoothAccess) {
        self.sync.signed_in = access.account.as_ref().is_some_and(|account| account.is_signed_in());
        self.lookups.access = Some(access);
    }

    pub fn looks_up_by_itself(&self) -> bool {
        !self.lookups.manual
    }

    pub fn look_up_by_itself(&mut self, yes: bool, cx: &mut Context<Self>) {
        self.lookups.manual = !yes;
        cx.notify();
        if yes {
            self.start_lookup(cx);
        }
    }

    pub fn link_booth(&mut self, id: ItemId, booth_id: u64, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let fetch = async move |web: Online| {
            let listing = fetch_listing(&web, booth_id).await?;
            let covers = fetch_covers(&web, &listing.images).await?;
            Ok((listing, covers))
        };
        let link = move |library: &mut Library, (listing, (cover, small)): (Listing, (Option<Picture>, Option<Picture>))| {
            library.undoable(Edit::Booth, |library| library.link_listing(id, &listing, cover.as_ref(), small.as_ref()))
        };
        self.write_fetched(fetch, link, cx)
    }

    pub fn list_gallery(&mut self, id: ItemId, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let Some(page) = self.snapshot().and_then(|library| library.booth_id(id)) else {
            return Task::ready(Err(UNAVAILABLE.to_owned()));
        };
        let fetch = async move |web: Online| fetch_listing(&web, page).await;
        self.write_fetched(fetch, move |library, listing| library.remember_listing(id, &listing), cx)
    }

    pub fn keep_page_again(&mut self, product: u64, cx: &mut Context<Self>) -> Task<Result<bool, String>> {
        let fetch = async move |web: Online| fetch_listing(&web, product).await;
        self.write_fetched(fetch, |library, listing| library.keep_page(&listing.page), cx)
    }

    pub fn fetch_gallery_picture(&mut self, id: ItemId, url: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let target = url.clone();
        let fetch = async move |web: Online| fetch_picture(&web, &target).await;
        self.write_fetched(fetch, move |library, picture| library.gallery_fetched(id, &url, picture.as_ref()), cx)
    }

    fn write_fetched<T: Send + 'static, W: Send + 'static>(
        &mut self,
        fetch: impl AsyncFnOnce(Online) -> Result<T, String> + 'static,
        write: impl FnOnce(&mut Library, T) -> Result<W, StoreError> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<W, String>> {
        let Some(access) = &self.lookups.access else {
            return Task::ready(Err(UNAVAILABLE.to_owned()));
        };
        let (web, epoch) = (access.web(cx), self.epoch);
        cx.spawn(async move |this, cx| {
            let fetched = fetch(web).await?;
            let written = this
                .update(cx, |this, cx| this.change_unless_restored(epoch, move |library| write(library, fetched), cx))
                .map_err(|error| error.to_string())?;
            written.await.ok_or_else(|| "the library could not be written".to_owned())
        })
    }

    pub fn lookup_progress(&self) -> &LookupProgress {
        &self.lookups.progress
    }

    pub fn set_lookup_order(&mut self, order: Vec<ItemId>) {
        self.lookups.order = order;
    }

    pub fn set_visible(&mut self, visible: Vec<ItemId>) {
        self.lookups.visible = visible;
    }

    pub fn dismiss_lookup(&mut self, cx: &mut Context<Self>) {
        if self.lookups.progress.phase == LookupPhase::Finished {
            self.lookups.progress.phase = LookupPhase::Idle;
        }
        cx.notify();
    }

    pub fn is_halted(&self) -> bool {
        self.lookups.resume_at.is_some_and(|at| SystemTime::now() < at)
    }

    pub fn look_up_again(&mut self, id: ItemId, cx: &mut Context<Self>) {
        if self.is_halted() {
            return;
        }
        self.lookups.failed.remove(&id);
        let forgotten = self.change(cx, move |library| library.forget_lookup(id));
        cx.spawn(async move |this, cx| {
            if forgotten.await.is_some() {
                this.update(cx, |this, cx| {
                    this.resume_lookup(cx);
                    this.look_up_first(vec![id], cx);
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn look_up_first(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        for id in &ids {
            self.lookups.failed.remove(id);
        }
        self.lookups.asked.extend(&ids);
        self.lookups.fresh.extend(ids);
        if !self.lookups.progress.phase.is_active() {
            self.start_lookup(cx);
        }
    }

    pub fn can_look_up(&self) -> bool {
        self.lookups.access.is_some()
    }

    pub fn is_asked(&self, id: ItemId) -> bool {
        !self.is_halted() && self.lookups.asked.contains(&id)
    }

    pub fn pause_lookup(&mut self, cx: &mut Context<Self>) {
        if self.lookups.progress.phase == LookupPhase::Running {
            self.lookups.progress.phase = LookupPhase::Paused;
            cx.notify();
        }
    }

    pub fn resume_lookup(&mut self, cx: &mut Context<Self>) {
        if self.lookups.progress.phase == LookupPhase::Paused {
            self.lookups.progress.phase = LookupPhase::Running;
        }
        if let Some(wake) = self.lookups.wake.take() {
            wake.send(()).ok();
        }
        cx.notify();
    }

    fn note_halt(&mut self, halt: Halt, until: SystemTime) {
        if halt == Halt::Offline {
            self.lookups.failed.clear();
        }
        self.lookups.progress.phase = LookupPhase::Halted(halt);
        self.lookups.resume_at = Some(until);
    }

    pub fn start_lookup(&mut self, cx: &mut Context<Self>) {
        let Some(access) = self.lookups.access.clone() else {
            return;
        };
        self.find_missing(cx);
        if self.is_halted() || self.lookups.manual && self.lookups.asked.is_empty() {
            return;
        }
        if self.lookups.progress.phase.is_active() {
            self.lookups.again = true;
            return;
        }
        let listed = self.change(cx, |library| Ok((library.pending_lookups(), library.lookups_stopped_until()?)));
        let earlier = (self.lookups.progress.phase == LookupPhase::Finished).then_some(self.lookups.progress.linked);
        self.lookups.progress = LookupProgress { phase: LookupPhase::Running, ..LookupProgress::default() };
        self.lookups.again = false;
        cx.notify();
        let session = Session::new(access.web(cx), access.start, access.floor, access.pictures);
        let task = cx.spawn(async move |this, cx| {
            match listed.await {
                Some((_, Some(until))) if SystemTime::now() < until => {
                    this.update(cx, |this, _| this.note_halt(Halt::Refused, until)).ok();
                }
                Some((pending, _)) => run(&this, cx, session, pending).await,
                None => {}
            }
            this.update(cx, |this, cx| {
                this.find_missing(cx);
                cx.notify();
                let lookups = &mut this.lookups;
                lookups.progress.linked += earlier.unwrap_or_default();
                if matches!(lookups.progress.phase, LookupPhase::Halted(_)) {
                    return;
                }
                let has_news = lookups.progress.done > 0 || earlier.is_some();
                lookups.progress.phase = if has_news { LookupPhase::Finished } else { LookupPhase::Idle };
                lookups.asked.clear();
                if lookups.again {
                    this.start_lookup(cx);
                }
            })
            .ok();
        });
        self.lookups.task = Some(task);
    }
}

async fn run(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, mut session: Session<Online>, mut pending: Vec<Lookup>) {
    this.update(cx, |this, cx| {
        pending.retain(|lookup| !this.lookups.failed.contains(&lookup.item_id));
        this.lookups.progress.total = pending.len();
        cx.notify();
    })
    .ok();
    loop {
        let fresh = this.update(cx, |this, _| std::mem::take(&mut this.lookups.fresh)).unwrap_or_default();
        let fresh: HashSet<ItemId> = fresh.into_iter().collect();
        if !fresh.is_empty() {
            let listed = this.update(cx, |this, cx| this.change(cx, |library| Ok(library.pending_lookups())));
            let listed = match listed {
                Ok(listed) => listed.await.unwrap_or_default(),
                Err(_) => return,
            };
            pending.retain(|lookup| !fresh.contains(&lookup.item_id));
            pending.extend(listed.into_iter().filter(|lookup| fresh.contains(&lookup.item_id)));
            this.update(cx, |this, _| {
                let lookups = &mut this.lookups;
                let left: HashSet<ItemId> = pending.iter().map(|lookup| lookup.item_id).chain(lookups.fresh.iter().copied()).collect();
                lookups.asked.retain(|id| left.contains(id));
                lookups.progress.total = lookups.progress.done + pending.len();
            })
            .ok();
        }
        this.update(cx, |this, _| {
            let lookups = &mut this.lookups;
            if lookups.manual {
                let asked: HashSet<ItemId> = lookups.asked.iter().copied().collect();
                pending.retain(|lookup| asked.contains(&lookup.item_id));
                lookups.progress.total = lookups.progress.done + pending.len();
            }
        })
        .ok();
        let without_page = this.read_with(cx, |this, _| {
            let products = this.snapshot().filter(|_| pending.is_empty() && !this.lookups.manual).map(|library| library.products_without_page());
            products.unwrap_or_default().into_iter().filter(|product| !this.lookups.unread.contains(product)).collect::<Vec<_>>()
        });
        let without_page = without_page.unwrap_or_default();
        this.update(cx, |this, cx| {
            this.lookups.progress.pages_left = without_page.len();
            cx.notify();
        })
        .ok();
        if pending.is_empty() && without_page.is_empty() {
            return;
        }
        let paused = this.update(cx, |this, _| {
            (this.lookups.progress.phase == LookupPhase::Paused).then(|| {
                let (wake, waiting) = oneshot::channel();
                this.lookups.wake = Some(wake);
                waiting
            })
        });
        let Ok(paused) = paused else {
            return;
        };
        if let Some(waiting) = paused {
            waiting.await.ok();
            continue;
        }
        if let Some(product) = without_page.first().copied() {
            if this.read_with(cx, |this, _| this.lookups.again).unwrap_or(true) {
                return;
            }
            let read = session.read_page(product).await;
            let halt = match read {
                PageRead::Halted(halt, wait) => Some((halt, SystemTime::now() + wait)),
                _ => None,
            };
            let kept = this.update(cx, |this, cx| {
                if let Some((halt, until)) = halt {
                    this.note_halt(halt, until);
                    return this.change(cx, move |library| library.halt_lookups(halt, until));
                }
                this.lookups.unread.insert(product);
                this.change(cx, move |library| library.apply_page_read(product, &read))
            });
            let Ok(kept) = kept else {
                return;
            };
            kept.await;
            if halt.is_some() {
                return;
            }
            continue;
        }
        let (asked, shown) = this
            .read_with(cx, |this, _| (this.lookups.asked.clone(), [&this.lookups.visible[..], &this.lookups.order].concat()))
            .unwrap_or_default();
        let Some(mut lookup) = take_next(&mut pending, &asked, &shown) else {
            return;
        };
        let wanted = this.update(cx, |this, cx| {
            let now = this.snapshot().and_then(|library| library.pending_lookup(lookup.item_id));
            let wanted = now.is_some();
            lookup = now.unwrap_or(lookup.clone());
            if !wanted {
                this.lookups.asked.retain(|asked| *asked != lookup.item_id);
                this.lookups.progress.total -= 1;
                cx.notify();
            }
            wanted
        });
        if !wanted.unwrap_or_default() {
            continue;
        }
        let looked = session.look_up(&lookup).await;
        let halt = looked.halt.map(|(halt, wait)| (halt, SystemTime::now() + wait));
        let id = lookup.item_id;
        let has_failed = looked.has_failed();
        let second_round = looked.second_round(&lookup);
        let more = usize::from(second_round.is_some());
        if second_round.is_none() && halt.is_none() {
            this.update(cx, |this, _| this.lookups.asked.retain(|asked| *asked != id)).ok();
        }
        pending.extend(second_round);
        let write = this.update(cx, |this, cx| {
            this.change(cx, move |library| {
                if let Some((halt, until)) = halt {
                    library.halt_lookups(halt, until)?;
                }
                match looked.result {
                    Some(result) => library.apply_lookup(lookup, result),
                    None => Ok(false),
                }
            })
        });
        let linked = match write {
            Ok(write) => write.await.unwrap_or_default(),
            Err(_) => return,
        };
        let stop = this
            .update(cx, |this, cx| {
                if let Some((halt, until)) = halt {
                    this.note_halt(halt, until);
                } else {
                    let lookups = &mut this.lookups;
                    lookups.progress.done += 1;
                    lookups.progress.total += more;
                    lookups.progress.linked += usize::from(linked);
                    if has_failed {
                        lookups.failed.insert(id);
                    }
                }
                cx.notify();
                halt.is_some()
            })
            .unwrap_or(true);
        if stop {
            return;
        }
    }
}
