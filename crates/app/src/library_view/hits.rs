use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::button::*;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::ItemId;
use snowcase_core::snapshot::{Part, Snapshot, item_node};

use crate::i18n::tr;
use crate::library_view::grid::{GRID_GAP, GRID_PADDING, card_meta, hit_label};
use crate::library_view::widgets::*;
use crate::library_view::*;

const PART_WIDTH: f32 = 120.;
const PART_HEIGHT: f32 = 136.;
const PART_PICTURE: f32 = 88.;
const PART_GAP: f32 = 8.;
const BLOCK_PADDING: f32 = 12.;
const HEAD_HEIGHT: f32 = 44.;
pub(crate) const PARTS_LISTED: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Strip {
    pub shown: usize,
    pub rows: usize,
}

pub(crate) fn strip(parts: usize, columns: usize, open: bool) -> Strip {
    let shown = match (parts > columns, open) {
        (false, _) => parts,
        (true, true) => parts.min(PARTS_LISTED),
        (true, false) => (columns - 1).max(1),
    };
    let cells = shown + usize::from(shown < parts);
    Strip { shown, rows: cells.div_ceil(columns) }
}

fn block_height(strip: Strip) -> f32 {
    let parts = strip.rows as f32 * (PART_HEIGHT + PART_GAP);
    BLOCK_PADDING * 2. + HEAD_HEIGHT + parts
}

impl LibraryView {
    fn part_columns(&self) -> usize {
        let usable = f32::from(self.grid.width) - (GRID_PADDING + BLOCK_PADDING) * 2. + PART_GAP;
        ((usable / (PART_WIDTH + PART_GAP)).floor() as usize).max(1)
    }

    pub(crate) fn render_hits(&self, cx: &Context<Self>) -> AnyElement {
        let columns = self.part_columns();
        let sizes: Vec<_> = self
            .grid.rows
            .iter()
            .zip(&self.grid.parts)
            .map(|(id, parts)| {
                let height = block_height(strip(parts.len(), columns, self.grid.open_hits.contains(id)));
                size(self.grid.width, px(height + GRID_GAP))
            })
            .collect();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .image_cache(retain_all(SharedString::from(format!("hits-{}-{:?}-{:?}", self.filter.search, self.filter.conditions, self.filter.tag))))
            .child(self.measure_width(cx))
            .child(
                v_virtual_list(cx.entity(), "asset-hits", Rc::new(sizes), move |this, range, _, cx| {
                    this.show_rows(range.clone(), cx);
                    let store = this.store.read(cx);
                    let Some(library) = store.snapshot() else {
                        return Vec::new();
                    };
                    range.map(|ix| this.render_hit(ix, columns, library, cx)).collect()
                })
                .track_scroll(&self.grid.scroll)
                .size_full(),
            )
            .child(Scrollbar::vertical(&self.grid.scroll))
            .into_any_element()
    }

