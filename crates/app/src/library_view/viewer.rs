use std::path::PathBuf;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::library::{Edit, NewPicture, prepare_picture};
use snowcase_core::snapshot::{ItemPicture, PictureSource, Snapshot};
use snowcase_core::{ImageOrigin, ItemId};

use crate::i18n::tr;
use crate::library_view::*;

pub(crate) struct Viewer {
    pub item: ItemId,
    pub ix: usize,
    pub shown: Option<ItemPicture>,
    pub busy: bool,
    pub unreadable: usize,
    pub error: Option<String>,
}

pub(crate) struct ViewerState {
    pub(super) open: Option<Viewer>,
    focus: FocusHandle,
}

impl ViewerState {
    pub(super) fn new(cx: &App) -> Self {
        Self { open: None, focus: cx.focus_handle() }
    }

    pub(super) fn close(&mut self) {
        self.open = None;
    }

    pub(super) fn refresh(&mut self, library: &Snapshot) {
        self.open = self.open.take().filter(|viewer| library.item(viewer.item).is_some());
    }
}

impl LibraryView {
    pub(crate) fn open_viewer(&mut self, item: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        let pictures = self.store.read(cx).snapshot().map(|library| library.pictures(item)).unwrap_or_default();
        let ix = pictures.iter().position(|picture| picture.cover).unwrap_or(0);
        let shown = pictures.into_iter().nth(ix);
        self.viewer.open = Some(Viewer { item, ix, shown, busy: false, unreadable: 0, error: None });
        self.viewer.focus.focus(window, cx);
        let known = self.store.read(cx).snapshot().is_none_or(|library| library.gallery_known(item));
        if known {
            self.load_shown_picture(cx);
        } else {
            let listed = self.store.update(cx, |store, cx| store.list_gallery(item, cx));
            self.wait_for_pictures(item, None, listed, cx);
        }
        cx.notify();
    }

