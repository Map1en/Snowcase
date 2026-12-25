use std::path::PathBuf;

use chrono::{DateTime, Local, TimeZone};
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use snowcase_core::library::folder_size;
use snowcase_core::purchases::SyncError;
use snowcase_core::{Backup, StoreError, list_backups};

use super::Shell;
use crate::i18n::{self, LOCALES, error_message, tr};
use crate::library_store::SyncNote;
use crate::library_view::format_size;
use crate::utils::prefs;

pub(super) const BOOTH_PREFS: &str = "booth.by_itself";

#[derive(Default)]
pub(super) struct Settings {
    pub(super) cache_size: Option<u64>,
    pub(super) backups: Vec<Backup>,
    pub(super) busy: bool,
    pub(super) note: Option<Result<SharedString, SharedString>>,
}

fn backup_time(backup: &Backup) -> String {
    let made: Option<DateTime<Local>> = Local.timestamp_millis_opt(backup.made_at).single();
    made.map(|made| made.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

impl Shell {
    pub(super) fn measure_library(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(dir) = store.library_dir() else {
            return;
        };
        let dirs = store.snapshot().map(|library| library.cache_dirs()).into_iter().flatten().collect::<Vec<_>>();
        let measured =
            cx.background_spawn(async move { (dirs.iter().map(|dir| folder_size(dir)).sum(), list_backups(&dir)) });
        cx.spawn(async move |this, cx| {
            let (size, backups) = measured.await;
            this.update(cx, |this, cx| {
                this.settings.cache_size = Some(size);
                this.settings.backups = backups;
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
                this.measure_library(cx);
            })
            .ok();
        })
        .detach();
    }

    fn finish(&mut self, done: Result<SharedString, StoreError>, cx: &mut Context<Self>) {
        self.settings.busy = false;
        self.settings.note = Some(done.map_err(|error| error_message(&error, cx)));
        self.measure_library(cx);
        cx.notify();
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let home = std::env::home_dir().unwrap_or_default();
        let name = format!("Snowcase-{}.zip", Local::now().format("%Y-%m-%d"));
        let picked = cx.prompt_for_new_path(&home, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(target))) = picked.await else {
                return;
            };
            let shown = target.display().to_string();
            let exported = this.update(cx, |this, cx| {
                this.settings.busy = true;
                cx.notify();
                this.store.update(cx, |store, cx| store.export(target, cx))
            });
            let Ok(exported) = exported else {
                return;
            };
            let done = exported.await;
            this.update(cx, |this, cx| {
                let done = done.map(|()| tr!(cx, "backup.exported", path = shown));
                this.finish(done, cx);
            })
            .ok();
        })
        .detach();
    }

    fn pick_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                this.restore(path, name, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn restore(&mut self, source: PathBuf, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let (message, detail) = (tr!(cx, "backup.confirm", name = name), tr!(cx, "backup.confirm_detail"));
        let (restore, cancel) = (tr!(cx, "backup.restore"), tr!(cx, "action.cancel"));
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &[restore.as_ref(), cancel.as_ref()], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let restored = this.update_in(cx, |this, window, cx| {
                this.settings.busy = true;
                this.library_view.update(cx, |view, cx| view.forget_library(window, cx));
                this.store.update(cx, |store, cx| store.restore(source, cx))
            });
            let Ok(restored) = restored else {
                return;
            };
            let done = restored.await;
            this.update_in(cx, |this, window, cx| {
                this.library_view.update(cx, |view, cx| view.forget_library(window, cx));
                let done = done.map(|()| tr!(cx, "backup.restored", name = name));
                this.finish(done, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_settings(&self, cx: &Context<Self>) -> AnyElement {
        let current = i18n::locale(cx);
        let muted = cx.theme().muted_foreground;
        let settings = &self.settings;
        let languages = ButtonGroup::new("locale")
            .outline()
            .compact()
            .children(LOCALES.iter().map(|(code, name)| {
                Button::new(SharedString::from(format!("locale-{code}"))).label(*name).selected(*code == current)
            }))
            .on_click(|selected: &Vec<usize>, _, cx| {
                if let Some((code, _)) = selected.first().and_then(|ix| LOCALES.get(*ix)) {
                    i18n::set_locale(code, cx);
                    prefs::set(i18n::LOCALE_PREFS, code, cx);
                }
            });
        let row = |label: SharedString| h_flex().gap_4().items_center().child(div().w(px(64.)).text_sm().child(label));
        let booth = row("BOOTH".into())
            .child(
                Checkbox::new("booth-by-itself")
                    .checked(self.store.read(cx).looks_up_by_itself())
                    .label(tr!(cx, "settings.booth"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        prefs::set(BOOTH_PREFS, checked, cx);
                        this.store.update(cx, |store, cx| store.look_up_by_itself(*checked, cx));
                    })),
            )
            .child(div().flex_1().min_w_0().text_xs().text_color(muted).child(tr!(cx, "settings.booth_about")));
        let store = self.store.read(cx);
        let (signed_in, syncing) = (store.is_signed_in(), store.is_syncing());
        let purchases = store.can_sign_in().then(|| {
            let sync = if signed_in { tr!(cx, "purchases.sync") } else { tr!(cx, "purchases.sign_in") };
            let note = store.sync_note().map(|note| match note {
                SyncNote::Reading(page) => tr!(cx, "purchases.reading", page = page),
                SyncNote::Done { products, matched } => tr!(cx, "purchases.done", products = products, matched = matched),
                SyncNote::Stopped(SyncError::Expired) => tr!(cx, "purchases.expired"),
                SyncNote::Stopped(SyncError::Refused) => tr!(cx, "purchases.refused"),
                SyncNote::Stopped(SyncError::Unreadable(code)) => tr!(cx, "purchases.failed", error = format!("HTTP {code}")),
                SyncNote::Stopped(SyncError::Failed(error)) => tr!(cx, "purchases.failed", error = error),
            });
            row("".into())
                .child(
                    Button::new("sync-purchases")
                        .outline()
                        .small()
                        .label(sync)
                        .loading(syncing)
                        .disabled(syncing)
                        .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |store, cx| store.sync_purchases(cx)))),
                )
                .when(signed_in, |row| {
                    row.child(
                        Button::new("sign-out-booth")
                            .ghost()
                            .small()
                            .label(tr!(cx, "purchases.sign_out"))
                            .disabled(syncing)
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |store, cx| store.sign_out(cx)))),
                    )
                })
                .child(match note {
                    Some(note) => div().id("sync-note").test_support().flex_1().min_w_0().text_sm().child(note).into_any_element(),
                    None => {
                        let about = tr!(cx, "purchases.about");
                        div().flex_1().min_w_0().text_xs().text_color(muted).child(about).into_any_element()
                    }
                })
        });
        let cache = row(tr!(cx, "settings.cache"))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(format_size(settings.cache_size.and_then(|size| i64::try_from(size).ok()).unwrap_or_default())),
            )
            .child(
                Button::new("clear-cache")
                    .outline()
                    .small()
                    .label(tr!(cx, "settings.clear"))
                    .on_click(cx.listener(|this, _, window, cx| this.clear_cache(window, cx))),
            );
        let backup = row(tr!(cx, "backup.title"))
            .child(
                Button::new("export-backup")
                    .outline()
                    .small()
                    .label(tr!(cx, "backup.export"))
                    .disabled(settings.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
            )
            .child(
                Button::new("pick-backup")
                    .outline()
                    .small()
                    .label(tr!(cx, "backup.from_file"))
                    .disabled(settings.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_backup(window, cx))),
            )
            .child(div().text_xs().text_color(muted).child(tr!(cx, "backup.about")));
        let backups = settings.backups.iter().enumerate().map(|(ix, backup)| {
            let (time, path) = (backup_time(backup), backup.path.clone());
            h_flex()
                .gap_4()
                .items_center()
                .pl(px(80.))
                .text_sm()
                .child(div().w(px(140.)).child(time.clone()))
                .child(div().w(px(80.)).text_color(muted).child(format_size(i64::try_from(backup.size).unwrap_or(i64::MAX))))
                .child(
                    Button::new(("restore-backup", ix))
                        .ghost()
                        .xsmall()
                        .label(tr!(cx, "backup.restore"))
                        .disabled(settings.busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.restore(path.clone(), time.clone(), window, cx))),
                )
        });
        let note = settings.note.clone().map(|note| match note {
            Ok(text) => div().id("backup-done").test_support().pl(px(80.)).text_sm().text_color(muted).child(text),
            Err(text) => div().id("backup-failed").test_support().pl(px(80.)).text_sm().text_color(cx.theme().danger).child(text),
        });
        v_flex()
            .id("settings")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .gap_4()
            .p_6()
            .child(div().text_lg().font_semibold().child(tr!(cx, "nav.settings")))
            .child(row(tr!(cx, "settings.language")).child(languages))
            .child(booth)
            .children(purchases)
            .child(cache)
            .child(backup)
            .children(note)
            .children(backups)
            .into_any_element()
    }
}
