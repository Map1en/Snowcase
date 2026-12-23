use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::channel::oneshot;
use gpui_kit::*;
use snowcase_booth::{self as booth, Card, FetchError, Fetched, Listing};
use snowcase_core::{ItemId, StoreError};
use snowcase_core::library::{Edit, Library, Picture, StorePage};
use snowcase_core::lookup::{Lookup, LookupResult, Next, RETRIES, Status, Throttle};

use super::LibraryStore;
use super::purchases::Account;

pub type Fetch = Arc<dyn Fn(&str, bool) -> Result<Fetched, FetchError> + Send + Sync>;

const CANDIDATES: usize = 3;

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
            fetch: Arc::new(booth::get),
            #[cfg(windows)]
            account: Some(Arc::new(crate::booth_login::Stored)),
            #[cfg(not(windows))]
            account: None,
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
    Offline,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LookupProgress {
    pub running: bool,
    pub paused: bool,
    pub done: usize,
    pub total: usize,
    pub linked: usize,
    pub pages_left: usize,
    pub halted: Option<Halt>,
    pub finished: bool,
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

struct Session {
    access: BoothAccess,
    throttle: Throttle,
    searches: HashMap<String, Vec<Card>>,
    listings: HashMap<u64, Result<Listing, Status>>,
}

enum Failure {
    Skip(Status),
    Keep,
    Halt(Halt, SystemTime),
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
        let Some(access) = self.lookups.access.clone() else {
            return Task::ready(Err("BOOTH is not available".to_owned()));
        };
        let fetched = cx.background_spawn(async move {
            let listing = read_listing(&access.fetch, booth_id)?;
            let (cover, small) = cover_pictures(&access.fetch, &listing.images)?;
            Ok::<_, String>((StorePage::new(&listing.item, &listing.images), listing.page, cover, small))
        });
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let (page, listed, cover, small) = fetched.await?;
            let written = this
                .update(cx, |this, cx| {
                    let link = move |library: &mut Library| {
                        library.keep_page(&listed).ok();
                        library.undoable(Edit::Booth, |library| library.link_booth(id, &page, cover.as_ref(), small.as_ref()))
                    };
                    this.change_unless_restored(epoch, link, cx)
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
        let fetched = cx.background_spawn(async move { read_listing(&access.fetch, page) });
        let keep = move |library: &mut Library, listing: Listing| {
            library.keep_page(&listing.page).ok();
            library.remember_gallery(id, &listing.images)
        };
        self.write_fetched(fetched, keep, cx)
    }

    pub fn keep_page_again(&mut self, product: u64, cx: &mut Context<Self>) -> Task<Result<bool, String>> {
        let Some(access) = self.lookups.access.clone() else {
            return Task::ready(Err("BOOTH is not available".to_owned()));
        };
        let fetched = cx.background_spawn(async move { read_listing(&access.fetch, product) });
        self.write_fetched(fetched, |library, listing| library.keep_page(&listing.page), cx)
    }

    pub fn fetch_gallery_picture(&mut self, id: ItemId, url: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let Some(access) = self.lookups.access.clone() else {
            return Task::ready(Err("BOOTH is not available".to_owned()));
        };
        let target = url.clone();
        let fetched = cx.background_spawn(async move { fetch_picture(&access.fetch, &target) });
        self.write_fetched(fetched, move |library, picture| library.gallery_fetched(id, &url, picture.as_ref()), cx)
    }

    fn write_fetched<T: Send + 'static, W: Send + 'static>(
        &mut self,
        fetched: Task<Result<T, String>>,
        write: impl FnOnce(&mut Library, T) -> Result<W, StoreError> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<W, String>> {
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

    pub fn set_visible(&mut self, visible: Vec<ItemId>) {
        self.lookups.visible = visible;
    }

    pub fn dismiss_lookup(&mut self, cx: &mut Context<Self>) {
        self.lookups.progress.finished = false;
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
        if !self.lookups.progress.running {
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

    fn halt_lookups(&mut self, halt: Halt, until: SystemTime) {
        if halt == Halt::Offline {
            self.lookups.failed.clear();
        }
        self.lookups.progress.halted = Some(halt);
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
        if self.lookups.progress.running {
            self.lookups.again = true;
            return;
        }
        let listed = self.change(cx, |library| Ok((library.pending_lookups(), library.lookups_stopped_until()?)));
        let earlier = self.lookups.progress.finished.then_some(self.lookups.progress.linked);
        self.lookups.progress = LookupProgress { running: true, ..LookupProgress::default() };
        self.lookups.again = false;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            match listed.await {
                Some((_, Some(until))) if SystemTime::now() < until => {
                    this.update(cx, |this, _| {
                        this.lookups.progress.halted = Some(Halt::Refused);
                        this.lookups.resume_at = Some(until);
                    })
                    .ok();
                }
                Some((pending, _)) => run(&this, cx, access, pending).await,
                None => {}
            }
            this.update(cx, |this, cx| {
                this.find_missing(cx);
                let lookups = &mut this.lookups;
                lookups.progress.running = false;
                lookups.progress.paused = false;
                lookups.progress.finished =
                    (lookups.progress.done > 0 || earlier.is_some()) && lookups.progress.halted.is_none();
                lookups.progress.linked += earlier.unwrap_or_default();
                if lookups.progress.halted.is_none() {
                    lookups.asked.clear();
                }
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

async fn run(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, access: BoothAccess, mut pending: Vec<Lookup>) {
    this.update(cx, |this, cx| {
        pending.retain(|lookup| !this.lookups.failed.contains(&lookup.item_id));
        this.lookups.progress.total = pending.len();
        cx.notify();
    })
    .ok();
    let mut session = Session {
        throttle: Throttle::new(access.start, access.floor),
        access,
        searches: HashMap::new(),
        listings: HashMap::new(),
    };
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
        if let Some(product) = without_page.first().copied() {
            if this.read_with(cx, |this, _| this.lookups.again).unwrap_or(true) {
                return;
            }
            let read = listing(&mut session, product, cx).await;
            let (kept, halted) = match this.update(cx, |this, cx| match read {
                Err(Failure::Halt(halt, until)) => {
                    this.halt_lookups(halt, until);
                    let stop = move |library: &mut Library| if halt == Halt::Offline { Ok(()) } else { library.stop_lookups(until) };
                    (this.change(cx, stop), true)
                }
                read => {
                    this.lookups.unread.insert(product);
                    let keep = move |library: &mut Library| match read {
                        Ok(listing) => library.keep_page(&listing.page).map(|_| ()),
                        Err(Failure::Skip(Status::Gone)) => library.note_missing_page(product),
                        Err(_) => Ok(()),
                    };
                    (this.change(cx, keep), false)
                }
            }) {
                Ok(kept) => kept,
                Err(_) => return,
            };
            kept.await;
            if halted {
                return;
            }
            continue;
        }
        let first = this.update(cx, |this, _| {
            let lookups = &this.lookups;
            lookups.asked.iter().chain(&lookups.visible).chain(&lookups.order).copied().collect::<Vec<_>>()
        });
        let mut rank: HashMap<ItemId, usize> = HashMap::new();
        for (ix, id) in first.unwrap_or_default().into_iter().enumerate() {
            rank.entry(id).or_insert(ix);
        }
        let asked = this.update(cx, |this, _| this.lookups.asked.clone()).unwrap_or_default();
        let next = (0..pending.len())
            .min_by_key(|ix| {
                let lookup = &pending[*ix];
                let later = !lookup.others.is_empty() && !asked.contains(&lookup.item_id);
                (later, !lookup.purchased, rank.get(&lookup.item_id).copied().unwrap_or(usize::MAX), *ix)
            })
            .unwrap_or(0);
        let mut lookup = pending.remove(next);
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
        let (result, halt) = match look_up(&mut session, &lookup, cx).await {
            Ok(result) => (Some(result), None),
            Err(Failure::Skip(status)) => (Some(skipped(status)), None),
            Err(Failure::Keep) => (None, None),
            Err(Failure::Halt(halt, until)) => {
                let refused = halt == Halt::Refused && !lookup.others.is_empty();
                (refused.then(|| LookupResult::Compared(lookup.others.clone())), Some((halt, until)))
            }
        };
        let id = lookup.item_id;
        let status = result.as_ref().map(LookupResult::status);
        if let Some(LookupResult::Candidates(cards)) = &result
            && cards.len() > 1
        {
            pending.push(Lookup { others: cards.clone(), ..lookup.clone() });
        } else if halt.is_none() {
            this.update(cx, |this, _| this.lookups.asked.retain(|asked| *asked != id)).ok();
        }
        let more = usize::from(matches!(&result, Some(LookupResult::Candidates(cards)) if cards.len() > 1));
        let write = this.update(cx, |this, cx| {
            this.change(cx, move |library| {
                if let Some((Halt::Busy | Halt::Refused, until)) = halt {
                    library.stop_lookups(until)?;
                }
                match result {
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
                    this.halt_lookups(halt, until);
                } else {
                    let lookups = &mut this.lookups;
                    lookups.progress.done += 1;
                    lookups.progress.total += more;
                    lookups.progress.linked += usize::from(linked);
                    if matches!(status, Some(Status::Failed) | None) {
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

pub(super) async fn pause(cx: &mut AsyncApp, wait: Duration) {
    if !wait.is_zero() {
        cx.background_executor().timer(wait).await;
    }
}

async fn request(session: &mut Session, url: String, cx: &mut AsyncApp) -> Result<Vec<u8>, Failure> {
    for _ in 0..=RETRIES {
        let wait = session.throttle.wait();
        pause(cx, wait).await;
        let fetch = session.access.fetch.clone();
        let target = url.clone();
        let reply = cx.background_spawn(async move { fetch(&target, false) }).await;
        match session.throttle.record(reply.as_ref().map(|_| ())) {
            Next::Continue => return reply.map(|fetched| fetched.bytes).map_err(|_| Failure::Skip(Status::Failed)),
            Next::Retry(wait) => pause(cx, wait).await,
            Next::Skip(status) => return Err(Failure::Skip(status)),
            Next::Busy(wait) => return Err(Failure::Halt(Halt::Busy, SystemTime::now() + wait)),
            Next::Refused(wait) => return Err(Failure::Halt(Halt::Refused, SystemTime::now() + wait)),
            Next::Offline(wait) => return Err(Failure::Halt(Halt::Offline, SystemTime::now() + wait)),
        }
    }
    Err(Failure::Skip(Status::Failed))
}

fn read_listing(fetch: &Fetch, product: u64) -> Result<Listing, String> {
    let page = fetch(&booth::listing_url(product), false).map_err(|error| error.to_string())?;
    booth::parse_listing(&String::from_utf8_lossy(&page.bytes))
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
    if let Some(known) = session.listings.get(&id) {
        return known.clone().map_err(Failure::Skip);
    }
    let read = match request(session, booth::listing_url(id), cx).await {
        Ok(bytes) => booth::parse_listing(&String::from_utf8_lossy(&bytes)).map_err(|_| Status::Failed),
        Err(Failure::Skip(status)) => Err(status),
        Err(halt) => return Err(halt),
    };
    session.listings.insert(id, read.clone());
    read.map_err(Failure::Skip)
}

async fn search(session: &mut Session, query: &str, cx: &mut AsyncApp) -> Result<Vec<Card>, Failure> {
    let key = query.to_lowercase();
    if let Some(known) = session.searches.get(&key) {
        return Ok(known.clone());
    }
    let page = request(session, booth::search_url(query), cx).await?;
    let cards = booth::parse_search(&String::from_utf8_lossy(&page));
    session.searches.insert(key, cards.clone());
    Ok(cards)
}

async fn compare_others(session: &mut Session, lookup: &Lookup, cx: &mut AsyncApp) -> Result<LookupResult, Failure> {
    let mut unread = false;
    for card in lookup.others.iter().skip(1) {
        match listing(session, card.id, cx).await {
            Ok(found) if lookup.confirms(&found) => {
                return confirmed(session, found, cx).await.map_err(|failure| match failure {
                    Failure::Skip(_) => Failure::Keep,
                    other => other,
                });
            }
            Ok(_) => {}
            Err(Failure::Skip(status)) => unread |= status == Status::Failed,
            Err(halt) => return Err(halt),
        }
    }
    if unread {
        return Err(Failure::Keep);
    }
    Ok(LookupResult::Compared(lookup.others.clone()))
}

async fn confirmed(session: &mut Session, found: Listing, cx: &mut AsyncApp) -> Result<LookupResult, Failure> {
    pause(cx, session.access.pictures).await;
    let fetch = session.access.fetch.clone();
    let images = found.images.clone();
    let (cover, small) = cx
        .background_spawn(async move { cover_pictures(&fetch, &images) })
        .await
        .map_err(|_| Failure::Skip(Status::Failed))?;
    Ok(LookupResult::Confirmed { listing: Box::new(found), cover, small })
}

async fn look_up(session: &mut Session, lookup: &Lookup, cx: &mut AsyncApp) -> Result<LookupResult, Failure> {
    if !lookup.others.is_empty() {
        return compare_others(session, lookup, cx).await;
    }
    if let Some(hint) = lookup.hint {
        match listing(session, hint, cx).await {
            Ok(found) if lookup.confirms(&found) => return confirmed(session, found, cx).await,
            Ok(found) if lookup.purchased => {
                let item = found.item;
                return Ok(LookupResult::Candidates(vec![Card { id: item.id, name: item.name, shop: item.shop }]));
            }
            Err(failure) if lookup.purchased => return Err(failure),
            Ok(_) | Err(Failure::Skip(Status::Gone | Status::NeedsLogin)) => {}
            Err(failure) => return Err(failure),
        }
    }
    let mut cards: Vec<Card> = Vec::new();
    for query in &lookup.queries {
        let mut found = lookup.same_shop_first(search(session, query, cx).await?);
        found.truncate(CANDIDATES);
        let Some(first) = found.first() else {
            continue;
        };
        let first = listing(session, first.id, cx).await?;
        if lookup.confirms(&first) {
            return confirmed(session, first, cx).await;
        }
        cards = if cards.is_empty() { found } else { [&cards[..1], &found[..1], &cards[1..]].concat() };
    }
    let mut seen = HashSet::new();
    cards.retain(|card| seen.insert(card.id));
    cards.truncate(CANDIDATES);
    Ok(if cards.is_empty() { LookupResult::NotFound } else { LookupResult::Candidates(cards) })
}
