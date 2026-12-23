use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::StoreError;
use snowcase_core::library::{Library, folder_size};

use crate::i18n::{self, LOCALES, tr};
use crate::library_store::{BoothAccess, LibraryStore};
use crate::library_view::{LibraryView, format_size};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Library,
    Tools,
    Settings,
}

pub struct Shell {
    page: Page,
    store: Entity<LibraryStore>,
    cache_size: Option<u64>,
    library_view: Entity<LibraryView>,
}

impl Shell {
    pub fn new(
        library: Result<Library, StoreError>,
        booth: Option<BoothAccess>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = cx.new(|cx| {
            let mut store = LibraryStore::new(library, cx);
            if let Some(booth) = booth {
                store.set_booth(booth);
            }
            store
        });
        Self {
            page: Page::Library,
            store: store.clone(),
            cache_size: None,
            library_view: cx.new(|cx| LibraryView::new(store, window, cx)),
        }
    }

    fn measure_cache(&mut self, cx: &mut Context<Self>) {
        let Some(dirs) = self.store.read(cx).snapshot().map(|library| library.cache_dirs()) else {
            return;
        };
        let measured = cx.background_spawn(async move { dirs.iter().map(|dir| folder_size(dir)).sum() });
        cx.spawn(async move |this, cx| {
            let size = measured.await;
            this.update(cx, |this, cx| {
                this.cache_size = Some(size);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn clear_cache(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (message, detail) = (tr!(cx, "settings.clear_confirm"), tr!(cx, "settings.clear_detail"));
        let (clear, cancel) = (tr!(cx, "settings.clear"), tr!(cx, "action.cancel"));
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &[clear.as_ref(), cancel.as_ref()], cx);
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let cleared = this.update(cx, |this, cx| this.store.update(cx, |store, cx| store.change(cx, |library| library.clear_cache())));
            if let Ok(cleared) = cleared {
                cleared.await;
            }
            this.update(cx, |this, cx| {
                this.store.update(cx, |store, cx| store.start_background(cx));
                this.measure_cache(cx);
            })
            .ok();
        })
        .detach();
    }

    fn settings(&self, cx: &Context<Self>) -> AnyElement {
        let current = i18n::locale(cx);
        let languages = ButtonGroup::new("locale")
            .outline()
            .compact()
            .children(LOCALES.iter().map(|(code, name)| {
                Button::new(SharedString::from(format!("locale-{code}")))
                    .label(*name)
                    .selected(*code == current)
            }))
            .on_click(|selected: &Vec<usize>, _, cx| {
                if let Some((code, _)) = selected.first().and_then(|ix| LOCALES.get(*ix)) {
                    i18n::set_locale(code, cx);
                }
            });
        v_flex()
            .id("settings")
            .test_support()
            .size_full()
            .gap_4()
            .p_6()
            .child(div().text_lg().font_semibold().child(tr!(cx, "nav.settings")))
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(div().text_sm().child(tr!(cx, "settings.language")))
                    .child(languages),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(div().text_sm().child(tr!(cx, "settings.cache")))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format_size(self.cache_size.and_then(|size| i64::try_from(size).ok()).unwrap_or_default())),
                    )
                    .child(
                        Button::new("clear-cache")
                            .outline()
                            .small()
                            .label(tr!(cx, "settings.clear"))
                            .on_click(cx.listener(|this, _, window, cx| this.clear_cache(window, cx))),
                    ),
            )
            .into_any_element()
    }
    fn nav_item(
        &self,
        id: &'static str,
        icon: IconName,
        label: SharedString,
        page: Page,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let active = self.page == page;
        v_flex()
            .id(id)
            .test_support()
            .w_full()
            .items_center()
            .gap_1()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .text_xs()
            .when(active, |this| {
                this.bg(theme.accent).text_color(theme.accent_foreground)
            })
            .when(!active, |this| {
                this.text_color(theme.muted_foreground)
                    .hover(|this| this.bg(theme.list_hover))
            })
            .child(Icon::new(icon).size(px(20.)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                if page == Page::Settings {
                    this.measure_cache(cx);
                }
                cx.notify();
            }))
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let rail = v_flex()
            .w(px(72.))
            .flex_shrink_0()
            .h_full()
            .gap_1()
            .p_2()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(self.nav_item("nav-library", IconName::LayoutDashboard, tr!(cx, "nav.library"), Page::Library, cx))
            .child(self.nav_item("nav-tools", IconName::Cpu, tr!(cx, "nav.tools"), Page::Tools, cx))
            .child(div().flex_1())
            .child(self.nav_item("nav-settings", IconName::Settings, tr!(cx, "nav.settings"), Page::Settings, cx));

        let page = match self.page {
            Page::Library => self.library_view.clone().into_any_element(),
            Page::Tools => placeholder("tools", tr!(cx, "nav.tools"), theme),
            Page::Settings => self.settings(cx),
        };

        h_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(rail)
            .child(div().flex_1().min_w_0().h_full().child(page))
    }
}

fn placeholder(id: &'static str, title: SharedString, theme: &Theme) -> AnyElement {
    v_flex()
        .id(id)
        .test_support()
        .size_full()
        .gap_4()
        .p_6()
        .child(div().text_lg().font_semibold().child(title))
        .child(
            div()
                .flex_1()
                .rounded_lg()
                .border_1()
                .border_dashed()
                .border_color(theme.border),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
