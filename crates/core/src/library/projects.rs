use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use snowcase_formats::{FileKind, guess_kind, is_junk};
use snowcase_store::{Blob, BlobId, ProjectId, StoreError, StoredProject};

use super::places::{below, comparable};
use super::Library;
use crate::ingest::project::{ProjectScan, is_gone, project_stamp};
use crate::snapshot::{ProjectChecks, find_uses};

pub(super) fn restore(stored: StoredProject) -> ProjectScan {
    let guids = stored.guids.chunks_exact(16).filter_map(|bytes| Some(u128::from_be_bytes(bytes.try_into().ok()?))).collect();
    ProjectScan { path: stored.path, stamp: stored.stamp, unity: stored.unity, guids }
}

impl Library {
    pub fn add_projects(&mut self, paths: &[PathBuf]) -> Result<usize, StoreError> {
        let mut added = 0;
        for path in paths {
            let path = path.to_str().ok_or_else(|| StoreError::NonUtf8Path(path.clone()))?;
            let known = self.snapshot.projects.iter().find(|project| comparable(&project.path) == comparable(path));
            if known.is_none_or(|project| project.hidden) {
                self.store.save_project(known.map_or(path, |project| &project.path), false)?;
                added += 1;
            }
        }
        self.reload_projects()?;
        Ok(added)
    }

    pub(super) fn note_projects(&mut self, root: &Path, found: &[String], unread: impl Fn(&str) -> bool) -> Result<(), StoreError> {
        let found: Vec<PathBuf> = found
            .iter()
            .map(|project| if project.is_empty() { root.to_path_buf() } else { root.join(project) })
            .map(|path| path.components().collect::<PathBuf>())
            .collect();
        let dir = comparable(&root.to_string_lossy());
        let gone: Vec<ProjectId> = self
            .snapshot
            .projects()
            .filter(|project| below(&comparable(&project.path), &dir).is_some_and(|rest| !unread(rest)))
            .filter(|project| !found.iter().any(|path| comparable(&path.to_string_lossy()) == comparable(&project.path)))
            .filter(|project| is_gone(Path::new(&project.path)))
            .map(|project| project.id)
            .collect();
        for id in &gone {
            self.store.delete_project(*id)?;
        }
        if !gone.is_empty() {
            self.reload_projects()?;
        }
        let new: Vec<PathBuf> = found
            .into_iter()
            .filter(|path| {
                let path = comparable(&path.to_string_lossy());
                !self.snapshot.projects.iter().any(|project| comparable(&project.path) == path)
            })
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        self.add_projects(&new).map(|_| ())
    }

    pub fn forget_project(&mut self, id: ProjectId) -> Result<(), StoreError> {
        let Some(path) = self.project(id).map(|project| project.path.clone()) else {
            return Ok(());
        };
        self.store.save_project(&path, true)?;
        self.reload_projects()
    }

    pub(super) fn reload_projects(&mut self) -> Result<(), StoreError> {
        let projects = self.store.load_projects()?;
        Arc::make_mut(&mut self.snapshot).projects = Arc::new(projects);
        self.refresh_uses();
        Ok(())
    }

    pub fn refresh_uses(&mut self) {
        let snapshot = &self.snapshot;
        let live: HashSet<&str> = snapshot.catalog.blobs.iter().filter_map(|blob| blob.fingerprint.as_deref()).collect();
        let shown: Vec<_> = snapshot.projects().cloned().collect();
        let mut keys: Vec<_> = snapshot.packages.keys().filter(|key| live.contains(key.fingerprint.as_str())).collect();
        keys.sort_unstable();
        let mut hasher = DefaultHasher::new();
        for key in keys {
            (key, snapshot.packages[key].guids.len()).hash(&mut hasher);
        }
        for project in &shown {
            let stamp = snapshot.project_scans.get(&project.path).map(|scan| (scan.stamp, scan.guids.len()));
            (project.id.0, &project.path, stamp).hash(&mut hasher);
        }
        let basis = hasher.finish();
        if self.uses_basis == Some(basis) {
            return;
        }
        let uses = find_uses(&snapshot.packages, &shown, &snapshot.project_scans, &live);
        self.uses_basis = Some(basis);
        if *self.snapshot.uses != uses {
            Arc::make_mut(&mut self.snapshot).uses = Arc::new(uses);
        }
    }

    pub(super) fn move_projects(&mut self, old: &str, new: &Path) -> Result<(), StoreError> {
        let old = comparable(old);
        let moved: Vec<(ProjectId, String, String)> = self
            .snapshot
            .projects
            .iter()
            .filter_map(|project| {
                let path = comparable(&project.path);
                let depth = match below(&path, &old) {
                    Some(rest) => rest.split('/').count(),
                    None if path == old => 0,
                    None => return None,
                };
                let parts: Vec<_> = Path::new(&project.path).components().collect();
                let rest: PathBuf = parts[parts.len() - depth..].iter().collect();
                let target = if depth == 0 { new.to_path_buf() } else { new.join(rest) };
                Some((project.id, project.path.clone(), target.to_str()?.to_owned()))
            })
            .collect();
        for (id, from, to) in &moved {
            self.store.move_project(*id, to)?;
            self.cache.move_project(from, to)?;
            let scans = Arc::make_mut(&mut Arc::make_mut(&mut self.snapshot).project_scans);
            if let Some(scan) = scans.remove(from) {
                scans.insert(to.clone(), Arc::new(ProjectScan { path: to.clone(), ..(*scan).clone() }));
            }
        }
        if moved.is_empty() { Ok(()) } else { self.reload_projects() }
    }

