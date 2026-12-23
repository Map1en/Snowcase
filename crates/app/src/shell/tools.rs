use std::path::Path;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;

use super::{Page, Shell};
use crate::i18n::tr;
use crate::library_view::format_size;

const COPIES_LISTED: usize = 200;

impl Shell {
    pub(super) fn render_tools(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let store = self.store.read(cx);
        let copies = store.snapshot().map(|library| library.extracted_copies()).unwrap_or_default();
        let total: i64 = copies.iter().map(|copy| copy.size).sum();
        let about = match copies.is_empty() {
            true => tr!(cx, "tools.no_copies"),
            false => tr!(cx, "tools.copies_about", count = copies.len(), size = format_size(total)),
        };
        let rows = copies.into_iter().take(COPIES_LISTED).enumerate().map(|(ix, copy)| {
            let (id, path) = (copy.item, copy.path);
            h_flex()
                .gap_3()
                .items_center()
                .text_sm()
                .child(
                    h_flex().flex_1().min_w_0().child(Button::new(("copy-item", ix)).ghost().small().label(copy.title).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.page = Page::Library;
                            this.library_view.update(cx, |view, cx| view.show_item(id, window, cx));
                            cx.notify();
                        },
                    ))),
                )
                .child(div().w(px(100.)).text_color(theme.muted_foreground).child(tr!(cx, "tags.files", count = copy.files)))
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
            .id("tools")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .gap_2()
            .p_6()
            .child(div().text_lg().font_semibold().child(tr!(cx, "nav.tools")))
            .child(div().pt_2().text_sm().font_semibold().child(tr!(cx, "tools.copies")))
            .child(div().id("copies-about").test_support().pb_2().text_sm().text_color(theme.muted_foreground).child(about))
            .children(rows)
            .into_any_element()
    }
}
