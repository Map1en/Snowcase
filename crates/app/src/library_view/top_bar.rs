use gpui_kit::component::button::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::select::Select;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::tr;
use crate::library_view::detail::ATTRIBUTE_ROWS;
use crate::library_view::nav::folder_name;
use crate::library_view::*;

impl LibraryView {
    fn is_browsing(&self) -> bool {
        self.disk.is_none() && self.tag_manager.is_none()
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
            self.selects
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
                    .selected(self.nav_open)
                    .tooltip(tr!(cx, "nav.toggle"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.nav_open = !this.nav_open;
                        cx.notify();
                    })),
            )
            .when(self.is_browsing(), |this| {
                this.child(
                    div()
                        .flex_1()
                        .min_w(px(240.))
                        .max_w(px(640.))
                        .child(Input::new(&self.search).id("search").cleanable(true)),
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
                        .selected(self.more_filters)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.more_filters = !this.more_filters;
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
                        Button::new("mode-library").label(tr!(cx, "nav.library")).selected(self.disk.is_none()),
                        Button::new("mode-disk").label(tr!(cx, "mode.disk")).selected(self.disk.is_some()),
                    ])
                    .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                        this.set_disk_mode(selected.first() == Some(&1), cx);
                    })),
            );
        v_flex()
            .border_b_1()
            .border_color(theme.border)
            .child(main)
            .when(self.more_filters && self.is_browsing(), |this| {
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
                                .selected(self.license_filter_open)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.license_filter_open = !this.license_filter_open;
                                    cx.notify();
                                })),
                        ),
                )
                .when(self.license_filter_open, |this| this.child(self.render_license_filter(cx)))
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
