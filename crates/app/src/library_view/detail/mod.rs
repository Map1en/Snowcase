mod booth;
mod files;
mod license;
mod note;
mod package_tree;
mod tags;

pub(crate) use booth::BoothStatus;
pub(crate) use files::TreeNode;
pub(crate) use license::{answer_label, item_label};
#[cfg(test)]
pub(crate) use note::NOTE_PAUSE;

use std::path::Path;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::snapshot::{Snapshot, item_node};
use snowcase_core::{BlobId, BlobLocation, FacetKey, ItemId, LocationState};
use snowcase_core::library::Edit;

use crate::i18n::tr;
use crate::library_view::*;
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
                cell = cell.child(removable(format!("remove-attribute-{ix}"), label, true, cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let value = value.clone();
                        this.edit(Edit::Attribute, cx, move |library| library.remove_facet(&item_node(id), key, &value));
                    }),
                ));
            }
            if let Some(shop) = shop {
                cell = cell.child(div().px_2().text_sm().child(shop));
            }
            rows = rows.child(attribute_row(tr!(cx, label), cell, theme));
        }
        if let Some(summary) = self.license_summary(id, library, cx) {
            rows = rows.child(attribute_row(tr!(cx, "license.label"), summary, theme));
        }
        section(tr!(cx, "item.attributes")).child(rows.child(attribute_row("BOOTH".into(), self.render_booth(id, library, cx), theme)))
    }
}

pub(crate) struct Place {
    pub path: String,
    pub offline: bool,
}

fn attribute_row(label: SharedString, cell: impl IntoElement, theme: &Theme) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .child(
            div()
                .w(px(56.))
                .flex_shrink_0()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(cell)
}
