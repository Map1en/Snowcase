use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::tr;
use crate::library_view::detail::ATTRIBUTE_ROWS;
use crate::library_view::license_filter::license_item_choices;
use crate::library_view::nav::folder_name;
use crate::library_view::*;

pub(crate) struct TopBarState {
    pub(super) nav_open: bool,
    pub(super) search: Entity<InputState>,
    selects: Vec<(FilterField, Choices)>,
    pub(super) license_item: Choices,
    more_filters: bool,
    license_filter_open: bool,
}

impl TopBarState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Self {
        let fields = [FilterField::Target, FilterField::Shop, FilterField::Tag];
        Self {
            nav_open: true,
            search: cx.new(|cx| InputState::new(window, cx)),
            selects: fields.map(|field| (field, cx.new(|cx| SelectState::new(Vec::new(), None, window, cx)))).into(),
            license_item: cx.new(|cx| SelectState::new(license_item_choices(cx), None, window, cx)),
            more_filters: false,
            license_filter_open: false,
        }
    }

    fn select(&self, field: FilterField) -> Option<&Choices> {
        self.selects.iter().find(|(known, _)| *known == field).map(|(_, select)| select)
    }

    pub(super) fn clear_search(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        self.search.update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub(super) fn clear(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        self.clear_search(window, cx);
        for (_, select) in &self.selects {
            select.update(cx, |select, cx| select.set_selected_index(None, window, cx));
        }
    }

    pub(super) fn pick(&self, field: FilterField, value: Option<&String>, window: &mut Window, cx: &mut Context<LibraryView>) {
        if let Some(select) = self.select(field) {
            select.update(cx, |select, cx| match value {
                Some(value) => select.set_selected_value(value, window, cx),
                None => select.set_selected_index(None, window, cx),
            });
        }
    }

    pub(super) fn set_choices(
        &self,
        choices: Vec<(FilterField, Vec<Choice>)>,
        tag: Option<String>,
        window: &mut Window,
        cx: &mut Context<LibraryView>,
    ) -> Vec<(FilterField, Option<String>)> {
        let items = license_item_choices(cx);
        self.license_item.update(cx, |select, cx| select.set_items(items, window, cx));
        let mut kept = Vec::new();
        for (field, items) in choices {
            let Some(select) = self.select(field) else {
                continue;
            };
            let value = select.update(cx, |select, cx| {
                select.set_items(items, window, cx);
                if let (FilterField::Tag, Some(tag)) = (field, &tag) {
                    select.set_selected_value(tag, window, cx);
                    return Some(tag.clone());
                }
                select.selected_value().cloned()
            });
            kept.push((field, value));
        }
        kept
    }

    pub(super) fn localize(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        set_placeholder(&self.search, "search.placeholder", window, cx);
    }

    pub(super) fn subscriptions(&self, window: &mut Window, cx: &mut Context<LibraryView>) -> Vec<Subscription> {
        let mut subscriptions = vec![
            cx.subscribe_in(&self.license_item, window, |_, _, _: &SelectEvent<Vec<Choice>>, _, cx| cx.notify()),
            cx.subscribe_in(&self.search, window, |this, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter.search = input.read(cx).value().to_string();
                    this.grid.fold_hits();
                    this.part = None;
                    this.refresh(cx);
                }
            }),
        ];
        for (field, select) in &self.selects {
            let field = *field;
            subscriptions.push(cx.subscribe_in(select, window, move |this, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                let SelectEvent::Confirm(value) = event;
                this.set_filter(field, value.clone());
                this.refresh(cx);
            }));
        }
        subscriptions
    }
}

impl LibraryView {
    pub(super) fn is_browsing(&self) -> bool {
        !self.disk.is_open() && !self.tags.is_open()
    }

    fn toggle_maybe(&mut self, cx: &mut Context<Self>) {
        self.filter.maybe_on_booth = !self.filter.maybe_on_booth;
        self.refresh(cx);
    }

    fn toggle_updates(&mut self, cx: &mut Context<Self>) {
        self.filter.updates = !self.filter.updates;
        self.refresh(cx);
    }

    fn toggle_unused(&mut self, cx: &mut Context<Self>) {
        self.filter.unused = !self.filter.unused;
        self.filter.project = None;
        self.refresh(cx);
    }

    fn toggle_unlinked(&mut self, cx: &mut Context<Self>) {
        self.filter.unlinked = !self.filter.unlinked;
        self.refresh(cx);
    }

