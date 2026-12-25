use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::*;
use snowcase_core::ItemId;
use snowcase_core::library::clean_copies;

use super::LibraryStore;
use crate::platform::recycle::can_recycle;

#[derive(Debug, Clone, Default)]
pub struct Cleaning {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub finished: bool,
    pub removed: usize,
    pub kept: Vec<String>,
    pub queued: Vec<ItemId>,
    stop: Arc<AtomicBool>,
}

impl LibraryStore {
    #[cfg(test)]
    pub fn set_recycle(&mut self, recycle: Option<crate::platform::recycle::Recycle>) {
        self.recycle = recycle;
    }

    pub fn can_recycle(&self) -> bool {
        self.recycle.is_some()
    }

    pub fn cleaning(&self) -> &Cleaning {
        &self.cleaning
    }

    pub fn stop_cleaning(&mut self) {
        self.cleaning.stop.store(true, Ordering::Relaxed);
    }

    pub(super) fn start_queued_cleaning(&mut self, cx: &mut Context<Self>) -> bool {
        let items = std::mem::take(&mut self.cleaning.queued);
        let queued = !items.is_empty();
        if queued {
            self.clean_copies(items, cx);
        }
        queued
    }

    pub fn clean_copies(&mut self, items: Vec<ItemId>, cx: &mut Context<Self>) {
        if items.is_empty() || self.recycle.is_none() || self.restoring || self.cleaning.running || self.tidying.running {
            return;
        }
        if self.scanning.running {
            self.cleaning = Cleaning { queued: items, ..Cleaning::default() };
            cx.notify();
            return;
        }
        self.cleaning = Cleaning { running: true, total: items.len(), ..Cleaning::default() };
        let epoch = self.epoch;
        self.hold_scans(cx);
        cx.spawn(async move |this, cx| {
            for id in items {
                let now = this.update(cx, |this, _| {
                    let current = this.epoch == epoch && !this.restoring && !this.cleaning.stop.load(Ordering::Relaxed);
                    Some((this.snapshot.clone()?, this.recycle.clone()?, this.cleaning.stop.clone())).filter(|_| current)
                });
                let Ok(Some((library, recycle, stop))) = now else {
                    break;
                };
                let cleaned = cx.background_spawn(async move { clean_copies(&library, id, can_recycle, &*recycle, &stop) }).await;
                let shown = this.update(cx, |this, cx| {
                    this.cleaning.done += 1;
                    this.cleaning.removed += cleaned.removed;
                    this.cleaning.kept.extend(cleaned.kept);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                this.cleaning.running = false;
                this.cleaning.finished = true;
                this.release_scans(cx);
            })
            .ok();
        })
        .detach();
    }
}
