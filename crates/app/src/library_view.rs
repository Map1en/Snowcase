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

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::select::{SelectEvent, SelectItem, SelectState};
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::ingest::files::{collect_files, inspect_file};
use snowcase_core::library::{Edit, Library, below, comparable};
use snowcase_core::snapshot::{Filter, Part, Scope, SortKey};
use snowcase_core::{FacetKey, FacetNode, ProjectId, FolderId, ItemId, StoreError, TagId};

use crate::i18n::{Locale, tr};
use crate::library_store::{LibraryChanged, LibraryStore};
use crate::utils::prefs;

pub(crate) use nav::folder_name as project_name;
pub(crate) use widgets::format_size;
pub(crate) use detail::{BoothStatus, Importing, PageView, TreeNode, answer_label, item_label};

actions!(library, [UndoEdit]);

pub(crate) const RESCAN_AFTER: Duration = Duration::from_secs(60);

pub(crate) const VIEW_PREFS: &str = "library.view";

pub(crate) const DIR_PREFS: &str = "library.open_dirs";

pub(crate) const COLUMN_WIDTHS: [f32; 5] = [140., 70., 110., 80., 110.];

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct ViewPrefs {
    list_view: bool,
    sort: SortKey,
    reversed: bool,
    widths: [f32; 5],
}

impl Default for ViewPrefs {
    fn default() -> Self {
        Self { list_view: false, sort: SortKey::Added, reversed: false, widths: COLUMN_WIDTHS }
    }
}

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
    sort: SortKey,
    reversed: bool,
    list_view: bool,
    widths: [f32; 5],
    resize_origin: Option<(Pixels, f32)>,
    nav_open: bool,
    more_filters: bool,
    rows: Vec<ItemId>,
    parts: Vec<Vec<Part>>,
    open_hits: HashSet<ItemId>,
    selected: Option<ItemId>,
    part: Option<Part>,
    looking_for_parts: bool,
    chosen: BTreeSet<FacetNode>,
    draft: Option<conditions::Draft>,
    editing_conditions: bool,
    saving_condition: bool,
    condition_name: Entity<InputState>,
    condition_words: Entity<InputState>,
    batch_input: Entity<InputState>,
    batch_folder: Choices,
    grid_width: Pixels,
    visible: std::ops::Range<usize>,
    grid_scroll: VirtualListScrollHandle,
    listed: Option<(Filter, SortKey, bool)>,
    search: Entity<InputState>,
    tag_input: Entity<InputState>,
    folder_input: Entity<InputState>,
    booth_input: Entity<InputState>,
    booth_status: Option<BoothStatus>,
    note_input: Entity<TextareaState>,
    unsaved_notes: HashMap<ItemId, (u64, String)>,
    note_edits: u64,
    closing: bool,
    note_pause: Option<Task<()>>,
    all_tags: bool,
    tag_manager: Option<tag_manager::TagManager>,
    viewer: Option<viewer::Viewer>,
    viewer_focus: FocusHandle,
    focus: FocusHandle,
    adding_attribute: bool,
    attribute_key: Choices,
    attribute_value: Entity<InputState>,
    tag_find: Entity<InputState>,
    tag_rename: Entity<InputState>,
    folder_rename: Entity<InputState>,
    renaming_folder: Option<FolderId>,
    selects: Vec<(FilterField, Choices)>,
    pending_imports: usize,
    last_failures: usize,
    outside: usize,
    notice: Option<&'static str>,
    open_nodes: HashSet<TreeNode>,
    importing: Option<Importing>,
    page: Option<PageView>,
    open_dirs: BTreeSet<disk::DirKey>,
    listings: HashMap<disk::DirKey, disk::Listing>,
    loading_dirs: HashSet<disk::DirKey>,
    disk: Option<disk::DirKey>,
    disk_scroll: VirtualListScrollHandle,
    disk_marks: Vec<snowcase_core::snapshot::DiskMarks>,
    disk_selected: Option<usize>,
    license_open: bool,
    license_choice: usize,
    license_filter_open: bool,
    license_item: Choices,
    _subscriptions: Vec<Subscription>,
}

impl Render for LibraryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let library = store.snapshot();
        let nav = library.filter(|_| self.nav_open).map(|library| self.render_nav(library, cx));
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
                    .child(match (&self.tag_manager, library) {
                        (Some(manager), Some(library)) => self.render_tag_manager(manager, library, cx),
                        _ if self.disk.is_some() => self.render_disk(cx),
                        _ => self.render_main(store, cx),
                    })
                    .children(detail),
            )
            .child(self.render_status(store, cx))
            .children(self.viewer.as_ref().zip(library).map(|(viewer, library)| self.render_viewer(viewer, library, cx)))
    }
}

