use std::path::Path;

use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::snapshot::{Scope, Snapshot};
use snowcase_core::RootId;
use snowcase_core::library::{Edit, share_found};
use snowcase_core::disk::join;

use crate::i18n::{self, tr};
use crate::library_view::disk::DirKey;
use crate::library_view::*;
use crate::utils::prefs;

pub(crate) const NAV_WIDTH: f32 = 220.;

pub(crate) const TAGS_LISTED: usize = 12;

pub(crate) const DIR_PREFS: &str = "library.open_dirs";

pub(crate) struct NavState {
    pub(super) name_input: Entity<InputState>,
    pub(super) open_dirs: BTreeSet<DirKey>,
    renaming: Option<FolderId>,
    all_tags: bool,
}

impl NavState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Self {
        let open_dirs: Vec<(i64, String)> = prefs::get(DIR_PREFS, cx).unwrap_or_default();
        Self {
            name_input: cx.new(|cx| InputState::new(window, cx)),
            open_dirs: open_dirs.into_iter().map(|(root, path)| (RootId(root), path)).collect(),
            renaming: None,
            all_tags: false,
        }
    }

    pub(super) fn subscriptions(&self, window: &mut Window, cx: &mut Context<LibraryView>) -> Vec<Subscription> {
        vec![cx.subscribe_in(&self.name_input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_folder_rename(cx);
            }
        })]
    }
}

