use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;
use snowcase_booth::{self as booth, FetchError, Fetched, Purchase};
use snowcase_core::StoreError;
use snowcase_core::library::Library;

use super::LibraryStore;

const LISTS: [&str; 3] = ["library", "library/gifts", "library/free_downloads"];

pub trait Account: Send + Sync {
    fn is_signed_in(&self) -> bool;
    fn sign_in(&self) -> Result<bool, String>;
    fn read(&self, url: &str) -> Result<Fetched, FetchError>;
    fn sign_out(&self);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncNote {
    Reading(usize),
    Done { products: usize, matched: usize },
    Expired,
    Refused,
    Unreadable(u16),
    Failed(String),
}

#[derive(Default)]
pub(super) struct PurchaseSync {
    pub(super) signed_in: bool,
    busy: bool,
    note: Option<SyncNote>,
    missing: Vec<Purchase>,
    search: Option<Task<()>>,
}

impl LibraryStore {
    pub fn can_sign_in(&self) -> bool {
        self.account().is_some()
    }

    pub fn is_signed_in(&self) -> bool {
        self.sync.signed_in
    }

    pub fn is_syncing(&self) -> bool {
        self.sync.busy
    }

    pub fn sync_note(&self) -> Option<&SyncNote> {
        self.sync.note.as_ref()
    }

    fn account(&self) -> Option<Arc<dyn Account>> {
        self.lookups.access.as_ref()?.account.clone()
    }

    pub fn missing_purchases(&self) -> &[Purchase] {
        &self.sync.missing
    }

    pub fn has_purchases(&self) -> bool {
        self.snapshot().is_some_and(|library| library.has_purchases())
    }

    pub fn find_missing(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.snapshot.clone() else {
            return;
        };
        let found = cx.background_spawn(async move { library.missing_purchases() });
        self.sync.search = Some(cx.spawn(async move |this, cx| {
            let missing = found.await;
            this.update(cx, |this, cx| {
                this.sync.missing = missing;
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn sync_purchases(&mut self, cx: &mut Context<Self>) {
        let (Some(account), Some(access)) = (self.account(), self.lookups.access.clone()) else {
            return;
        };
        if self.sync.busy {
            return;
        }
        self.sync.busy = true;
        self.sync.note = None;
        cx.notify();
        let mut reader = Reader { account: account.clone(), pace: access.start, read: 0 };
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let note = sync(&this, cx, &mut reader, epoch).await;
            this.update(cx, |this, cx| {
                this.sync.busy = false;
                this.sync.note = note.map_or_else(|failed| failed, Some);
                if this.sync.note == Some(SyncNote::Expired) {
                    this.sync.signed_in = false;
                    account.sign_out();
                }
                this.find_missing(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(account) = self.account() {
            account.sign_out();
        }
        self.sync = PurchaseSync::default();
        self.change(cx, |library| library.forget_purchases()).detach();
        cx.notify();
    }
}

struct Reader {
    account: Arc<dyn Account>,
    pace: Duration,
    read: usize,
}

impl Reader {
    async fn page(&mut self, this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, url: String) -> Result<String, SyncNote> {
        self.read += 1;
        let read = self.read;
        this.update(cx, |this, cx| {
            this.sync.note = Some(SyncNote::Reading(read));
            cx.notify();
        })
        .ok();
        super::lookup::pause(cx, self.pace).await;
        let account = self.account.clone();
        let fetched = cx.background_spawn(async move { account.read(&url) }).await;
        let fetched = fetched.map_err(|error| match error {
            FetchError::Status { code: 300..=399 | 401, .. } => SyncNote::Expired,
            FetchError::Status { code: 403 | 429, .. } => SyncNote::Refused,
            FetchError::Status { code, .. } => SyncNote::Unreadable(code),
            FetchError::Network(error) => SyncNote::Failed(error),
        })?;
        Ok(String::from_utf8_lossy(&fetched.bytes).into_owned())
    }
}

async fn write<T: Send + 'static>(
    this: &WeakEntity<LibraryStore>,
    cx: &mut AsyncApp,
    epoch: u64,
    change: impl FnOnce(&mut Library) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, Option<SyncNote>> {
    let written = this.update(cx, |this, cx| this.change_unless_restored(epoch, change, cx)).map_err(|_| None)?;
    written.await.ok_or(None)
}

async fn sync(
    this: &WeakEntity<LibraryStore>,
    cx: &mut AsyncApp,
    reader: &mut Reader,
    epoch: u64,
) -> Result<SyncNote, Option<SyncNote>> {
    if !this.read_with(cx, |this, _| this.sync.signed_in).unwrap_or_default() {
        let account = reader.account.clone();
        if !cx.background_spawn(async move { account.sign_in() }).await.map_err(SyncNote::Failed)? {
            return Err(None);
        }
        this.update(cx, |this, cx| {
            this.sync.signed_in = true;
            cx.notify();
        })
        .ok();
    }
    let mut purchases: Vec<Purchase> = Vec::new();
    for list in LISTS {
        for page in 1.. {
            let url = format!("{}{list}?page={page}", booth::ACCOUNTS);
            let html = reader.page(this, cx, url.clone()).await?;
            let found = booth::parse_purchases(&html, &url);
            let last = found.is_empty() || !booth::has_page(&html, page + 1);
            purchases.extend(found);
            if last {
                break;
            }
        }
    }
    let products = purchases.iter().map(|purchase| purchase.id).collect::<HashSet<_>>().len();
    if products == 0 {
        return Ok(SyncNote::Done { products, matched: 0 });
    }
    let matched = write(this, cx, epoch, move |library| library.set_purchases(&purchases)).await?;
    let note = SyncNote::Done { products, matched: matched.len() };
    this.update(cx, |this, cx| {
        this.find_missing(cx);
        this.look_up_first(matched, cx);
    })
    .ok();
    let read = read_orders(this, cx, reader, epoch).await;
    write(this, cx, epoch, |library| library.reload_purchases()).await?;
    read?;
    Ok(note)
}

async fn read_orders(
    this: &WeakEntity<LibraryStore>,
    cx: &mut AsyncApp,
    reader: &mut Reader,
    epoch: u64,
) -> Result<(), Option<SyncNote>> {
    let mut orders: Vec<u64> = Vec::new();
    for page in 1.. {
        let html = reader.page(this, cx, format!("{}orders?page={page}", booth::ACCOUNTS)).await?;
        let listed = booth::parse_orders(&html);
        let unread = this.read_with(cx, |this, _| this.snapshot().map(|library| library.unread_orders(&listed)));
        let unread = unread.ok().flatten().ok_or(None)?;
        if unread.is_empty() || !booth::has_page(&html, page + 1) {
            orders.extend(unread);
            break;
        }
        orders.extend(unread);
    }
    orders.sort_unstable();
    for order in orders {
        let html = match reader.page(this, cx, booth::order_url(order)).await {
            Err(SyncNote::Unreadable(_)) => continue,
            page => page?,
        };
        write(this, cx, epoch, move |library| library.save_order(order, &booth::parse_order_products(&html))).await?;
    }
    Ok(())
}
