use std::collections::BTreeSet;

use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::snapshot::item_node;
use snowcase_core::{FacetNode, FolderId, ItemId};
use snowcase_core::library::Edit;

use crate::i18n::tr;
use crate::library_view::grid::GRID_PADDING;
use crate::library_view::*;

pub(crate) struct OrganizeState {
    tags: Entity<InputState>,
    folder: Choices,
}

impl OrganizeState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Self {
        Self {
            tags: cx.new(|cx| InputState::new(window, cx)),
            folder: cx.new(|cx| SelectState::new(Vec::new(), None, window, cx)),
        }
    }

    pub(super) fn set_folders(&self, folders: Vec<Choice>, window: &mut Window, cx: &mut Context<LibraryView>) {
        self.folder.update(cx, |select, cx| select.set_items(folders, window, cx));
    }

    pub(super) fn localize(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        set_placeholder(&self.tags, "batch.tags", window, cx);
    }

    pub(super) fn subscriptions(&self, window: &mut Window, cx: &mut Context<LibraryView>) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(&self.tags, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.tag_chosen(window, cx);
                }
            }),
            cx.subscribe_in(&self.folder, window, |this, select, event: &SelectEvent<Vec<Choice>>, window, cx| {
                let SelectEvent::Confirm(Some(folder)) = event else {
                    return;
                };
                match folder.parse() {
                    Ok(folder) => this.file_chosen(FolderId(folder), cx),
                    Err(_) => this.add_folder(true, window, cx),
                }
                select.update(cx, |select, cx| select.set_selected_index(None, window, cx));
            }),
        ]
    }
}

impl LibraryView {
    pub(crate) fn render_choice<I: Into<ElementId>>(&self, id: I, node: FacetNode, cx: &Context<Self>) -> impl IntoElement + use<I> {
        let chosen = self.chosen.contains(&node);
        div()
            .id(id)
            .test_support()
            .p_0p5()
            .rounded_sm()
            .bg(cx.theme().background)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(Checkbox::new("choice").checked(chosen).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                if *checked {
                    this.chosen.insert(node.clone());
                } else {
                    this.chosen.remove(&node);
                }
                cx.notify();
            })))
    }

    pub(crate) fn choose_all(&mut self, cx: &mut Context<Self>) {
        for (ix, id) in self.grid.rows.iter().enumerate() {
            match self.grid.parts.get(ix).filter(|parts| !parts.is_empty() && !self.grid.view.list_view) {
                Some(parts) => self.chosen.extend(parts.iter().map(|part| part.node.clone())),
                None => {
                    self.chosen.insert(item_node(*id));
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn tag_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.organize.tags.read(cx).value().to_string();
        let names: Vec<String> = text.split(TAG_SEPARATORS).map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()).collect();
        if names.is_empty() {
            return;
        }
        let tagged = self.chosen.clone();
        let nodes: Vec<FacetNode> = tagged.iter().cloned().collect();
        let written = self.store.update(cx, |store, cx| store.change(cx, move |library| library.undoable(Edit::Tag, |library| library.tag_all(&nodes, &names))));
        cx.spawn_in(window, async move |this, cx| {
            if written.await.is_some() {
                this.update_in(cx, |this, window, cx| {
                    this.chosen.retain(|node| !tagged.contains(node));
                    if this.organize.tags.read(cx).value() == text {
                        this.organize.tags.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn file_chosen(&mut self, folder: FolderId, cx: &mut Context<Self>) {
        let filed = self.chosen.clone();
        let items: BTreeSet<ItemId> = filed.iter().map(|node| node.item_id).collect();
        let items: Vec<ItemId> = items.into_iter().collect();
        let written = self.store.update(cx, |store, cx| store.change(cx, move |library| library.undoable(Edit::Folder, |library| library.put_all_in_folder(&items, folder))));
        cx.spawn(async move |this, cx| {
            if written.await.is_some() {
                this.update(cx, |this, cx| {
                    this.chosen.retain(|node| !filed.contains(node));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn chosen_items(&self) -> Option<Vec<ItemId>> {
        let items: BTreeSet<ItemId> = self.chosen.iter().filter(|node| node.blob_id.is_none()).map(|node| node.item_id).collect();
        (items.len() > 1 && items.len() == self.chosen.len()).then(|| items.into_iter().collect())
    }

    fn merge_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(items), Some(library)) = (self.chosen_items(), self.store.read(cx).snapshot()) else {
            return;
        };
        let size = |id: &ItemId| (library.facts(*id).map_or(0, |facts| facts.file_count), std::cmp::Reverse(*id));
        let Some(into) = items.iter().copied().max_by_key(size) else {
            return;
        };
        let title = library.item(into).map(|item| item.title.clone()).unwrap_or_default();
        let others: Vec<ItemId> = items.into_iter().filter(|id| *id != into).collect();
        let message = tr!(cx, "batch.merge_confirm", count = others.len() + 1, title = title);
        let detail = tr!(cx, "batch.merge_detail");
        let (merge, cancel) = (tr!(cx, "tags.merge"), tr!(cx, "action.cancel"));
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &[merge.as_ref(), cancel.as_ref()], cx);
        let epoch = self.store.read(cx).epoch();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                let merged = move |library: &mut Library| library.undoable(Edit::Merge, |library| library.merge_all(into, &others));
                this.store.update(cx, |store, cx| store.change_unless_restored(epoch, merged, cx)).detach();
                this.chosen.clear();
                this.select(Some(into), window, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn render_batch(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.chosen.is_empty() {
            return None;
        }
        let theme = cx.theme();
        Some(
            h_flex()
                .id("batch")
                .test_support()
                .flex_wrap()
                .gap_3()
                .items_center()
                .px(px(GRID_PADDING))
                .py_2()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.primary.opacity(0.06))
                .child(div().text_sm().font_semibold().child(tr!(cx, "batch.chosen", count = self.chosen.len())))
                .child(div().w(px(240.)).child(Input::new(&self.organize.tags).id("batch-tags").small()))
                .child(
                    Button::new("batch-tag")
                        .primary()
                        .small()
                        .label(tr!(cx, "batch.tag"))
                        .on_click(cx.listener(|this, _, window, cx| this.tag_chosen(window, cx))),
                )
                .child(
                    div()
                        .w(px(190.))
                        .child(Select::new(&self.organize.folder).id("batch-folder").placeholder(tr!(cx, "batch.folder")).small()),
                )
                .children(self.chosen_items().map(|_| {
                    Button::new("batch-merge")
                        .outline()
                        .small()
                        .label(tr!(cx, "batch.merge"))
                        .on_click(cx.listener(|this, _, window, cx| this.merge_chosen(window, cx)))
                }))
                .child(div().flex_1())
                .child(Button::new("batch-clear").ghost().small().label(tr!(cx, "batch.clear")).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.chosen.clear();
                        cx.notify();
                    },
                ))),
        )
    }
}
