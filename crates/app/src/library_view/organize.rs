use std::collections::BTreeSet;

use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::select::Select;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::snapshot::item_node;
use snowcase_core::{FacetNode, FolderId, ItemId};

use crate::i18n::tr;
use crate::library_view::grid::GRID_PADDING;
use crate::library_view::*;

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
        for (ix, id) in self.rows.iter().enumerate() {
            match self.parts.get(ix).filter(|parts| !parts.is_empty() && !self.list_view) {
                Some(parts) => self.chosen.extend(parts.iter().map(|part| part.node.clone())),
                None => {
                    self.chosen.insert(item_node(*id));
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn tag_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.batch_input.read(cx).value().to_string();
        let names: Vec<String> = text.split(TAG_SEPARATORS).map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()).collect();
        if names.is_empty() {
            return;
        }
        let tagged = self.chosen.clone();
        let nodes: Vec<FacetNode> = tagged.iter().cloned().collect();
        let written = self.store.update(cx, |store, cx| store.change(cx, move |library| library.tag_all(&nodes, &names)));
        cx.spawn_in(window, async move |this, cx| {
            if written.await.is_some() {
                this.update_in(cx, |this, window, cx| {
                    this.chosen.retain(|node| !tagged.contains(node));
                    if this.batch_input.read(cx).value() == text {
                        this.batch_input.update(cx, |input, cx| input.set_value("", window, cx));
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
        let written = self.store.update(cx, |store, cx| store.change(cx, move |library| library.put_all_in_folder(&items, folder)));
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
                .child(div().w(px(240.)).child(Input::new(&self.batch_input).id("batch-tags").small()))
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
                        .child(Select::new(&self.batch_folder).id("batch-folder").placeholder(tr!(cx, "batch.folder")).small()),
                )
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
