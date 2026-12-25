use std::path::Path;

use gpui_kit::component::button::*;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::ItemId;
use snowcase_core::{Vn3Answer, Vn3Item};
use snowcase_core::snapshot::{ItemLicense, Snapshot, Tone, shown_name};

use super::Place;
use crate::i18n::tr;
use crate::library_view::*;
use crate::library_view::widgets::*;

const SECTIONS: usize = 8;

pub(crate) fn item_label(item: Vn3Item, cx: &App) -> String {
    let key = format!("vn3.item.{}", item.letter().to_ascii_lowercase());
    format!("{} {}", item.letter(), tr!(cx, &key))
}

pub(crate) fn answer_label(answer: Vn3Answer, cx: &App) -> SharedString {
    let key = format!("vn3.answer.{answer:?}");
    tr!(cx, &key)
}

fn tone_color(tone: Tone, theme: &Theme) -> Hsla {
    match tone {
        Tone::Allow => theme.success,
        Tone::Conditional => theme.warning,
        Tone::Deny => theme.danger,
        Tone::Unsure => theme.muted_foreground,
        Tone::Neutral => theme.foreground,
    }
}

fn license_name(found: &ItemLicense) -> String {
    match found.member.rsplit('/').next().filter(|name| !name.is_empty()) {
        Some(name) => name.to_owned(),
        None => shown_name(found.file).to_owned(),
    }
}

impl LibraryView {
    fn chosen_license<'a>(&self, licenses: &'a [ItemLicense<'a>]) -> Option<(usize, &'a ItemLicense<'a>)> {
        let ix = if self.detail.license_choice < licenses.len() { self.detail.license_choice } else { 0 };
        licenses.get(ix).map(|found| (ix, found))
    }

    pub(crate) fn license_summary(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme();
        let licenses = library.licenses_of(id);
        let (_, chosen) = self.chosen_license(&licenses)?;
        let separator = || div().text_color(theme.muted_foreground).child("·");
        let self_use = match chosen.license.self_use_limit() {
            Some(term) => div().text_color(theme.warning).child(tr!(
                cx,
                "license.limit",
                item = item_label(term.item, cx),
                answer = answer_label(term.answer, cx)
            )),
            None => div().child(tr!(cx, "license.self_free")),
        };
        let parts = h_flex()
            .flex_wrap()
            .gap_1()
            .text_sm()
            .child("VN3")
            .child(separator())
            .child(self_use)
            .when(licenses.iter().any(|found| found.license.notes.is_some()), |this| {
                this.child(separator())
                    .child(div().text_color(theme.warning).child(tr!(cx, "license.notes_mark")))
            })
            .when(licenses.len() > 1, |this| {
                this.child(separator()).child(tr!(cx, "license.multiple_mark"))
            })
            .child(div().text_color(theme.muted_foreground).child(if self.detail.license_open { "▾" } else { "▸" }));
        Some(
            div()
                .id("license-summary")
                .test_support()
                .flex_1()
                .min_w_0()
                .px_2()
                .cursor_pointer()
                .child(parts)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.detail.license_open = !this.detail.license_open;
                    cx.notify();
                })),
        )
    }

    pub(crate) fn render_license(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.detail.license_open {
            return None;
        }
        let theme = cx.theme();
        let licenses = library.licenses_of(id);
        let (chosen_ix, chosen) = self.chosen_license(&licenses)?;
        let license = chosen.license;
        let mut body = section(tr!(cx, "license.label")).id("license").test_support();
        if licenses.len() > 1 {
            body = body.child(h_flex().flex_wrap().gap_1().children(licenses.iter().enumerate().map(|(ix, found)| {
                let button = Button::new(("license-file", ix)).compact().small().label(license_name(found));
                let button = if ix == chosen_ix { button.outline() } else { button.ghost() };
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.detail.license_choice = ix;
                    cx.notify();
                }))
            })));
        }
        body = body.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("VN3 Ver.{} · {}", license.license_version, license_name(chosen))),
        );
        if let Some(notes) = &license.notes {
            body = body.child(
                v_flex()
                    .id("license-notes")
                    .test_support()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.warning)
                    .child(div().text_xs().text_color(theme.warning).child(tr!(cx, "license.notes")))
                    .child(div().text_sm().child(notes.clone())),
            );
        }
        for section_ix in 0..SECTIONS {
            let key = format!("vn3.section.{section_ix}");
            let mut group = v_flex().gap_0p5().child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr!(cx, &key)),
            );
            for term in license.terms.iter().filter(|term| term.item.section() == section_ix) {
                let raw = SharedString::from(term.raw.clone());
                group = group.child(
                    h_flex()
                        .id(("license-term", term.item as usize))
                        .test_support()
                        .gap_2()
                        .items_start()
                        .text_sm()
                        .child(
                            div()
                                .w(px(150.))
                                .flex_shrink_0()
                                .text_color(theme.muted_foreground)
                                .child(item_label(term.item, cx)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(tone_color(term.answer.tone(), theme))
                                .child(answer_label(term.answer, cx)),
                        )
                        .when(!raw.is_empty(), |this| {
                            this.tooltip(move |window, cx| Tooltip::new(raw.clone()).build(window, cx))
                        }),
                );
            }
            body = body.child(group);
        }
        let zipped = !chosen.member.is_empty();
        body = body.children(self.place(id, chosen.file.blob_id, library, cx).filter(|place| !place.offline).map(|Place { path, .. }| {
            Button::new("open-license")
                .outline()
                .small()
                .icon(if zipped { IconName::FolderOpen } else { IconName::File })
                .label(tr!(cx, if zipped { "action.reveal" } else { "license.open" }))
                .on_click(move |_, _, cx| {
                    if zipped {
                        cx.reveal_path(Path::new(&path));
                    } else {
                        cx.open_with_system(Path::new(&path));
                    }
                })
        }));
        Some(body.child(div().text_xs().text_color(theme.muted_foreground).child(tr!(cx, "license.disclaimer"))))
    }
}
