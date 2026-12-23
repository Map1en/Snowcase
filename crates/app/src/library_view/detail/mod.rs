mod booth;
mod files;
mod license;
mod note;
mod package_tree;
mod page;
mod tags;
mod unity;

pub(crate) use booth::BoothStatus;
pub(crate) use files::TreeNode;
pub(crate) use license::{answer_label, item_label};
#[cfg(test)]
pub(crate) use note::NOTE_PAUSE;
pub(crate) use page::PageView;
pub(crate) use unity::Importing;

use std::path::Path;

use gpui_kit::component::button::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::select::Select;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::snapshot::{Snapshot, item_node};
use snowcase_core::{BlobId, BlobLocation, FacetKey, ItemId, LocationState};
use snowcase_core::library::Edit;

use crate::i18n::tr;
use crate::library_view::*;
use crate::library_view::nav::folder_name;
use crate::library_view::widgets::*;

pub(crate) const DETAIL_WIDTH: f32 = 380.;

pub(crate) const ATTRIBUTE_ROWS: [(FacetKey, &str); 7] = [
    (FacetKey::Category, "filter.category"),
    (FacetKey::Target, "filter.target"),
    (FacetKey::Part, "facet.part"),
    (FacetKey::Color, "facet.color"),
    (FacetKey::Version, "facet.version"),
    (FacetKey::Role, "facet.role"),
    (FacetKey::Shop, "filter.shop"),
];

