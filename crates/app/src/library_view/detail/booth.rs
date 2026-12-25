
use gpui_kit::component::button::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_booth as booth;
use snowcase_core::snapshot::Snapshot;
use snowcase_core::ItemId;
use snowcase_core::lookup::Status;
use snowcase_core::library::Edit;

use crate::i18n::tr;
use crate::library_view::*;

pub(crate) enum BoothStatus {
    Fetching,
    Failed(String),
}

impl LibraryView {
    pub(crate) fn link_booth(&mut self, id: ItemId, text: &str, cx: &mut Context<Self>) {
        let Some(booth_id) = booth::item_id(text) else {
            self.detail.booth_status = Some(BoothStatus::Failed(tr!(cx, "booth.not_a_link").to_string()));
            cx.notify();
            return;
        };
        self.detail.booth_status = Some(BoothStatus::Fetching);
        cx.notify();
        let linked = self.store.update(cx, |store, cx| store.link_booth(id, booth_id, cx));
        cx.spawn(async move |this, cx| {
            let linked = linked.await;
            this.update(cx, |this, cx| {
                this.detail.booth_status = linked.err().map(BoothStatus::Failed);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_candidates(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Option<Div> {
        let candidates = &library.lookup(id)?.candidates;
        if candidates.is_empty() {
            return None;
        }
        let theme = cx.theme();
        Some(
            v_flex()
                .gap_1()
                .child(div().text_color(theme.muted_foreground).child(tr!(cx, "booth.maybe")))
                .children(candidates.iter().enumerate().map(|(ix, card)| {
                    let booth_id = card.id.to_string();
                    let page = format!("https://booth.pm/ja/items/{booth_id}");
                    h_flex()
                        .gap_1()
                        .child(
                            div()
                                .id(("open-candidate", ix))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .cursor_pointer()
                                .hover(|this| this.text_color(theme.primary).underline())
                                .child(format!("{} · {}", card.name, card.shop))
                                .on_click(move |_, _, cx| cx.open_url(&page)),
                        )
                        .child(
                            Button::new(("booth-candidate", ix))
                                .outline()
                                .xsmall()
                                .label(tr!(cx, "booth.is_this"))
                                .tooltip(tr!(cx, "booth.link_candidate"))
                                .on_click(cx.listener(move |this, _, _, cx| this.link_booth(id, &booth_id, cx))),
                        )
                })),
        )
    }

    pub(crate) fn render_booth(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Div {
        if let Some((url, title)) = library.booth_page(id) {
            let url = url.to_owned();
            let page = h_flex()
                .min_w_0()
                .gap_1()
                .child(div().min_w_0().px_2().text_sm().truncate().child(title.to_owned()))
                .child(
                    Button::new("open-booth")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ExternalLink)
                        .tooltip(tr!(cx, "booth.open"))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
                .child(
                    Button::new("unlink-booth")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(tr!(cx, "booth.unlink"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(Edit::Booth, cx, move |library| library.unlink_booth(id));
                        })),
                );
            let muted = cx.theme().muted_foreground;
            let update = library.update_of(id).map(|update| {
                v_flex()
                    .id("booth-update")
                    .test_support()
                    .px_2()
                    .gap_1()
                    .text_xs()
                    .child(tr!(cx, "booth.update", latest = update.latest, have = update.have))
                    .child(div().text_color(muted).child(update.file.clone()))
                    .child(
                        h_flex().child(
                            Button::new("open-booth-library")
                                .outline()
                                .xsmall()
                                .label(tr!(cx, "booth.open_library"))
                                .tooltip(tr!(cx, "booth.update_tip"))
                                .on_click(|_, _, cx| cx.open_url(&format!("{}library", booth::ACCOUNTS))),
                        ),
                    )
            });
            let kept = library.booth_id(id).filter(|product| library.has_page(*product));
            let button = kept.map(|product| h_flex().px_1().child(self.page_button(product, cx)));
            return v_flex().flex_1().min_w_0().gap_1().child(page).children(update).children(button).children(kept.and_then(|product| self.render_page(product, cx)));
        }
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .text_xs()
            .child(Input::new(&self.detail.booth_input).id("booth-input").small())
            .children(self.detail.booth_status.as_ref().map(|status| match status {
                BoothStatus::Fetching => {
                    div().text_color(theme.muted_foreground).child(tr!(cx, "booth.fetching")).into_any_element()
                }
                BoothStatus::Failed(error) => div()
                    .id("booth-error")
                    .test_support()
                    .text_color(theme.danger)
                    .child(error.clone())
                    .into_any_element(),
            }))
            .children(self.render_candidates(id, library, cx))
            .children(self.render_lookup(id, library, cx))
    }

    fn render_lookup(&self, id: ItemId, library: &Snapshot, cx: &Context<Self>) -> Option<Div> {
        let store = self.store.read(cx);
        if !store.can_look_up() {
            return None;
        }
        let asked = store.is_asked(id);
        let state = match library.lookup(id).map(|state| state.status) {
            _ if asked => Some(tr!(cx, "booth.searching")),
            Some(Status::NotFound) => Some(tr!(cx, "booth.not_found")),
            Some(Status::Gone) => Some(tr!(cx, "booth.gone")),
            Some(Status::NeedsLogin) => Some(tr!(cx, "booth.needs_login")),
            _ => None,
        };
        let muted = cx.theme().muted_foreground;
        Some(
            h_flex()
                .gap_2()
                .items_center()
                .children(state.map(|state| div().id("lookup-state").test_support().text_color(muted).child(state)))
                .child(
                    Button::new("look-up-again")
                        .ghost()
                        .xsmall()
                        .label(tr!(cx, "booth.look_up"))
                        .disabled(asked || store.is_halted())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.look_up_again(id, cx));
                        })),
                ),
        )
    }
}
