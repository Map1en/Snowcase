use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::*;
use snowcase_core::library::{ItemMove, MoveLog, Moved};
use snowcase_core::RootId;

use super::LibraryStore;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tidying {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub finished: bool,
    pub failed: Vec<String>,
    pub last: Option<MoveLog>,
}

impl LibraryStore {
    pub fn tidying(&self) -> &Tidying {
        &self.tidying
    }

    pub fn can_tidy(&self) -> bool {
        !self.scanning.running && !self.restoring && !self.tidying.running
    }

    pub fn find_last_moves(&mut self, cx: &mut Context<Self>) {
        let found = self.change(cx, |library| Ok(library.last_moves()));
        cx.spawn(async move |this, cx| {
            let last = found.await.flatten();
            this.update(cx, |this, cx| {
                this.tidying.last = last;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn note_failure(&mut self) {
        let error = self.error.as_ref().map(ToString::to_string);
        self.tidying.failed.push(error.unwrap_or_else(|| "the library could not be written".to_owned()));
    }

    pub(super) fn hold_scans(&mut self, cx: &mut Context<Self>) {
        self.scanning.running = true;
        self.scanning.everything = true;
        if self.background.progress.running {
            self.cancel_background(cx);
        }
        cx.notify();
    }

    pub(super) fn release_scans(&mut self, cx: &mut Context<Self>) {
        self.scanning.running = false;
        let next = (!self.scanning.waiting.is_empty()).then(|| self.scanning.waiting.remove(0));
        self.scan(next, cx);
        self.scanning.again = !self.scanning.waiting.is_empty();
    }

    fn finish_tidying(&mut self, cx: &mut Context<Self>) {
        self.tidying.running = false;
        self.tidying.finished = true;
        self.release_scans(cx);
        self.find_last_moves(cx);
    }

    pub fn tidy(&mut self, root: RootId, moves: Vec<ItemMove>, cx: &mut Context<Self>) {
        if !self.can_tidy() || moves.is_empty() || self.is_offline(root) {
            return;
        }
        self.tidying = Tidying { running: true, total: moves.len(), ..Tidying::default() };
        self.hold_scans(cx);
        let epoch = self.epoch;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX));
        let planned = moves.clone();
        let logged = self.change(cx, move |library| Ok(library.log_moves(root, &planned, now)?));
        cx.spawn(async move |this, cx| {
            if logged.await.is_none() {
                this.update(cx, |this, _| this.note_failure()).ok();
            } else {
                let mut moved = Vec::new();
                for item in moves {
                    let write = this.update(cx, |this, cx| {
                        let item = item.clone();
                        this.change_unless_restored(epoch, move |library| library.tidy(root, &item), cx)
                    });
                    let Ok(write) = write else {
                        return;
                    };
                    let Some(outcome) = write.await else {
                        this.update(cx, |this, _| this.note_failure()).ok();
                        break;
                    };
                    this.update(cx, |this, cx| {
                        this.tidying.done += 1;
                        match outcome {
                            Moved::Done => moved.push(item),
                            Moved::Failed { error, left } => {
                                this.tidying.failed.push(error);
                                for file in &left {
                                    this.tidying.failed.push(format!("{} -> {}", file.from, file.to));
                                }
                                if !left.is_empty() {
                                    moved.push(ItemMove { files: left, ..item });
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                }
                let kept = this.update(cx, |this, cx| {
                    this.change_unless_restored(epoch, move |library| Ok(library.log_moves(root, &moved, now)?), cx)
                });
                if let Ok(kept) = kept {
                    kept.await;
                }
            }
            this.update(cx, |this, cx| this.finish_tidying(cx)).ok();
        })
        .detach();
    }

    pub fn forget_moves(&mut self, cx: &mut Context<Self>) {
        if let Some(log) = self.tidying.last.take() {
            self.change(cx, move |library| Ok(library.forget_moves(log.at_ms)?)).detach();
            self.find_last_moves(cx);
        }
    }

    pub fn untidy(&mut self, cx: &mut Context<Self>) {
        let Some(log) = self.tidying.last.clone().filter(|_| self.can_tidy()) else {
            return;
        };
        self.tidying = Tidying { running: true, total: log.items, ..Tidying::default() };
        self.hold_scans(cx);
        let done = log.items;
        let back = self.change(cx, move |library| library.untidy(&log));
        cx.spawn(async move |this, cx| {
            let failed = back.await;
            this.update(cx, |this, cx| {
                this.tidying.done = done;
                match failed {
                    Some(failed) => this.tidying.failed = failed,
                    None => this.note_failure(),
                }
                this.finish_tidying(cx);
            })
            .ok();
        })
        .detach();
    }
}
