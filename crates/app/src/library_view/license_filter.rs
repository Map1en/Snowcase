use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::select::Select;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::{Vn3Answer, Vn3Item};
use snowcase_core::snapshot::{LicenseCondition, LicenseMarks};

use crate::i18n::tr;
use crate::library_view::*;

pub(crate) fn license_item_choices(cx: &App) -> Vec<Choice> {
    Vn3Item::ALL
        .iter()
        .map(|&item| Choice { value: item.letter().to_string(), title: item_label(item, cx).into() })
        .collect()
}

pub(crate) fn marks_label(marks: LicenseMarks, cx: &App) -> Option<SharedString> {
    let parts: Vec<SharedString> = [
        (marks.unsure, "license.unsure_mark"),
        (marks.notes, "license.notes_mark"),
        (marks.multiple, "license.multiple_mark"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, key)| tr!(cx, key))
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · ").into())
}

impl LibraryView {
    fn license_item(&self, cx: &App) -> Option<Vn3Item> {
        let letter = self.top_bar.license_item.read(cx).selected_value()?.chars().next()?;
        Vn3Item::ALL.into_iter().find(|item| item.letter() == letter)
    }

    fn toggle_license_answer(&mut self, item: Vn3Item, answer: Vn3Answer, cx: &mut Context<Self>) {
        let conditions = &mut self.filter.license;
        match conditions.iter().position(|condition| condition.item == item) {
            Some(ix) => {
                let accepted = &mut conditions[ix].accepted;
                match accepted.iter().position(|seen| *seen == answer) {
                    Some(at) => {
                        accepted.remove(at);
                    }
                    None => accepted.push(answer),
                }
                if accepted.is_empty() {
                    conditions.remove(ix);
                }
            }
            None => conditions.push(LicenseCondition { item, accepted: vec![answer] }),
        }
        self.refresh(cx);
    }

    pub(crate) fn license_chips(&self, cx: &Context<Self>) -> Vec<Button> {
        self.filter
            .license
            .iter()
            .enumerate()
            .map(|(ix, condition)| {
                let answers: Vec<SharedString> =
                    condition.accepted.iter().map(|answer| answer_label(*answer, cx)).collect();
                Button::new(("active-filter-license", ix))
                    .compact()
                    .small()
                    .primary()
                    .label(format!(
                        "{} {}: {}  ×",
                        tr!(cx, "license.label"),
                        item_label(condition.item, cx),
                        answers.join(" / ")
                    ))
                    .tooltip(tr!(cx, "action.remove"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter.license.remove(ix);
                        this.refresh(cx);
                    }))
            })
            .collect()
    }

    pub(crate) fn render_license_filter(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let item = self.license_item(cx);
        let accepted: &[Vn3Answer] = item
            .and_then(|item| self.filter.license.iter().find(|condition| condition.item == item))
            .map_or(&[], |condition| &condition.accepted);
        let options = item.into_iter().flat_map(|item| {
            item.options().iter().enumerate().map(move |(ix, &(raw, answer))| {
                h_flex()
                    .gap_2()
                    .items_baseline()
                    .child(
                        Checkbox::new(("license-option", ix))
                            .small()
                            .label(answer_label(answer, cx))
                            .checked(accepted.contains(&answer))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_license_answer(item, answer, cx);
                            })),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(raw))
            })
        });
        v_flex()
            .id("license-filter")
            .test_support()
            .gap_1()
            .px_4()
            .pb_2()
            .child(
                div()
                    .w(px(260.))
                    .child(Select::new(&self.top_bar.license_item).id("license-item").placeholder(tr!(cx, "license.pick_item")).small()),
            )
            .children(options)
            .when(!self.filter.license.is_empty(), |this| {
                this.child(
                    h_flex().child(
                        Button::new("save-license-condition")
                            .outline()
                            .xsmall()
                            .label(tr!(cx, "condition.keep"))
                            .on_click(cx.listener(|this, _, window, cx| this.draft_license(window, cx))),
                    ),
                )
            })
    }
}
