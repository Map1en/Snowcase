use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use snowcase_store::{Blob, BlobId, BlobLocation, Catalog, Facet, FacetKey, FacetNode, FacetOrigin, Folder, FolderId, Item, ItemFile, ItemId, LocationState, NodeTag, PackageKey, Project, Root, RootId, Tag, TagId};

use facts::facts_of;

use crate::ingest::project::ProjectScan;
use crate::library::Edit;
use crate::lookup::{Lookup, LookupState, LookupSummary, Status};
use crate::purchases::Purchases;

mod conditions;
mod disk;
mod facts;
mod hints;
mod index;
mod licenses;
mod packages;
mod pictures;
mod projects;
mod query;
mod tags;
mod updates;

pub use conditions::{Condition, Rule};
pub use disk::{DiskMark, DiskMarks};
pub use facts::ItemFacts;
pub use hints::{CopySource, ExtractedCopy, Hints};
pub use licenses::{ItemLicense, LicenseCondition, LicenseMarks, Tone};
pub(crate) use licenses::{Licenses, record};
pub use packages::PackageSummary;
pub use pictures::{GalleryPicture, ItemPicture, PictureSource};
pub use projects::ProjectUse;
pub(crate) use projects::{ProjectChecks, Uses, find_uses};
pub use query::{Filter, Hit, Part, Scope, SortKey};
pub use tags::TagUse;
pub use updates::Update;

pub struct FileView<'a> {
    pub file: &'a ItemFile,
    pub blob: &'a Blob,
    pub locations: Vec<&'a BlobLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFacet {
    pub value: String,
    pub target_item_id: Option<ItemId>,
    pub origin: FacetOrigin,
    pub from: FacetNode,
}

pub fn item_node(item_id: ItemId) -> FacetNode {
    FacetNode {
        item_id,
        blob_id: None,
        inner_path: None,
    }
}

fn parent_node(node: &FacetNode) -> Option<FacetNode> {
    let parent = |blob_id, inner_path| FacetNode {
        item_id: node.item_id,
        blob_id,
        inner_path,
    };
    match (&node.inner_path, node.blob_id) {
        (Some(path), blob_id) => {
            let cut = path.rfind('/').map(|ix| {
                if path[..ix].ends_with('!') {
                    ix - 1
                } else {
                    ix
                }
            });
            match cut.filter(|ix| *ix > 0) {
                Some(ix) => Some(parent(blob_id, Some(path[..ix].to_owned()))),
                None => Some(parent(blob_id, None)),
            }
        }
        (None, Some(_)) => Some(parent(None, None)),
        (None, None) => None,
    }
}

pub struct FolderRow<'a> {
    pub folder: &'a Folder,
    pub depth: usize,
    pub count: usize,
}

#[derive(Clone)]
pub struct Snapshot {
    pub(crate) catalog: Catalog,
    pub(crate) facts: HashMap<ItemId, ItemFacts>,
    pub(crate) packages: Arc<HashMap<PackageKey, Arc<PackageSummary>>>,
    pub(crate) pictures: Arc<HashMap<PackageKey, Option<String>>>,
    pub(crate) licenses: Arc<licenses::Licenses>,
    pub(crate) lookups: Arc<HashMap<ItemId, LookupState>>,
    pub(crate) shortcuts: Arc<HashMap<PackageKey, Option<u64>>>,
    pub(crate) purchases: Arc<Purchases>,
    pub(crate) conditions: Arc<Vec<Condition>>,
    pub(crate) media_dir: PathBuf,
    pub(crate) thumbs_dir: PathBuf,
    pub(crate) gallery_dir: PathBuf,
    pub(crate) pages_dir: PathBuf,
    pub(crate) pages: Arc<HashSet<u64>>,
    pub(crate) gallery: Arc<HashMap<u64, Vec<GalleryPicture>>>,
    pub(crate) last_edit: Option<Edit>,
    pub(crate) projects: Arc<Vec<Project>>,
    pub(crate) project_scans: Arc<HashMap<String, Arc<ProjectScan>>>,
    pub(crate) uses: Arc<Uses>,
    pub(crate) project_checks: Option<Arc<ProjectChecks>>,
    index: index::Index,
}

