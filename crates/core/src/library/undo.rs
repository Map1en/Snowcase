use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use snowcase_store::{Media, StoreError};

use super::Library;
use crate::snapshot::{Snapshot, media_path};

const STEPS: usize = 30;
const TRASH: &str = "trash";
const TRASH_DAYS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Tag,
    Folder,
    Attribute,
    Merge,
    Split,
    Tags,
    Condition,
    Picture,
    Booth,
    Root,
    Project,
}

pub(super) struct Step {
    edit: Edit,
    statements: Vec<String>,
}

fn today() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 86_400
}

impl Library {
    pub fn undoable<T>(&mut self, edit: Edit, change: impl FnOnce(&mut Self) -> Result<T, StoreError>) -> Result<T, StoreError> {
        self.store.start_recording()?;
        let changed = change(self);
        let statements = self.store.stop_recording()?;
        if !statements.is_empty() {
            self.steps.push(Step { edit, statements });
            if self.steps.len() > STEPS {
                self.steps.remove(0);
            }
            self.show_last_step();
        }
        changed
    }

    pub fn undo(&mut self) -> Result<bool, StoreError> {
        let Some(step) = self.steps.pop() else {
            return Ok(false);
        };
        self.show_last_step();
        let reverted = self.store.revert(&step.statements).is_ok();
        let before = self.snapshot.catalog.media.clone();
        self.reload()?;
        self.recognize_all()?;
        self.recover_media();
        let kept: HashSet<&str> = self.snapshot.catalog.media.iter().map(|media| media.hash.as_str()).collect();
        let gone: Vec<Media> = before.iter().filter(|media| !kept.contains(media.hash.as_str())).cloned().collect();
        self.discard_media(&gone);
        Ok(reverted)
    }

    fn show_last_step(&mut self) {
        Arc::make_mut(&mut self.snapshot).last_edit = self.steps.last().map(|step| step.edit);
    }

    fn reload(&mut self) -> Result<(), StoreError> {
        let catalog = self.store.load()?;
        let conditions = self.store.load_conditions()?;
        let snapshot = Arc::make_mut(&mut self.snapshot);
        let fresh = Snapshot::new(catalog);
        snapshot.catalog = fresh.catalog;
        snapshot.facts = fresh.facts;
        snapshot.conditions = Arc::new(conditions.into_iter().filter_map(crate::snapshot::Condition::restore).collect());
        snapshot.reindex();
        self.reload_projects()
    }

    fn trash_days(&self) -> Vec<(u64, PathBuf)> {
        let folders = fs::read_dir(self.dir.join(TRASH)).into_iter().flatten().flatten();
        folders.filter_map(|folder| Some((folder.file_name().to_str()?.parse().ok()?, folder.path()))).collect()
    }

    pub(super) fn discard_media(&self, unused: &[Media]) {
        let folder = self.dir.join(TRASH).join(today().to_string());
        for media in unused {
            let path = media_path(&self.snapshot.media_dir, &media.hash, &media.mime);
            if let Some(name) = path.file_name().filter(|_| path.exists()) {
                fs::create_dir_all(&folder).ok();
                fs::rename(&path, folder.join(name)).ok();
            }
        }
    }

    pub(super) fn recover_media(&self) {
        let media = &self.snapshot.catalog.media;
        let missing: Vec<PathBuf> = media
            .iter()
            .map(|media| media_path(&self.snapshot.media_dir, &media.hash, &media.mime))
            .filter(|path| !path.exists())
            .collect();
        if missing.is_empty() {
            return;
        }
        let mut discarded = HashMap::new();
        for (_, folder) in self.trash_days() {
            for file in fs::read_dir(folder).into_iter().flatten().flatten() {
                discarded.insert(file.file_name(), file.path());
            }
        }
        for path in missing {
            if let Some(kept) = path.file_name().and_then(|name| discarded.get(name)) {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).ok();
                }
                fs::rename(kept, &path).ok();
            }
        }
    }

    pub(super) fn empty_old_trash(&self) {
        for (day, folder) in self.trash_days() {
            if day + TRASH_DAYS < today() {
                fs::remove_dir_all(folder).ok();
            }
        }
    }
}

#[cfg(test)]
mod tests;
