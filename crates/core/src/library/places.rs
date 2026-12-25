use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use snowcase_formats::quick_fingerprint;
use snowcase_store::{BlobId, ItemId, LocationId, LocationState, RootId, StoreError};

use super::Library;
use crate::ingest::files::collect_files;
use crate::snapshot::Snapshot;

const SAMPLE: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LooseFile {
    pub location: LocationId,
    pub blob: BlobId,
    pub path: PathBuf,
    pub size: u64,
    pub fingerprint: Option<String>,
    pub present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundAgain {
    pub location: LocationId,
    pub path: PathBuf,
    pub modified_ms: i64,
}

pub fn comparable(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

pub(crate) fn below<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    path.strip_prefix(dir)?.strip_prefix('/')
}

pub(crate) fn within(path: &str, dir: &str) -> bool {
    path == dir || below(path, dir).is_some()
}

impl Snapshot {
    pub fn root_paths(&self) -> Vec<(RootId, PathBuf)> {
        self.catalog.roots.iter().map(|root| (root.id, PathBuf::from(&root.path))).collect()
    }

    pub(crate) fn overlaps_root(&self, dir: &Path, except: Option<RootId>) -> bool {
        let dir = comparable(&dir.to_string_lossy());
        self.catalog.roots.iter().filter(|root| Some(root.id) != except).any(|root| {
            let root = comparable(&root.path);
            within(&root, &dir) || within(&dir, &root)
        })
    }

    pub fn can_add_root(&self, dir: &Path) -> bool {
        let known = comparable(&dir.to_string_lossy());
        self.catalog.roots.iter().any(|root| comparable(&root.path) == known) || !self.overlaps_root(dir, None)
    }

    pub fn loose_files(&self) -> Vec<LooseFile> {
        let locations = self.catalog.locations.iter().filter(|location| location.root_id.is_none());
        locations
            .filter_map(|location| {
                let blob = self.blob(location.blob_id)?;
                Some(LooseFile {
                    location: location.id,
                    blob: blob.id,
                    path: PathBuf::from(&location.rel_path),
                    size: u64::try_from(blob.size).unwrap_or(0),
                    fingerprint: blob.fingerprint.clone(),
                    present: location.state == LocationState::Present,
                })
            })
            .collect()
    }

    pub fn sample_of_root(&self, root: RootId) -> Vec<(String, u64)> {
        let locations = self.catalog.locations.iter();
        let files: Vec<_> =
            locations.filter(|location| location.root_id == Some(root) && location.state == LocationState::Present).collect();
        files
            .iter()
            .step_by((files.len() / SAMPLE).max(1))
            .filter_map(|location| {
                let size = u64::try_from(self.blob(location.blob_id)?.size).ok()?;
                Some((location.rel_path.clone(), size))
            })
            .collect()
    }
}

pub fn share_found(dir: &Path, files: &[(String, u64)]) -> f64 {
    if files.is_empty() {
        return 1.;
    }
    let found = files.iter().filter(|(path, size)| dir.join(path).metadata().is_ok_and(|file| file.len() == *size)).count();
    found as f64 / files.len() as f64
}

pub fn check_loose(files: Vec<LooseFile>) -> Vec<(LocationId, bool)> {
    files
        .into_iter()
        .filter_map(|file| {
            let present = file.path.is_file();
            let reachable = present || file.path.ancestors().last().is_some_and(Path::exists);
            (reachable && present != file.present).then_some((file.location, present))
        })
        .collect()
}

pub fn find_moved(folder: &Path, lost: &[LooseFile]) -> Vec<FoundAgain> {
    let mut left: Vec<&LooseFile> = lost.iter().collect();
    let mut found = Vec::new();
    for path in collect_files(&[folder.to_path_buf()]) {
        if left.is_empty() {
            break;
        }
        let Ok(metadata) = path.metadata() else {
            continue;
        };
        let size = metadata.len();
        if !left.iter().any(|file| file.size == size) {
            continue;
        }
        let fingerprint = File::open(&path).ok().and_then(|file| quick_fingerprint(file, size).ok());
        let same = left.iter().position(|file| {
            file.size == size
                && match &file.fingerprint {
                    Some(known) => fingerprint.as_ref() == Some(known),
                    None => file.path.file_name() == path.file_name(),
                }
        });
        if let Some(ix) = same {
            let modified = metadata.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok());
            found.push(FoundAgain {
                location: left.swap_remove(ix).location,
                path,
                modified_ms: modified.map_or(0, |time| i64::try_from(time.as_millis()).unwrap_or(i64::MAX)),
            });
        }
    }
    found
}

