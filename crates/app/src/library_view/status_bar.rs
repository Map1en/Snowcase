
use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::library::Edit;
use snowcase_core::lookup::Halt;
use snowcase_core::snapshot::Snapshot;

use crate::i18n::{self, tr};
use crate::library_store::{BackgroundPhase, LibraryStore, LookupPhase, Stage};
use crate::library_view::*;
use crate::library_view::widgets::format_size;

pub(crate) const UNSUPPORTED_LISTED: usize = 20;

#[derive(Default)]
pub(crate) struct StatusState {
    pending_imports: usize,
    pub(super) last_failures: usize,
    pub(super) outside: usize,
    pub(super) notice: Option<&'static str>,
}

impl StatusState {
    pub(super) fn show(&mut self, notice: Option<&'static str>) {
        self.notice = notice;
    }

    pub(super) fn clear(&mut self) {
        *self = Self { pending_imports: self.pending_imports, ..Self::default() };
    }

    pub(super) fn start_import(&mut self) {
        self.pending_imports += 1;
    }

    pub(super) fn finish_import(&mut self, failures: usize, outside: usize) {
        self.pending_imports -= 1;
        self.last_failures = failures;
        self.outside = outside;
    }

    pub(super) fn refresh(&mut self, library: &Snapshot) {
        self.outside = self.outside.min(library.loose_files().len());
    }
}