impl LibraryView {
    pub(crate) fn render_nav(&self, library: &Snapshot, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let mut column = v_flex()
            .id("filters")
            .test_support()
            .w(px(NAV_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .gap_4()
            .p_3()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar);

        column = column.child(
            filter_group(tr!(cx, "nav.library"), [])
                .child(self.nav_item(
                    "scope-all".into(),
                    tr!(cx, "scope.all"),
                    0,
                    library.count(&Scope::All),
                    Scope::All,
                    cx,
                ))
                .child(self.nav_item(
                    "scope-recent".into(),
                    tr!(cx, "scope.recent"),
                    0,
                    library.count(&Scope::Recent),
                    Scope::Recent,
                    cx,
                ))
                .child(self.nav_item(
                    "scope-unsorted".into(),
                    tr!(cx, "scope.unsorted"),
                    0,
                    library.count(&Scope::Unsorted),
                    Scope::Unsorted,
                    cx,
                )),
        );

        let add = Button::new("add-folder")
            .ghost()
            .compact()
            .icon(IconName::Plus)
            .tooltip(tr!(cx, "folder.new"))
            .on_click(cx.listener(|this, _, window, cx| this.add_folder(false, window, cx)));
        let mut folders = filter_group(tr!(cx, "item.folders"), [add]);
        for row in library.folder_tree() {
            let (id, name) = (row.folder.id, row.folder.name.clone());
            if self.nav.renaming == Some(id) {
                folders = folders.child(Input::new(&self.nav.name_input).id("folder-rename").small());
                continue;
            }
            let group = SharedString::from(format!("folder-row-{}", id.0));
            let item = self.nav_item(
                format!("scope-folder-{}", id.0).into(),
                name.clone().into(),
                row.depth,
                row.count,
                Scope::Folder(id),
                cx,
            );
            let actions = h_flex()
                .absolute()
                .right_0()
                .top_0()
                .h_full()
                .items_center()
                .bg(theme.sidebar)
                .opacity(0.)
                .group_hover(group.clone(), |this| this.opacity(1.))
                .child(
                    Button::new(("rename-folder", id.0 as usize))
                        .ghost()
                        .xsmall()
                        .icon(IconName::CaseSensitive)
                        .tooltip(tr!(cx, "tags.rename"))
                        .on_click(cx.listener(move |this, _, window, cx| this.start_folder_rename(id, &name, window, cx))),
                )
                .child(
                    Button::new(("delete-folder", id.0 as usize))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(tr!(cx, "folder.delete"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(Edit::Folder, cx, move |library| library.delete_folder(id));
                        })),
                );
            folders = folders.child(div().relative().group(group).child(item).child(actions));
        }
        column = column.child(folders).children(self.render_tag_nav(library, cx));

        let rescan = Button::new("rescan")
            .ghost()
            .compact()
            .icon(IconName::RefreshCw)
            .loading(self.store.read(cx).is_scanning())
            .tooltip(tr!(cx, "root.rescan"))
            .on_click(cx.listener(|this, _, _, cx| this.scan(None, cx)));
        let add = Button::new("add-root")
            .ghost()
            .compact()
            .icon(IconName::Plus)
            .tooltip(tr!(cx, "root.add"))
            .on_click(cx.listener(|this, _, _, cx| this.pick_root(cx)));
        let actions = if library.roots().is_empty() { vec![add] } else { vec![rescan, add] };
        let mut roots = filter_group(tr!(cx, "root.title"), actions);
        for (root, count) in library.roots() {
            let root_id = root.id;
            let doomed = library.only_in_root(root_id);
            let path = root.path.clone();
            let group = SharedString::from(format!("root-row-{}", root.id.0));
            let open = self.nav.open_dirs.contains(&(root_id, String::new()));
            roots = roots.child(
                h_flex()
                    .group(group.clone())
                    .items_start()
                    .child(self.dir_toggle(root_id, String::new(), cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(self.nav_item(
                                format!("scope-root-{}", root.id.0).into(),
                                folder_name(&root.path).into(),
                                0,
                                count,
                                Scope::Root(root.id),
                                cx,
                            ))
                            .child(
                                div()
                                    .px_2()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .child(root.path.clone()),
                            )
                            .when(self.store.read(cx).is_offline(root_id), |this| {
                                this.child(
                                    div()
                                        .id(("root-offline", root_id.0 as usize))
                                        .test_support()
                                        .px_2()
                                        .text_xs()
                                        .text_color(theme.warning)
                                        .child(tr!(cx, "root.offline")),
                                )
                                .child(h_flex().px_1().child(
                                    Button::new(("move-root", root_id.0 as usize))
                                        .outline()
                                        .xsmall()
                                        .label(tr!(cx, "root.move"))
                                        .on_click(cx.listener(move |this, _, window, cx| this.pick_new_place(root_id, window, cx))),
                                ))
                            }),
                    )
                    .child(
                        div().opacity(0.).group_hover(group, |this| this.opacity(1.)).child(
                            Button::new(("remove-root", root.id.0 as usize))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Close)
                                .tooltip(tr!(cx, "root.remove"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_remove_root(root_id, &path, doomed, window, cx);
                                })),
                        ),
                    ),
            );
            if open {
                roots = roots.children(self.dir_rows(root_id, "", 1, cx));
            }
        }
        column.child(roots)
    }

    pub(crate) fn confirm_remove_root(&mut self, root: RootId, path: &str, doomed: usize, window: &mut Window, cx: &mut Context<Self>) {
        let message = tr!(cx, "root.remove_confirm", path = path);
        let detail = tr!(cx, "root.remove_detail", count = doomed);
        let (remove, cancel) = (tr!(cx, "root.remove"), tr!(cx, "action.cancel"));
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &[remove.as_ref(), cancel.as_ref()], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| {
                    if this.filter.scope == Scope::Root(root) {
                        this.filter.scope = Scope::All;
                    }
                    this.edit(Edit::Root, cx, move |library| library.remove_root(root));
                })
                .ok();
            }
        })
        .detach();
    }

    fn dir_rows(&self, root: RootId, dir: &str, depth: usize, cx: &Context<Self>) -> Vec<Div> {
        let theme = cx.theme();
        let mut rows = Vec::new();
        for name in self.subdirs(root, dir).unwrap_or_default() {
            let path = join(dir, &name);
            let active = self.disk.open.as_ref().is_some_and(|(shown, dir)| *shown == root && *dir == path);
            let open_path = path.clone();
            rows.push(
                h_flex()
                    .pl(px(12. * depth as f32))
                    .child(self.dir_toggle(root, path.clone(), cx))
                    .child(
                        div()
                            .id(ElementId::Name(format!("dir-{}-{}", root.0, path).into()))
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_sm()
                            .truncate()
                            .cursor_pointer()
                            .when(active, |this| this.bg(theme.accent).text_color(theme.accent_foreground))
                            .when(!active, |this| this.hover(|this| this.bg(theme.list_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| this.open_disk(root, open_path.clone(), cx)))
                            .child(name),
                    ),
            );
            if self.nav.open_dirs.contains(&(root, path.clone())) {
                rows.extend(self.dir_rows(root, &path, depth + 1, cx));
            }
        }
        rows
    }

    fn dir_toggle(&self, root: RootId, path: String, cx: &Context<Self>) -> impl IntoElement + use<> {
        let open = self.nav.open_dirs.contains(&(root, path.clone()));
        let foldable = self.subdirs(root, &path).is_none_or(|subdirs| !subdirs.is_empty());
        div()
            .id(ElementId::Name(format!("fold-dir-{}-{}", root.0, path).into()))
            .test_support()
            .w(px(14.))
            .flex_shrink_0()
            .py_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .when(foldable, |this| {
                this.cursor_pointer()
                    .child(if open { "▾" } else { "▸" })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_dir(root, path.clone(), cx)))
            })
    }

    fn toggle_dir(&mut self, root: RootId, path: String, cx: &mut Context<Self>) {
        let key = (root, path.clone());
        if !self.nav.open_dirs.remove(&key) {
            self.nav.open_dirs.insert(key);
            self.load_dir(root, path, cx);
        }
        let saved: Vec<(i64, &str)> = self.nav.open_dirs.iter().map(|(root, path)| (root.0, path.as_str())).collect();
        prefs::set(DIR_PREFS, &saved, cx);
        cx.notify();
    }

    pub(crate) fn nav_item(
        &self,
        id: SharedString,
        label: SharedString,
        depth: usize,
        count: usize,
        scope: Scope,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let active = !self.tags.is_open() && match (&self.disk.open, &scope) {
            (Some((shown, dir)), Scope::Root(root)) => shown == root && dir.is_empty(),
            (Some(_), _) => false,
            (None, Scope::All) => self.filter.scope == scope && self.filter.tag.is_none(),
            (None, _) => self.filter.scope == scope,
        };
        nav_row(id, label, depth, count, active, theme)
            .on_click(cx.listener(move |this, _, window, cx| this.set_scope(scope.clone(), window, cx)))
    }

    fn render_tag_nav(&self, library: &Snapshot, cx: &Context<Self>) -> Option<Div> {
        if library.tags().is_empty() {
            return None;
        }
        let mut tags = library.tag_counts();
        tags.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let more = tags.len().saturating_sub(TAGS_LISTED);
        let listed = if self.nav.all_tags { tags.len() } else { TAGS_LISTED };
        let rows = tags.into_iter().take(listed).map(|(tag, count)| {
            let id = tag.id;
            let active = self.is_browsing() && self.filter.tag == Some(id);
            nav_row(format!("nav-tag-{}", id.0).into(), format!("#{}", tag.name).into(), 0, count, active, cx.theme())
                .on_click(cx.listener(move |this, _, window, cx| this.show_tag(id, window, cx)))
        });
        let manage = Button::new("manage-tags")
            .ghost()
            .xsmall()
            .label(tr!(cx, "condition.edit"))
            .selected(self.tags.is_open())
            .on_click(cx.listener(|this, _, window, cx| this.open_tag_manager(window, cx)));
        Some(filter_group(tr!(cx, "item.my_tags"), [manage]).children(rows).when(more > 0, |this| {
            let label = if self.nav.all_tags { tr!(cx, "nav.less") } else { tr!(cx, "tree.more", count = more) };
            this.child(h_flex().child(Button::new("nav-all-tags").ghost().xsmall().label(label).on_click(cx.listener(
                |this, _, _, cx| {
                    this.nav.all_tags = !this.nav.all_tags;
                    cx.notify();
                },
            ))))
        }))
    }

    fn pick_new_place(&mut self, root: RootId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sample) = self.store.read(cx).snapshot().map(|library| library.sample_of_root(root)) else {
            return;
        };
        let epoch = self.store.read(cx).epoch();
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let (dir, share) = cx
                .background_spawn(async move {
                    let share = share_found(&dir, &sample);
                    (dir, share)
                })
                .await;
            if share < 0.5 {
                let asked = this.update_in(cx, |_, window, cx| {
                    let message = tr!(cx, "root.move_confirm", path = dir.display());
                    let detail = tr!(cx, "root.move_detail", share = (share * 100.).round());
                    let (go, cancel) = (tr!(cx, "root.move_anyway"), tr!(cx, "action.cancel"));
                    window.prompt(PromptLevel::Warning, &message, Some(&detail), &[go.as_ref(), cancel.as_ref()], cx)
                });
                let Ok(asked) = asked else {
                    return;
                };
                if asked.await != Ok(0) {
                    return;
                }
            }
            let moved = this.update(cx, |this, cx| {
                this.store.update(cx, |store, cx| store.change_unless_restored(epoch, move |library| library.move_root(root, &dir), cx))
            });
            let Ok(moved) = moved else {
                return;
            };
            let moved = moved.await;
            this.update(cx, |this, cx| {
                this.status.show((moved == Some(false)).then_some("root.overlaps"));
                if moved == Some(true) {
                    this.scan(None, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn pick_root(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                this.update(cx, |this, cx| {
                    for path in paths {
                        let library = this.store.read(cx).snapshot();
                        let overlaps = library.is_some_and(|library| !library.can_add_root(&path));
                        this.status.show(overlaps.then_some("root.overlaps"));
                        if !overlaps {
                            this.scan(Some(path), cx);
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn add_folder(&mut self, with_chosen: bool, window: &mut Window, cx: &mut Context<Self>) {
        let locale = i18n::locale(cx);
        let filed = if with_chosen { self.chosen.clone() } else { Default::default() };
        let items: BTreeSet<ItemId> = filed.iter().map(|node| node.item_id).collect();
        let items: Vec<ItemId> = items.into_iter().collect();
        let added = move |library: &mut Library| {
            let taken: Vec<String> = library
                .folder_tree()
                .iter()
                .map(|row| row.folder.name.to_lowercase())
                .collect();
            let name = (1..)
                .map(|n| rust_i18n::t!("folder.new_name", locale = locale, n = n).into_owned())
                .find(|name| !taken.contains(&name.to_lowercase()))
                .unwrap_or_default();
            let folder = library.create_folder(None, &name)?;
            if let Some(folder) = folder {
                library.put_all_in_folder(&items, folder)?;
            }
            Ok(folder.map(|folder| (folder, name)))
        };
        let added = self.store.update(cx, |store, cx| store.change(cx, move |library| library.undoable(Edit::Folder, added)));
        cx.spawn_in(window, async move |this, cx| {
            if let Some(Some((folder, name))) = added.await {
                this.update_in(cx, |this, window, cx| {
                    this.chosen.retain(|node| !filed.contains(node));
                    this.start_folder_rename(folder, &name, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn start_folder_rename(&mut self, folder: FolderId, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.renaming = Some(folder);
        self.nav.name_input.update(cx, |input, cx| {
            input.set_value(name.to_owned(), window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn finish_folder_rename(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.nav.renaming.take() else {
            return;
        };
        let name = self.nav.name_input.read(cx).value().trim().to_owned();
        self.edit(Edit::Folder, cx, move |library| library.rename_folder(folder, &name));
        cx.notify();
    }
}

pub fn folder_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

pub(crate) fn filter_group(label: SharedString, actions: impl IntoIterator<Item = Button>) -> Div {
    v_flex().gap_0p5().child(
        h_flex()
            .justify_between()
            .items_center()
            .px_2()
            .pb_1()
            .child(div().flex_1().text_xs().font_semibold().opacity(0.6).child(label))
            .children(actions),
    )
}

fn nav_row(id: SharedString, label: SharedString, depth: usize, count: usize, active: bool, theme: &Theme) -> impl StatefulInteractiveElement + IntoElement + use<> {
    h_flex()
        .id(ElementId::Name(id))
        .test_support()
        .justify_between()
        .pl(px(8. + 12. * depth as f32))
        .pr_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .when(active, |this| {
            this.bg(theme.accent).text_color(theme.accent_foreground)
        })
        .when(!active, |this| this.hover(|this| this.bg(theme.list_hover)))
        .child(div().truncate().child(label))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(count.to_string()),
        )
}
