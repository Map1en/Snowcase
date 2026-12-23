use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::*;
use snowcase_core::ItemId;
use snowcase_core::ingest::scan::readable;
use snowcase_core::library::{CheckedCopies, check_copies, remove_empty_folders};
use snowcase_core::snapshot::Snapshot;

use super::LibraryStore;
use crate::utils::recycle::Recycle;

const LONGEST_PATH: usize = 259;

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
    pub fn set_recycle(&mut self, recycle: Option<Recycle>) {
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
                let (removed, kept) = cx.background_spawn(async move { clean(&library, id, &recycle, &stop) }).await;
                let shown = this.update(cx, |this, cx| {
                    this.cleaning.done += 1;
                    this.cleaning.removed += removed;
                    this.cleaning.kept.extend(kept);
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

fn clean(library: &Snapshot, id: ItemId, recycle: &Recycle, stop: &AtomicBool) -> (usize, Vec<String>) {
    let CheckedCopies { same, mut kept } = check_copies(&library.copies_from_zips(id), stop);
    if stop.load(Ordering::Relaxed) {
        return (0, Vec::new());
    }
    let (same, long): (Vec<_>, Vec<_>) = same.into_iter().partition(|path| path.to_string_lossy().encode_utf16().count() <= LONGEST_PATH);
    if let Err(error) = recycle(&same) {
        kept.push(error);
    }
    let roots: Vec<_> = library.root_paths().into_iter().map(|(_, root)| root).filter(|root| readable(root)).collect();
    let is_gone = |path: &PathBuf| {
        let missing = path.symlink_metadata().is_err_and(|error| error.kind() == ErrorKind::NotFound);
        missing && roots.iter().any(|root| path.starts_with(root))
    };
    let (gone, left): (Vec<_>, Vec<_>) = same.into_iter().partition(is_gone);
    kept.extend(left.iter().chain(&long).map(|path| path.display().to_string()));
    remove_empty_folders(&roots, &gone);
    (gone.len(), kept)
}
