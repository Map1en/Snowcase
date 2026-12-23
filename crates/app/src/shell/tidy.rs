use std::collections::HashSet;
use std::rc::Rc;

use chrono::{Local, TimeZone};
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::library::{ItemMove, TidyPlan};
use snowcase_core::{ItemId, RootId};

use super::Shell;
use crate::i18n::tr;
use crate::library_view::project_name;

const ROW: f32 = 44.;
const ROWS_SHOWN: usize = 9;
const FAILURES_LISTED: usize = 20;

pub(super) struct Preview {
    root: RootId,
    plan: Rc<TidyPlan>,
    left_out: HashSet<ItemId>,
}

impl Preview {
    fn chosen(&self) -> Vec<ItemMove> {
        self.plan.moves.iter().filter(|item| !self.left_out.contains(&item.item)).cloned().collect()
    }
}

impl Shell {
    fn preview_tidy(&mut self, root: RootId, cx: &mut Context<Self>) {
        let plan = self.store.read(cx).snapshot().map(|library| library.plan_tidy(root));
        self.tidy = plan.map(|plan| Preview { root, plan: Rc::new(plan), left_out: HashSet::new() });
        cx.notify();
    }

    fn run_tidy(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = self.tidy.take() {
            self.store.update(cx, |store, cx| store.tidy(preview.root, preview.chosen(), cx));
        }
    }

    fn render_move(&self, ix: usize, item: &ItemMove, chosen: bool, cx: &Context<Self>) -> AnyElement {
        let (id, muted) = (item.item, cx.theme().muted_foreground);
        let from = if item.from.is_empty() { tr!(cx, "tidy.top").to_string() } else { item.from.clone() };
        h_flex()
            .id(("tidy-move", ix))
            .test_support()
            .w_full()
            .h(px(ROW))
            .gap_3()
            .items_center()
            .child(Checkbox::new(("tidy-pick", ix)).checked(chosen).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                if let Some(preview) = &mut this.tidy {
                    match checked {
                        true => preview.left_out.remove(&id),
                        false => preview.left_out.insert(id),
                    };
                }
                cx.notify();
            })))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().truncate().child(item.to.clone()))
                    .child(div().text_xs().text_color(muted).truncate().child(tr!(cx, "tidy.from", folder = from))),
            )
            .child(div().w(px(100.)).text_sm().text_color(muted).child(tr!(cx, "tags.files", count = item.files.len())))
            .into_any_element()
    }

    fn render_preview(&self, preview: &Preview, cx: &Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let plan = preview.plan.clone();
        let chosen = preview.chosen();
        let files: usize = chosen.iter().map(|item| item.files.len()).sum();
        let skipped = [
            (plan.no_shop, tr!(cx, "tidy.no_shop", count = plan.no_shop)),
            (plan.shared, tr!(cx, "tidy.shared", count = plan.shared)),
            (plan.too_long, tr!(cx, "tidy.too_long", count = plan.too_long)),
        ];
        let skipped = skipped.into_iter().filter(|(count, _)| *count > 0).map(|(_, text)| div().text_sm().text_color(muted).child(text));
        let count = plan.moves.len();
        let rows = uniform_list(
            "tidy-moves",
            count,
            cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                let Some(preview) = &this.tidy else {
                    return Vec::new();
                };
                let row = |ix: usize| {
                    let item = preview.plan.moves.get(ix)?;
                    Some(this.render_move(ix, item, !preview.left_out.contains(&item.item), cx))
                };
                range.filter_map(row).collect()
            }),
        );
        let ready = !chosen.is_empty() && self.store.read(cx).can_tidy();
        v_flex()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().id("tidy-summary").test_support().text_sm().child(match count {
                        0 => tr!(cx, "tidy.nothing"),
                        _ => tr!(cx, "tidy.summary", items = chosen.len(), files = files),
                    }))
                    .children((count > 1).then(|| {
                        let label = if chosen.is_empty() { tr!(cx, "batch.all") } else { tr!(cx, "tidy.none") };
                        Button::new("tidy-all").outline().xsmall().label(label).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(preview) = &mut this.tidy {
                                let all = preview.plan.moves.iter().map(|item| item.item);
                                preview.left_out = if preview.left_out.len() == preview.plan.moves.len() { HashSet::new() } else { all.collect() };
                            }
                            cx.notify();
                        }))
                    })),
            )
            .child(rows.h(px(ROW * count.min(ROWS_SHOWN) as f32)))
            .children(skipped)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("tidy-run")
                            .primary()
                            .small()
                            .label(tr!(cx, "tidy.run", count = chosen.len()))
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.run_tidy(cx))),
                    )
                    .child(Button::new("tidy-close").ghost().small().label(tr!(cx, "action.cancel")).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.tidy = None;
                            cx.notify();
                        },
                    ))),
            )
    }

    pub(super) fn render_tidy(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let store = self.store.read(cx);
        let Some(library) = store.snapshot() else {
            return div();
        };
        let tidying = store.tidying();
        let roots = library.roots();
        let buttons = roots.iter().map(|(root, _)| {
            let id = root.id;
            Button::new(("tidy-root", id.0 as usize))
                .outline()
                .small()
                .label(tr!(cx, "tidy.preview", folder = project_name(&root.path)))
                .tooltip(root.path.clone())
                .disabled(!store.can_tidy() || store.is_offline(id))
                .on_click(cx.listener(move |this, _, _, cx| this.preview_tidy(id, cx)))
        });
        let state = if tidying.running {
            Some(tr!(cx, "tidy.running", done = tidying.done, total = tidying.total))
        } else if tidying.finished && tidying.failed.is_empty() {
            Some(tr!(cx, "tidy.done"))
        } else if tidying.finished {
            Some(tr!(cx, "tidy.failed"))
        } else {
            None
        };
        let failures = tidying.failed.iter().take(FAILURES_LISTED).map(|error| div().text_xs().text_color(theme.danger).child(error.clone()));
        let last = tidying.last.as_ref().filter(|_| !tidying.running).map(|last| {
            let time = Local.timestamp_millis_opt(last.at_ms).single().map(|time| time.format("%Y-%m-%d %H:%M").to_string());
            h_flex()
                .gap_3()
                .items_center()
                .text_sm()
                .child(div().text_color(muted).child(tr!(cx, "tidy.last", time = time.unwrap_or_default(), count = last.items)))
                .child(
                    Button::new("tidy-back")
                        .outline()
                        .xsmall()
                        .label(tr!(cx, "tidy.back"))
                        .disabled(!store.can_tidy())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tidy = None;
                            this.store.update(cx, |store, cx| store.untidy(cx));
                        })),
                )
                .child(
                    Button::new("tidy-forget")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(tr!(cx, "tidy.forget"))
                        .disabled(!store.can_tidy())
                        .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |store, cx| store.forget_moves(cx)))),
                )
        });
        v_flex()
            .gap_2()
            .pt_4()
            .child(div().text_sm().font_semibold().child(tr!(cx, "tidy.title")))
            .child(div().text_sm().text_color(muted).child(tr!(cx, "tidy.about")))
            .child(h_flex().gap_2().flex_wrap().children(buttons))
            .children(state.map(|state| div().id("tidy-state").test_support().text_sm().child(state)))
            .children(failures)
            .children(self.tidy.as_ref().map(|preview| self.render_preview(preview, cx)))
            .children(last)
    }
}
