mod conditions;
mod detail;
mod disk;
mod grid;
mod hits;
mod license_filter;
mod nav;
mod organize;
mod status_bar;
mod tag_manager;
mod top_bar;
mod viewer;
mod widgets;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::component::select::{SelectItem, SelectState};
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::library::{Edit, Library};
use snowcase_core::snapshot::{Filter, Part, Scope};
use snowcase_core::{FacetKey, FacetNode, ProjectId, FolderId, ItemId, StoreError, TagId};

use crate::i18n::{Locale, tr};
use crate::library_store::{LibraryChanged, LibraryStore};

pub(crate) use nav::folder_name as project_name;
pub(crate) use widgets::format_size;
pub(crate) use detail::{answer_label, item_label};

use conditions::ConditionState;
use detail::{DetailState, NoteState};
use disk::DiskState;
use grid::GridState;
use nav::NavState;
use organize::OrganizeState;
use status_bar::StatusState;
use tag_manager::TagState;
use top_bar::TopBarState;
use viewer::ViewerState;

actions!(library, [UndoEdit]);

pub(crate) const RESCAN_AFTER: Duration = Duration::from_secs(60);

pub(crate) const TAG_SEPARATORS: [char; 3] = [',', '，', '、'];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    value: String,
    title: SharedString,
}

impl SelectItem for Choice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &String {
        &self.value
    }
}

fn set_placeholder(input: &Entity<InputState>, key: &'static str, window: &mut Window, cx: &mut Context<LibraryView>) {
    let placeholder = tr!(cx, key);
    input.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
}

pub(crate) type Choices = Entity<SelectState<Vec<Choice>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilterField {
    Target,
    Shop,
    Tag,
}

pub struct LibraryView {
    store: Entity<LibraryStore>,
    filter: Filter,
    selected: Option<ItemId>,
    part: Option<Part>,
    chosen: BTreeSet<FacetNode>,
    focus: FocusHandle,
    grid: GridState,
    top_bar: TopBarState,
    conditions: ConditionState,
    organize: OrganizeState,
    nav: NavState,
    detail: DetailState,
    note: NoteState,
    tags: TagState,
    viewer: ViewerState,
    disk: DiskState,
    status: StatusState,
    _subscriptions: Vec<Subscription>,
}

impl Render for LibraryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let library = store.snapshot();
        let nav = library.filter(|_| self.top_bar.nav_open).map(|library| self.render_nav(library, cx));
        let detail = self
            .selected
            .zip(library)
            .and_then(|(id, library)| self.render_detail(id, library, cx));
        v_flex()
            .id("library")
            .test_support()
            .key_context("Library")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &UndoEdit, _, cx| this.undo(cx)))
            .relative()
            .size_full()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_paths(paths.paths().to_vec(), cx);
            }))
            .child(self.render_top_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .children(nav)
                    .child(match (&self.tags.manager, library) {
                        (Some(manager), Some(library)) => self.render_tag_manager(manager, library, cx),
                        _ if self.disk.is_open() => self.render_disk(cx),
                        _ => self.render_main(store, cx),
                    })
                    .children(detail),
            )
            .child(self.render_status(store, cx))
            .children(self.viewer.open.as_ref().zip(library).map(|(viewer, library)| self.render_viewer(viewer, library, cx)))
    }
}

impl LibraryView {
    pub fn new(store: Entity<LibraryStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            filter: Filter::default(),
            selected: None,
            part: None,
            chosen: BTreeSet::new(),
            focus: cx.focus_handle(),
            grid: GridState::new(cx),
            top_bar: TopBarState::new(window, cx),
            conditions: ConditionState::new(window, cx),
            organize: OrganizeState::new(window, cx),
            nav: NavState::new(window, cx),
            detail: DetailState::new(window, cx),
            note: NoteState::new(window, cx),
            tags: TagState::new(window, cx),
            viewer: ViewerState::new(cx),
            disk: DiskState::new(),
            status: StatusState::default(),
            _subscriptions: Self::follow(&store, window, cx),
            store,
        };
        let panels = [
            view.top_bar.subscriptions(window, cx),
            view.conditions.subscriptions(window, cx),
            view.organize.subscriptions(window, cx),
            view.nav.subscriptions(window, cx),
            view.detail.subscriptions(window, cx),
            view.note.subscriptions(window, cx),
            view.tags.subscriptions(window, cx),
        ];
        view._subscriptions.extend(panels.into_iter().flatten());
        view.apply_locale(window, cx);
        view.refresh_choices(window, cx);
        view.refresh(cx);
        view.scan(None, cx);
        cx.bind_keys([KeyBinding::new(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" }, UndoEdit, Some("Library"))]);
        view.focus.focus(window, cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.may_close(window, cx)).unwrap_or(true)
        });
        view
    }

