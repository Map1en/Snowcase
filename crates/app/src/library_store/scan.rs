use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::*;
use snowcase_core::{FileInfo, RootId};
use snowcase_core::library::{ImportPlan, check_loose, comparable, plan_import};
use snowcase_core::snapshot::Snapshot;

use super::LibraryStore;
use crate::platform::code_page::system_code_page;

#[derive(Default)]
pub(super) struct Scanning {
    pub(super) running: bool,
    everything: bool,
    last: Option<Instant>,
    unsupported: Vec<String>,
    pub(super) unity_projects: Vec<String>,
    offline: Vec<(RootId, PathBuf)>,
    again: bool,
    waiting: Vec<PathBuf>,
}

impl LibraryStore {
    pub fn is_scanning(&self) -> bool {
        self.scanning.running
    }

    pub fn is_scanning_everything(&self) -> bool {
        self.scanning.running && self.scanning.everything
    }

    pub fn last_scan(&self) -> Option<Instant> {
        self.scanning.last
    }

    pub fn unsupported(&self) -> &[String] {
        &self.scanning.unsupported
    }

    pub fn is_unsupported(&self, path: &str) -> bool {
        let path = comparable(path);
        self.scanning.unsupported.iter().any(|known| comparable(known) == path)
    }

    pub fn is_offline(&self, root: RootId) -> bool {
        self.scanning.offline.iter().any(|(id, _)| *id == root)
    }

    pub(super) fn is_below_offline(&self, path: &Path) -> bool {
        self.scanning.offline.iter().any(|(_, root)| path.starts_with(root))
    }

    pub fn scan(&mut self, new_root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.scan_some(new_root, None, cx);
    }

    pub(super) fn scan_some(&mut self, new_root: Option<PathBuf>, only: Option<HashSet<RootId>>, cx: &mut Context<Self>) {
        let has_roots = self.snapshot().is_some_and(|library| !library.roots().is_empty());
        if self.scanning.running {
            self.scanning.again = true;
            self.scanning.waiting.extend(new_root);
            return;
        }
        let everything = only.is_none();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX));
        self.change(cx, move |library| library.back_up_if_due(now)).detach();
        self.check_loose(cx);
        if new_root.is_none() && !has_roots {
            return;
        }
        self.scanning.running = true;
        self.scanning.everything = everything;
        cx.notify();
        let planned = self.change(cx, move |library| Ok(library.plan_scan(only.as_ref(), new_root)));
        cx.spawn(async move |this, cx| {
            let mut report = None;
            let mut checked: Vec<PathBuf> = Vec::new();
            if let Some(mut plan) = planned.await {
                let asked = plan.asked();
                let (plan, offline) = cx
                    .background_spawn(async move {
                        let offline = plan.leave_offline();
                        (plan, offline)
                    })
                    .await;
                checked = plan.roots();
                let watched = this.update(cx, |this, cx| {
                    this.scanning.offline.retain(|(root, _)| !everything && !asked.contains(root));
                    this.scanning.offline.extend(offline);
                    cx.notify();
                    let known = this.snapshot().map(|library| library.root_paths()).unwrap_or_default();
                    let online = known.into_iter().filter(|(_, path)| checked.contains(path)).collect();
                    this.watch_roots(online, everything, cx)
                });
                if let Ok(watched) = watched {
                    watched.await;
                }
                let read = cx.background_spawn(async move { plan.read(system_code_page()) }).await;
                let applied = this.update(cx, |this, cx| this.change(cx, move |library| library.apply_scans(read)));
                if let Ok(applied) = applied {
                    report = applied.await;
                }
            }
            this.update(cx, |this, cx| {
                this.scanning.running = false;
                if everything {
                    this.scanning.last = Some(cx.background_executor().now());
                }
                if let Some(report) = report {
                    let kept = |path: &String| !everything && !checked.iter().any(|root| Path::new(path).starts_with(root));
                    this.scanning.unsupported.retain(kept);
                    this.scanning.unsupported.extend(report.unsupported);
                    this.scanning.unity_projects.retain(kept);
                    this.scanning.unity_projects.extend(report.unity_projects);
                }
                this.watch_new_roots(cx);
                cx.notify();
                if std::mem::take(&mut this.scanning.again) {
                    this.release_scans(cx);
                    return;
                }
                if this.start_queued_cleaning(cx) {
                    return;
                }
                this.start_background(cx);
                this.start_lookup(cx);
            })
            .ok();
        })
        .detach();
    }

    fn check_loose(&mut self, cx: &mut Context<Self>) {
        let loose = self.snapshot().map(Snapshot::loose_files).unwrap_or_default();
        if loose.is_empty() {
            return;
        }
        let epoch = self.epoch;
        let checked = cx.background_spawn(async move { check_loose(loose) });
        cx.spawn(async move |this, cx| {
            let checked = checked.await;
            if !checked.is_empty() {
                this.update(cx, |this, cx| {
                    this.change_unless_restored(epoch, move |library| library.mark_loose(&checked), cx).detach();
                })
                .ok();
            }
        })
        .detach();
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

    pub fn plan_import(&self, paths: Vec<PathBuf>) -> ImportPlan {
        plan_import(self.snapshot().map(Snapshot::root_paths).unwrap_or_default(), paths)
    }

    pub fn import(&mut self, files: Vec<FileInfo>, cx: &mut Context<Self>) {
        self.change(cx, move |library| library.import(files)).detach();
        self.start_background(cx);
    }
}
