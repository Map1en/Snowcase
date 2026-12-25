use std::rc::Rc;

use gpui_kit::component::button::*;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::snapshot::{Hit, Listed, Snapshot, SortKey, item_node};
use snowcase_core::{FacetKey, ItemId};

use crate::i18n::tr;
use crate::library_store::LibraryStore;
use crate::library_view::*;
use crate::library_view::widgets::*;
use crate::utils::prefs;

pub(crate) const CARD_WIDTH: f32 = 172.;

pub(crate) const CARD_HEIGHT: f32 = 244.;

pub(crate) const GRID_GAP: f32 = 12.;

pub(crate) const GRID_PADDING: f32 = 16.;

pub(crate) const ROW_HEIGHT: f32 = 36.;

pub(crate) const MIN_COLUMN_WIDTH: f32 = 48.;

pub(crate) const COLUMN_SORTS: [SortKey; 6] =
    [SortKey::Name, SortKey::Shop, SortKey::Version, SortKey::Kind, SortKey::Size, SortKey::Booth];

#[derive(Clone)]
pub(crate) struct ResizeColumn(usize);

impl Render for ResizeColumn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

const VIEW_PREFS: &str = "library.view";

const COLUMN_WIDTHS: [f32; 5] = [140., 70., 110., 80., 110.];

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct ViewPrefs {
    pub(super) list_view: bool,
    pub(super) sort: SortKey,
    pub(super) reversed: bool,
    widths: [f32; 5],
}

impl Default for ViewPrefs {
    fn default() -> Self {
        Self { list_view: false, sort: SortKey::Added, reversed: false, widths: COLUMN_WIDTHS }
    }
}

pub(crate) struct GridState {
    pub(super) rows: Vec<ItemId>,
    pub(super) parts: Vec<Vec<Part>>,
    pub(super) view: ViewPrefs,
    pub(super) width: Pixels,
    pub(super) scroll: VirtualListScrollHandle,
    pub(super) open_hits: HashSet<ItemId>,
    resize_origin: Option<(Pixels, f32)>,
    looking_for_parts: bool,
    visible: std::ops::Range<usize>,
    listed: Option<(Filter, SortKey, bool)>,
}

impl GridState {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            rows: Vec::new(),
            parts: Vec::new(),
            view: prefs::get(VIEW_PREFS, cx).unwrap_or_default(),
            width: px(0.),
            scroll: VirtualListScrollHandle::new(),
            open_hits: HashSet::new(),
            resize_origin: None,
            looking_for_parts: false,
            visible: 0..0,
            listed: None,
        }
    }

    pub(super) fn fold_hits(&mut self) {
        self.open_hits.clear();
    }

    fn save_view(&self, cx: &mut App) {
        prefs::set(VIEW_PREFS, &self.view, cx);
    }

    pub(super) fn list(&mut self, library: &Snapshot, filter: &Filter) {
        let Listed { rows, parts } = library.list(filter, self.view.sort, self.view.reversed);
        self.rows = rows;
        self.looking_for_parts = parts.is_some();
        self.parts = parts.unwrap_or_default();
        self.visible = 0..0;
        let listed = Some((filter.clone(), self.view.sort, self.view.reversed));
        if self.listed != listed {
            self.listed = listed;
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }
}

