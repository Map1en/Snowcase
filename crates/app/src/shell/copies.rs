use std::collections::HashSet;
use std::path::Path;

use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::snapshot::ExtractedCopy;

use super::{Page, Shell};
use crate::i18n::tr;
use crate::library_store::CleaningPhase;
use crate::library_view::format_size;

const LISTED: usize = 200;
const KEPT_LISTED: usize = 50;

impl Shell {
    fn copies(&self, cx: &App) -> Vec<ExtractedCopy> {
        self.store.read(cx).snapshot().map(|library| library.extracted_copies()).unwrap_or_default()
    }

    fn confirm_cleaning(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.copies(cx).into_iter().take(LISTED).filter(|copy| copy.cleanable > 0 && self.picked_copies.contains(&copy.item));
        let items: Vec<_> = picked.map(|copy| copy.item).collect();
        let message = tr!(cx, "copies.confirm", count = items.len());
        let detail = tr!(cx, "copies.confirm_detail");
        let (go, cancel) = (tr!(cx, "copies.go"), tr!(cx, "action.cancel"));
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &[go.as_ref(), cancel.as_ref()], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| {
                    this.picked_copies.clear();
                    this.store.update(cx, |store, cx| store.clean_copies(items, cx));
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn render_copies(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let store = self.store.read(cx);
        let (cleaning, ready) = (store.cleaning(), store.can_tidy() && store.can_recycle());
        let copies = self.copies(cx);
        let total: i64 = copies.iter().map(|copy| copy.size).sum();
        let about = match copies.is_empty() {
            true => tr!(cx, "tools.no_copies"),
            false => tr!(cx, "tools.copies_about", count = copies.len(), size = format_size(total)),
        };
        let offered: HashSet<_> = copies.iter().take(LISTED).filter(|copy| copy.cleanable > 0).map(|copy| copy.item).collect();
        let picked = copies.iter().take(LISTED).filter(|copy| copy.cleanable > 0 && self.picked_copies.contains(&copy.item));
        let (count, size) = picked.fold((0, 0), |(count, size), copy| (count + 1, size + copy.cleanable));
        let bar = (store.can_recycle() && !offered.is_empty()).then(|| {
            let label = if count == 0 { tr!(cx, "batch.all") } else { tr!(cx, "tidy.none") };
            h_flex()
                .gap_2()
                .child(Button::new("pick-copies").outline().small().label(label).on_click(cx.listener(move |this, _, _, cx| {
                    this.picked_copies = if count == 0 { offered.clone() } else { HashSet::new() };
                    cx.notify();
                })))
                .child(
                    Button::new("clean-copies")
                        .primary()
                        .small()
                        .label(match count {
                            0 => tr!(cx, "copies.go"),
                            _ => tr!(cx, "copies.clean", count = count, size = format_size(size)),
                        })
                        .disabled(count == 0 || !ready || matches!(cleaning.phase, CleaningPhase::Waiting(_)))
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_cleaning(window, cx))),
                )
        });
        let state = match cleaning.phase {
            CleaningPhase::Idle => None,
            CleaningPhase::Waiting(_) => Some(tr!(cx, "copies.queued")),
            CleaningPhase::Running => Some(tr!(cx, "copies.running", done = cleaning.done, total = cleaning.total)),
            CleaningPhase::Finished => Some(tr!(cx, "copies.done", count = cleaning.removed)),
        };
        let kept = cleaning.kept.iter().take(KEPT_LISTED).map(|path| div().text_xs().text_color(muted).child(path.clone()));
        let rows = copies.into_iter().take(LISTED).enumerate().map(|(ix, copy)| {
            let (id, path) = (copy.item, copy.path);
            let pick = Checkbox::new(("pick-copy", ix))
                .checked(self.picked_copies.contains(&id) && copy.cleanable > 0)
                .disabled(copy.cleanable == 0 || !store.can_recycle())
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    match checked {
                        true => this.picked_copies.insert(id),
                        false => this.picked_copies.remove(&id),
                    };
                    cx.notify();
                }));
            let note = (copy.cleanable == 0).then(|| div().text_xs().text_color(muted).child(tr!(cx, "copies.not_zip")));
            h_flex()
                .gap_3()
                .items_center()
                .text_sm()
                .child(pick)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(Button::new(("copy-item", ix)).ghost().small().label(copy.title).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.page = Page::Library;
                                this.library_view.update(cx, |view, cx| view.show_item(id, window, cx));
                                cx.notify();
                            },
                        )))
                        .children(note),
                )
                .child(div().w(px(100.)).text_color(muted).child(tr!(cx, "tags.files", count = copy.files)))
                .child(div().w(px(90.)).text_right().child(format_size(copy.size)))
                .child(
                    Button::new(("reveal-copy", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::FolderOpen)
                        .tooltip(tr!(cx, "action.reveal"))
                        .on_click(move |_, _, cx| cx.reveal_path(Path::new(&path))),
                )
        });
        v_flex()
            .gap_2()
            .pt_4()
            .child(div().text_sm().font_semibold().child(tr!(cx, "tools.copies")))
            .child(div().id("copies-about").test_support().text_sm().text_color(muted).child(about))
            .children(bar)
            .children(state.map(|state| {
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().id("copies-state").test_support().text_sm().child(state))
                    .children((cleaning.phase == CleaningPhase::Running).then(|| {
                        Button::new("stop-cleaning")
                            .outline()
                            .xsmall()
                            .label(tr!(cx, "action.stop"))
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |store, _| store.stop_cleaning())))
                    }))
            }))
            .children((!cleaning.kept.is_empty()).then(|| div().text_sm().child(tr!(cx, "copies.kept"))))
            .children(kept)
            .children(rows)
    }
}
