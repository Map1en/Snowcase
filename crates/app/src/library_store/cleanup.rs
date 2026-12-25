use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::*;
use snowcase_core::ItemId;
use snowcase_core::library::clean_copies;

use super::LibraryStore;
use crate::platform::recycle::can_recycle;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CleaningPhase {
    #[default]
    Idle,
    Waiting(Vec<ItemId>),
    Running,
    Finished,
}

#[derive(Debug, Clone, Default)]
pub struct Cleaning {
    pub phase: CleaningPhase,
    pub done: usize,
    pub total: usize,
    pub removed: usize,
    pub kept: Vec<String>,
    stop: Arc<AtomicBool>,
}

impl Cleaning {
    pub(super) fn take_waiting(&mut self) -> Option<Vec<ItemId>> {
        let CleaningPhase::Waiting(items) = &mut self.phase else {
            return None;
        };
        let items = std::mem::take(items);
        self.phase = CleaningPhase::Idle;
        Some(items)
    }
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
        let Some(items) = self.cleaning.take_waiting() else {
            return false;
        };
        self.clean_copies(items, cx);
        true
    }

    pub fn clean_copies(&mut self, items: Vec<ItemId>, cx: &mut Context<Self>) {
        if items.is_empty() || self.recycle.is_none() || self.restoring || self.cleaning.phase == CleaningPhase::Running || self.tidying.running {
            return;
        }
        if self.scanning.running {
            self.cleaning = Cleaning { phase: CleaningPhase::Waiting(items), ..Cleaning::default() };
            cx.notify();
            return;
        }
        self.cleaning = Cleaning { phase: CleaningPhase::Running, total: items.len(), ..Cleaning::default() };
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
                this.cleaning.phase = CleaningPhase::Finished;
                this.release_scans(cx);
            })
            .ok();
        })
        .detach();
    }
}
