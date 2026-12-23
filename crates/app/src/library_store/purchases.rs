use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::*;
use snowcase_booth::{self as booth, FetchError, Fetched, Purchase};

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
    Failed(String),
}

#[derive(Default)]
pub(super) struct PurchaseSync {
    pub(super) signed_in: bool,
    busy: bool,
    note: Option<SyncNote>,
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
            let note = async {
                if !this.read_with(cx, |this, _| this.sync.signed_in).unwrap_or_default() {
                    let account = account.clone();
                    if !cx.background_spawn(async move { account.sign_in() }).await.map_err(SyncNote::Failed)? {
                        return Ok(None);
                    }
                    this.update(cx, |this, cx| {
                        this.sync.signed_in = true;
                        cx.notify();
                    })
                    .ok();
                }
                let mut purchases: Vec<Purchase> = Vec::new();
                let mut read = 0;
                for list in LISTS {
                    for page in 1.. {
                        read += 1;
                        this.update(cx, |this, cx| {
                            this.sync.note = Some(SyncNote::Reading(read));
                            cx.notify();
                        })
                        .ok();
                        super::lookup::pause(cx, access.start).await;
                        let (account, url) = (account.clone(), format!("{}{list}?page={page}", booth::ACCOUNTS));
                        let fetched = cx.background_spawn(async move { account.read(&url) }).await.map_err(|error| match error {
                            FetchError::Status { code: 300..=399 | 401, .. } => SyncNote::Expired,
                            FetchError::Status { code: 403 | 429, .. } => SyncNote::Refused,
                            other => SyncNote::Failed(other.to_string()),
                        })?;
                        let html = String::from_utf8_lossy(&fetched.bytes);
                        let found = booth::parse_purchases(&html);
                        let last = found.is_empty() || !booth::has_page(&html, page + 1);
                        purchases.extend(found);
                        if last {
                            break;
                        }
                    }
                }
                let products = purchases.iter().map(|purchase| purchase.id).collect::<HashSet<_>>().len();
                if products == 0 {
                    return Ok(Some(SyncNote::Done { products, matched: 0 }));
                }
                let written = this
                    .update(cx, |this, cx| {
                        this.change_unless_restored(epoch, move |library| library.set_purchases(&purchases), cx)
                    })
                    .map_err(|error| SyncNote::Failed(error.to_string()))?;
                let Some(matched) = written.await else {
                    return Ok(None);
                };
                let note = SyncNote::Done { products, matched: matched.len() };
                this.update(cx, |this, cx| this.look_up_first(matched, cx)).ok();
                Ok(Some(note))
            }
            .await;
            this.update(cx, |this, cx| {
                this.sync.busy = false;
                this.sync.note = note.unwrap_or_else(Some);
                if this.sync.note == Some(SyncNote::Expired) {
                    this.sync.signed_in = false;
                    account.sign_out();
                }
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
        self.change(cx, |library| library.set_purchases(&[])).detach();
        cx.notify();
    }
}
