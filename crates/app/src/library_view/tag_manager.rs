use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::TagId;
use snowcase_core::tag_key;
use snowcase_core::snapshot::{Snapshot, TagUse};
use snowcase_core::library::Edit;

use crate::i18n::tr;
use crate::library_view::grid::{GRID_PADDING, centered};
use crate::library_view::*;

const TAG_ROW_HEIGHT: f32 = 38.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagSort {
    Uses,
    Recent,
    Name,
}

const SORTS: [(TagSort, &str, &str); 3] = [
    (TagSort::Uses, "tag-sort-uses", "tags.sort_uses"),
    (TagSort::Recent, "tag-sort-recent", "tags.sort_recent"),
    (TagSort::Name, "tag-sort-name", "item.name"),
];

pub(crate) struct TagManager {
    pub sort: TagSort,
    pub rows: Vec<TagUse>,
    pub picked: BTreeSet<TagId>,
    pub renaming: Option<TagId>,
    scroll: VirtualListScrollHandle,
}

pub(crate) struct TagState {
    find: Entity<InputState>,
    pub(super) manager: Option<TagManager>,
    rename: Entity<InputState>,
}

impl TagState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Self {
        Self {
            find: cx.new(|cx| InputState::new(window, cx)),
            manager: None,
            rename: cx.new(|cx| InputState::new(window, cx)),
        }
    }

    pub(super) fn localize(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        set_placeholder(&self.find, "tags.find", window, cx);
    }

    pub(super) fn subscriptions(&self, window: &mut Window, cx: &mut Context<LibraryView>) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(&self.find, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_tags(cx);
                }
            }),
            cx.subscribe_in(&self.rename, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.finish_rename(window, cx);
                }
            }),
        ]
    }

    pub(super) fn is_open(&self) -> bool {
        self.manager.is_some()
    }

    pub(super) fn close(&mut self) {
        self.manager = None;
    }
}