    fn render_hit(&self, ix: usize, columns: usize, library: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (Some(item), Some(parts)) = (self.grid.rows.get(ix).and_then(|id| library.item(*id)), self.grid.parts.get(ix)) else {
            return div().into_any_element();
        };
        let id = item.id;
        let selected = self.selected == Some(id);
        let open = self.grid.open_hits.contains(&id);
        let strip = strip(parts.len(), columns, open);
        let reason = parts.is_empty().then(|| library.reason(id, &self.filter)).flatten();
        let notes: Vec<SharedString> =
            reason.map(|hit| hit_label(&hit, cx)).into_iter().chain(self.license_note(id, library, cx)).collect();
        let head = h_flex()
            .id(("asset", ix))
            .test_support()
            .h(px(HEAD_HEIGHT))
            .gap_3()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .hover(|this| this.bg(theme.list_hover))
            .child(mini_cover(library, item, px(40.), theme))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(180.))
                    .child(div().text_sm().font_semibold().truncate().child(item.title.clone()))
                    .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(card_meta(library, id))),
            )
            .when(!notes.is_empty(), |this| {
                this.child(
                    div()
                        .id(("hit", ix))
                        .test_support()
                        .max_w(px(420.))
                        .min_w_0()
                        .px_1p5()
                        .rounded_sm()
                        .text_xs()
                        .bg(theme.accent)
                        .text_color(theme.accent_foreground)
                        .truncate()
                        .child(notes.join(" · ")),
                )
            })
            .child(self.render_choice(("choose", ix), item_node(id), cx))
            .on_click(cx.listener(move |this, _, window, cx| this.select(Some(id), window, cx)));
        let more = parts.len() - strip.shown;
        div()
            .px(px(GRID_PADDING))
            .pt(px(GRID_GAP))
            .child(
                v_flex()
                    .h(px(block_height(strip)))
                    .p(px(BLOCK_PADDING - 1.))
                    .rounded_lg()
                    .border_1()
                    .border_color(if selected { theme.primary } else { theme.border })
                    .child(head)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_start()
                            .gap(px(PART_GAP))
                            .pt(px(PART_GAP))
                            .children(
                                parts.iter().take(strip.shown).enumerate().map(|(n, part)| self.render_part((ix, n), id, part, library, cx)),
                            )
                            .when(more > 0, |this| {
                                this.child(
                                    Button::new(("more-parts", ix))
                                        .outline()
                                        .w(px(PART_WIDTH))
                                        .h(px(PART_HEIGHT))
                                        .label(if open {
                                            tr!(cx, "tree.more", count = more)
                                        } else {
                                            format!("+{more}").into()
                                        })
                                        .disabled(open)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.grid.open_hits.insert(id);
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_part(&self, (ix, n): (usize, usize), id: ItemId, part: &Part, library: &Snapshot, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let selected = self.selected == Some(id) && self.part.as_ref().is_some_and(|shown| shown.node == part.node);
        let (kind, color) = if part.stands_alone {
            (tr!(cx, "part.alone"), theme.info)
        } else {
            (tr!(cx, "part.within"), theme.muted_foreground)
        };
        let extension = Path::new(&part.path).extension().map(|text| text.to_string_lossy().to_uppercase()).unwrap_or_default();
        let blank = {
            let muted = theme.muted_foreground;
            move || {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child(extension.clone())
                    .into_any_element()
            }
        };
        let picture = match &part.preview {
            Some(hash) => img(library.preview_path(hash))
                .size_full()
                .aspect_ratio((PART_WIDTH - 2.) / PART_PICTURE)
                .object_fit(ObjectFit::Contain)
                .with_fallback(blank)
                .into_any_element(),
            None => blank(),
        };
        let picked = part.clone();
        let tags = part.tags.iter().map(|tag| format!("#{tag}")).collect::<Vec<_>>().join(" ");
        let shown = SharedString::from(part.path.clone());
        v_flex()
            .id(SharedString::from(format!("part-{ix}-{n}")))
            .test_support()
            .relative()
            .w(px(PART_WIDTH))
            .h(px(PART_HEIGHT))
            .rounded_md()
            .border_1()
            .border_color(if selected { theme.primary } else { theme.border })
            .overflow_hidden()
            .cursor_pointer()
            .hover(|this| this.bg(theme.list_hover))
            .tooltip(move |window, cx| Tooltip::new(shown.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select(Some(id), window, cx);
                this.part = Some(picked.clone());
            }))
            .child(
                div()
                    .relative()
                    .h(px(PART_PICTURE))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .bg(theme.muted)
                    .child(picture)
                    .when(!tags.is_empty(), |this| {
                        this.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .px_1p5()
                                .text_xs()
                                .truncate()
                                .bg(gpui_kit::black().opacity(0.6))
                                .text_color(gpui_kit::white())
                                .child(tags),
                        )
                    }),
            )
            .child(
                v_flex()
                    .px_1p5()
                    .pt_1()
                    .gap_0p5()
                    .items_start()
                    .text_xs()
                    .child(div().w_full().truncate().child(part.name().to_owned()))
                    .child(div().px_1().rounded_sm().bg(color.opacity(0.14)).text_color(color).child(kind)),
            )
            .child(
                div()
                    .absolute()
                    .top_1()
                    .right_1()
                    .child(self.render_choice(SharedString::from(format!("choose-part-{ix}-{n}")), part.node.clone(), cx)),
            )
    }
}

#[cfg(test)]
mod tests;