impl LibraryView {
    pub(crate) fn render_detail(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let item = library.item(id)?;
        let facts = library.facts(id).cloned().unwrap_or_default();
        let subtitle: Vec<String> = [
            facts.shop.clone(),
            facts.attribute(FacetKey::Version).map(|version| format!("v{version}")),
            Some(format_size(facts.size)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let main = library.main_file(id).and_then(|main| self.place(id, main.blob_id, library, cx));
        let title = h_flex()
            .items_start()
            .gap_3()
            .child(
                div()
                    .id("detail-cover")
                    .test_support()
                    .w(px(96.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.open_viewer(id, window, cx)))
                    .child(cover(library, id, px(96.), theme)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().font_semibold().line_height(px(22.)).line_clamp(3).child(item.title.clone()))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(subtitle.join(" · "))),
            )
            .child(
                Button::new("close-detail")
                    .ghost()
                    .compact()
                    .icon(IconName::Close)
                    .tooltip(tr!(cx, "action.close"))
                    .on_click(cx.listener(|this, _, window, cx| this.select(None, window, cx))),
            );
        let reveal = main.map(|Place { path, offline }| {
            Button::new("reveal-main")
                .outline()
                .small()
                .icon(IconName::FolderOpen)
                .label(if offline { tr!(cx, "root.offline") } else { tr!(cx, "action.reveal") })
                .tooltip(path.clone())
                .disabled(offline)
                .on_click(move |_, _, cx| cx.reveal_path(Path::new(&path)))
        });
        let header = v_flex()
            .gap_3()
            .p_4()
            .border_b_1()
            .border_color(theme.border)
            .child(title)
            .children(reveal);
        let body = v_flex()
            .id("detail-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_5()
            .p_4()
            .children(self.render_picked_part(id, library, cx))
            .child(self.render_tags(id, library, cx))
            .child(self.render_folders(id, library, cx))
            .child(self.render_note(cx))
            .child(self.render_attributes(id, library, cx))
            .children(self.render_license(id, library, cx))
            .child(self.render_files(id, library, cx));
        Some(
            v_flex()
                .id("detail")
                .test_support()
                .w(px(DETAIL_WIDTH))
                .flex_shrink_0()
                .h_full()
                .border_l_1()
                .border_color(theme.border)
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }

    fn render_picked_part(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let part = self.part.as_ref().filter(|part| part.node.item_id == id)?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let blob = part.node.blob_id?;
        let file = library.files(id).into_iter().find(|view| view.file.blob_id == blob).map(|view| snowcase_core::snapshot::shown_name(view.file).to_owned());
        let picture = div().size(px(64.)).flex_shrink_0().rounded_md().overflow_hidden().bg(theme.muted);
        let picture = match &part.preview {
            Some(hash) => picture.child(img(library.preview_path(hash)).size_full().object_fit(ObjectFit::Contain)),
            None => picture,
        };
        Some(
            h_flex()
                .id("picked-part")
                .p_2()
                .gap_3()
                .items_center()
                .rounded_md()
                .bg(theme.list_hover)
                .child(picture)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().font_semibold().truncate().child(part.name().to_owned()))
                        .children(file.map(|file| div().text_xs().text_color(muted).truncate().child(tr!(cx, "part.inside", file = file))))
                        .child(div().text_xs().text_color(muted).line_clamp(2).child(part.path.clone())),
                ),
        )
    }

    pub(crate) fn place(&self, id: ItemId, blob: BlobId, library: &Snapshot, cx: &App) -> Option<Place> {
        let file = library.files(id).into_iter().find(|view| view.file.blob_id == blob)?;
        self.place_of(&file.locations, library, cx)
    }

    pub(crate) fn place_of(&self, locations: &[&BlobLocation], library: &Snapshot, cx: &App) -> Option<Place> {
        let store = self.store.read(cx);
        locations
            .iter()
            .filter(|location| location.state == LocationState::Present)
            .map(|location| (location.root_id.is_some_and(|root| store.is_offline(root)), location))
            .min_by_key(|(offline, _)| *offline)
            .map(|(offline, location)| Place { path: library.location_path(location), offline })
    }

    pub(crate) fn render_attributes(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let facts = library.facts(id).cloned().unwrap_or_default();
        let mut rows = v_flex().gap_1();
        for (key, label) in ATTRIBUTE_ROWS {
            let values: Vec<(usize, String)> = facts
                .attributes
                .iter()
                .enumerate()
                .filter(|(_, (candidate, _))| *candidate == key)
                .map(|(ix, (_, value))| (ix, value.clone()))
                .collect();
            let shop = facts.shop.clone().filter(|_| key == FacetKey::Shop && values.is_empty());
            if values.is_empty() && shop.is_none() {
                continue;
            }
            let mut cell = h_flex().flex_1().min_w_0().flex_wrap().gap_1().items_center();
            for (ix, value) in values {
                let label = if key == FacetKey::Version { format!("v{value}") } else { value.clone() };
                let wanted = value.clone();
                let name = Button::new(("filter-by-attribute", ix))
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| this.show_attribute(key, &wanted, window, cx)));
                let (frame, remove) = chip(name, format!("remove-attribute-{ix}"), true, cx);
                cell = cell.child(frame.child(remove.on_click(cx.listener(move |this, _, _, cx| {
                    let value = value.clone();
                    this.edit(Edit::Attribute, cx, move |library| library.remove_facet(&item_node(id), key, &value));
                }))));
            }
            if let Some(shop) = shop {
                let wanted = shop.clone();
                cell = cell.child(
                    Button::new("filter-by-shop")
                        .ghost()
                        .compact()
                        .small()
                        .label(shop)
                        .tooltip(tr!(cx, "action.show_same"))
                        .on_click(cx.listener(move |this, _, window, cx| this.show_attribute(FacetKey::Shop, &wanted, window, cx))),
                );
            }
            rows = rows.child(attribute_row(tr!(cx, label), cell, theme));
        }
        let uses = library.uses(id);
        if !uses.is_empty() {
            let mut cell = h_flex().flex_1().min_w_0().flex_wrap().gap_1().items_center();
            for used in uses {
                let Some(project) = library.project(used.project) else {
                    continue;
                };
                let id = project.id;
                cell = cell.child(
                    Button::new(("used-in", id.0 as usize))
                        .ghost()
                        .compact()
                        .small()
                        .label(folder_name(&project.path))
                        .tooltip(tr!(cx, "project.matched", matched = used.matched, total = used.total, path = project.path))
                        .on_click(cx.listener(move |this, _, window, cx| this.show_project(id, window, cx))),
                );
            }
            rows = rows.child(attribute_row(tr!(cx, "project.used_in"), cell, theme));
        }
        if let Some(summary) = self.license_summary(id, library, cx) {
            rows = rows.child(attribute_row(tr!(cx, "license.label"), summary, theme));
        }
        let rows = rows.child(attribute_row("BOOTH".into(), self.render_booth(id, library, cx), theme));
        section(tr!(cx, "item.attributes")).child(rows).child(self.render_new_attribute(cx))
    }

    fn render_new_attribute(&self, cx: &Context<Self>) -> Div {
        if !self.adding_attribute {
            let open = Button::new("add-attribute")
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .label(tr!(cx, "attribute.add"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.adding_attribute = true;
                    this.attribute_value.update(cx, |input, cx| input.set_value("", window, cx));
                    this.attribute_key.update(cx, |select, cx| select.set_selected_index(None, window, cx));
                    cx.notify();
                }));
            return h_flex().child(open);
        }
        h_flex()
            .gap_2()
            .items_center()
            .child(div().w(px(110.)).child(Select::new(&self.attribute_key).id("attribute-key").placeholder(tr!(cx, "attribute.which")).small()))
            .child(div().flex_1().min_w_0().child(Input::new(&self.attribute_value).id("attribute-value").small()))
            .child(Button::new("attribute-cancel").ghost().xsmall().icon(IconName::Close).on_click(cx.listener(|this, _, _, cx| {
                this.adding_attribute = false;
                cx.notify();
            })))
    }

    pub(crate) fn save_attribute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.attribute_key.read(cx).selected_value();
        let key = picked.and_then(|picked| ATTRIBUTE_ROWS.iter().find(|(key, _)| key.as_str() == picked)).map(|(key, _)| *key);
        let value = self.attribute_value.read(cx).value().trim().to_owned();
        let (Some(id), Some(key)) = (self.selected, key.filter(|_| !value.is_empty())) else {
            return;
        };
        self.adding_attribute = false;
        self.attribute_value.update(cx, |input, cx| input.set_value("", window, cx));
        self.edit(Edit::Attribute, cx, move |library| library.add_attribute(id, key, &value));
        cx.notify();
    }

    pub(crate) fn show_attribute(&mut self, key: FacetKey, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.disk = None;
        self.tag_manager = None;
        self.filter.scope = snowcase_core::snapshot::Scope::All;
        let library = self.store.read(cx).snapshot();
        let is_shop = key == FacetKey::Shop
            && self.selected.zip(library).and_then(|(id, library)| library.facts(id)?.shop.as_deref()) == Some(value);
        if is_shop {
            self.pick_filter(FilterField::Shop, Some(value.to_owned()), window, cx);
        } else if key == FacetKey::Target {
            self.pick_filter(FilterField::Target, Some(value.to_owned()), window, cx);
        } else {
            self.pick_filter(FilterField::Target, None, window, cx);
            self.filter.attribute = Some((key, value.to_owned()));
            self.refresh(cx);
        }
    }

    pub(crate) fn attribute_choices(cx: &App) -> Vec<Choice> {
        ATTRIBUTE_ROWS.iter().map(|(key, label)| Choice { value: key.as_str().to_owned(), title: tr!(cx, *label) }).collect()
    }
}

pub(crate) struct Place {
    pub path: String,
    pub offline: bool,
}

fn attribute_row(label: SharedString, cell: impl IntoElement, theme: &Theme) -> Div {
    h_flex()
        .gap_2()
        .items_start()
        .child(
            div()
                .w(px(56.))
                .pt(px(3.))
                .flex_shrink_0()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(cell)
}