impl LibraryView {
    pub fn new(store: Entity<LibraryStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let tag_input = cx.new(|cx| InputState::new(window, cx));
        let folder_input = cx.new(|cx| InputState::new(window, cx));
        let booth_input = cx.new(|cx| InputState::new(window, cx));
        let attribute_key = cx.new(|cx| SelectState::new(Self::attribute_choices(cx), None, window, cx));
        let attribute_value = cx.new(|cx| InputState::new(window, cx));
        let tag_find = cx.new(|cx| InputState::new(window, cx));
        let tag_rename = cx.new(|cx| InputState::new(window, cx));
        let folder_rename = cx.new(|cx| InputState::new(window, cx));
        let note_input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6));
        let batch_input = cx.new(|cx| InputState::new(window, cx));
        let condition_name = cx.new(|cx| InputState::new(window, cx));
        let condition_words = cx.new(|cx| InputState::new(window, cx));
        let batch_folder = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let selects: Vec<(FilterField, Choices)> =
            [FilterField::Target, FilterField::Shop, FilterField::Tag]
                .into_iter()
                .map(|field| (field, cx.new(|cx| SelectState::new(Vec::new(), None, window, cx))))
                .collect();
        let license_item = cx.new(|cx| SelectState::new(license_filter::license_item_choices(cx), None, window, cx));
        let mut subscriptions = vec![
            cx.subscribe_in(&license_item, window, |_, _, _: &SelectEvent<Vec<Choice>>, _, cx| cx.notify()),
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&store, window, |this, _, _: &LibraryChanged, window, cx| {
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
            cx.subscribe_in(&search, window, |this, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter.search = input.read(cx).value().to_string();
                    this.open_hits.clear();
                    this.part = None;
                    this.refresh(cx);
                }
            }),
            cx.subscribe_in(&tag_input, window, |this, input, event, window, cx| {
                let text = input.read(cx).value().to_string();
                match event {
                    InputEvent::PressEnter { .. } => {
                        this.add_tag(text, cx);
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    InputEvent::Change if text.contains(TAG_SEPARATORS) => {
                        let mut parts: Vec<&str> = text.split(TAG_SEPARATORS).collect();
                        let rest = parts.pop().unwrap_or_default().to_owned();
                        for part in parts {
                            this.add_tag(part.to_owned(), cx);
                        }
                        input.update(cx, |input, cx| input.set_value(rest, window, cx));
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            }),
            cx.subscribe_in(&booth_input, window, |this, input, event, _, cx| {
                if let (InputEvent::PressEnter { .. }, Some(id)) = (event, this.selected) {
                    let text = input.read(cx).value().to_string();
                    this.link_booth(id, &text, cx);
                }
            }),
            cx.subscribe_in(&attribute_value, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_attribute(window, cx);
                }
            }),
            cx.subscribe_in(&tag_find, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_tags(cx);
                }
            }),
            cx.subscribe_in(&tag_rename, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.finish_rename(window, cx);
                }
            }),
            cx.subscribe_in(&folder_rename, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.finish_folder_rename(cx);
                }
            }),
            cx.subscribe_in(&note_input, window, |this, _, event, _, cx| this.note_typed(event, cx)),
            cx.subscribe_in(&condition_name, window, |this, _, event, window, cx| this.draft_typed(event, window, cx)),
            cx.subscribe_in(&condition_words, window, |this, _, event, window, cx| this.draft_typed(event, window, cx)),
            cx.subscribe_in(&batch_input, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.tag_chosen(window, cx);
                }
            }),
            cx.subscribe_in(&batch_folder, window, |this, select, event: &SelectEvent<Vec<Choice>>, window, cx| {
                let SelectEvent::Confirm(Some(folder)) = event else {
                    return;
                };
                match folder.parse() {
                    Ok(folder) => this.file_chosen(FolderId(folder), cx),
                    Err(_) => this.add_folder(true, window, cx),
                }
                select.update(cx, |select, cx| select.set_selected_index(None, window, cx));
            }),
            cx.subscribe_in(&folder_input, window, |this, input, event, window, cx| {
                let (InputEvent::PressEnter { .. }, Some(id)) = (event, this.selected) else {
                    return;
                };
                let name = input.read(cx).value();
                this.edit(Edit::Folder, cx, move |library| {
                    if let Some(folder) = library.create_folder(None, &name)? {
                        library.put_in_folder(id, folder)?;
                    }
                    Ok(())
                });
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }),
        ];
        for (field, select) in &selects {
            let field = *field;
            subscriptions.push(cx.subscribe_in(
                select,
                window,
                move |this, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                    let SelectEvent::Confirm(value) = event;
                    this.set_filter(field, value.clone());
                    this.refresh(cx);
                },
            ));
        }
        let saved: ViewPrefs = prefs::get(VIEW_PREFS, cx).unwrap_or_default();
        let open_dirs: Vec<(i64, String)> = prefs::get(DIR_PREFS, cx).unwrap_or_default();
        let mut view = Self {
            store,
            filter: Filter::default(),
            sort: saved.sort,
            reversed: saved.reversed,
            list_view: saved.list_view,
            widths: saved.widths,
            resize_origin: None,
            nav_open: true,
            more_filters: false,
            rows: Vec::new(),
            parts: Vec::new(),
            open_hits: HashSet::new(),
            selected: None,
            part: None,
            looking_for_parts: false,
            chosen: BTreeSet::new(),
            draft: None,
            editing_conditions: false,
            saving_condition: false,
            condition_name,
            condition_words,
            batch_input,
            batch_folder,
            grid_width: px(0.),
            visible: 0..0,
            grid_scroll: VirtualListScrollHandle::new(),
            listed: None,
            search,
            tag_input,
            folder_input,
            booth_input,
            booth_status: None,
            note_input,
            unsaved_notes: HashMap::new(),
            note_edits: 0,
            closing: false,
            note_pause: None,
            all_tags: false,
            tag_manager: None,
            viewer: None,
            viewer_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            adding_attribute: false,
            attribute_key,
            attribute_value,
            tag_find,
            tag_rename,
            folder_rename,
            renaming_folder: None,
            selects,
            pending_imports: 0,
            last_failures: 0,
            outside: 0,
            notice: None,
            open_nodes: HashSet::new(),
            importing: None,
            page: None,
            open_dirs: open_dirs.into_iter().map(|(root, path)| (snowcase_core::RootId(root), path)).collect(),
            listings: HashMap::new(),
            loading_dirs: HashSet::new(),
            disk: None,
            disk_scroll: VirtualListScrollHandle::new(),
            disk_marks: Vec::new(),
            disk_selected: None,
            license_open: false,
            license_choice: 0,
            license_filter_open: false,
            license_item,
            _subscriptions: subscriptions,
        };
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

    pub(crate) fn apply_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (input, key) in [
            (&self.search, "search.placeholder"),
            (&self.tag_input, "tag.placeholder"),
            (&self.folder_input, "folder.placeholder"),
            (&self.booth_input, "booth.placeholder"),
            (&self.batch_input, "batch.tags"),
            (&self.tag_find, "tags.find"),
            (&self.attribute_value, "attribute.value"),
            (&self.condition_name, "condition.name"),
            (&self.condition_words, "condition.words"),
        ] {
            let placeholder = tr!(cx, key);
            input.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
        }
        let placeholder = tr!(cx, "note.placeholder");
        self.note_input.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
    }

    pub(crate) fn save_view(&self, cx: &mut App) {
        let saved = ViewPrefs { list_view: self.list_view, sort: self.sort, reversed: self.reversed, widths: self.widths };
        prefs::set(VIEW_PREFS, &saved, cx);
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
                    self.open_hits.clear();
                }
            }
        }
    }

    pub(crate) fn pick_filter(&mut self, field: FilterField, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, select)) = self.selects.iter().find(|(candidate, _)| *candidate == field) {
            select.update(cx, |select, cx| match &value {
                Some(value) => select.set_selected_value(value, window, cx),
                None => select.set_selected_index(None, window, cx),
            });
        }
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
        self.batch_folder.update(cx, |select, cx| select.set_items(folders, window, cx));
        let items = Self::attribute_choices(cx);
        self.attribute_key.update(cx, |select, cx| select.set_items(items, window, cx));
        let items = license_filter::license_item_choices(cx);
        self.license_item.update(cx, |select, cx| select.set_items(items, window, cx));
        for (field, items) in choices {
            let Some((_, select)) = self.selects.iter().find(|(candidate, _)| *candidate == field) else {
                continue;
            };
            let kept = select.update(cx, |select, cx| {
                select.set_items(items, window, cx);
                if let (FilterField::Tag, Some(tag)) = (field, &tag) {
                    select.set_selected_value(tag, window, cx);
                    return Some(tag.clone());
                }
                select.selected_value().cloned()
            });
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
                this.notice = (undone == Some(false)).then_some("undo.failed");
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
        self.rows = library
            .query(&self.filter, self.sort)
            .into_iter()
            .map(|item| item.id)
            .collect();
        if self.reversed {
            self.rows.reverse();
        }
        self.editing_conditions &= !library.conditions().is_empty();
        self.looking_for_parts = library.looks_for_parts(&self.filter);
        self.parts = if self.looking_for_parts {
            self.rows.iter().map(|id| library.parts(*id, &self.filter)).collect()
        } else {
            Vec::new()
        };
        if self.looking_for_parts && !self.filter.search.trim().is_empty() {
            let mut found: Vec<_> = std::mem::take(&mut self.rows).into_iter().zip(std::mem::take(&mut self.parts)).collect();
            found.sort_by_cached_key(|(id, parts)| library.relevance(*id, &self.filter.search, parts));
            (self.rows, self.parts) = found.into_iter().unzip();
        }
        self.selected = self.selected.filter(|id| library.item(*id).is_some());
        self.part = self.part.take().filter(|part| library.has_node(&part.node));
        self.chosen.retain(|node| library.has_node(node));
        self.outside = self.outside.min(library.loose_files().len());
        self.viewer = self.viewer.take().filter(|viewer| library.item(viewer.item).is_some());
        self.visible = 0..0;
        let listed = Some((self.filter.clone(), self.sort, self.reversed));
        if self.listed != listed {
            self.listed = listed;
            self.grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        let order = self.rows.clone();
        self.store.update(cx, |store, _| store.set_lookup_order(order));
        cx.notify();
    }

    pub(crate) fn scan(&mut self, new_root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.scan(new_root, cx));
        self.reload_disk(cx);
        for (root, dir) in self.open_dirs.clone() {
            self.load_dir(root, dir, cx);
        }
    }

    pub(crate) fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let roots: Vec<String> = self
            .store
            .read(cx)
            .snapshot()
            .map(|library| library.roots().into_iter().map(|(root, _)| comparable(&root.path)).collect())
            .unwrap_or_default();
        let (inside, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
            let path = comparable(&path.to_string_lossy());
            roots.iter().any(|root| path == *root || below(&path, root).is_some())
        });
        self.outside = 0;
        self.last_failures = 0;
        self.notice = None;
        if !inside.is_empty() {
            self.scan(None, cx);
        }
        if paths.is_empty() {
            return;
        }
        self.pending_imports += 1;
        cx.notify();
        let inspected = cx.background_spawn(async move {
            let (inside, outside): (Vec<_>, Vec<_>) = collect_files(&paths)
                .into_iter()
                .partition(|path| roots.iter().any(|root| below(&comparable(&path.to_string_lossy()), root).is_some()));
            (outside.iter().map(|path| inspect_file(path)).collect::<Vec<_>>(), !inside.is_empty())
        });
        cx.spawn(async move |this, cx| {
            let (results, scan) = inspected.await;
            this.update(cx, |this, cx| {
                if scan {
                    this.scan(None, cx);
                }
                let (files, failures): (Vec<_>, Vec<_>) =
                    results.into_iter().partition(Result::is_ok);
                this.last_failures = failures.len();
                this.pending_imports -= 1;
                let files: Vec<_> = files.into_iter().flatten().collect();
                this.outside = files.len();
                this.change(cx, move |library| library.import(files));
                this.store.update(cx, |store, cx| store.start_background(cx));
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
        if let Some(ix) = self.rows.iter().position(|row| *row == id) {
            self.scroll_to_row(ix);
        }
    }

    pub(crate) fn show_tag(&mut self, tag: TagId, window: &mut Window, cx: &mut Context<Self>) {
        let again = self.disk.is_none() && self.tag_manager.is_none() && self.filter.tag == Some(tag);
        self.disk = None;
        self.tag_manager = None;
        self.filter.scope = Scope::All;
        self.pick_filter(FilterField::Tag, (!again).then(|| tag.0.to_string()), window, cx);
    }

    pub(crate) fn set_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(_), Scope::Root(root)) = (&self.disk, &scope) {
            self.open_disk(*root, String::new(), cx);
            return;
        }
        self.disk = None;
        self.tag_manager = None;
        self.filter.scope = scope;
        self.pick_filter(FilterField::Tag, None, window, cx);
    }

    pub fn forget_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unsaved_notes.clear();
        self.reset(window, cx);
        self.unsaved_notes.clear();
    }

    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select(None, window, cx);
        self.filter = Filter::default();
        self.search.update(cx, |input, cx| input.set_value("", window, cx));
        for (_, select) in &self.selects {
            select.update(cx, |select, cx| select.set_selected_index(None, window, cx));
        }
        self.chosen.clear();
        self.open_hits.clear();
        self.draft = None;
        self.editing_conditions = false;
        self.disk = None;
        self.tag_manager = None;
        self.viewer = None;
        self.refresh(cx);
    }

    pub(crate) fn select(&mut self, id: Option<ItemId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != id {
            if let Some(shown) = self.selected {
                self.save_note(shown, cx);
            }
            self.tag_input.update(cx, |input, cx| input.set_value("", window, cx));
            self.open_nodes.clear();
            self.importing = None;
            self.page = None;
            self.license_choice = 0;
            self.booth_status = None;
            self.adding_attribute = false;
            self.booth_input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.selected = id;
        self.part = None;
        self.show_note(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