impl Snapshot {
    pub(crate) fn new(catalog: Catalog) -> Self {
        let facts = facts_of(&catalog, |_| true);
        Self {
            catalog,
            facts,
            packages: Arc::default(),
            pictures: Arc::default(),
            licenses: Arc::default(),
            lookups: Arc::default(),
            shortcuts: Arc::default(),
            purchases: Arc::default(),
            conditions: Arc::default(),
            media_dir: PathBuf::new(),
            thumbs_dir: PathBuf::new(),
            gallery_dir: PathBuf::new(),
            pages_dir: PathBuf::new(),
            pages: Arc::default(),
            gallery: Arc::default(),
            last_edit: None,
            projects: Arc::default(),
            project_scans: Arc::default(),
            uses: Arc::default(),
            project_checks: None,
            index: index::Index::default(),
        }
    }

    pub(crate) fn apply_items(&mut self, ids: &[ItemId], rows: Catalog) {
        let ids: HashSet<ItemId> = ids.iter().copied().collect();
        let catalog = &mut self.catalog;
        catalog.items.retain(|item| !ids.contains(&item.id));
        catalog.sources.retain(|source| !ids.contains(&source.item_id));
        catalog.files.retain(|file| !ids.contains(&file.item_id));
        catalog.facets.retain(|facet| !ids.contains(&facet.item_id));
        catalog.images.retain(|image| !ids.contains(&image.item_id));
        catalog.node_tags.retain(|link| !ids.contains(&link.item_id));
        catalog.item_folders.retain(|link| !ids.contains(&link.item_id));
        upsert(&mut catalog.items, rows.items, |item| item.id);
        upsert(&mut catalog.sources, rows.sources, |source| source.id);
        upsert(&mut catalog.files, rows.files, |file| (file.item_id, file.blob_id));
        upsert(&mut catalog.facets, rows.facets, |facet| facet.id);
        let fetched: HashSet<BlobId> = rows.blobs.iter().map(|blob| blob.id).collect();
        catalog.locations.retain(|location| !fetched.contains(&location.blob_id));
        upsert(&mut catalog.blobs, rows.blobs, |blob| blob.id);
        upsert(&mut catalog.locations, rows.locations, |location| location.id);
        let referenced: HashSet<BlobId> = catalog.files.iter().map(|file| file.blob_id).collect();
        catalog.blobs.retain(|blob| referenced.contains(&blob.id));
        catalog.locations.retain(|location| referenced.contains(&location.blob_id));
        upsert(&mut catalog.images, rows.images, |image| (image.item_id, image.position));
        upsert(&mut catalog.node_tags, rows.node_tags, |link| link.id);
        upsert(&mut catalog.item_folders, rows.item_folders, |link| (link.item_id, link.folder_id));
        self.facts.retain(|id, _| !ids.contains(id));
        self.facts
            .extend(facts_of(&self.catalog, |id| ids.contains(&id)));
        self.reindex();
    }

    pub fn last_edit(&self) -> Option<Edit> {
        self.last_edit
    }

    pub fn items(&self) -> &[Item] {
        &self.catalog.items
    }

    pub fn facts(&self, id: ItemId) -> Option<&ItemFacts> {
        self.facts.get(&id)
    }

    pub fn cover_path(&self, id: ItemId) -> Option<PathBuf> {
        self.media_file(self.item(id)?.cover_media.as_deref()?)
    }

    pub fn cover_small_path(&self, id: ItemId) -> Option<PathBuf> {
        self.media_file(self.item(id)?.cover_small.as_deref()?)
    }

    pub fn found_cover_path(&self, id: ItemId) -> Option<PathBuf> {
        self.index.covers.get(&id).map(|hash| self.preview_path(hash)).filter(|path| path.exists())
    }

    fn media_file(&self, hash: &str) -> Option<PathBuf> {
        let media = &self.catalog.media;
        let ix = media.binary_search_by(|media| media.hash.as_str().cmp(hash)).ok()?;
        Some(media_path(&self.media_dir, hash, &media[ix].mime))
    }

    pub fn preview_path(&self, hash: &str) -> PathBuf {
        thumb_path(&self.thumbs_dir, hash)
    }

    pub fn lookup(&self, id: ItemId) -> Option<&LookupState> {
        self.lookups.get(&id)
    }

    pub fn still_wants(&self, lookup: &Lookup) -> bool {
        self.item(lookup.item_id).is_some_and(|item| item.title == lookup.title) && !self.index.decided.contains(&lookup.item_id)
    }

