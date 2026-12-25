use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use futures::channel::oneshot;
use gpui_kit::*;
use snowcase_core::unity::{ReadError, read_project};
use snowcase_core::library::{Outcome, Work, changed_projects, run};

use super::LibraryStore;

const BATCH: usize = 32;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Files,
    Packages,
    Projects,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackgroundPhase {
    #[default]
    Idle,
    Running,
    Paused,
    Stopping,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub phase: BackgroundPhase,
    pub stage: Stage,
    pub since: Option<(Instant, u64)>,
    pub done: usize,
    pub total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub failures: Vec<(String, String)>,
}

#[derive(Default)]
pub(super) struct Background {
    pub(super) progress: Progress,
    stop: Arc<AtomicBool>,
    again: bool,
    wake: Option<oneshot::Sender<()>>,
    task: Option<Task<()>>,
}

enum Step {
    Go,
    Wait(oneshot::Receiver<()>),
    Stop,
}

impl LibraryStore {
    pub fn progress(&self) -> &Progress {
        &self.background.progress
    }

    pub fn start_background(&mut self, cx: &mut Context<Self>) {
        if self.background.progress.phase != BackgroundPhase::Idle {
            self.background.again = true;
            return;
        }
        let listed = self.change(cx, |library| Ok(library.pending_files()));
        self.background = Background {
            progress: Progress {
                phase: BackgroundPhase::Running,
                ..Progress::default()
            },
            ..Background::default()
        };
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let files = listed.await.unwrap_or_default();
            if run_stage(&this, cx, Stage::Files, files).await {
                let listed = this.update(cx, |this, cx| this.change(cx, |library| Ok(library.pending_contents())));
                if let Ok(listed) = listed {
                    let packages = listed.await.unwrap_or_default();
                    if run_stage(&this, cx, Stage::Packages, packages).await {
                        read_projects(&this, cx).await;
                    }
                }
            }
            finish(&this, cx);
        });
        self.background.task = Some(task);
    }

    pub fn pause_background(&mut self, cx: &mut Context<Self>) {
        if self.background.progress.phase == BackgroundPhase::Running {
            self.background.progress.phase = BackgroundPhase::Paused;
            self.background.stop.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    pub fn resume_background(&mut self, cx: &mut Context<Self>) {
        let progress = &mut self.background.progress;
        if progress.phase != BackgroundPhase::Paused {
            return;
        }
        progress.phase = BackgroundPhase::Running;
        progress.since = Some((cx.background_executor().now(), progress.bytes_done));
        self.background.stop.store(false, Ordering::Relaxed);
        if let Some(wake) = self.background.wake.take() {
            wake.send(()).ok();
        }
        cx.notify();
    }

    pub fn cancel_background(&mut self, cx: &mut Context<Self>) {
        self.resume_background(cx);
        if self.background.progress.phase == BackgroundPhase::Idle {
            return;
        }
        self.background.progress.phase = BackgroundPhase::Stopping;
        self.background.again = false;
        self.background.stop.store(true, Ordering::Relaxed);
        cx.notify();
    }
}

fn next_step(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, stage: Stage) -> Step {
    this.update(cx, |this, _| {
        let background = &mut this.background;
        match background.progress.phase {
            BackgroundPhase::Stopping => Step::Stop,
            BackgroundPhase::Paused => {
                let (wake, waiting) = oneshot::channel();
                background.wake = Some(wake);
                Step::Wait(waiting)
            }
            _ if stage != Stage::Files && background.again => Step::Stop,
            _ => Step::Go,
        }
    })
    .unwrap_or(Step::Stop)
}

async fn read_projects(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp) {
    let listed = this.update(cx, |this, cx| this.change(cx, |library| Ok(library.known_projects())));
    let Ok(listed) = listed else {
        return;
    };
    let known = listed.await.unwrap_or_default();
    if known.is_empty() {
        return;
    }
    let changes = cx.background_spawn(async move { changed_projects(known) }).await;
    let changed = changes.changed.clone();
    let noted = this.update(cx, |this, cx| this.change(cx, move |library| library.note_project_changes(&changes)));
    if let Ok(noted) = noted {
        noted.await;
    }
    if changed.is_empty() {
        return;
    }
    this.update(cx, |this, cx| {
        let progress = &mut this.background.progress;
        progress.stage = Stage::Projects;
        progress.done = 0;
        progress.total = changed.len();
        cx.notify();
    })
    .ok();
    let mut left = VecDeque::from(changed);
    while let Some(project) = left.pop_front() {
        match next_step(this, cx, Stage::Projects) {
            Step::Go => {}
            Step::Wait(waiting) => {
                waiting.await.ok();
                left.push_front(project);
                continue;
            }
            Step::Stop => break,
        }
        let stop = this.update(cx, |this, _| this.background.stop.clone()).unwrap_or_default();
        let path = project.clone();
        let read = cx.background_spawn(async move { read_project(&path, &stop) }).await;
        if matches!(read, Err(ReadError::Stopped)) {
            left.push_front(project);
            continue;
        }
        let saved = this.update(cx, |this, cx| {
            let progress = &mut this.background.progress;
            progress.done += 1;
            match read {
                Ok(scan) => Some(this.change(cx, move |library| library.save_project_scan(scan))),
                Err(ReadError::Unreadable(error)) => {
                    progress.failures.push((project.to_string_lossy().into_owned(), error));
                    None
                }
                Err(ReadError::Stopped) => None,
            }
        });
        if let Ok(Some(saved)) = saved {
            saved.await;
        }
    }
}

async fn run_stage(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, stage: Stage, mut work: Vec<Work>) -> bool {
    this.update(cx, |this, cx| {
        work.retain(|item| !this.is_below_offline(&item.path));
        let progress = &mut this.background.progress;
        progress.stage = stage;
        progress.since = Some((cx.background_executor().now(), 0));
        progress.done = 0;
        progress.total = work.len();
        progress.bytes_done = 0;
        progress.bytes_total = work.iter().map(|item| item.bytes()).sum();
        cx.notify();
    })
    .ok();
    let mut batch: Vec<Outcome> = Vec::new();
    for item in work {
        loop {
            match next_step(this, cx, stage) {
                Step::Go => break,
                Step::Wait(waiting) => {
                    flush(this, cx, &mut batch).await;
                    waiting.await.ok();
                }
                Step::Stop => {
                    flush(this, cx, &mut batch).await;
                    return false;
                }
            }
        }
        let bytes = item.bytes();
        let outcome = cx.background_spawn(async move { run(item) }).await;
        this.update(cx, |this, cx| {
            let progress = &mut this.background.progress;
            progress.done += 1;
            progress.bytes_done += bytes;
            if let Err(error) = &outcome.result {
                progress.failures.push((outcome.work.path.to_string_lossy().into_owned(), error.clone()));
            }
            cx.notify();
        })
        .ok();
        batch.push(outcome);
        if batch.len() >= BATCH {
            flush(this, cx, &mut batch).await;
        }
    }
    flush(this, cx, &mut batch).await;
    true
}

async fn flush(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp, batch: &mut Vec<Outcome>) {
    if batch.is_empty() {
        return;
    }
    let outcomes = std::mem::take(batch);
    let write = this.update(cx, |this, cx| this.change(cx, move |library| library.apply_work(&outcomes)));
    if let Ok(write) = write {
        write.await;
    }
}

fn finish(this: &WeakEntity<LibraryStore>, cx: &mut AsyncApp) {
    this.update(cx, |this, cx| {
        this.background.progress.phase = BackgroundPhase::Idle;
        let again = this.background.again;
        cx.notify();
        if again {
            this.start_background(cx);
        } else {
            this.start_lookup(cx);
        }
    })
    .ok();
}