impl LibraryView {
    pub(crate) fn render_status(&self, store: &LibraryStore, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let progress = store.progress();
        let mut notes: Vec<SharedString> = Vec::new();
        if store.is_scanning() {
            notes.push(tr!(cx, "status.scanning"));
        } else if self.status.pending_imports > 0 || store.is_busy() {
            notes.push(tr!(cx, "status.adding"));
        } else if self.status.last_failures > 0 {
            notes.push(tr!(cx, "status.failures", count = self.status.last_failures));
        } else if self.status.outside > 0 {
            notes.push(tr!(cx, "status.outside", count = self.status.outside));
        }
        if let Some(notice) = self.status.notice {
            notes.push(tr!(cx, notice));
        }
        let unread = (!progress.failures.is_empty()).then(|| {
            let listed: Vec<String> =
                progress.failures.iter().take(UNSUPPORTED_LISTED).map(|(path, error)| format!("{path}: {error}")).collect();
            Button::new("unread-files")
                .ghost()
                .xsmall()
                .label(tr!(cx, "status.unread", count = progress.failures.len()))
                .tooltip(listed.join("\n"))
        });
        let unsupported = (!store.unsupported().is_empty()).then(|| {
            let listed: Vec<&str> = store.unsupported().iter().take(UNSUPPORTED_LISTED).map(String::as_str).collect();
            Button::new("unsupported")
                .ghost()
                .xsmall()
                .label(tr!(cx, "status.unsupported", count = store.unsupported().len()))
                .tooltip(format!("{}\n{}", tr!(cx, "status.unsupported_tip"), listed.join("\n")))
        });
        let paused = progress.phase == BackgroundPhase::Paused;
        let background = (progress.phase != BackgroundPhase::Idle).then(|| {
            let mut label = match progress.stage {
                Stage::Files => tr!(cx, "status.background", done = progress.done, total = progress.total).to_string(),
                Stage::Projects => tr!(cx, "status.projects", done = progress.done, total = progress.total).to_string(),
                Stage::Packages => {
                    let size = |bytes: u64| format_size(i64::try_from(bytes).unwrap_or(i64::MAX));
                    let mut label =
                        tr!(cx, "status.packages", done = size(progress.bytes_done), total = size(progress.bytes_total))
                            .to_string();
                    let speed = progress.since.filter(|_| !paused).and_then(|(since, bytes)| {
                        let seconds = cx.background_executor().now().duration_since(since).as_secs_f64();
                        (seconds >= 1.).then(|| (progress.bytes_done.saturating_sub(bytes) as f64 / seconds) as u64)
                    });
                    if let Some(speed) = speed {
                        label.push_str(&format!(" · {}/s", size(speed)));
                        let minutes = progress.bytes_total.saturating_sub(progress.bytes_done) / speed.max(1) / 60 + 1;
                        label.push_str(" · ");
                        label.push_str(&match minutes {
                            0..=90 => tr!(cx, "status.minutes_left", count = minutes),
                            _ => tr!(cx, "status.hours_left", count = (minutes + 30) / 60),
                        });
                    }
                    label
                }
            };
            if paused {
                label.push_str(" · ");
                label.push_str(&tr!(cx, "status.paused"));
            }
            h_flex()
                .gap_2()
                .items_center()
                .child(div().id("background-progress").child(label))
                .child(
                    Button::new("pause-background")
                        .outline()
                        .xsmall()
                        .label(if paused { tr!(cx, "action.resume") } else { tr!(cx, "action.pause") })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |store, cx| {
                                if paused {
                                    store.resume_background(cx);
                                } else {
                                    store.pause_background(cx);
                                }
                            });
                        })),
                )
                .child(
                    Button::new("cancel-background")
                        .ghost()
                        .xsmall()
                        .label(tr!(cx, "action.cancel"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.cancel_background(cx));
                        })),
                )
        });
        let lookup = store.lookup_progress();
        let lookup = (!matches!(lookup.phase, LookupPhase::Idle | LookupPhase::Finished)).then(|| {
            let mut label = match lookup.pages_left {
                0 => tr!(cx, "status.lookup", done = lookup.done, total = lookup.total, linked = lookup.linked).to_string(),
                left => tr!(cx, "status.pages", count = left).to_string(),
            };
            let note = match lookup.phase {
                LookupPhase::Halted(Halt::Busy) => Some(tr!(cx, "status.lookup_busy")),
                LookupPhase::Halted(Halt::Refused) => Some(tr!(cx, "status.lookup_refused")),
                LookupPhase::Halted(Halt::Offline) => Some(tr!(cx, "status.lookup_offline")),
                LookupPhase::Paused => Some(tr!(cx, "status.paused")),
                _ => None,
            };
            if let Some(note) = note {
                label.push_str(" · ");
                label.push_str(&note);
            }
            let paused = lookup.phase == LookupPhase::Paused;
            h_flex()
                .gap_2()
                .items_center()
                .child(div().id("lookup-progress").test_support().child(label))
                .when(lookup.phase.is_active(), |this| {
                    this.child(
                        Button::new("pause-lookup")
                            .ghost()
                            .xsmall()
                            .label(if paused { tr!(cx, "action.resume") } else { tr!(cx, "action.pause") })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.store.update(cx, |store, cx| {
                                    if paused {
                                        store.resume_lookup(cx);
                                    } else {
                                        store.pause_lookup(cx);
                                    }
                                });
                            })),
                    )
                })
        });
        let finished = store.snapshot().filter(|_| store.lookup_progress().phase == LookupPhase::Finished).map(|library| {
            let summary = library.lookup_summary();
            h_flex()
                .gap_2()
                .items_center()
                .child(div().id("lookup-summary").test_support().child(tr!(
                    cx,
                    "status.lookup_summary",
                    linked = store.lookup_progress().linked,
                    missing = summary.not_found,
                    login = summary.needs_login
                )))
                .when(summary.maybe > 0, |this| {
                    this.child(
                        Button::new("show-maybe")
                            .outline()
                            .xsmall()
                            .label(tr!(cx, "status.lookup_maybe", count = summary.maybe))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset(window, cx);
                                this.filter.maybe_on_booth = true;
                                this.refresh(cx);
                            })),
                    )
                })
                .child(Button::new("dismiss-summary").ghost().xsmall().icon(IconName::Close).on_click(cx.listener(
                    |this, _, _, cx| this.store.update(cx, |store, cx| store.dismiss_lookup(cx)),
                )))
        });
        h_flex()
            .id("status-bar")
            .test_support()
            .gap_3()
            .px_4()
            .py_1()
            .min_h(px(30.))
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .children(background)
            .children(lookup)
            .children(finished)
            .children(notes.into_iter().map(|note| div().child(note)))
            .children(unsupported)
            .children(unread)
            .child(div().flex_1())
            .children(store.snapshot().and_then(|library| library.last_edit()).map(|edit| {
                let what = match edit {
                    Edit::Tag => tr!(cx, "undo.tag"),
                    Edit::Folder => tr!(cx, "undo.folder"),
                    Edit::Attribute => tr!(cx, "undo.attribute"),
                    Edit::Merge => tr!(cx, "undo.merge"),
                    Edit::Split => tr!(cx, "undo.split"),
                    Edit::Tags => tr!(cx, "undo.tags"),
                    Edit::Condition => tr!(cx, "undo.condition"),
                    Edit::Picture => tr!(cx, "undo.picture"),
                    Edit::Booth => tr!(cx, "undo.booth"),
                    Edit::Root => tr!(cx, "undo.root"),
                    Edit::Project => tr!(cx, "undo.project"),
                };
                Button::new("undo")
                    .outline()
                    .xsmall()
                    .label(tr!(cx, "undo.label", what = what))
                    .tooltip("Ctrl+Z")
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx)))
            }))
            .children(store.error().map(|error| {
                div()
                    .text_color(theme.danger)
                    .truncate()
                    .child(i18n::error_message(error, cx))
            }))
    }
}
