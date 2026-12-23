use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui_kit::*;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use snowcase_core::ingest::project::forget_unpacked_packages;
use snowcase_core::RootId;
use snowcase_core::library::{below, comparable};

use super::LibraryStore;

const TICK: Duration = Duration::from_secs(1);
pub(super) const QUIET: Duration = Duration::from_secs(3);
pub(super) const LONGEST: Duration = Duration::from_secs(300);
const UNFINISHED: [&str; 5] = [".crdownload", ".part", ".tmp", ".partial", ".download"];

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
        for path in paths {
            let path = comparable(&path.to_string_lossy());
            let root = self.roots.iter().find(|(_, root)| path == *root || below(&path, root).is_some());
            if let Some((root, _)) = root.filter(|(root, _)| !self.changed.contains(root))
                && matters(&path, &self.projects)
            {
                self.changed.insert(*root);
            }
        }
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

fn matters(path: &str, projects: &[String]) -> bool {
    let unfinished = UNFINISHED.iter().any(|ending| path.ends_with(ending));
    !unfinished && !projects.iter().any(|project| path == project || below(path, project).is_some())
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
    pub(super) fn hear(&mut self, path: &Path, cx: &mut Context<Self>) {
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

#[cfg(windows)]
fn is_internal(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BusType1394, BusTypeSd, BusTypeUsb, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
    };

    const FIXED: u32 = 3;
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    let Some(Component::Prefix(prefix)) = real.components().next() else {
        return false;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => char::from(letter),
        _ => return false,
    };
    let wide = |text: String| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (root, volume) = (wide(format!("{letter}:\\")), wide(format!("\\\\.\\{letter}:")));
    // SAFETY: both strings are NUL-terminated and outlive the calls.
    let handle = unsafe {
        if GetDriveTypeW(root.as_ptr()) != FIXED {
            return false;
        }
        CreateFileW(volume.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
    };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut descriptor = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut returned = 0;
    // SAFETY: the handle is open, both buffers are live and their exact sizes are passed.
    let answered = unsafe {
        let answered = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            (&raw mut descriptor).cast(),
            size_of_val(&descriptor) as u32,
            &mut returned,
            std::ptr::null_mut(),
        );
        CloseHandle(handle);
        answered
    };
    answered != 0 && ![BusTypeUsb, BusTypeSd, BusType1394].contains(&descriptor.BusType)
}

#[cfg(not(windows))]
fn is_internal(_: &Path) -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    use snowcase_core::RootId;

    use super::{Heard, is_internal, matters};

    #[test]
    fn unfinished_downloads_and_unity_projects_do_not_matter() {
        let projects = ["d:/booth/my world".to_owned()];
        for (path, expected) in [
            ("d:/booth/coat.zip", true),
            ("d:/booth/coat.zip.crdownload", false),
            ("d:/booth/my world/library/x.bin", false),
            ("d:/booth/my world 2/coat.zip", true),
        ] {
            assert_eq!(matters(path, &projects), expected, "{path}");
        }
    }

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

    #[test]
    fn a_network_share_is_never_watched() {
        assert!(!is_internal(Path::new(r"\\server\share\BOOTH")));
        assert!(!is_internal(Path::new("BOOTH")));
    }
}
