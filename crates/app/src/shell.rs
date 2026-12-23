use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::StoreError;
use snowcase_core::library::Library;

use crate::i18n::tr;
use crate::library_store::{BoothAccess, LibraryStore};
use crate::library_view::LibraryView;

mod settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Library,
    Tools,
    Settings,
}

pub struct Shell {
    page: Page,
    store: Entity<LibraryStore>,
    settings: settings::Settings,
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
            settings: settings::Settings::default(),
            library_view: cx.new(|cx| LibraryView::new(store, window, cx)),
        }
    }

    pub fn set_home(&self, dir: std::path::PathBuf, cx: &mut Context<Self>) {
        self.store.update(cx, |store, _| store.set_home(dir));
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
                    this.measure_library(cx);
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
            Page::Settings => self.render_settings(cx),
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
