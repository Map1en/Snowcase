#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

rust_i18n::i18n!("locales", fallback = "en");

#[cfg(windows)]
mod booth_login;
#[cfg(windows)]
mod credentials;
mod i18n;
mod library_store;
mod library_view;
mod shell;
mod utils;

use gpui_kit::*;

use snowcase_core::library::Library;

use crate::library_store::BoothAccess;
use crate::shell::Shell;

fn main() {
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some(booth_login::ARGUMENT) {
        let data = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        if let Err(error) = booth_login::show("Snowcase: BOOTH".into(), booth_login::HOME, &data.join("Snowcase").join("booth-login")) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let library_dir = if smoke {
        std::env::temp_dir().join("snowcase-smoke")
    } else {
        std::env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Snowcase")
    };
    let prefs_path = (!smoke).then(|| {
        std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Snowcase")
            .join("prefs.json")
    });
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            utils::prefs::init(prefs_path, cx);
            i18n::set_locale(i18n::saved_locale(cx), cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Snowcase".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(800.)),
                    cx,
                ))),
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                if smoke {
                    window.on_next_frame(|_, cx| cx.quit());
                }
                cx.new(|cx| {
                    let shell = Shell::new(Library::open(&library_dir), (!smoke).then(BoothAccess::online), window, cx);
                    shell.set_home(library_dir, cx);
                    if !smoke {
                        shell.start_watching(cx);
                    }
                    shell
                })
            });
            cx.spawn(async move |_| {
                opened.await.expect("failed to open the main window");
            })
            .detach();
        });
}
