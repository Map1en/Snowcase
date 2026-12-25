
use gpui_kit::component::button::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::snapshot::{Snapshot, item_node};
use snowcase_core::{FacetNode, ItemId};
use snowcase_core::library::Edit;

use crate::i18n::tr;
use crate::library_view::*;
use crate::library_view::widgets::*;

pub(crate) const SUGGESTIONS: usize = 6;

impl LibraryView {
    pub(crate) fn add_tag(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(node) = self.selected.map(|id| self.tag_target(id)) else {
            return;
        };
        if name.trim().is_empty() {
            return;
        }
        self.edit(Edit::Tag, cx, move |library| library.tag(&node, &name));
    }

    fn tag_target(&self, id: ItemId) -> FacetNode {
        self.part.as_ref().map_or_else(|| item_node(id), |part| part.node.clone())
    }

    pub(crate) fn use_tag(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.add_tag(name, cx);
        self.detail.tag_input.update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub(crate) fn render_tags(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let node = self.tag_target(id);
        let own = library.tags_on(&node);
        let tags = h_flex().flex_wrap().gap_1().items_center().children(own.iter().map(|tag| {
            let (tag_id, node) = (tag.id, node.clone());
            let name = Button::new(SharedString::from(format!("filter-by-tag-{}", tag_id.0)))
                .label(format!("#{}", tag.name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.filter.tag = None;
                    this.show_tag(tag_id, window, cx);
                }));
            let (frame, remove) = chip(name, format!("remove-tag-{}", tag_id.0), false, cx);
            frame.child(remove.on_click(cx.listener(move |this, _, _, cx| {
                let node = node.clone();
                this.edit(Edit::Tag, cx, move |library| library.untag(&node, tag_id));
            })))
        }));
        let draft = self.detail.tag_input.read(cx).value();
        let suggestions: Vec<(String, usize)> = library
            .suggest_tags(&draft, id)
            .into_iter()
            .filter(|(tag, _)| !own.iter().any(|mine| mine.id == tag.id))
            .take(SUGGESTIONS)
            .map(|(tag, count)| (tag.name.clone(), count))
            .collect();
        let prompt = if draft.trim().is_empty() { tr!(cx, "tag.common") } else { tr!(cx, "tag.similar") };
        let similar = !draft.trim().is_empty() && !suggestions.is_empty();
        let title = match &self.part {
            Some(part) => tr!(cx, "tag.on_part", name = part.name()),
            None => tr!(cx, "item.my_tags"),
        };
        section(title)
            .when(self.part.is_some(), |this| {
                this.child(h_flex().child(Button::new("tag-item").outline().xsmall().label(tr!(cx, "tag.whole_item")).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.part = None;
                        cx.notify();
                    }),
                )))
            })
            .child(tags.child(div().w(px(150.)).child(Input::new(&self.detail.tag_input).id("tag-input").small())))
            .when(!suggestions.is_empty(), |this| {
                this.child(
                    h_flex()
                        .id("tag-suggestions")
                        .test_support()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .p_1()
                        .rounded_md()
                        .when(similar, |this| this.bg(theme.warning.opacity(0.15)))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(prompt))
                        .children(suggestions.into_iter().enumerate().map(|(ix, (name, count))| {
                            Button::new(("suggest-tag", ix))
                                .outline()
                                .xsmall()
                                .label(format!("#{name}  {count}"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.use_tag(name.clone(), window, cx);
                                }))
                        })),
                )
            })
    }

    pub(crate) fn render_folders(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Div {
        let folders = h_flex().flex_wrap().gap_1().items_center().children(library.folders_of(id).into_iter().map(|folder| {
            let folder_id = folder.id;
            removable(format!("remove-folder-{}", folder_id.0), folder.name.clone(), false, cx).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.edit(Edit::Folder, cx, move |library| library.remove_from_folder(id, folder_id));
                }),
            )
        }));
        section(tr!(cx, "item.folders"))
            .child(folders.child(div().w(px(170.)).child(Input::new(&self.detail.folder_input).id("folder-input").small())))
    }
}
