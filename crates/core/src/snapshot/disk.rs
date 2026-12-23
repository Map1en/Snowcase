use std::collections::{BTreeSet, HashMap};

use snowcase_store::{BlobId, FacetKey, ItemFile, ItemId, LocationState, RootId};

use super::Snapshot;
use crate::disk::{DiskEntry, natural_cmp};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiskMark {
    Version(String),
    Newer(String),
    Extracted(String),
    Duplicate(usize),
    Unsupported,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskMarks {
    pub marks: Vec<DiskMark>,
    pub item: Option<ItemId>,
}

impl DiskMarks {
    pub fn outdated(&self) -> bool {
        self.marks.iter().any(|mark| matches!(mark, DiskMark::Newer(_)))
    }
}

#[derive(Default)]
struct Gathered {
    shared: Option<BTreeSet<DiskMark>>,
    items: BTreeSet<ItemId>,
}

impl Snapshot {
    pub fn disk_marks(&self, root: RootId, dir: &str, entries: &[DiskEntry]) -> Vec<DiskMarks> {
        let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let mut files: HashMap<BlobId, Vec<&ItemFile>> = HashMap::new();
        for file in &self.catalog.files {
            files.entry(file.blob_id).or_default().push(file);
        }
        let mut versions: HashMap<ItemId, Vec<DiskMark>> = HashMap::new();
        let mut gathered: HashMap<&str, Gathered> = HashMap::new();
        for location in &self.catalog.locations {
            if location.root_id != Some(root) || location.state != LocationState::Present {
                continue;
            }
            let Some(rest) = location.rel_path.strip_prefix(&prefix) else {
                continue;
            };
            let child = rest.split('/').next().unwrap_or(rest);
            let Some(owners) = files.get(&location.blob_id) else {
                continue;
            };
            let mut marks: BTreeSet<DiskMark> = BTreeSet::new();
            for file in owners {
                marks.extend(versions.entry(file.item_id).or_insert_with(|| self.version_marks(file.item_id)).iter().cloned());
                if let Some(name) = file.extracted_from_blob_id.and_then(|source| self.file_name_of(source)) {
                    marks.insert(DiskMark::Extracted(name));
                }
            }
            let copies = self.copies(location.blob_id);
            if copies > 0 {
                marks.insert(DiskMark::Duplicate(copies));
            }
            let entry = gathered.entry(child).or_default();
            entry.items.extend(owners.iter().map(|file| file.item_id));
            entry.shared = Some(match entry.shared.take() {
                None => marks,
                Some(shared) => shared
                    .into_iter()
                    .filter_map(|mark| match mark {
                        DiskMark::Duplicate(n) => marks.iter().find_map(|other| match other {
                            DiskMark::Duplicate(m) => Some(DiskMark::Duplicate(n.min(*m))),
                            _ => None,
                        }),
                        mark => marks.contains(&mark).then_some(mark),
                    })
                    .collect(),
            });
        }
        entries
            .iter()
            .map(|entry| {
                let mut marks = DiskMarks::default();
                if let Some(found) = gathered.get(entry.name.as_str()) {
                    marks.marks = found.shared.clone().unwrap_or_default().into_iter().collect();
                    if found.items.len() == 1 {
                        marks.item = found.items.first().copied();
                    }
                }
                if !entry.is_dir && entry.name.to_ascii_lowercase().ends_with(".rar") {
                    marks.marks.push(DiskMark::Unsupported);
                }
                marks
            })
            .collect()
    }

    fn version_marks(&self, id: ItemId) -> Vec<DiskMark> {
        let Some(own) = self.facts.get(&id).and_then(|facts| facts.attribute(FacetKey::Version)) else {
            return Vec::new();
        };
        let newest = self
            .hints(id)
            .versions
            .pop()
            .map(|(_, version)| version)
            .filter(|version| natural_cmp(version, own).is_gt());
        [Some(DiskMark::Version(own.to_owned())), newest.map(DiskMark::Newer)]
            .into_iter()
            .flatten()
            .collect()
    }

    fn file_name_of(&self, blob: BlobId) -> Option<String> {
        let ix = *self.index.locations.get(&blob)?.first()?;
        let path = &self.catalog.locations[ix].rel_path;
        Some(path.rsplit('/').next().unwrap_or(path).to_owned())
    }

    fn copies(&self, blob: BlobId) -> usize {
        let Some(print) = self.fingerprint(blob) else {
            return 0;
        };
        let others: BTreeSet<BlobId> = self
            .index
            .prints
            .get(print)
            .into_iter()
            .flatten()
            .map(|(_, other)| *other)
            .filter(|other| *other != blob)
            .collect();
        others.len()
    }
}

#[cfg(test)]
mod tests;
