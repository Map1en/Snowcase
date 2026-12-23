use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::channel::oneshot;
use gpui_kit::*;
use snowcase_booth::{self as booth, Card, FetchError, Fetched, Listing};
use snowcase_core::{ItemId, StoreError};
use snowcase_core::library::{Library, Picture, StorePage};
use snowcase_core::lookup::{DAILY_REQUESTS, Lookup, LookupResult, Next, RETRIES, Status, Throttle};

use super::LibraryStore;

pub type Fetch = Arc<dyn Fn(&str, bool) -> Result<Fetched, FetchError> + Send + Sync>;

const CANDIDATES: usize = 3;

#[derive(Clone)]
pub struct BoothAccess {
    pub fetch: Fetch,
    pub start: Duration,
    pub floor: Duration,
    pub pictures: Duration,
}

impl BoothAccess {
    pub fn online() -> Self {
        Self {
            fetch: Arc::new(booth::get),
            start: Duration::from_secs(2),
            floor: Duration::from_millis(1500),
            pictures: Duration::from_millis(300),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    Busy,
    Refused,
    Budget,
    Offline,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LookupProgress {
    pub running: bool,
    pub paused: bool,
    pub done: usize,
    pub total: usize,
    pub linked: usize,
    pub halted: Option<Halt>,
}

#[derive(Default)]
pub(super) struct Lookups {
    pub(super) access: Option<BoothAccess>,
    pub(super) progress: LookupProgress,
    pub(super) order: Vec<ItemId>,
    again: bool,
    failed: HashSet<ItemId>,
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
        self.progress = LookupProgress::default();
    }
}

fn today() -> String {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 86_400;
    days.to_string()
}

fn next_day() -> SystemTime {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 86_400;
    UNIX_EPOCH + Duration::from_secs((days + 1) * 86_400)
}

struct Session {
    access: BoothAccess,
    throttle: Throttle,
    spent: i32,
}

enum Failure {
    Skip(Status),
    Halt(Halt, SystemTime),
}

impl LibraryStore {
    pub fn set_booth(&mut self, access: BoothAccess) {
        self.lookups.access = Some(access);
    }

    pub fn link_booth(&mut self, id: ItemId, booth_id: u64, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let Some(access) = self.lookups.access.clone() else {
            return Task::ready(Err("BOOTH is not available".to_owned()));
        };
        let fetched = cx.background_spawn(async move {
            let page = (access.fetch)(&booth::listing_url(booth_id), false).map_err(|error| error.to_string())?;
            let listing = booth::parse_listing(&String::from_utf8_lossy(&page.bytes))?;
            let (cover, small) = cover_pictures(&access.fetch, &listing.images)?;
            Ok::<_, String>((StorePage::new(&listing.item, &listing.images), cover, small))
        });
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let (page, cover, small) = fetched.await?;
            let written = this
                .update(cx, |this, cx| {
                    this.change_unless_restored(epoch, move |library| library.link_booth(id, &page, cover.as_ref(), small.as_ref()), cx)
                })
                .map_err(|error| error.to_string())?;
            written.await.ok_or_else(|| "the library could not be written".to_owned())
        })
    }

    pub fn list_gallery(&mut self, id: ItemId, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let page = self.snapshot().and_then(|library| library.booth_id(id));
        let (Some(access), Some(page)) = (self.lookups.access.clone(), page) else {
            return Task::ready(Err("BOOTH is not available".to_owned()));
        };
        let fetched = cx.background_spawn(async move {
            let page = (access.fetch)(&booth::listing_url(page), false).map_err(|error| error.to_string())?;
            Ok::<_, String>(booth::parse_listing(&String::from_utf8_lossy(&page.bytes))?.images)
        });
        self.write_fetched(fetched, move |library, urls| library.remember_gallery(id, &urls), cx)
    }

    pub fn fetch_gallery_picture(&mut self, id: ItemId, url: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let Some(access) = self.lookups.access.clone() else {
            return Task::ready(Err("BOOTH is not available".to_owned()));
        };
        let target = url.clone();
        let fetched = cx.background_spawn(async move { fetch_picture(&access.fetch, &target) });
        self.write_fetched(fetched, move |library, picture| library.gallery_fetched(id, &url, picture.as_ref()), cx)
    }