    pub fn may_be_on_booth(&self, id: ItemId) -> bool {
        !self.index.decided.contains(&id) && self.lookup(id).is_some_and(|state| !state.candidates.is_empty())
    }

    pub fn lookup_summary(&self) -> LookupSummary {
        let mut summary = LookupSummary::default();
        for item in self.items().iter().filter(|item| !self.index.decided.contains(&item.id)) {
            match self.lookup(item.id).map(|state| state.status) {
                Some(Status::Candidates | Status::Compared) => summary.maybe += 1,
                Some(Status::NotFound | Status::Gone) => summary.not_found += 1,
                Some(Status::NeedsLogin) => summary.needs_login += 1,
                _ => {}
            }
        }
        summary
    }

    pub fn booth_page(&self, id: ItemId) -> Option<(&str, &str)> {
        let source = &self.catalog.sources[*self.index.booth.get(&id)?];
        Some((source.url.as_deref()?, source.title.as_deref().unwrap_or_default()))
    }

    pub(crate) fn node_tags_of(&self, id: ItemId) -> impl Iterator<Item = &NodeTag> {
        self.index
            .node_tags
            .get(&id)
            .into_iter()
            .flatten()
            .map(|ix| &self.catalog.node_tags[*ix])
    }

    pub fn item_tags(&self, id: ItemId) -> Vec<&Tag> {
        self.tags_on(&item_node(id))
    }

    pub fn tags_on(&self, node: &FacetNode) -> Vec<&Tag> {
        self.tags_where(node.item_id, |link| link.blob_id == node.blob_id && link.inner_path == node.inner_path)
    }

    pub fn file_tags(&self, id: ItemId, blob: BlobId) -> Vec<&Tag> {
        self.tags_where(id, |link| link.blob_id == Some(blob))
    }

    fn tags_where(&self, id: ItemId, wanted: impl Fn(&NodeTag) -> bool) -> Vec<&Tag> {
        let ids: BTreeSet<TagId> = self.node_tags_of(id).filter(|link| wanted(link)).map(|link| link.tag_id).collect();
        ids.into_iter().filter_map(|tag| self.tag(tag)).collect()
    }

    pub(crate) fn is_present(&self, blob: BlobId) -> bool {
        let locations = self.index.locations.get(&blob).into_iter().flatten();
        locations.map(|ix| &self.catalog.locations[*ix]).any(|location| location.state == LocationState::Present)
    }

    pub fn has_node(&self, node: &FacetNode) -> bool {
        self.item(node.item_id).is_some()
            && node.blob_id.is_none_or(|blob| self.item_file(node.item_id, blob).is_some() && self.is_present(blob))
    }

    pub fn tag_counts(&self) -> Vec<(&Tag, usize)> {
        let mut counts: HashMap<TagId, usize> = HashMap::new();
        for tag in self.facts.values().flat_map(|facts| &facts.all_tags) {
            *counts.entry(*tag).or_default() += 1;
        }
        let mut tags: Vec<_> =
            self.catalog.tags.iter().filter_map(|tag| Some((tag, *counts.get(&tag.id)?))).collect();
        tags.sort_by_key(|(tag, _)| tag.name.to_lowercase());
        tags
    }

    pub fn folders_of(&self, id: ItemId) -> Vec<&Folder> {
        self.facts
            .get(&id)
            .map(|facts| {
                facts
                    .folders
                    .iter()
                    .filter_map(|folder| self.catalog.folders.iter().find(|f| f.id == *folder))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn folder_tree(&self) -> Vec<FolderRow<'_>> {
        fn walk<'a>(
            library: &'a Snapshot,
            parent: Option<FolderId>,
            depth: usize,
            rows: &mut Vec<FolderRow<'a>>,
        ) {
            let mut children: Vec<_> = library
                .catalog
                .folders
                .iter()
                .filter(|folder| folder.parent_id == parent)
                .collect();
            children.sort_by_key(|folder| (folder.position, folder.id));
            for folder in children {
                rows.push(FolderRow {
                    folder,
                    depth,
                    count: library.count(&Scope::Folder(folder.id)),
                });
                walk(library, Some(folder.id), depth + 1, rows);
            }
        }
        let mut rows = Vec::new();
        walk(self, None, 0, &mut rows);
        rows
    }

    pub fn files(&self, id: ItemId) -> Vec<FileView<'_>> {
        let mut files: Vec<FileView<'_>> = self
            .item_files(id)
            .iter()
            .filter_map(|file| {
                let blob = self.blob(file.blob_id)?;
                Some(FileView {
                    file,
                    blob,
                    locations: self
                        .index
                        .locations
                        .get(&blob.id)
                        .into_iter()
                        .flatten()
                        .map(|ix| &self.catalog.locations[*ix])
                        .collect(),
                })
            })
            .collect();
        files.sort_by_key(|view| std::cmp::Reverse((view.file.added_at, view.file.blob_id)));
        files
    }