    pub(crate) fn render_top_bar(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let active = self.active_filters();
        let updates = self.store.read(cx).snapshot().map(|library| library.update_count());
        let select = |field: FilterField, id: &'static str, label: SharedString| {
            self.top_bar.selects
                .iter()
                .find(|(candidate, _)| *candidate == field)
                .map(|(_, state)| {
                    div()
                        .w(px(170.))
                        .flex_shrink_0()
                        .child(Select::new(state).id(id).placeholder(label).cleanable(true).small())
                })
        };
        let count = active.len() + self.filter.license.len() + usize::from(self.filter.unlinked) + usize::from(self.filter.maybe_on_booth) + usize::from(self.filter.attribute.is_some())
            + usize::from(self.filter.project.is_some())
            + usize::from(self.filter.unused)
            + usize::from(self.filter.updates);
        let filter_label = if count == 0 {
            tr!(cx, "filter.more")
        } else {
            format!("{} · {count}", tr!(cx, "filter.more")).into()
        };
        let chips = active.into_iter().map(|(field, value)| {
            let (key, id) = match field {
                FilterField::Target => ("filter.target", "active-filter-target"),
                FilterField::Shop => ("filter.shop", "active-filter-shop"),
                FilterField::Tag => ("item.tags", "active-filter-tag"),
            };
            let shown = match field {
                FilterField::Tag => self
                    .store
                    .read(cx)
                    .snapshot()
                    .and_then(|library| {
                        library.tags().iter().find(|tag| tag.id.0.to_string() == value).map(|tag| format!("#{}", tag.name))
                    })
                    .unwrap_or(value),
                _ => value,
            };
            Button::new(id)
                .compact()
                .small()
                .primary()
                .label(format!("{}: {shown}  ×", tr!(cx, key)))
                .tooltip(tr!(cx, "action.remove"))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_filter(field, None, window, cx)))
        });
        let main = h_flex()
            .gap_2()
            .items_center()
            .px_4()
            .py_2()
            .child(
                Button::new("toggle-nav")
                    .ghost()
                    .compact()
                    .icon(IconName::PanelLeft)
                    .selected(self.top_bar.nav_open)
                    .tooltip(tr!(cx, "nav.toggle"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.top_bar.nav_open = !this.top_bar.nav_open;
                        cx.notify();
                    })),
            )
            .when(self.is_browsing(), |this| {
                this.child(
                    div()
                        .flex_1()
                        .min_w(px(240.))
                        .max_w(px(640.))
                        .child(Input::new(&self.top_bar.search).id("search").cleanable(true)),
                )
                .when(!self.filter.search.trim().is_empty(), |this| {
                    this.child(
                        Button::new("save-condition")
                            .ghost()
                            .small()
                            .label(tr!(cx, "condition.keep"))
                            .on_click(cx.listener(|this, _, window, cx| this.draft_search(window, cx))),
                    )
                })
                .child(
                    Button::new("more-filters")
                        .outline()
                        .small()
                        .icon(IconName::ChevronDown)
                        .label(filter_label)
                        .selected(self.top_bar.more_filters)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.top_bar.more_filters = !this.top_bar.more_filters;
                            cx.notify();
                        })),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .overflow_hidden()
                        .children(chips)
                        .children(self.filter.unlinked.then(|| {
                            Button::new("active-filter-unlinked")
                                .compact()
                                .small()
                                .primary()
                                .label(format!("{}  ×", tr!(cx, "filter.unlinked")))
                                .tooltip(tr!(cx, "action.remove"))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_unlinked(cx)))
                        }))
                        .children(self.filter.attribute.as_ref().map(|(key, value)| {
                            let label = ATTRIBUTE_ROWS.iter().find(|(known, _)| known == key).map_or("item.attributes", |(_, label)| *label);
                            Button::new("active-filter-attribute")
                                .compact()
                                .small()
                                .primary()
                                .label(format!("{}: {value}  ×", tr!(cx, label)))
                                .tooltip(tr!(cx, "action.remove"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.filter.attribute = None;
                                    this.pick_filter(FilterField::Target, None, window, cx);
                                }))
                        }))
                        .children(self.filter.project.map(|project| {
                            let name = self.store.read(cx).snapshot().and_then(|library| library.project(project)).map(|project| folder_name(&project.path));
                            Button::new("active-filter-project")
                                .compact()
                                .small()
                                .primary()
                                .label(format!("{}: {}  ×", tr!(cx, "project.used_in"), name.unwrap_or_default()))
                                .tooltip(tr!(cx, "action.remove"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.filter.project = None;
                                    this.refresh(cx);
                                }))
                        }))
                        .children(self.filter.unused.then(|| {
                            Button::new("active-filter-unused")
                                .compact()
                                .small()
                                .primary()
                                .label(format!("{}  ×", tr!(cx, "filter.unused")))
                                .tooltip(tr!(cx, "action.remove"))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_unused(cx)))
                        }))
                        .children(self.filter.maybe_on_booth.then(|| {
                            Button::new("active-filter-maybe")
                                .compact()
                                .small()
                                .primary()
                                .label(format!("{}  ×", tr!(cx, "filter.maybe_on_booth")))
                                .tooltip(tr!(cx, "action.remove"))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_maybe(cx)))
                        }))
                        .children(self.filter.updates.then(|| {
                            Button::new("active-filter-updates")
                                .compact()
                                .small()
                                .primary()
                                .label(format!("{}  ×", tr!(cx, "filter.updates")))
                                .tooltip(tr!(cx, "action.remove"))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_updates(cx)))
                        }))
                        .children(self.license_chips(cx)),
                )
            })
            .when(!self.is_browsing(), |this| this.child(div().flex_1()))
            .child(
                ButtonGroup::new("mode")
                    .outline()
                    .small()
                    .children([
                        Button::new("mode-library").label(tr!(cx, "nav.library")).selected(!self.disk.is_open()),
                        Button::new("mode-disk").label(tr!(cx, "mode.disk")).selected(self.disk.is_open()),
                    ])
                    .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                        this.set_disk_mode(selected.first() == Some(&1), cx);
                    })),
            );
        v_flex()
            .border_b_1()
            .border_color(theme.border)
            .child(main)
            .when(self.top_bar.more_filters && self.is_browsing(), |this| {
                this.child(
                    h_flex()
                        .id("more-filter-row")
                        .test_support()
                        .flex_wrap()
                        .gap_2()
                        .px_4()
                        .pb_2()
                        .children(select(FilterField::Target, "filter-target", tr!(cx, "filter.target")))
                        .children(select(FilterField::Shop, "filter-shop", tr!(cx, "filter.shop")))
                        .children(select(FilterField::Tag, "filter-tag", tr!(cx, "item.tags")))
                        .child(
                            Button::new("filter-unlinked")
                                .ghost()
                                .small()
                                .label(tr!(cx, "filter.unlinked"))
                                .selected(self.filter.unlinked)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_unlinked(cx))),
                        )
                        .child(
                            Button::new("filter-maybe")
                                .ghost()
                                .small()
                                .label(tr!(cx, "filter.maybe_on_booth"))
                                .selected(self.filter.maybe_on_booth)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_maybe(cx))),
                        )
                        .children(updates.filter(|count| *count > 0 || self.filter.updates).map(|count| {
                            Button::new("filter-updates")
                                .ghost()
                                .small()
                                .label(format!("{} · {count}", tr!(cx, "filter.updates")))
                                .tooltip(tr!(cx, "booth.update_tip"))
                                .selected(self.filter.updates)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_updates(cx)))
                        }))
                        .when(self.store.read(cx).snapshot().is_some_and(|library| library.projects().next().is_some()), |this| {
                            this.child(
                                Button::new("filter-unused")
                                    .ghost()
                                    .small()
                                    .label(tr!(cx, "filter.unused"))
                                    .selected(self.filter.unused)
                                    .disabled(!self.filter.unused && self.store.read(cx).snapshot().is_none_or(|library| !library.usage_is_known()))
                                    .tooltip(tr!(cx, "filter.unused_tip"))
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_unused(cx))),
                            )
                        })
                        .child(
                            Button::new("license-filter-toggle")
                                .ghost()
                                .small()
                                .label(tr!(cx, "license.label"))
                                .selected(self.top_bar.license_filter_open)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.top_bar.license_filter_open = !this.top_bar.license_filter_open;
                                    cx.notify();
                                })),
                        ),
                )
                .when(self.top_bar.license_filter_open, |this| this.child(self.render_license_filter(cx)))
            })
            .children(
                self.store
                    .read(cx)
                    .snapshot()
                    .filter(|_| self.is_browsing())
                    .and_then(|library| self.render_conditions(library, cx)),
            )
    }
}
