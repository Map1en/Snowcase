use chrono::{DateTime, Local, TimeZone};
use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::library::KeptPage;

use crate::i18n::tr;
use crate::library_view::*;

pub(crate) struct PageView {
    product: u64,
    pub(crate) pages: Vec<KeptPage>,
    shown: usize,
    fetching: bool,
    note: Option<Result<bool, String>>,
}

fn kept_on(page: &KeptPage) -> String {
    let kept: Option<DateTime<Local>> = Local.timestamp_millis_opt(page.kept_at).single();
    kept.map(|kept| kept.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

impl LibraryView {
    fn load_pages(&mut self, product: u64, note: Option<Result<bool, String>>, cx: &mut Context<Self>) {
        let Some(library) = self.store.read(cx).shared_snapshot() else {
            return;
        };
        let read = cx.background_spawn(async move { library.kept_pages(product) });
        cx.spawn(async move |this, cx| {
            let pages = read.await;
            this.update(cx, |this, cx| {
                if this.selected.and_then(|id| this.store.read(cx).snapshot()?.booth_id(id)) == Some(product) {
                    this.detail.page = Some(PageView { product, pages, shown: 0, fetching: false, note });
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn keep_page_again(&mut self, product: u64, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.detail.page {
            page.fetching = true;
        }
        cx.notify();
        let kept = self.store.update(cx, |store, cx| store.keep_page_again(product, cx));
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            this.update(cx, |this, cx| {
                if this.detail.page.is_some() {
                    this.load_pages(product, Some(kept), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn page_button(&self, product: u64, cx: &Context<Self>) -> Button {
        let open = self.detail.page.as_ref().is_some_and(|view| view.product == product);
        Button::new("kept-page").ghost().xsmall().label(tr!(cx, "page.kept")).tooltip(tr!(cx, "page.about")).selected(open).on_click(cx.listener(
            move |this, _, _, cx| {
                if open {
                    this.detail.page = None;
                    cx.notify();
                } else {
                    this.load_pages(product, None, cx);
                }
            },
        ))
    }

    pub(crate) fn render_page(&self, product: u64, cx: &Context<Self>) -> Option<Div> {
        let view = self.detail.page.as_ref().filter(|view| view.product == product)?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let dates = view.pages.iter().enumerate().map(|(ix, page)| {
            Button::new(("page-version", ix)).ghost().xsmall().label(kept_on(page)).selected(ix == view.shown).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(view) = &mut this.detail.page {
                        view.shown = ix;
                    }
                    cx.notify();
                },
            ))
        });
        let note = match &view.note {
            _ if view.fetching => Some(tr!(cx, "booth.fetching")),
            Some(Ok(true)) => Some(tr!(cx, "page.changed")),
            Some(Ok(false)) => Some(tr!(cx, "page.same")),
            Some(Err(error)) => Some(error.clone().into()),
            None if view.pages.is_empty() => Some(tr!(cx, "page.none")),
            None => None,
        };
        let text = view.pages.get(view.shown).map(|kept| {
            let page = &kept.page;
            let variations = page.variations.iter().map(|variation| {
                let price = variation.price.map(|price| format!("¥{price}")).unwrap_or_default();
                let about = [variation.name.as_str(), price.as_str()].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" · ");
                v_flex().child(about).child(div().text_color(muted).child(variation.files.join("\n")))
            });
            v_flex()
                .id("page-text")
                .test_support()
                .max_h(px(360.))
                .overflow_y_scroll()
                .gap_2()
                .p_2()
                .rounded_md()
                .bg(theme.muted)
                .child(div().font_semibold().child(page.name.clone()))
                .children((!page.tags.is_empty()).then(|| div().text_color(muted).child(page.tags.iter().map(|tag| format!("#{tag}")).collect::<Vec<_>>().join(" "))))
                .child(page.description.clone())
                .children(variations)
        });
        Some(
            v_flex()
                .px_2()
                .gap_1()
                .text_xs()
                .child(
                    h_flex().flex_wrap().gap_1().children(dates).child(
                        Button::new("keep-page-again")
                            .outline()
                            .xsmall()
                            .label(tr!(cx, "page.again"))
                            .disabled(view.fetching)
                            .on_click(cx.listener(move |this, _, _, cx| this.keep_page_again(product, cx))),
                    ),
                )
                .children(note.map(|note| div().id("page-note").test_support().text_color(muted).child(note)))
                .children(text),
        )
    }
}
