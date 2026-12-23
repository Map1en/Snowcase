use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use snowcase_formats::FileKind;
use snowcase_store::{BlobId, FacetKey, ItemId, LocationState};

use super::Snapshot;
use crate::disk::natural_cmp;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hints {
    pub extracted: usize,
    pub extracted_size: i64,
    pub duplicates: usize,
    pub versions: Vec<(ItemId, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedCopy {
    pub item: ItemId,
    pub title: String,
    pub files: usize,
    pub size: i64,
    pub cleanable: i64,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopySource {
    pub archive: PathBuf,
    pub files: Vec<(String, PathBuf)>,
    pub size: i64,
}

impl Snapshot {
    pub fn copies_from_zips(&self, id: ItemId) -> Vec<CopySource> {
        let present = |blob: BlobId| {
            let locations = self.index.locations.get(&blob).into_iter().flatten().map(|ix| &self.catalog.locations[*ix]);
            locations.filter(|location| location.state == LocationState::Present && location.root_id.is_some()).map(|location| self.location_path(location))
        };
        let mut sources: BTreeMap<BlobId, CopySource> = BTreeMap::new();
        for file in self.item_files(id) {
            let (Some(archive), Some(member)) = (file.extracted_from_blob_id, &file.extracted_from_path) else {
                continue;
            };
            if self.blob(file.blob_id).is_some_and(|blob| FileKind::from(blob.kind) == FileKind::Archive) {
                continue;
            }
            let Some(zip) = present(archive).find(|path| path.to_lowercase().ends_with(".zip")) else {
                continue;
            };
            let source = sources.entry(archive).or_insert_with(|| CopySource { archive: PathBuf::from(zip), files: Vec::new(), size: 0 });
            for path in present(file.blob_id) {
                source.files.push((member.clone(), PathBuf::from(path)));
                source.size += self.blob(file.blob_id).map_or(0, |blob| blob.size);
            }
        }
        sources.into_values().filter(|source| !source.files.is_empty()).collect()
    }

    pub fn extracted_copies(&self) -> Vec<ExtractedCopy> {
        let mut copies: Vec<ExtractedCopy> = self
            .items()
            .iter()
            .filter_map(|item| {
                let files: Vec<_> = self.item_files(item.id).iter().filter(|file| file.extracted_from_blob_id.is_some()).collect();
                let locations = self.index.locations.get(&files.first()?.blob_id)?;
                let path = self.location_path(&self.catalog.locations[*locations.first()?]);
                let size = files.iter().filter_map(|file| self.blob(file.blob_id)).map(|blob| blob.size).sum();
                let cleanable = self.copies_from_zips(item.id).iter().map(|source| source.size).sum();
                Some(ExtractedCopy { item: item.id, title: item.title.clone(), files: files.len(), size, cleanable, path })
            })
            .collect();
        copies.sort_by_key(|copy| std::cmp::Reverse(copy.size));
        copies
    }

    pub fn hints(&self, id: ItemId) -> Hints {
        let own = self.item_files(id);
        let blobs: HashSet<BlobId> = own.iter().map(|file| file.blob_id).collect();
        let prints: HashSet<&str> = own.iter().filter_map(|file| self.fingerprint(file.blob_id)).collect();
        let duplicates = prints
            .iter()
            .filter_map(|print| self.index.prints.get(*print))
            .flatten()
            .filter(|(_, blob)| !blobs.contains(blob))
            .count();
        let title = self.item(id).map(|item| item.title.to_lowercase()).unwrap_or_default();
        let version = self.facts.get(&id).and_then(|facts| facts.attribute(FacetKey::Version));
        let mut versions: Vec<(ItemId, String)> = self
            .index
            .titles
            .get(&title)
            .into_iter()
            .flatten()
            .filter(|other| **other != id)
            .filter_map(|other| {
                let other_version = self.facts.get(other)?.attribute(FacetKey::Version)?;
                (Some(other_version) != version).then(|| (*other, other_version.to_owned()))
            })
            .collect();
        let copies = own.iter().filter(|file| file.extracted_from_blob_id.is_some());
        versions.sort_by(|a, b| natural_cmp(&a.1, &b.1));
        Hints {
            extracted: copies.clone().count(),
            extracted_size: copies.filter_map(|file| self.blob(file.blob_id)).map(|blob| blob.size).sum(),
            duplicates,
            versions,
        }
    }
}