impl LibraryView {
    pub(crate) fn render_results_bar(&self, total: usize, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let sort = self.grid.view.sort;
        let descending = self.descending();
        h_flex()
            .gap_2()
            .items_center()
            .px(px(GRID_PADDING))
            .py_1p5()
            .border_b_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .id("result-count")
                    .flex_1()
                    .child(tr!(cx, "status.count", shown = self.grid.rows.len(), total = total)),
            )
            .when(!self.grid.rows.is_empty(), |this| {
                this.child(
                    Button::new("choose-all")
                        .ghost()
                        .small()
                        .label(tr!(cx, "batch.all"))
                        .on_click(cx.listener(|this, _, _, cx| this.choose_all(cx))),
                )
            })
            .child(
                ButtonGroup::new("sort")
                    .ghost()
                    .compact()
                    .children([
                        Button::new("sort-added")
                            .label(tr!(cx, "sort.newest"))
                            .selected(sort == SortKey::Added),
                        Button::new("sort-name")
                            .label(tr!(cx, "item.name"))
                            .selected(sort == SortKey::Name),
                        Button::new("sort-size")
                            .label(tr!(cx, "item.size"))
                            .selected(sort == SortKey::Size),
                    ])
                    .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                        this.grid.view.sort = match selected.first() {
                            Some(1) => SortKey::Name,
                            Some(2) => SortKey::Size,
                            _ => SortKey::Added,
                        };
                        this.grid.view.reversed = false;
                        this.grid.save_view(cx);
                        this.refresh(cx);
                    })),
            )
            .child(
                Button::new("sort-direction")
                    .ghost()
                    .compact()
                    .icon(if descending { IconName::SortDescending } else { IconName::SortAscending })
                    .tooltip(tr!(cx, "sort.direction"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.grid.view.reversed = !this.grid.view.reversed;
                        this.grid.save_view(cx);
                        this.refresh(cx);
                    })),
            )
            .child(
                ButtonGroup::new("view")
                    .outline()
                    .compact()
                    .children([
                        Button::new("view-grid")
                            .icon(IconName::LayoutDashboard)
                            .tooltip(tr!(cx, "view.grid"))
                            .selected(!self.grid.view.list_view),
                        Button::new("view-list")
                            .icon(IconName::Menu)
                            .tooltip(tr!(cx, "view.list"))
                            .selected(self.grid.view.list_view),
                    ])
                    .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                        this.grid.view.list_view = selected.first() == Some(&1);
                        this.grid.save_view(cx);
                        cx.notify();
                    })),
            )
    }

    fn columns(&self) -> usize {
        let usable = f32::from(self.grid.width) - GRID_PADDING * 2. + GRID_GAP;
        ((usable / (CARD_WIDTH + GRID_GAP)).floor() as usize).max(1)
    }

    pub(crate) fn scroll_to_row(&self, ix: usize) {
        self.grid.scroll.scroll_to_item(if self.grid.view.list_view { ix } else { ix / self.columns() }, ScrollStrategy::Center);
    }

    fn card_to_keep_in_view(&mut self, width: Pixels) -> Option<usize> {
        let before = self.columns();
        self.grid.width = width;
        let selected = self.selected.and_then(|id| self.grid.rows.iter().position(|row| *row == id));
        selected.filter(|_| self.columns() != before)
    }

    pub(crate) fn show_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let range = range.start.min(self.grid.rows.len())..range.end.min(self.grid.rows.len());
        if self.grid.visible != range {
            let shown = self.grid.rows[range.clone()].to_vec();
            self.grid.visible = range;
            self.store.update(cx, |store, _| store.set_visible(shown));
        }
    }

    pub(crate) fn measure_width(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        canvas(
            move |bounds, _, cx| {
                let resized = view.update(cx, |this, _| {
                    (this.grid.width != bounds.size.width).then(|| this.card_to_keep_in_view(bounds.size.width))
                });
                if let Ok(Some(kept)) = resized {
                    let view = view.clone();
                    cx.defer(move |cx| {
                        view.update(cx, |this, cx| {
                            if let Some(ix) = kept {
                                this.scroll_to_row(ix);
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    pub(crate) fn license_note(&self, id: ItemId, library: &Snapshot, cx: &App) -> Option<SharedString> {
        license_filter::marks_label(library.license_fit(id, &self.filter)?, cx)
    }

    pub(crate) fn render_grid(&self, cx: &Context<Self>) -> AnyElement {
        let columns = self.columns();
        let sizes = Rc::new(vec![
            size(self.grid.width, px(CARD_HEIGHT + GRID_GAP));
            self.grid.rows.len().div_ceil(columns)
        ]);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(self.measure_width(cx))
            .child(
                v_virtual_list(cx.entity(), "asset-grid", sizes, move |this, range, _, cx| {
                    this.show_rows(range.start * columns..range.end * columns, cx);
                    let store = this.store.read(cx);
                    let Some(library) = store.snapshot() else {
                        return Vec::new();
                    };
                    range
                        .map(|row| {
                            let start = row * columns;
                            let end = (start + columns).min(this.grid.rows.len());
                            h_flex()
                                .gap(px(GRID_GAP))
                                .px(px(GRID_PADDING))
                                .pt(px(GRID_GAP))
                                .children((start..end).map(|ix| this.render_card(ix, library, cx)))
                        })
                        .collect()
                })
                .track_scroll(&self.grid.scroll)
                .size_full(),
            )
            .child(Scrollbar::vertical(&self.grid.scroll))
            .into_any_element()
    }

    pub(crate) fn render_card(&self, ix: usize, library: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(item) = self.grid.rows.get(ix).and_then(|id| library.item(*id)) else {
            return div().into_any_element();
        };
        let id = item.id;
        let selected = self.selected == Some(id);
        let note = self.license_note(id, library, cx);
        let group = SharedString::from(format!("card-{ix}"));
        let choosing = !self.chosen.is_empty();
        v_flex()
            .id(("asset", ix))
            .group(group.clone())
            .test_support()
            .w(px(CARD_WIDTH))
            .h(px(CARD_HEIGHT))
            .gap_1()
            .p_1()
            .rounded_lg()
            .border_2()
            .cursor_pointer()
            .border_color(if selected { theme.primary } else { transparent_black() })
            .when(selected, |this| this.bg(theme.primary.opacity(0.06)))
            .when(!selected, |this| this.hover(|this| this.bg(theme.list_hover)))
            .child(
                div()
                    .relative()
                    .child(cover(library, id, px(150.), theme))
                    .child(
                        div()
                            .absolute()
                            .top_1()
                            .left_1()
                            .when(!choosing, |this| this.opacity(0.).group_hover(group, |this| this.opacity(1.)))
                            .child(self.render_choice(("choose", ix), item_node(id), cx)),
                    )
                    .children(library.update_of(id).map(|update| {
                        div()
                            .id(("update", ix))
                            .test_support()
                            .absolute()
                            .top_1()
                            .right_1()
                            .px_1()
                            .rounded_sm()
                            .text_xs()
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .child(tr!(cx, "booth.update_badge", latest = update.latest))
                    })),
            )
            .child(
                div()
                    .h(px(40.))
                    .text_sm()
                    .line_height(px(20.))
                    .font_medium()
                    .line_clamp(2)
                    .child(item.title.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(card_meta(library, id)),
            )
            .children(note.map(|note| {
                div()
                    .id(("hit", ix))
                    .test_support()
                    .px_1()
                    .rounded_sm()
                    .text_xs()
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
                    .truncate()
                    .child(note)
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.select(Some(id), window, cx)))
            .into_any_element()
    }

    pub(crate) fn descending(&self) -> bool {
        matches!(self.grid.view.sort, SortKey::Added | SortKey::Size) != self.grid.view.reversed
    }

    pub(crate) fn sort_by_column(&mut self, sort: SortKey, cx: &mut Context<Self>) {
        if self.grid.view.sort == sort {
            self.grid.view.reversed = !self.grid.view.reversed;
        } else {
            self.grid.view.sort = sort;
            self.grid.view.reversed = false;
        }
        self.grid.save_view(cx);
        self.refresh(cx);
    }

    pub(crate) fn render_list(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let sizes = Rc::new(vec![size(px(0.), px(ROW_HEIGHT)); self.grid.rows.len()]);
        let labels: [SharedString; 6] = [
            tr!(cx, "item.name"),
            tr!(cx, "filter.shop"),
            tr!(cx, "facet.version"),
            tr!(cx, "item.type"),
            tr!(cx, "item.size"),
            "BOOTH".into(),
        ];
        let cells: Vec<AnyElement> = labels
            .into_iter()
            .enumerate()
            .map(|(ix, label)| {
                let sort = COLUMN_SORTS[ix];
                let active = self.grid.view.sort == sort;
                let arrow = active.then(|| {
                    Icon::new(if self.descending() { IconName::SortDescending } else { IconName::SortAscending })
                        .size(px(12.))
                        .flex_shrink_0()
                });
                h_flex()
                    .id(("column", ix))
                    .test_support()
                    .relative()
                    .w_full()
                    .h_full()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .hover(|this| this.text_color(theme.foreground))
                    .when(active, |this| this.text_color(theme.foreground))
                    .child(div().min_w_0().truncate().child(label))
                    .children(arrow)
                    .on_click(cx.listener(move |this, _, _, cx| this.sort_by_column(sort, cx)))
                    .when(ix < 5, |this| this.child(self.render_resize_handle(ix, cx)))
                    .into_any_element()
            })
            .collect();
        let header = list_columns(
            h_flex()
                .h(px(ROW_HEIGHT - 8.))
                .text_xs()
                .font_semibold()
                .text_color(theme.muted_foreground)
                .border_b_1()
                .border_color(theme.border),
            cells,
            self.grid.view.widths,
            false,
        );
        v_flex()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        v_virtual_list(cx.entity(), "asset-list", sizes, move |this, range, _, cx| {
                            this.show_rows(range.clone(), cx);
                            let store = this.store.read(cx);
                            let Some(library) = store.snapshot() else {
                                return Vec::new();
                            };
                            range.map(|ix| this.render_row(ix, library, cx)).collect()
                        })
                        .track_scroll(&self.grid.scroll)
                        .size_full(),
                    )
                    .child(Scrollbar::vertical(&self.grid.scroll)),
            )
            .into_any_element()
    }

    pub(crate) fn render_resize_handle(&self, boundary: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (column, sign) = if boundary == 0 { (0, -1.) } else { (boundary - 1, 1.) };
        let group = SharedString::from(format!("resize-column-{boundary}"));
        h_flex()
            .id(("resize-column", boundary))
            .test_support()
            .group(group.clone())
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-12.))
            .w(px(12.))
            .justify_center()
            .occlude()
            .cursor_col_resize()
            .child(div().w(px(1.)).h_full().bg(theme.border).group_hover(group, |this| this.bg(theme.primary)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.grid.resize_origin = Some((event.position.x, this.grid.view.widths[column]));
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_drag(ResizeColumn(boundary), |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<ResizeColumn>, _, cx| {
                if event.drag(cx).0 != boundary {
                    return;
                }
                let Some((x, width)) = this.grid.resize_origin else {
                    return;
                };
                let moved = f32::from(event.event.position.x - x);
                this.grid.view.widths[column] = (width + sign * moved).max(MIN_COLUMN_WIDTH);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_resize(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_resize(cx)))
    }

    pub(crate) fn end_resize(&mut self, cx: &mut Context<Self>) {
        if self.grid.resize_origin.take().is_some() {
            self.grid.save_view(cx);
        }
    }

    pub(crate) fn render_row(&self, ix: usize, library: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(item) = self.grid.rows.get(ix).and_then(|id| library.item(*id)) else {
            return div().into_any_element();
        };
        let id = item.id;
        let selected = self.selected == Some(id);
        let facts = library.facts(id);
        let shop = facts.and_then(|facts| facts.shop.clone());
        let version = facts.and_then(|facts| facts.attribute(FacetKey::Version));
        let size = facts.map_or(0, |facts| facts.size);
        let dash = || SharedString::from("—");
        let name = h_flex()
            .gap_2()
            .items_center()
            .child(self.render_choice(("choose", ix), item_node(id), cx))
            .child(mini_cover(library, item, px(24.), theme))
            .child(div().truncate().child(item.title.clone()));
        let cells = [
            name.into_any_element(),
            shop.map_or_else(dash, SharedString::from).into_any_element(),
            match library.update_of(id) {
                Some(update) => format!("{}→{}", update.have, update.latest).into(),
                None => version.map_or_else(dash, |version| format!("v{version}").into()),
            }
            .into_any_element(),
            library.main_extension(id).map_or_else(dash, SharedString::from).into_any_element(),
            format_size(size).into_any_element(),
            library.booth_page(id).map_or_else(dash, |_| "✓".into()).into_any_element(),
        ];
        list_columns(
            h_flex()
                .id(("asset", ix))
                .test_support()
                .h(px(ROW_HEIGHT))
                .text_sm()
                .border_b_1()
                .border_color(theme.border.opacity(0.5))
                .cursor_pointer()
                .when(selected, |this| this.bg(theme.primary.opacity(0.08)))
                .when(!selected, |this| this.hover(|this| this.bg(theme.list_hover)))
                .on_click(cx.listener(move |this, _, window, cx| this.select(Some(id), window, cx))),
            cells,
            self.grid.view.widths,
            true,
        )
        .into_any_element()
    }

    fn render_welcome(&self, cx: &Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .id("empty-state")
            .test_support()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .child(div().text_lg().font_semibold().child(tr!(cx, "welcome.title")))
            .child(div().max_w(px(460.)).text_sm().text_center().text_color(muted).child(tr!(cx, "welcome.about")))
            .child(
                Button::new("welcome-pick")
                    .primary()
                    .label(tr!(cx, "welcome.pick"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_root(cx))),
            )
            .child(div().text_xs().text_color(muted).child(tr!(cx, "welcome.drop")))
            .into_any_element()
    }

    pub(crate) fn render_main(&self, store: &LibraryStore, cx: &Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let total = store.snapshot().map_or(0, |library| library.items().len());
        let body = match store.snapshot() {
            None => centered("library-error", tr!(cx, "empty.no_library"), muted),
            Some(library) if library.items().is_empty() => self.render_welcome(cx),
            Some(_) if self.grid.rows.is_empty() => {
                centered("no-results", tr!(cx, "empty.no_results"), muted)
            }
            Some(_) if self.grid.view.list_view => self.render_list(cx),
            Some(_) if self.grid.looking_for_parts => self.render_hits(cx),
            Some(_) => self.render_grid(cx),
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(total > 0, |this| this.child(self.render_results_bar(total, cx)))
            .child(body)
            .children(self.render_batch(cx))
    }
}

pub(crate) fn card_meta(library: &Snapshot, id: ItemId) -> String {
    let facts = library.facts(id);
    let shop = facts.and_then(|facts| facts.shop.clone());
    let size = format_size(facts.map_or(0, |facts| facts.size));
    shop.into_iter().chain([size]).collect::<Vec<_>>().join(" · ")
}

const KEEP_WIDTH: [usize; 3] = [2, 4, 5];

pub(crate) fn list_columns<E: ParentElement + Styled>(
    row: E,
    cells: impl IntoIterator<Item = AnyElement>,
    widths: [f32; 5],
    clip: bool,
) -> E {
    let mut row = row.w_full().px(px(GRID_PADDING)).gap_3().items_center();
    for (ix, cell) in cells.into_iter().enumerate() {
        let column = div().min_w_0().when(clip, |this| this.truncate()).child(cell);
        row = row.child(match ix.checked_sub(1).and_then(|ix| widths.get(ix)) {
            Some(width) => column.w(px(*width)).when(KEEP_WIDTH.contains(&ix), |this| this.flex_shrink_0()),
            None => column.flex_1().min_w(px(160.)),
        });
    }
    row
}

pub(crate) fn hit_label(hit: &Hit, cx: &App) -> SharedString {
    match hit {
        Hit::File(name) | Hit::Attribute(name) => tr!(cx, "hit.match", name = name),
        Hit::Package { package, path, .. } => {
            tr!(cx, "hit.package", name = path.rsplit('/').next().unwrap_or(path), package = package)
        }
        Hit::PackageFolder { package, folder } => tr!(cx, "hit.package_folder", folder = folder, package = package),
        Hit::Note(text) => tr!(cx, "hit.note", text = text.split_whitespace().collect::<Vec<_>>().join(" ")),
        Hit::Tag { name, file: None } => tr!(cx, "hit.tag", name = name),
        Hit::Tag { name, file: Some(file) } => tr!(cx, "hit.tag_in", name = name, file = file),
    }
}

pub(crate) fn centered(id: &'static str, text: SharedString, color: Hsla) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_color(color)
        .child(text)
        .into_any_element()
}