    fn follow(store: &Entity<LibraryStore>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Subscription> {
        vec![
            cx.observe(store, |_, _, cx| cx.notify()),
            cx.subscribe_in(store, window, |this, _, _: &LibraryChanged, window, cx| {
                this.refresh_choices(window, cx);
                this.refresh(cx);
                this.refresh_tags(cx);
                this.follow_viewer(cx);
                this.show_note(window, cx);
                this.leave_removed_root(cx);
                this.refresh_disk(cx);
            }),
            cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                let now = cx.background_executor().now();
                let due = this.store.read(cx).last_scan().is_none_or(|last| now.duration_since(last) >= RESCAN_AFTER);
                if window.is_window_active() && due && !this.store.read(cx).is_scanning_everything() {
                    this.scan(None, cx);
                }
            }),
            cx.observe_global_in::<Locale>(window, |this, window, cx| {
                this.apply_locale(window, cx);
                this.refresh_choices(window, cx);
                this.refresh(cx);
            }),
        ]
    }

    pub(crate) fn apply_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.top_bar.localize(window, cx);
        self.conditions.localize(window, cx);
        self.organize.localize(window, cx);
        self.detail.localize(window, cx);
        self.note.localize(window, cx);
        self.tags.localize(window, cx);
    }

    pub(crate) fn set_filter(&mut self, field: FilterField, value: Option<String>) {
        match field {
            FilterField::Target => match value {
                Some(value) => self.filter.attribute = Some((FacetKey::Target, value)),
                None if self.filter.attribute.as_ref().is_some_and(|(key, _)| *key == FacetKey::Target) => self.filter.attribute = None,
                None => {}
            },
            FilterField::Shop => self.filter.shop = value,
            FilterField::Tag => {
                let tag = value.and_then(|value| value.parse().ok()).map(TagId);
                if self.filter.tag != tag {
                    self.filter.tag = tag;
                    self.grid.fold_hits();
                }
            }
        }
    }

    pub(crate) fn pick_filter(&mut self, field: FilterField, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.top_bar.pick(field, value.as_ref(), window, cx);
        self.set_filter(field, value);
        self.refresh(cx);
    }

    pub(crate) fn active_filters(&self) -> Vec<(FilterField, String)> {
        [
            (FilterField::Shop, self.filter.shop.clone()),
            (FilterField::Tag, self.filter.tag.map(|tag| tag.0.to_string())),
        ]
        .into_iter()
        .filter_map(|(field, value)| Some((field, value?)))
        .collect()
    }

    pub(crate) fn refresh_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(library) = self.store.read(cx).snapshot() else {
            return;
        };
        let counted = |values: Vec<(String, usize)>| -> Vec<Choice> {
            values
                .into_iter()
                .map(|(value, count)| Choice {
                    title: format!("{value}  {count}").into(),
                    value,
                })
                .collect()
        };
        let tag = self.filter.tag.filter(|tag| library.tags().iter().any(|known| known.id == *tag)).map(|tag| tag.0.to_string());
        let choices: Vec<(FilterField, Vec<Choice>)> = vec![
            (FilterField::Target, counted(library.avatars())),
            (FilterField::Shop, counted(library.shops())),
            (
                FilterField::Tag,
                library
                    .tag_counts()
                    .into_iter()
                    .map(|(tag, count)| Choice {
                        value: tag.id.0.to_string(),
                        title: format!("#{}  {count}", tag.name).into(),
                    })
                    .collect(),
            ),
        ];
        let folders = library
            .folder_tree()
            .into_iter()
            .map(|row| Choice { value: row.folder.id.0.to_string(), title: row.folder.name.clone().into() })
            .chain([Choice { value: "new".to_owned(), title: tr!(cx, "folder.new") }])
            .collect();
        self.organize.set_folders(folders, window, cx);
        self.detail.refresh_attributes(window, cx);
        for (field, kept) in self.top_bar.set_choices(choices, tag, window, cx) {
            self.set_filter(field, kept);
        }
    }

    pub(crate) fn change<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Library) -> Result<T, StoreError> + Send + 'static,
    ) {
        self.store
            .update(cx, |store, cx| store.change(cx, change))
            .detach();
    }

    pub(crate) fn edit<T: Send + 'static>(
        &mut self,
        edit: Edit,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Library) -> Result<T, StoreError> + Send + 'static,
    ) {
        self.change(cx, move |library| library.undoable(edit, change));
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).snapshot().is_none_or(|library| library.last_edit().is_none()) {
            return;
        }
        let undone = self.store.update(cx, |store, cx| store.change(cx, Library::undo));
        cx.spawn(async move |this, cx| {
            let undone = undone.await;
            this.update(cx, |this, cx| {
                this.status.show((undone == Some(false)).then_some("undo.failed"));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.store.read(cx).snapshot() else {
            return;
        };
        let known = |(key, value): &(FacetKey, String)| library.attribute_values(*key).any(|known| known == value);
        self.filter.attribute = self.filter.attribute.take().filter(known);
        if matches!(self.filter.scope, Scope::Folder(id) if !library.folder_tree().iter().any(|row| row.folder.id == id)) {
            self.filter.scope = Scope::All;
        }
        self.filter.project = self.filter.project.filter(|project| library.project(*project).is_some());
        self.conditions.refresh(library);
        self.grid.list(library, &self.filter);
        self.selected = self.selected.filter(|id| library.item(*id).is_some());
        self.part = self.part.take().filter(|part| library.has_node(&part.node));
        self.chosen.retain(|node| library.has_node(node));
        self.status.refresh(library);
        self.viewer.refresh(library);
        let order = self.grid.rows.clone();
        self.store.update(cx, |store, _| store.set_lookup_order(order));
        cx.notify();
    }

    pub(crate) fn scan(&mut self, new_root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.scan(new_root, cx));
        self.reload_disk(cx);
        for (root, dir) in self.nav.open_dirs.clone() {
            self.load_dir(root, dir, cx);
        }
    }

    pub(crate) fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let plan = self.store.read(cx).plan_import(paths);
        self.status.clear();
        if plan.needs_scan() {
            self.scan(None, cx);
        }
        if !plan.has_files() {
            return;
        }
        self.status.start_import();
        cx.notify();
        let read = cx.background_spawn(async move { plan.read() });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                this.status.finish_import(read.failures, read.files.len());
                if read.in_roots {
                    this.scan(None, cx);
                }
                this.store.update(cx, |store, cx| store.import(read.files, cx));
            })
            .ok();
        })
        .detach();
    }

    pub fn show_project(&mut self, project: ProjectId, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected;
        self.reset(window, cx);
        self.selected = selected;
        self.filter.project = Some(project);
        self.show_note(window, cx);
        self.refresh(cx);
    }

    pub fn show_item(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        self.reset(window, cx);
        self.select(Some(id), window, cx);
        if let Some(ix) = self.grid.rows.iter().position(|row| *row == id) {
            self.scroll_to_row(ix);
        }
    }

    pub(crate) fn show_library(&mut self) {
        self.disk.close();
        self.tags.close();
    }

    pub(crate) fn show_tag(&mut self, tag: TagId, window: &mut Window, cx: &mut Context<Self>) {
        let again = self.is_browsing() && self.filter.tag == Some(tag);
        self.show_library();
        self.filter.scope = Scope::All;
        self.pick_filter(FilterField::Tag, (!again).then(|| tag.0.to_string()), window, cx);
    }

    pub(crate) fn set_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(_), Scope::Root(root)) = (&self.disk.open, &scope) {
            self.open_disk(*root, String::new(), cx);
            return;
        }
        self.show_library();
        self.filter.scope = scope;
        self.pick_filter(FilterField::Tag, None, window, cx);
    }

    pub fn forget_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note.drop_unsaved();
        self.reset(window, cx);
        self.note.drop_unsaved();
    }

    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select(None, window, cx);
        self.filter = Filter::default();
        self.top_bar.clear(window, cx);
        self.chosen.clear();
        self.grid.fold_hits();
        self.conditions.close();
        self.show_library();
        self.viewer.close();
        self.refresh(cx);
    }

    pub(crate) fn select(&mut self, id: Option<ItemId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != id {
            if let Some(shown) = self.selected {
                self.save_note(shown, cx);
            }
            self.detail.forget_item(window, cx);
        }
        self.selected = id;
        self.part = None;
        self.show_note(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