    fn write_fetched<T: Send + 'static>(
        &mut self,
        fetched: Task<Result<T, String>>,
        write: impl FnOnce(&mut Library, T) -> Result<(), StoreError> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let fetched = fetched.await?;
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

    pub fn pause_lookup(&mut self, cx: &mut Context<Self>) {
        if self.lookups.progress.running {
            self.lookups.progress.paused = true;
            cx.notify();
        }
    }

    pub fn resume_lookup(&mut self, cx: &mut Context<Self>) {
        self.lookups.progress.paused = false;
        if let Some(wake) = self.lookups.wake.take() {
            wake.send(()).ok();
        }
        cx.notify();
    }

    pub fn start_lookup(&mut self, cx: &mut Context<Self>) {
        let Some(access) = self.lookups.access.clone() else {
            return;
        };
        if self.lookups.resume_at.is_some_and(|at| SystemTime::now() < at) {
            return;
        }
        if self.lookups.progress.running {
            self.lookups.again = true;
            return;
        }
        let day = today();
        let listed = self.change(cx, move |library| {
            let spent = library.lookups_spent_today(&day)?;
            Ok((library.pending_lookups(), spent))
        });
        self.lookups.progress = LookupProgress { running: true, ..LookupProgress::default() };
        self.lookups.again = false;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            if let Some((pending, spent)) = listed.await {
                run(&this, cx, access, pending, spent).await;
            }
            this.update(cx, |this, cx| {
                let lookups = &mut this.lookups;
                lookups.progress.running = false;
                lookups.progress.paused = false;
                let again = lookups.again && lookups.progress.halted.is_none();
                cx.notify();
                if again {
                    this.start_lookup(cx);
                }
            })
            .ok();
        });
        self.lookups.task = Some(task);
    }
}