    pub fn location_path(&self, location: &BlobLocation) -> String {
        match location.root_id {
            None => location.rel_path.clone(),
            Some(root_id) => {
                let root = self
                    .catalog
                    .roots
                    .iter()
                    .find(|root| root.id == root_id)
                    .map_or("", |root| root.path.as_str());
                Path::new(root).join(&location.rel_path).to_string_lossy().into_owned()
            }
        }
    }

    pub fn facets(&self, node: &FacetNode, key: FacetKey) -> Vec<ResolvedFacet> {
        let rows: Vec<&Facet> = self
            .catalog
            .facets
            .iter()
            .filter(|facet| facet.item_id == node.item_id && facet.key == key)
            .collect();
        resolve(&rows, node)
    }

    pub fn roots(&self) -> Vec<(&Root, usize)> {
        self.catalog
            .roots
            .iter()
            .map(|root| (root, self.count(&Scope::Root(root.id))))
            .collect()
    }

    pub(crate) fn items_in_root(&self, root: RootId) -> Vec<ItemId> {
        self.facts
            .iter()
            .filter(|(_, facts)| facts.roots.contains(&root))
            .map(|(id, _)| *id)
            .collect()
    }

    pub fn only_in_root(&self, root: RootId) -> usize {
        let catalog = &self.catalog;
        let elsewhere: HashSet<BlobId> = catalog
            .locations
            .iter()
            .filter(|location| location.root_id != Some(root))
            .map(|location| location.blob_id)
            .collect();
        self.items_in_root(root)
            .into_iter()
            .filter(|id| self.item_files(*id).iter().all(|file| !elsewhere.contains(&file.blob_id)))
            .count()
    }
}

pub(crate) fn resolve(rows: &[&Facet], node: &FacetNode) -> Vec<ResolvedFacet> {
    let here: Vec<&Facet> = rows
        .iter()
        .copied()
        .filter(|facet| facet.blob_id == node.blob_id && facet.inner_path == node.inner_path)
        .collect();
    let removed: HashSet<&str> = here
        .iter()
        .filter(|facet| facet.removed)
        .map(|facet| facet.value.as_str())
        .collect();
    let of = |origin| {
        here.iter()
            .filter(move |facet| !facet.removed && facet.origin == origin)
            .map(|facet| ResolvedFacet {
                value: facet.value.clone(),
                target_item_id: facet.target_item_id,
                origin,
                from: node.clone(),
            })
            .collect::<Vec<_>>()
    };
    let user = of(FacetOrigin::User);
    if !user.is_empty() {
        return user;
    }
    let auto = of(FacetOrigin::Auto);
    if !auto.is_empty() {
        return auto;
    }
    parent_node(node)
        .map(|parent| resolve(rows, &parent))
        .unwrap_or_default()
        .into_iter()
        .filter(|facet| !removed.contains(facet.value.as_str()))
        .collect()
}

pub(crate) fn thumb_path(dir: &Path, hash: &str) -> PathBuf {
    dir.join(&hash[..2]).join(format!("{hash}.png"))
}

pub(crate) fn media_path(dir: &Path, hash: &str, mime: &str) -> PathBuf {
    let extension = match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    };
    dir.join(&hash[..2]).join(format!("{hash}.{extension}"))
}

pub fn shown_name(file: &ItemFile) -> &str {
    file.display_name.as_deref().unwrap_or(&file.file_name)
}

fn upsert<T, K: Ord>(rows: &mut Vec<T>, changed: Vec<T>, key: impl Fn(&T) -> K) {
    for row in changed {
        match rows.binary_search_by_key(&key(&row), &key) {
            Ok(ix) => rows[ix] = row,
            Err(ix) => rows.insert(ix, row),
        }
    }
}

#[cfg(test)]
mod tests;