    pub fn note_project_changes(&mut self, changes: &ProjectChanges) -> Result<(), StoreError> {
        let names = |paths: &[PathBuf]| paths.iter().filter_map(|path| path.to_str()).map(str::to_owned).collect::<HashSet<String>>();
        let checks = ProjectChecks { outdated: names(&changes.changed), gone: names(&changes.gone), read: self.read_blobs() };
        for path in checks.gone.iter().filter(|path| self.snapshot.project_scans.contains_key(*path)).cloned().collect::<Vec<_>>() {
            self.cache.forget_project(&path)?;
            Arc::make_mut(&mut Arc::make_mut(&mut self.snapshot).project_scans).remove(&path);
        }
        if self.snapshot.project_checks.as_deref() != Some(&checks) {
            Arc::make_mut(&mut self.snapshot).project_checks = Some(Arc::new(checks));
        }
        self.refresh_uses();
        Ok(())
    }

    fn read_blobs(&self) -> HashSet<BlobId> {
        let snapshot = &self.snapshot;
        let read = |blob: BlobId, member: &str| {
            let summary = snapshot.package_key(blob, member).and_then(|key| snapshot.packages.get(&key));
            summary.is_some_and(|summary| summary.error.is_none())
        };
        let mut copies: HashMap<(BlobId, &str), BlobId> = HashMap::new();
        for file in &snapshot.catalog.files {
            if let (Some(archive), Some(member)) = (file.extracted_from_blob_id, file.extracted_from_path.as_deref()) {
                copies.insert((archive, member), file.blob_id);
            }
        }
        let origins: HashMap<BlobId, (BlobId, &str)> = copies.iter().map(|(origin, copy)| (*copy, *origin)).collect();
        let paths = self.present_paths();
        let is_read = |blob: &Blob| match FileKind::from(blob.kind) {
            FileKind::UnityPackage => read(blob.id, "") || origins.get(&blob.id).is_some_and(|(archive, member)| read(*archive, member)),
            FileKind::Archive => {
                let entries = paths.get(&blob.id).and_then(|path| self.archives.get(&path.to_string_lossy()));
                entries.is_some_and(|entries| {
                    entries.iter().filter(|entry| !is_junk(&entry.path)).all(|entry| {
                        let copy = copies.get(&(blob.id, entry.path.as_str()));
                        match guess_kind(Path::new(&entry.path).extension().and_then(|extension| extension.to_str())) {
                            FileKind::UnityPackage => read(blob.id, &entry.path) || copy.is_some_and(|copy| read(*copy, "")),
                            FileKind::Archive => copy.is_some(),
                            _ => true,
                        }
                    })
                })
            }
            _ => false,
        };
        snapshot.catalog.blobs.iter().filter(|blob| is_read(blob)).map(|blob| blob.id).collect()
    }

    pub fn known_projects(&self) -> Vec<(PathBuf, Option<i64>)> {
        let stamp = |path: &str| self.snapshot.project_scans.get(path).map(|scan| scan.stamp);
        self.snapshot.projects().map(|project| (PathBuf::from(&project.path), stamp(&project.path))).collect()
    }

    pub fn save_project_scan(&mut self, scan: ProjectScan) -> Result<(), StoreError> {
        self.cache.save_project(&StoredProject {
            path: scan.path.clone(),
            stamp: scan.stamp,
            unity: scan.unity.clone(),
            guids: scan.guids.iter().flat_map(|guid| guid.to_be_bytes()).collect(),
        })?;
        Arc::make_mut(&mut Arc::make_mut(&mut self.snapshot).project_scans).insert(scan.path.clone(), Arc::new(scan.clone()));
        if let Some(checks) = &mut Arc::make_mut(&mut self.snapshot).project_checks {
            Arc::make_mut(checks).outdated.remove(&scan.path);
        }
        self.refresh_uses();
        Ok(())
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ProjectChanges {
    pub changed: Vec<PathBuf>,
    pub gone: Vec<PathBuf>,
}

pub fn changed_projects(known: Vec<(PathBuf, Option<i64>)>) -> ProjectChanges {
    let mut changes = ProjectChanges::default();
    for (path, read) in known {
        match project_stamp(&path) {
            Some(now) if read != Some(now) => changes.changed.push(path),
            None if is_gone(&path) => changes.gone.push(path),
            _ => {}
        }
    }
    changes
}

#[cfg(test)]
mod tests;