async fn run(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, access: BoothAccess, mut pending: Vec<Lookup>, spent: i32) {
    this.update(cx, |this, cx| {
        pending.retain(|lookup| !this.lookups.failed.contains(&lookup.item_id));
        this.lookups.progress.total = pending.len();
        cx.notify();
    })
    .ok();
    let mut session = Session { throttle: Throttle::new(access.start, access.floor), access, spent };
    while !pending.is_empty() {
        let paused = this.update(cx, |this, _| {
            this.lookups.progress.paused.then(|| {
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
        let order = this.update(cx, |this, _| this.lookups.order.clone()).unwrap_or_default();
        let rank: HashMap<ItemId, usize> = order.iter().enumerate().map(|(ix, id)| (*id, ix)).collect();
        let next = (0..pending.len())
            .min_by_key(|ix| (rank.get(&pending[*ix].item_id).copied().unwrap_or(usize::MAX), *ix))
            .unwrap_or(0);
        let lookup = pending.remove(next);
        let before = session.spent;
        let outcome = look_up(&mut session, &lookup, cx).await;
        let used = match outcome {
            Err(Failure::Halt(Halt::Busy | Halt::Refused, _)) => DAILY_REQUESTS - before,
            _ => session.spent - before,
        };
        let day = today();
        let (result, halt) = match outcome {
            Ok(result) => (Some(result), None),
            Err(Failure::Skip(status)) => (Some(skipped(status)), None),
            Err(Failure::Halt(halt, until)) => (None, Some((halt, until))),
        };
        let id = lookup.item_id;
        let status = result.as_ref().map(LookupResult::status);
        let write = this.update(cx, |this, cx| {
            this.change(cx, move |library| {
                library.spend_lookups(&day, used)?;
                match result {
                    Some(result) => library.apply_lookup(lookup, result),
                    None => Ok(()),
                }
            })
        });
        if let Ok(write) = write {
            write.await;
        }
        let stop = this
            .update(cx, |this, cx| {
                let lookups = &mut this.lookups;
                if let Some((halt, until)) = halt {
                    if halt == Halt::Offline {
                        lookups.failed.clear();
                    }
                    lookups.progress.halted = Some(halt);
                    lookups.resume_at = Some(until);
                } else {
                    lookups.progress.done += 1;
                    lookups.progress.linked += usize::from(status == Some(Status::Confirmed));
                    if status == Some(Status::Failed) {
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

fn skipped(status: Status) -> LookupResult {
    match status {
        Status::NeedsLogin => LookupResult::NeedsLogin,
        Status::Gone => LookupResult::Gone,
        _ => LookupResult::Failed,
    }
}

async fn pause(cx: &mut AsyncApp, wait: Duration) {
    if !wait.is_zero() {
        cx.background_executor().timer(wait).await;
    }
}

async fn request(session: &mut Session, url: String, cx: &mut AsyncApp) -> Result<Vec<u8>, Failure> {
    for _ in 0..=RETRIES {
        if session.spent >= DAILY_REQUESTS {
            return Err(Failure::Halt(Halt::Budget, next_day()));
        }
        let wait = session.throttle.wait();
        pause(cx, wait).await;
        let fetch = session.access.fetch.clone();
        let target = url.clone();
        let reply = cx.background_spawn(async move { fetch(&target, false) }).await;
        session.spent += i32::from(!matches!(reply, Err(FetchError::Network(_))));
        match session.throttle.record(reply.as_ref().map(|_| ())) {
            Next::Continue => return reply.map(|fetched| fetched.bytes).map_err(|_| Failure::Skip(Status::Failed)),
            Next::Retry(wait) => pause(cx, wait).await,
            Next::Skip(status) => return Err(Failure::Skip(status)),
            Next::StopToday => return Err(Failure::Halt(Halt::Busy, next_day())),
            Next::StopFor(wait) => return Err(Failure::Halt(Halt::Refused, SystemTime::now() + wait)),
            Next::Offline(wait) => return Err(Failure::Halt(Halt::Offline, SystemTime::now() + wait)),
        }
    }
    Err(Failure::Skip(Status::Failed))
}

fn fetch_picture(fetch: &Fetch, url: &str) -> Result<Option<Picture>, String> {
    let fetched = match fetch(url, false) {
        Err(FetchError::Status { code: 403, .. }) => fetch(url, true),
        other => other,
    };
    match fetched {
        Ok(Fetched { bytes, mime }) => {
            let mime = if mime.starts_with("image/") { mime } else { "image/jpeg".to_owned() };
            Ok(Some(Picture { bytes, mime }))
        }
        Err(FetchError::Status { .. }) => Ok(None),
        Err(FetchError::Network(error)) => Err(error),
    }
}

fn cover_pictures(fetch: &Fetch, images: &[String]) -> Result<(Option<Picture>, Option<Picture>), String> {
    let Some((url, small_url)) = images.first().and_then(|url| Some((url, booth::small_image_url(url)?))) else {
        return Ok((None, None));
    };
    let cover = fetch_picture(fetch, url)?;
    let small = if cover.is_some() { fetch_picture(fetch, &small_url)? } else { None };
    Ok((cover, small))
}

async fn listing(session: &mut Session, id: u64, cx: &mut AsyncApp) -> Result<Listing, Failure> {
    let bytes = request(session, booth::listing_url(id), cx).await?;
    booth::parse_listing(&String::from_utf8_lossy(&bytes)).map_err(|_| Failure::Skip(Status::Failed))
}

async fn look_up(session: &mut Session, lookup: &Lookup, cx: &mut AsyncApp) -> Result<LookupResult, Failure> {
    let (found, cards) = match (lookup.hint, &lookup.query) {
        (Some(hint), _) => {
            let found = listing(session, hint, cx).await?;
            let card = Card { id: found.item.id, name: found.item.name.clone(), shop: found.item.shop.clone() };
            (found, vec![card])
        }
        (None, Some(query)) => {
            let page = request(session, booth::search_url(query), cx).await?;
            let mut cards = booth::parse_search(&String::from_utf8_lossy(&page));
            cards.truncate(CANDIDATES);
            let Some(first) = cards.first() else {
                return Ok(LookupResult::NotFound);
            };
            (listing(session, first.id, cx).await?, cards)
        }
        (None, None) => return Ok(LookupResult::NotFound),
    };
    if !lookup.confirms(&found) {
        return Ok(LookupResult::Candidates(cards));
    }
    pause(cx, session.access.pictures).await;
    let fetch = session.access.fetch.clone();
    let images = found.images.clone();
    let (cover, small) = cx
        .background_spawn(async move { cover_pictures(&fetch, &images) })
        .await
        .map_err(|_| Failure::Skip(Status::Failed))?;
    Ok(LookupResult::Confirmed { listing: Box::new(found), cover, small })
}
