use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui_kit::*;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use snowcase_core::unity::forget_unpacked_packages;
use snowcase_core::RootId;
use snowcase_core::library::{changed_root, comparable};

use super::LibraryStore;
use crate::platform::drives::is_internal;

const TICK: Duration = Duration::from_secs(1);
pub(super) const QUIET: Duration = Duration::from_secs(3);
pub(super) const LONGEST: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Heard {
    roots: Vec<(RootId, String)>,
    projects: Vec<String>,
    changed: HashSet<RootId>,
    broken: bool,
}

impl Heard {
    fn take_in(&mut self, event: notify::Result<notify::Event>) {
        match event {
            Ok(event) if !event.need_rescan() => self.paths(&event.paths),
            Ok(_) => self.changed.extend(self.roots.iter().map(|(root, _)| *root)),
            Err(_) => {
                self.broken = true;
                self.changed.extend(self.roots.iter().map(|(root, _)| *root));
            }
        }
    }

    fn paths(&mut self, paths: &[PathBuf]) {
        self.changed.extend(paths.iter().filter_map(|path| changed_root(path, &self.roots, &self.projects)));
    }
}

#[derive(Default)]
pub(super) struct Watching {
    watcher: Option<RecommendedWatcher>,
    watched: HashMap<RootId, PathBuf>,
    heard: Arc<Mutex<Heard>>,
    waiting: HashMap<RootId, (Instant, Instant)>,
    ticking: Option<Task<()>>,
    _events: Option<Task<()>>,
}

impl LibraryStore {
    pub fn start_watching(&mut self, cx: &mut Context<Self>) {
        cx.background_spawn(async { forget_unpacked_packages() }).detach();
        let (sender, mut events) = mpsc::unbounded();
        let heard = self.watching.heard.clone();
        let watcher = notify::recommended_watcher(move |event| {
            let mut heard = heard.lock().unwrap_or_else(PoisonError::into_inner);
            let before = heard.changed.len();
            heard.take_in(event);
            if before == 0 && !heard.changed.is_empty() {
                sender.unbounded_send(()).ok();
            }
        });
        self.watching.watcher = watcher.ok();
        self.watching._events = Some(cx.spawn(async move |this, cx| {
            while events.next().await.is_some() {
                if this.update(cx, |this, cx| this.disk_changed(cx)).is_err() {
                    return;
                }
            }
        }));
    }

    #[cfg(test)]
    pub(super) fn hear(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.tell_watcher();
        self.watching.heard.lock().unwrap().paths(&[path.to_path_buf()]);
        self.disk_changed(cx);
    }

    fn tell_watcher(&self) {
        let mut heard = self.watching.heard.lock().unwrap_or_else(PoisonError::into_inner);
        let roots = self.snapshot().map(|library| library.root_paths()).unwrap_or_default();
        heard.roots = roots.into_iter().map(|(root, path)| (root, comparable(&path.to_string_lossy()))).collect();
        heard.projects = self.scanning.unity_projects.iter().map(|path| comparable(path)).collect();
    }

    fn disk_changed(&mut self, cx: &mut Context<Self>) {
        self.note_changes(cx.background_executor().now());
        if self.watching.ticking.is_some() || self.watching.waiting.is_empty() {
            return;
        }
        self.watching.ticking = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if !this.update(cx, |this, cx| this.scan_when_quiet(cx)).unwrap_or_default() {
                    return;
                }
            }
        }));
    }

    fn note_changes(&mut self, now: Instant) {
        let mut heard = self.watching.heard.lock().unwrap_or_else(PoisonError::into_inner);
        if std::mem::take(&mut heard.broken) {
            for (_, path) in self.watching.watched.drain() {
                if let Some(watcher) = &mut self.watching.watcher {
                    watcher.unwatch(&path).ok();
                }
            }
        }
        for root in heard.changed.drain() {
            self.watching.waiting.entry(root).or_insert((now, now)).1 = now;
        }
    }

    fn scan_when_quiet(&mut self, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        self.note_changes(now);
        if self.scanning.running {
            return true;
        }
        let due: HashSet<RootId> = self
            .watching
            .waiting
            .iter()
            .filter(|(_, (first, last))| now - *last >= QUIET || now - *first >= LONGEST)
            .map(|(root, _)| *root)
            .collect();
        self.watching.waiting.retain(|root, _| !due.contains(root));
        if !due.is_empty() {
            self.scan_some(None, Some(due), cx);
        }
        let more = !self.watching.waiting.is_empty();
        if !more {
            self.watching.ticking.take().map(Task::detach);
        }
        more
    }

    pub(super) fn watch_roots(&mut self, online: Vec<(RootId, PathBuf)>, afresh: bool, cx: &mut Context<Self>) -> Task<()> {
        if self.watching.watcher.is_none() {
            return Task::ready(());
        }
        let checked =
            cx.background_spawn(async move { online.into_iter().filter(|(_, path)| is_internal(path)).collect::<Vec<_>>() });
        cx.spawn(async move |this, cx| {
            let wanted = checked.await;
            this.update(cx, |this, _| {
                this.tell_watcher();
                let known: HashMap<RootId, PathBuf> =
                    this.snapshot().map(|library| library.root_paths().into_iter().collect()).unwrap_or_default();
                let watching = &mut this.watching;
                let Some(watcher) = &mut watching.watcher else {
                    return;
                };
                watching.watched.retain(|root, path| {
                    let keep = !afresh && known.get(root) == Some(path);
                    if !keep {
                        watcher.unwatch(path).ok();
                    }
                    keep
                });
                for (root, path) in wanted {
                    if !watching.watched.contains_key(&root) && watcher.watch(&path, RecursiveMode::Recursive).is_ok() {
                        watching.watched.insert(root, path);
                    }
                }
            })
            .ok();
        })
    }

    pub(super) fn watch_new_roots(&mut self, cx: &mut Context<Self>) {
        let roots = self.snapshot().map(|library| library.root_paths()).unwrap_or_default();
        let new: Vec<_> =
            roots.into_iter().filter(|(root, _)| !self.is_offline(*root) && !self.watching.watched.contains_key(root)).collect();
        let ids: Vec<RootId> = new.iter().map(|(root, _)| *root).collect();
        let watched = self.watch_roots(new, false, cx);
        cx.spawn(async move |this, cx| {
            watched.await;
            this.update(cx, |this, cx| {
                let started = ids.into_iter().filter(|root| this.watching.watched.contains_key(root)).collect::<Vec<_>>();
                this.watching.heard.lock().unwrap_or_else(PoisonError::into_inner).changed.extend(started);
                this.disk_changed(cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use snowcase_core::RootId;

    use super::Heard;

    #[test]
    fn a_flood_of_events_is_heard_as_one_change_per_folder() {
        let mut heard = Heard { roots: vec![(RootId(1), "d:/booth".into()), (RootId(2), "d:/other".into())], ..Heard::default() };
        for n in 0..50_000 {
            heard.paths(&[PathBuf::from(format!("D:\\BOOTH\\Coat\\{n}.png"))]);
        }
        assert_eq!(heard.changed, HashSet::from([RootId(1)]));
        heard.take_in(Err(notify::Error::generic("the folder is gone")));
        assert!(heard.broken && heard.changed.len() == 2);
    }
}