    pub(crate) fn follow_viewer(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).snapshot();
        let Some((viewer, library)) = self.viewer.open.as_mut().zip(library) else {
            return;
        };
        let mut pictures = library.pictures(viewer.item);
        let kept = viewer.shown.as_ref().and_then(|shown| pictures.iter().position(|picture| picture.is_same(shown)));
        viewer.ix = kept.unwrap_or(viewer.ix.min(pictures.len().saturating_sub(1)));
        viewer.shown = (viewer.ix < pictures.len()).then(|| pictures.swap_remove(viewer.ix));
        self.load_shown_picture(cx);
        cx.notify();
    }

    fn wait_for_pictures(&mut self, item: ItemId, url: Option<String>, work: Task<Result<(), String>>, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.viewer.open {
            viewer.busy = true;
        }
        cx.spawn(async move |this, cx| {
            let done = work.await;
            this.update(cx, |this, cx| {
                if let Some(viewer) = this.viewer.open.as_mut().filter(|viewer| viewer.item == item) {
                    viewer.busy = false;
                    let still_shown = url.is_none() || viewer.shown.as_ref().and_then(|picture| picture.url()) == url.as_deref();
                    match done.err().filter(|_| still_shown) {
                        Some(error) => viewer.error = Some(error),
                        None => this.load_shown_picture(cx),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn shown_picture(&self) -> Option<(ItemId, ItemPicture)> {
        let viewer = self.viewer.open.as_ref()?;
        Some((viewer.item, viewer.shown.clone()?))
    }

    fn load_shown_picture(&mut self, cx: &mut Context<Self>) {
        let Some((item, picture)) = self.shown_picture().filter(|_| self.viewer.open.as_ref().is_some_and(|viewer| !viewer.busy && viewer.error.is_none())) else {
            return;
        };
        let (PictureSource::Store { url, missing: false }, None) = (picture.source, picture.path) else {
            return;
        };
        let fetched = self.store.update(cx, |store, cx| store.fetch_gallery_picture(item, url.clone(), cx));
        self.wait_for_pictures(item, Some(url), fetched, cx);
    }

    fn turn(&mut self, forward: bool, cx: &mut Context<Self>) {
        let library = self.store.read(cx).snapshot();
        let Some((viewer, library)) = self.viewer.open.as_mut().zip(library) else {
            return;
        };
        let mut pictures = library.pictures(viewer.item);
        let count = pictures.len();
        if count == 0 {
            return;
        }
        let ix = viewer.ix.min(count - 1);
        viewer.ix = if forward { (ix + 1) % count } else { (ix + count - 1) % count };
        viewer.shown = Some(pictures.swap_remove(viewer.ix));
        viewer.error = None;
        self.load_shown_picture(cx);
        cx.notify();
    }

    fn close_viewer(&mut self, cx: &mut Context<Self>) {
        self.viewer.close();
        cx.notify();
    }

    fn use_shown_picture(&mut self, as_cover: bool, cx: &mut Context<Self>) {
        let Some((item, ItemPicture { source, path: Some(path), .. })) = self.shown_picture() else {
            return;
        };
        let origin = match source {
            PictureSource::Kept { origin, .. } => origin,
            PictureSource::Store { .. } => ImageOrigin::Store,
            PictureSource::Found => ImageOrigin::User,
        };
        let epoch = self.store.read(cx).epoch();
        let read = cx.background_spawn(async move { read_picture(path) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| match read {
                Ok(picture) => {
                    let write = move |library: &mut Library| {
                        library.undoable(Edit::Picture, |library| match as_cover {
                            true => library.choose_cover(item, &picture, origin),
                            false => library.keep_picture(item, &picture.full, origin),
                        })
                    };
                    this.store.update(cx, |store, cx| store.change_unless_restored(epoch, write, cx)).detach();
                }
                Err(error) => {
                    if let Some(viewer) = &mut this.viewer.open {
                        viewer.error = Some(error);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn remove_shown_picture(&mut self, cx: &mut Context<Self>) {
        if let Some((item, ItemPicture { source: PictureSource::Kept { hash, .. }, .. })) = self.shown_picture() {
            self.edit(Edit::Picture, cx, move |library| library.remove_picture(item, &hash));
        }
    }

    fn pick_pictures(&mut self, item: ItemId, cx: &mut Context<Self>) {
        let epoch = self.store.read(cx).epoch();
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let read = cx.background_spawn(async move { paths.into_iter().map(read_picture).collect::<Vec<_>>() }).await;
            let (good, bad): (Vec<_>, Vec<_>) = read.into_iter().partition(Result::is_ok);
            let good: Vec<NewPicture> = good.into_iter().flatten().collect();
            this.update(cx, |this, cx| {
                if let Some(viewer) = this.viewer.open.as_mut().filter(|viewer| viewer.item == item) {
                    viewer.unreadable = bad.len();
                }
                if !good.is_empty() {
                    let write = move |library: &mut Library| library.undoable(Edit::Picture, |library| library.add_pictures(item, &good));
                    this.store.update(cx, |store, cx| store.change_unless_restored(epoch, write, cx)).detach();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn render_viewer(&self, viewer: &Viewer, library: &Snapshot, cx: &Context<Self>) -> impl IntoElement + use<> {
        let light = gpui_kit::white();
        let item = viewer.item;
        let pictures = library.pictures(item);
        let ix = viewer.ix.min(pictures.len().saturating_sub(1));
        let shown = viewer.shown.as_ref();
        let note = |text: SharedString| div().text_color(light.opacity(0.7)).child(text).into_any_element();
        let body = match shown {
            None if viewer.busy => note(tr!(cx, "picture.loading")),
            None => note(tr!(cx, "picture.none")),
            Some(ItemPicture { path: Some(path), .. }) => {
                let picture = img(path.clone()).w_full().flex_1().min_h_0().object_fit(ObjectFit::Contain);
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .image_cache(retain_all(SharedString::from(path.to_string_lossy().into_owned())))
                    .child(picture)
                    .into_any_element()
            }
            Some(ItemPicture { source: PictureSource::Store { missing: true, .. }, .. }) => note(tr!(cx, "picture.missing")),
            Some(_) if viewer.error.is_some() => note(tr!(cx, "picture.missing")),
            Some(_) => note(tr!(cx, "picture.loading")),
        };
        let from = shown.map(|picture| match &picture.source {
            PictureSource::Kept { origin: ImageOrigin::Store, .. } | PictureSource::Store { .. } => "BOOTH".into(),
            PictureSource::Kept { .. } => tr!(cx, "picture.yours"),
            PictureSource::Found => tr!(cx, "picture.found"),
        });
        let mut status: Vec<SharedString> = Vec::new();
        if !pictures.is_empty() {
            status.push(format!("{} / {}", ix + 1, pictures.len()).into());
        }
        status.extend(from);
        if shown.is_some_and(|picture| picture.cover) {
            status.push(tr!(cx, "picture.is_cover"));
        }
        if viewer.unreadable > 0 {
            status.push(tr!(cx, "picture.unreadable", count = viewer.unreadable));
        }
        status.extend(viewer.error.clone().map(SharedString::from));
        let usable = shown.is_some_and(|picture| picture.path.is_some());
        let kept = shown.is_some_and(|picture| matches!(picture.source, PictureSource::Kept { .. }));
        let from_store = shown.is_some_and(|picture| matches!(picture.source, PictureSource::Store { .. }));
        let is_cover = shown.is_some_and(|picture| picture.cover);
        let several = pictures.len() > 1;
        div()
            .id("viewer")
            .test_support()
            .track_focus(&self.viewer.focus)
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .bg(gpui_kit::black().opacity(0.88))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| match event.keystroke.key.as_str() {
                "escape" => this.close_viewer(cx),
                "left" => this.turn(false, cx),
                "right" => this.turn(true, cx),
                _ => {}
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_3()
                    .items_center()
                    .when(several, |this| {
                        this.child(
                            Button::new("picture-back")
                                .icon(IconName::ChevronLeft)
                                .on_click(cx.listener(|this, _, _, cx| this.turn(false, cx))),
                        )
                    })
                    .child(div().relative().flex_1().min_w_0().h_full().overflow_hidden().flex().items_center().justify_center().child(body))
                    .when(several, |this| {
                        this.child(
                            Button::new("picture-next")
                                .icon(IconName::ChevronRight)
                                .on_click(cx.listener(|this, _, _, cx| this.turn(true, cx))),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .px_4()
                    .py_3()
                    .child(div().flex_1().min_w(px(160.)).text_sm().text_color(light).child(status.join(" · ")))
                    .when(usable && !is_cover, |this| {
                        this.child(
                            Button::new("picture-cover")
                                .small()
                                .label(tr!(cx, "picture.set_cover"))
                                .on_click(cx.listener(|this, _, _, cx| this.use_shown_picture(true, cx))),
                        )
                    })
                    .when(usable && from_store, |this| {
                        this.child(
                            Button::new("picture-keep")
                                .small()
                                .label(tr!(cx, "picture.keep"))
                                .tooltip(tr!(cx, "picture.keep_tip"))
                                .on_click(cx.listener(|this, _, _, cx| this.use_shown_picture(false, cx))),
                        )
                    })
                    .when(kept, |this| {
                        this.child(
                            Button::new("picture-remove")
                                .small()
                                .label(tr!(cx, "action.remove"))
                                .on_click(cx.listener(|this, _, _, cx| this.remove_shown_picture(cx))),
                        )
                    })
                    .child(
                        Button::new("picture-add")
                            .small()
                            .label(tr!(cx, "picture.add"))
                            .on_click(cx.listener(move |this, _, _, cx| this.pick_pictures(item, cx))),
                    )
                    .child(
                        Button::new("picture-close")
                            .small()
                            .label(tr!(cx, "action.close"))
                            .on_click(cx.listener(|this, _, _, cx| this.close_viewer(cx))),
                    ),
            )
    }
}

fn read_picture(path: PathBuf) -> Result<NewPicture, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    prepare_picture(bytes)
}