impl Library {
    pub fn move_root(&mut self, root: RootId, dir: &Path) -> Result<bool, StoreError> {
        let path = dir.to_str().ok_or_else(|| StoreError::NonUtf8Path(dir.to_path_buf()))?;
        if self.overlaps_root(dir, Some(root)) {
            return Ok(false);
        }
        let old = self.snapshot.catalog.roots.iter().find(|known| known.id == root).map(|known| known.path.clone());
        self.store.set_root_path(root, path)?;
        if let Some(old) = &old {
            self.move_projects(old, dir)?;
        }
        self.moved_roots.insert(root);
        let roots = self.store.load_roots()?;
        self.shown().set_roots(roots);
        if let Some(old) = old {
            self.follow_root(&old, path)?;
        }
        Ok(true)
    }

    pub fn mark_loose(&mut self, checked: &[(LocationId, bool)]) -> Result<(), StoreError> {
        self.store.transaction(|store| {
            checked.iter().try_for_each(|(location, present)| match present {
                true => store.mark_present(*location),
                false => store.mark_missing(*location),
            })
        })?;
        self.refresh_locations(checked.iter().map(|(location, _)| *location).collect())
    }

    pub fn relocate(&mut self, found: &[FoundAgain]) -> Result<usize, StoreError> {
        let mut moved = Vec::new();
        self.store.transaction(|store| {
            for file in found {
                let path = file.path.to_str().ok_or_else(|| StoreError::NonUtf8Path(file.path.clone()))?.replace('\\', "/");
                let locations = &self.snapshot.catalog.locations;
                if locations.iter().any(|known| known.root_id.is_none() && known.rel_path == path && known.id != file.location) {
                    continue;
                }
                store.move_location(file.location, &path, file.modified_ms)?;
                moved.push(file.location);
            }
            Ok(())
        })?;
        let count = moved.len();
        self.refresh_locations(moved)?;
        self.adopt_loose()?;
        Ok(count)
    }

    pub(super) fn adopt_loose(&mut self) -> Result<(), StoreError> {
        let catalog = &self.snapshot.catalog;
        let roots: Vec<(RootId, String)> = catalog.roots.iter().map(|root| (root.id, comparable(&root.path))).collect();
        let inside: Vec<(BlobId, RootId, String)> = catalog
            .locations
            .iter()
            .filter(|location| location.root_id.is_none())
            .filter_map(|location| {
                let path = comparable(&location.rel_path);
                let (root, rest) = roots.iter().find_map(|(root, dir)| Some((*root, below(&path, dir)?)))?;
                Some((location.blob_id, root, rest.to_owned()))
            })
            .collect();
        if inside.is_empty() {
            return Ok(());
        }
        let mut scanned = HashMap::new();
        for location in catalog.locations.iter().filter(|location| location.state == LocationState::Present) {
            if let Some(root) = location.root_id {
                scanned.insert((root, comparable(&location.rel_path)), location.blob_id);
            }
        }
        let size = |blob| self.blob(blob).map(|blob| blob.size);
        let pairs: Vec<(BlobId, BlobId)> = inside
            .into_iter()
            .filter_map(|(loose, root, path)| Some((loose, *scanned.get(&(root, path))?)))
            .filter(|(loose, rooted)| size(*loose) == size(*rooted))
            .collect();
        if pairs.is_empty() {
            return Ok(());
        }
        let mut owners: HashMap<BlobId, Vec<ItemId>> = HashMap::new();
        for file in &catalog.files {
            owners.entry(file.blob_id).or_default().push(file.item_id);
        }
        let mut merged: HashMap<ItemId, ItemId> = HashMap::new();
        let mut touched: BTreeSet<ItemId> = BTreeSet::new();
        let mut unused = Vec::new();
        self.store.transaction(|store| {
            for (loose, rooted) in pairs {
                let now = |blob: BlobId, merged: &HashMap<ItemId, ItemId>| -> Vec<ItemId> {
                    let current = |mut item: ItemId| {
                        while let Some(into) = merged.get(&item) {
                            item = *into;
                        }
                        item
                    };
                    owners.get(&blob).into_iter().flatten().map(|item| current(*item)).collect()
                };
                let Some(&item) = now(loose, &merged).first() else {
                    continue;
                };
                for other in now(rooted, &merged) {
                    if other != item && merged.insert(other, item).is_none() {
                        unused.extend(store.merge_items(item, other)?);
                        touched.insert(other);
                    }
                }
                store.absorb_file(item, loose, rooted)?;
                touched.insert(item);
            }
            Ok(())
        })?;
        let touched: Vec<ItemId> = touched.into_iter().collect();
        self.pictures_changed(&touched, &unused)?;
        self.recognize(&touched)
    }

    pub(super) fn refresh_locations(&mut self, changed: Vec<LocationId>) -> Result<(), StoreError> {
        let catalog = &self.snapshot.catalog;
        let blobs: Vec<BlobId> =
            catalog.locations.iter().filter(|location| changed.contains(&location.id)).map(|location| location.blob_id).collect();
        let items: BTreeSet<_> =
            catalog.files.iter().filter(|file| blobs.contains(&file.blob_id)).map(|file| file.item_id).collect();
        self.refresh_items(&items.into_iter().collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests;