impl LibraryView {
    pub(crate) fn open_tag_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disk.close();
        self.tags.find.update(cx, |input, cx| input.set_value("", window, cx));
        self.tags.manager = Some(TagManager {
            sort: TagSort::Uses,
            rows: Vec::new(),
            picked: BTreeSet::new(),
            renaming: None,
            scroll: VirtualListScrollHandle::new(),
        });
        self.refresh_tags(cx);
    }

    pub(crate) fn refresh_tags(&mut self, cx: &mut Context<Self>) {
        let find = tag_key(&self.tags.find.read(cx).value());
        let (Some(manager), Some(library)) = (&mut self.tags.manager, self.store.read(cx).snapshot()) else {
            return;
        };
        let mut rows = library.tag_uses();
        manager.picked.retain(|tag| rows.iter().any(|row| row.tag.id == *tag));
        manager.renaming = manager.renaming.filter(|tag| rows.iter().any(|row| row.tag.id == *tag));
        rows.retain(|row| row.tag.key.contains(&find));
        rows.sort_by(|a, b| {
            let name = || a.tag.key.cmp(&b.tag.key);
            match manager.sort {
                TagSort::Uses => Reverse(a.items).cmp(&Reverse(b.items)).then_with(name),
                TagSort::Recent => Reverse(a.last_use).cmp(&Reverse(b.last_use)).then_with(name),
                TagSort::Name => name(),
            }
        });
        manager.rows = rows;
        cx.notify();
    }

    fn pick_tags(&mut self, tags: impl IntoIterator<Item = TagId>, cx: &mut Context<Self>) {
        if let Some(manager) = &mut self.tags.manager {
            manager.picked.extend(tags);
        }
        cx.notify();
    }

    fn start_rename(&mut self, tag: TagId, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(manager) = &mut self.tags.manager {
            manager.renaming = Some(tag);
        }
        self.tags.rename.update(cx, |input, cx| {
            input.set_value(name.to_owned(), window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.tags.rename.read(cx).value().trim().to_owned();
        let Some(tag) = self.tags.manager.as_ref().and_then(|manager| manager.renaming).filter(|_| !name.is_empty()) else {
            return;
        };
        let taken = self.store.read(cx).snapshot().and_then(|library| library.tag_with_name(&name)).filter(|other| other.id != tag);
        if let Some(other) = taken.cloned() {
            self.merge_tags([tag].into(), other.id, &other.name, window, cx);
            return;
        }
        if let Some(manager) = &mut self.tags.manager {
            manager.renaming = None;
        }
        self.edit(Edit::Tags, cx, move |library| library.rename_tag(tag, &name));
    }

    fn merge_tags(&mut self, tags: BTreeSet<TagId>, into: TagId, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let others: Vec<TagId> = tags.into_iter().filter(|tag| *tag != into).collect();
        let message = tr!(cx, "tags.merge_confirm", count = others.len(), name = name);
        let detail = tr!(cx, "tags.merge_detail");
        self.confirm_tags(&message, &detail, tr!(cx, "tags.merge"), window, cx, move |this, window, cx| {
            if this.filter.tag.is_some_and(|tag| others.contains(&tag)) {
                this.pick_filter(FilterField::Tag, Some(into.0.to_string()), window, cx);
            }
            if let Some(manager) = this.tags.manager.as_mut().filter(|manager| manager.picked.contains(&into)) {
                manager.picked.clear();
            }
            this.edit(Edit::Tags, cx, move |library| library.merge_tags(&others, into));
        });
    }

    fn delete_tag(&mut self, row: &TagUse, window: &mut Window, cx: &mut Context<Self>) {
        let tag = row.tag.id;
        let message = tr!(cx, "tags.delete_confirm", name = row.tag.name);
        let detail = tr!(cx, "tags.delete_detail", count = row.items);
        self.confirm_tags(&message, &detail, tr!(cx, "tags.delete"), window, cx, move |this, _, cx| {
            this.edit(Edit::Tags, cx, move |library| library.delete_tag(tag));
        });
    }

    fn confirm_tags(
        &mut self,
        message: &str,
        detail: &str,
        confirm: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let cancel = tr!(cx, "action.cancel");
        let answer = window.prompt(PromptLevel::Warning, message, Some(detail), &[confirm.as_ref(), cancel.as_ref()], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| {
                    then(this, window, cx);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn render_tag_manager(&self, manager: &TagManager, library: &Snapshot, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let head = h_flex()
            .gap_3()
            .items_center()
            .px(px(GRID_PADDING))
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(div().text_sm().font_semibold().child(format!("{} · {}", tr!(cx, "item.my_tags"), library.tags().len())))
            .child(div().w(px(220.)).child(Input::new(&self.tags.find).id("tag-find").cleanable(true).small()))
            .child(div().flex_1())
            .child(ButtonGroup::new("tag-sort").ghost().small().children(SORTS.map(|(sort, id, key)| {
                Button::new(id).label(tr!(cx, key)).selected(manager.sort == sort)
            })).on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                if let (Some(manager), Some((sort, ..))) = (&mut this.tags.manager, selected.first().and_then(|ix| SORTS.get(*ix))) {
                    manager.sort = *sort;
                }
                this.refresh_tags(cx);
            })))
            .child(Button::new("close-tags").outline().small().label(tr!(cx, "condition.done")).on_click(cx.listener(
                |this, _, _, cx| {
                    this.tags.close();
                    cx.notify();
                },
            )));
        let body = if manager.rows.is_empty() {
            centered("no-tags", tr!(cx, "tags.none"), theme.muted_foreground)
        } else {
            let sizes = Rc::new(vec![size(px(0.), px(TAG_ROW_HEIGHT)); manager.rows.len()]);
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(
                    v_virtual_list(cx.entity(), "tag-list", sizes, |this, range, _, cx| {
                        let Some(manager) = &this.tags.manager else {
                            return Vec::new();
                        };
                        range.filter_map(|ix| Some(this.render_tag_row(ix, manager.rows.get(ix)?, manager, cx))).collect()
                    })
                    .track_scroll(&manager.scroll)
                    .size_full(),
                )
                .child(Scrollbar::vertical(&manager.scroll))
                .into_any_element()
        };
        v_flex().flex_1().min_w_0().h_full().child(head).child(body).children(self.render_tag_merge(manager, library, cx))
    }

    fn render_tag_row(&self, ix: usize, row: &TagUse, manager: &TagManager, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let tag = row.tag.id;
        let mut uses = tr!(cx, "tags.items", count = row.items).to_string();
        if row.files > 0 {
            uses.push_str(&format!(" · {}", tr!(cx, "tags.files", count = row.files)));
        }
        let near = row.near.iter().take(3).map(|other| {
            let id = other.id;
            Button::new(SharedString::from(format!("near-tag-{ix}-{}", id.0)))
                .outline()
                .xsmall()
                .label(format!("#{}", other.name))
                .tooltip(tr!(cx, "tags.pick_near"))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_tags([tag, id], cx)))
        });
        let name = if manager.renaming == Some(tag) {
            div().w_full().child(Input::new(&self.tags.rename).id("tag-rename").small()).into_any_element()
        } else {
            h_flex()
                .child(Button::new(("tag-name", ix)).ghost().small().label(format!("#{}", row.tag.name)).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.show_tag(tag, window, cx);
                    },
                )))
                .into_any_element()
        };
        let (old_name, doomed) = (row.tag.name.clone(), row.clone());
        h_flex()
            .id(("tag-row", ix))
            .test_support()
            .w_full()
            .h(px(TAG_ROW_HEIGHT))
            .px(px(GRID_PADDING))
            .gap_3()
            .items_center()
            .text_sm()
            .border_b_1()
            .border_color(theme.border.opacity(0.5))
            .hover(|this| this.bg(theme.list_hover))
            .child(Checkbox::new(("pick-tag", ix)).checked(manager.picked.contains(&tag)).on_click(cx.listener(
                move |this, checked: &bool, _, cx| {
                    if let Some(manager) = &mut this.tags.manager {
                        if *checked {
                            manager.picked.insert(tag);
                        } else {
                            manager.picked.remove(&tag);
                        }
                    }
                    cx.notify();
                },
            )))
            .child(div().w(px(170.)).flex_shrink_0().overflow_hidden().child(name))
            .child(div().w(px(110.)).flex_shrink_0().text_xs().text_color(theme.muted_foreground).child(uses))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .overflow_hidden()
                    .when(!row.near.is_empty(), |this| {
                        this.child(div().text_xs().text_color(theme.muted_foreground).child(tr!(cx, "tags.near")))
                    })
                    .children(near),
            )
            .child(Button::new(("rename-tag", ix)).ghost().xsmall().label(tr!(cx, "tags.rename")).on_click(cx.listener(
                move |this, _, window, cx| {
                    if this.tags.manager.as_ref().is_some_and(|manager| manager.renaming == Some(tag)) {
                        this.finish_rename(window, cx);
                    } else {
                        this.start_rename(tag, &old_name, window, cx);
                    }
                },
            )))
            .child(
                Button::new(("delete-tag", ix))
                    .ghost()
                    .xsmall()
                    .label(tr!(cx, "tags.delete"))
                    .on_click(cx.listener(move |this, _, window, cx| this.delete_tag(&doomed, window, cx))),
            )
            .into_any_element()
    }

    fn render_tag_merge(&self, manager: &TagManager, library: &Snapshot, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        if manager.picked.len() < 2 {
            return None;
        }
        let theme = cx.theme();
        let picked: Vec<_> = library.tags().iter().filter(|tag| manager.picked.contains(&tag.id)).cloned().collect();
        Some(
            h_flex()
                .id("merge-tags")
                .test_support()
                .flex_wrap()
                .gap_2()
                .items_center()
                .px(px(GRID_PADDING))
                .py_2()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.primary.opacity(0.06))
                .child(div().text_sm().font_semibold().child(tr!(cx, "tags.keep", count = picked.len())))
                .children(picked.into_iter().map(|tag| {
                    Button::new(("keep-tag", tag.id.0 as usize)).outline().small().label(format!("#{}", tag.name)).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let picked = this.tags.manager.as_ref().map(|manager| manager.picked.clone()).unwrap_or_default();
                            this.merge_tags(picked, tag.id, &tag.name, window, cx);
                        },
                    ))
                }))
                .child(div().flex_1())
                .child(Button::new("merge-clear").ghost().small().label(tr!(cx, "batch.clear")).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(manager) = &mut this.tags.manager {
                            manager.picked.clear();
                        }
                        cx.notify();
                    },
                ))),
        )
    }
}
