use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;
use snowcase_booth::Purchase;
use snowcase_core::{StoreError, Web};
use snowcase_core::library::Library;
use snowcase_core::purchases::{AccountReader, SyncError};

use super::LibraryStore;
use super::web::Online;
use crate::platform::account::Account;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncNote {
    Reading(usize),
    Done { products: usize, matched: usize },
    Stopped(SyncError),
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
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let note = sync(&this, cx, account.clone(), access.start, epoch).await;
            this.update(cx, |this, cx| {
                this.sync.busy = false;
                this.sync.note = note.map_or_else(|stopped| stopped.map(SyncNote::Stopped), Some);
                if this.sync.note == Some(SyncNote::Stopped(SyncError::Expired)) {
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

async fn write<T: Send + 'static>(
    this: &WeakEntity<LibraryStore>,
    cx: &mut AsyncApp,
    epoch: u64,
    change: impl FnOnce(&mut Library) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, Option<SyncError>> {
    let written = this.update(cx, |this, cx| this.change_unless_restored(epoch, change, cx)).map_err(|_| None)?;
    written.await.ok_or(None)
}

async fn sync(
    this: &WeakEntity<LibraryStore>,
    cx: &mut AsyncApp,
    account: Arc<dyn Account>,
    pace: Duration,
    epoch: u64,
) -> Result<SyncNote, Option<SyncError>> {
    if !this.read_with(cx, |this, _| this.sync.signed_in).unwrap_or_default() {
        let account = account.clone();
        if !cx.background_spawn(async move { account.sign_in() }).await.map_err(SyncError::Failed)? {
            return Err(None);
        }
        this.update(cx, |this, cx| {
            this.sync.signed_in = true;
            cx.notify();
        })
        .ok();
    }
    let web = Online { fetch: Arc::new(move |url, _| account.read(url)), executor: cx.background_executor().clone() };
    let mut shown = cx.clone();
    let mut reader = AccountReader::new(web, pace, move |page| {
        this.update(&mut shown, |this, cx| {
            this.sync.note = Some(SyncNote::Reading(page));
            cx.notify();
        })
        .ok();
    });
    let purchases = reader.purchases().await?;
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
    let read = read_orders(this, cx, &mut reader, epoch).await;
    write(this, cx, epoch, |library| library.reload_purchases()).await?;
    read?;
    Ok(note)
}

async fn read_orders(
    this: &WeakEntity<LibraryStore>,
    cx: &mut AsyncApp,
    reader: &mut AccountReader<impl Web, impl FnMut(usize)>,
    epoch: u64,
) -> Result<(), Option<SyncError>> {
    let library = this.read_with(cx, |this, _| this.shared_snapshot()).ok().flatten().ok_or(None)?;
    let orders = reader.new_orders(&library).await?;
    drop(library);
    for order in orders {
        if let Some(products) = reader.order_products(order).await? {
            write(this, cx, epoch, move |library| library.save_order(order, &products)).await?;
        }
    }
    Ok(())
}
