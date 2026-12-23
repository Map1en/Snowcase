use std::path::Path;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::ingest::project::find_projects;
use snowcase_core::library::{Edit, Library};

use super::{Page, Shell};
use crate::i18n::tr;
use crate::library_view::{format_size, project_name};

const COPIES_LISTED: usize = 200;
const PROJECTS_LISTED: usize = 6;

impl Shell {
    fn add_projects(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = picked.await else {
                return;
            };
            let found =
                cx.background_spawn(async move { folders.iter().flat_map(|folder| find_projects(folder)).collect::<Vec<_>>() }).await;
            let none = found.is_empty();
            let added = this.update(cx, |this, cx| {
                this.no_projects_found = none;
                cx.notify();
                let write = move |library: &mut Library| library.undoable(Edit::Project, |library| library.add_projects(&found));
                this.store.update(cx, |store, cx| store.change(cx, write))
            });
            if let Ok(added) = added {
                added.await;
            }
            this.update(cx, |this, cx| this.store.update(cx, |store, cx| store.start_background(cx))).ok();
        })
        .detach();
    }

    fn render_projects(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let store = self.store.read(cx);
        let Some(library) = store.snapshot() else {
            return div();
        };
        let counts = library.project_counts();
        let count = library.projects().count();
        let shown = if self.all_projects || count <= PROJECTS_LISTED { count } else { PROJECTS_LISTED };
        let rows = library.projects().take(shown).map(|project| {
            let (id, path) = (project.id, project.path.clone());
            let scan = library.project_scan(id);
            let about = match scan {
                _ if library.is_project_gone(project) => tr!(cx, "project.gone"),
                Some(_) => tr!(cx, "tags.items", count = counts.get(&id).copied().unwrap_or_default()),
                None => tr!(cx, "project.unread"),
            };
            h_flex()
                .gap_3()
                .items_center()
                .text_sm()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .child(Button::new(("project", id.0 as usize)).ghost().small().label(project_name(&path)).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.page = Page::Library;
                                this.library_view.update(cx, |view, cx| view.show_project(id, window, cx));
                                cx.notify();
                            },
                        )))
                        .child(div().px_2().text_xs().text_color(muted).truncate().child(path.clone())),
                )
                .child(div().w(px(110.)).text_xs().text_color(muted).children(scan.and_then(|scan| scan.unity.clone())))
                .child(div().w(px(100.)).text_color(muted).child(about))
                .child(
                    Button::new(("reveal-project", id.0 as usize))
                        .ghost()
                        .xsmall()
                        .icon(IconName::FolderOpen)
                        .tooltip(tr!(cx, "action.reveal"))
                        .on_click(move |_, _, cx| cx.reveal_path(Path::new(&path))),
                )
                .child(
                    Button::new(("forget-project", id.0 as usize))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(tr!(cx, "project.forget"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let write = move |library: &mut Library| library.undoable(Edit::Project, |library| library.forget_project(id));
                            this.store.update(cx, |store, cx| store.change(cx, write)).detach();
                        })),
                )
        });
        v_flex()
            .gap_2()
            .pt_2()
            .child(
                h_flex().gap_3().items_center().child(div().text_sm().font_semibold().child(tr!(cx, "project.title"))).child(
                    Button::new("add-projects")
                        .outline()
                        .xsmall()
                        .label(tr!(cx, "project.add"))
                        .on_click(cx.listener(|this, _, _, cx| this.add_projects(cx))),
                ),
            )
            .child(div().text_sm().text_color(muted).child(match self.no_projects_found {
                true => tr!(cx, "project.none_found"),
                false => tr!(cx, "project.about"),
            }))
            .children(rows)
            .children((count > PROJECTS_LISTED).then(|| {
                let label = if self.all_projects { tr!(cx, "project.show_less") } else { tr!(cx, "project.show_all", count = count) };
                h_flex().child(Button::new("all-projects").ghost().small().label(label).on_click(cx.listener(|this, _, _, cx| {
                    this.all_projects = !this.all_projects;
                    cx.notify();
                })))
            }))
    }

    pub(super) fn render_tools(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let store = self.store.read(cx);
        let copies = store.snapshot().map(|library| library.extracted_copies()).unwrap_or_default();
        let total: i64 = copies.iter().map(|copy| copy.size).sum();
        let about = match copies.is_empty() {
            true => tr!(cx, "tools.no_copies"),
            false => tr!(cx, "tools.copies_about", count = copies.len(), size = format_size(total)),
        };
        let rows = copies.into_iter().take(COPIES_LISTED).enumerate().map(|(ix, copy)| {
            let (id, path) = (copy.item, copy.path);
            h_flex()
                .gap_3()
                .items_center()
                .text_sm()
                .child(
                    h_flex().flex_1().min_w_0().child(Button::new(("copy-item", ix)).ghost().small().label(copy.title).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.page = Page::Library;
                            this.library_view.update(cx, |view, cx| view.show_item(id, window, cx));
                            cx.notify();
                        },
                    ))),
                )
                .child(div().w(px(100.)).text_color(theme.muted_foreground).child(tr!(cx, "tags.files", count = copy.files)))
                .child(div().w(px(90.)).text_right().child(format_size(copy.size)))
                .child(
                    Button::new(("reveal-copy", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::FolderOpen)
                        .tooltip(tr!(cx, "action.reveal"))
                        .on_click(move |_, _, cx| cx.reveal_path(Path::new(&path))),
                )
        });
        v_flex()
            .id("tools")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .gap_2()
            .p_6()
            .child(div().text_lg().font_semibold().child(tr!(cx, "nav.tools")))
            .child(self.render_projects(cx))
            .child(self.render_tidy(cx))
            .child(div().pt_4().text_sm().font_semibold().child(tr!(cx, "tools.copies")))
            .child(div().id("copies-about").test_support().pb_2().text_sm().text_color(theme.muted_foreground).child(about))
            .children(rows)
            .into_any_element()
    }
}
