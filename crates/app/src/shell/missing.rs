use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;

use super::Shell;
use crate::i18n::tr;

const LISTED: usize = 200;

impl Shell {
    pub(super) fn render_missing(&self, cx: &Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let store = self.store.read(cx);
        let missing = store.missing_purchases();
        let about = match (store.has_purchases(), missing.len()) {
            (false, _) => tr!(cx, "missing.unread"),
            (true, 0) => tr!(cx, "missing.none"),
            (true, count) => tr!(cx, "missing.about", count = count),
        };
        let rows = missing.iter().take(LISTED).enumerate().map(|(ix, product)| {
            let link = product.link.clone();
            let files = match product.files.is_empty() {
                true => tr!(cx, "missing.no_files"),
                false => product.files.join(", ").into(),
            };
            h_flex()
                .id(("missing", ix))
                .test_support()
                .gap_3()
                .items_center()
                .text_sm()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(product.name.clone()))
                        .child(div().text_xs().text_color(muted).truncate().child(files)),
                )
                .child(div().w(px(160.)).text_color(muted).truncate().child(product.shop.clone()))
                .child(
                    Button::new(("open-order", ix))
                        .outline()
                        .xsmall()
                        .icon(IconName::ExternalLink)
                        .label(tr!(cx, "missing.open"))
                        .on_click(move |_, _, cx| cx.open_url(&link)),
                )
        });
        v_flex()
            .gap_2()
            .pt_4()
            .child(div().text_sm().font_semibold().child(tr!(cx, "missing.title")))
            .child(div().id("missing-about").test_support().text_sm().text_color(muted).child(about))
            .children(rows)
    }
}
