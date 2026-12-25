use std::path::PathBuf;

use gpui_kit::*;
use snowcase_core::StoreError;
use snowcase_core::library::{Library, finish_export};

use super::background::Background;
use super::{LibraryChanged, LibraryStore};

impl LibraryStore {
    pub fn restore(&mut self, source: PathBuf, cx: &mut Context<Self>) -> Task<Result<(), StoreError>> {
        if self.jobs.is_none() {
            return self.open_from_backup(source, cx);
        }
        self.background = Background::default();
        self.lookups.forget_progress();
        self.cleaning.queued.clear();
        let restored = self.write(cx, move |library| Ok(library.restore(&source)));
        self.restoring = true;
        cx.spawn(async move |this, cx| {
            let restored = restored.await.unwrap_or(Err(StoreError::NotABackup));
            this.update(cx, |this, cx| {
                this.restoring = false;
                this.epoch += 1;
                this.scan(None, cx);
                if !this.scanning.running {
                    this.start_background(cx);
                }
            })
            .ok();
            restored
        })
    }

    fn open_from_backup(&mut self, source: PathBuf, cx: &mut Context<Self>) -> Task<Result<(), StoreError>> {
        let Some(home) = self.home.clone() else {
            return Task::ready(Err(StoreError::NotABackup));
        };
        let opened = cx.background_spawn(async move { Library::open_from_backup(&home, &source) });
        cx.spawn(async move |this, cx| {
            let library = opened.await?;
            this.update(cx, |this, cx| {
                this.hold(library, cx);
                cx.emit(LibraryChanged);
                this.scan(None, cx);
                cx.notify();
            })
            .ok();
            Ok(())
        })
    }

    pub fn export(&mut self, target: PathBuf, cx: &mut Context<Self>) -> Task<Result<(), StoreError>> {
        let started = self.change(cx, |library| Ok(library.start_export()));
        cx.background_spawn(async move {
            let export = started.await.unwrap_or(Err(StoreError::NotABackup))?;
            Ok(finish_export(&export, &target)?)
        })
    }
}
