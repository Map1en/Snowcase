use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::RootId;
use snowcase_core::disk::{DiskEntry, join, list_dir};
use snowcase_core::snapshot::{DiskMark, DiskMarks};

use crate::i18n::tr;
use crate::library_view::grid::{GRID_PADDING, ROW_HEIGHT, centered};
use crate::library_view::nav::folder_name;
use crate::library_view::widgets::format_size;
use crate::library_view::*;

pub(crate) type DirKey = (RootId, String);

pub(crate) type Listing = Result<Vec<DiskEntry>, ()>;

pub(crate) struct DiskState {
    pub(super) open: Option<DirKey>,
    pub(super) listings: HashMap<DirKey, Listing>,
    pub(super) marks: Vec<DiskMarks>,
    loading: HashSet<DirKey>,
    scroll: VirtualListScrollHandle,
    selected: Option<usize>,
}

impl DiskState {
    pub(super) fn new() -> Self {
        Self {
            open: None,
            listings: HashMap::new(),
            marks: Vec::new(),
            loading: HashSet::new(),
            scroll: VirtualListScrollHandle::new(),
            selected: None,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn close(&mut self) {
        self.open = None;
    }
}

impl LibraryView {
    fn root_path(&self, root: RootId, cx: &App) -> Option<String> {
        let library = self.store.read(cx).snapshot()?;
        library.roots().into_iter().find(|(candidate, _)| candidate.id == root).map(|(root, _)| root.path.clone())
    }

    fn disk_folder(&self, cx: &App) -> Option<PathBuf> {
        let (root, dir) = self.disk.open.as_ref()?;
        Some(Path::new(&self.root_path(*root, cx)?).join(dir))
    }

    pub(crate) fn load_dir(&mut self, root: RootId, dir: String, cx: &mut Context<Self>) {
        let Some(base) = self.root_path(root, cx) else {
            return;
        };
        let key = (root, dir.clone());
        if !self.disk.loading.insert(key.clone()) {
            return;
        }
        let path: PathBuf = if dir.is_empty() { PathBuf::from(base) } else { Path::new(&base).join(&dir) };
        let listed = cx.background_spawn(async move { list_dir(&path).map_err(|_| ()) });
        cx.spawn(async move |this, cx| {
            let listing = listed.await;
            this.update(cx, |this, cx| {
                this.disk.loading.remove(&key);
                let shown = this.disk.open.as_ref() == Some(&key);
                this.disk.listings.insert(key, listing);
                if shown {
                    this.refresh_disk(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn open_disk(&mut self, root: RootId, dir: String, cx: &mut Context<Self>) {
        self.tags.close();
        self.disk.open = Some((root, dir));
        self.disk.selected = None;
        self.disk.scroll = VirtualListScrollHandle::new();
        self.reload_disk(cx);
        self.refresh_disk(cx);
        cx.notify();
    }

    pub(crate) fn set_disk_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.tags.close();
        if !on {
            self.disk.close();
            cx.notify();
            return;
        }
        if self.disk.is_open() {
            return;
        }
        let first = self
            .store
            .read(cx)
            .snapshot()
            .and_then(|library| library.roots().first().map(|(root, _)| root.id));
        match first {
            Some(root) => self.open_disk(root, String::new(), cx),
            None => {
                self.disk.open = Some((RootId(0), String::new()));
                cx.notify();
            }
        }
    }

    pub(crate) fn leave_removed_root(&mut self, cx: &mut Context<Self>) {
        if self.disk.open.as_ref().is_some_and(|(root, _)| self.root_path(*root, cx).is_none()) {
            self.disk.close();
            self.set_disk_mode(true, cx);
        }
    }

    pub(crate) fn reload_disk(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.disk.open.clone() {
            self.disk.listings.remove(&place);
            self.load_dir(place.0, place.1, cx);
        }
    }

    pub(crate) fn refresh_disk(&mut self, cx: &App) {
        self.disk.marks = match (&self.disk.open, self.store.read(cx).snapshot()) {
            (Some(place), Some(library)) => match self.disk.listings.get(place) {
                Some(Ok(entries)) => library.disk_marks(place.0, &place.1, entries),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
    }

    pub(crate) fn subdirs(&self, root: RootId, dir: &str) -> Option<Vec<String>> {
        match self.disk.listings.get(&(root, dir.to_owned()))? {
            Ok(entries) => Some(entries.iter().filter(|entry| entry.is_dir).map(|entry| entry.name.clone()).collect()),
            Err(()) => Some(Vec::new()),
        }
    }

    fn pick_disk_entry(&mut self, ix: usize, enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.disk.open.clone() else {
            return;
        };
        let Some(Ok(entries)) = self.disk.listings.get(&place) else {
            return;
        };
        let Some(entry) = entries.get(ix) else {
            return;
        };
        if enter && entry.is_dir {
            let dir = join(&place.1, &entry.name);
            self.open_disk(place.0, dir, cx);
            return;
        }
        self.disk.selected = Some(ix);
        let item = self.disk.marks.get(ix).and_then(|marks| marks.item);
        self.select(item, window, cx);
    }

    pub(crate) fn render_disk(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let Some(place) = &self.disk.open else {
            return div();
        };
        let (root, dir) = (place.0, &place.1);
        let Some(base) = self.root_path(root, cx) else {
            return v_flex().flex_1().min_w_0().h_full().child(centered("empty-state", tr!(cx, "empty.library"), muted));
        };
        let mut crumbs = h_flex()
            .id("disk-path")
            .gap_1()
            .items_center()
            .px(px(GRID_PADDING))
            .py_1p5()
            .border_b_1()
            .border_color(theme.border)
            .text_sm();
        let mut segments = vec![(folder_name(&base), String::new())];
        let mut walked = String::new();
        for part in dir.split('/').filter(|part| !part.is_empty()) {
            walked = join(&walked, part);
            segments.push((part.to_owned(), walked.clone()));
        }
        let last = segments.len() - 1;
        for (ix, (label, dir)) in segments.into_iter().enumerate() {
            if ix > 0 {
                crumbs = crumbs.child(div().text_color(muted).child("›"));
            }
            crumbs = crumbs.child(
                div()
                    .id(("crumb", ix))
                    .test_support()
                    .px_1()
                    .rounded_sm()
                    .when(ix == last, |this| this.font_semibold())
                    .when(ix != last, |this| {
                        this.cursor_pointer()
                            .text_color(muted)
                            .hover(|this| this.bg(theme.list_hover))
                            .on_click(cx.listener(move |this, _, _, cx| this.open_disk(root, dir.clone(), cx)))
                    })
                    .child(label),
            );
        }
        let body = match self.disk.listings.get(place) {
            None => div().flex_1().into_any_element(),
            Some(Err(())) => div().flex_1().child(centered("disk-unreadable", tr!(cx, "disk.unreadable"), muted)).into_any_element(),
            Some(Ok(entries)) if entries.is_empty() => div().flex_1().child(centered("disk-empty", tr!(cx, "disk.empty"), muted)).into_any_element(),
            Some(Ok(entries)) => {
                let sizes = Rc::new(vec![size(px(0.), px(ROW_HEIGHT)); entries.len()]);
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        v_virtual_list(cx.entity(), "disk-list", sizes, |this, range, _, cx| {
                            let Some(Ok(entries)) = this.disk.open.as_ref().and_then(|place| this.disk.listings.get(place)) else {
                                return Vec::new();
                            };
                            range
                                .filter_map(|ix| Some(this.render_disk_row(ix, entries.get(ix)?, cx)))
                                .collect()
                        })
                        .track_scroll(&self.disk.scroll)
                        .size_full(),
                    )
                    .child(Scrollbar::vertical(&self.disk.scroll))
                    .into_any_element()
            }
        };
        v_flex().flex_1().min_w_0().h_full().child(crumbs).child(body)
    }

    fn render_disk_row(&self, ix: usize, entry: &DiskEntry, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = self.disk.selected == Some(ix);
        let marks = self.disk.marks.get(ix);
        let icon = if entry.is_dir { IconName::Folder } else { IconName::File };
        let chips = marks.into_iter().flat_map(|marks| &marks.marks).enumerate().map(|(n, mark)| {
            let (text, color) = match mark {
                DiskMark::Version(version) => (format!("v{version}").into(), theme.muted_foreground),
                DiskMark::Newer(version) => (tr!(cx, "disk.newer", version = version), theme.muted_foreground),
                DiskMark::Extracted(name) => (tr!(cx, "disk.extracted", name = name), theme.info),
                DiskMark::Duplicate(count) => (tr!(cx, "disk.duplicate", count = count), theme.warning),
            };
            (n, text, color)
        });
        let store = self.store.read(cx);
        let unsupported = !store.unsupported().is_empty()
            && self.disk_folder(cx).is_some_and(|dir| store.is_unsupported(&dir.join(&entry.name).to_string_lossy()));
        let last = marks.map_or(0, |marks| marks.marks.len());
        let unsupported = unsupported.then(|| (last, tr!(cx, "disk.unsupported"), theme.danger));
        let chips = chips.chain(unsupported).map(|(n, text, color)| {
            div()
                .id(SharedString::from(format!("disk-mark-{ix}-{n}")))
                .test_support()
                .flex_shrink_0()
                .px_1p5()
                .rounded_md()
                .text_xs()
                .bg(color.opacity(0.14))
                .text_color(color)
                .child(text)
        });
        h_flex()
            .id(("disk-entry", ix))
            .test_support()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(GRID_PADDING))
            .gap_3()
            .items_center()
            .text_sm()
            .border_b_1()
            .border_color(theme.border.opacity(0.5))
            .cursor_pointer()
            .when(marks.is_some_and(DiskMarks::outdated), |this| this.text_color(theme.muted_foreground))
            .when(selected, |this| this.bg(theme.primary.opacity(0.08)))
            .when(!selected, |this| this.hover(|this| this.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.pick_disk_entry(ix, event.click_count() >= 2, window, cx);
            }))
            .child(Icon::new(icon).size(px(16.)).flex_shrink_0().text_color(theme.muted_foreground))
            .child(div().flex_1().min_w(px(160.)).truncate().child(entry.name.clone()))
            .child(h_flex().flex_shrink_0().max_w(px(420.)).gap_1().overflow_hidden().children(chips))
            .child(
                div()
                    .w(px(80.))
                    .flex_shrink_0()
                    .text_right()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if entry.is_dir { String::new() } else { format_size(entry.size as i64) }),
            )
            .into_any_element()
    }
}
