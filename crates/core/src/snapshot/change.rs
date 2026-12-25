use std::collections::HashSet;
use std::sync::Arc;

use snowcase_store::{BlobId, Catalog, Folder, ItemId, Media, PackageKey, Project, Root, Tag};

use super::data::{Contents, Data};
use super::facts::facts_of;
use super::projects::{ProjectChecks, Uses};
use super::{Condition, GalleryPicture, Snapshot};
use crate::ingest::project::ProjectScan;
use crate::library::Edit;
use crate::lookup::LookupState;
use crate::purchases::Purchases;

impl Snapshot {
    pub(crate) fn new(mut data: Data, contents: Contents) -> Self {
        data.facts = facts_of(&data.catalog, |_| true);
        data.absorb(contents);
        let mut snapshot = Self { data, index: Default::default() };
        snapshot.reindex();
        snapshot
    }

    pub(crate) fn replace_catalog(&mut self, catalog: Catalog, conditions: Vec<Condition>) {
        self.data.facts = facts_of(&catalog, |_| true);
        self.data.catalog = catalog;
        self.set_conditions(conditions);
        self.reindex();
    }

    pub(crate) fn apply_items(&mut self, ids: &[ItemId], rows: Catalog) {
        self.data.replace_items(ids, rows);
        self.reindex();
    }

    pub(crate) fn learn(&mut self, contents: Contents, ids: &[ItemId], rows: Catalog) {
        self.data.absorb(contents);
        self.apply_items(ids, rows);
    }

    pub(crate) fn copy_contents(&mut self, copies: &[(PackageKey, PackageKey)]) {
        for (from, to) in copies {
            self.data.copy(from, to);
        }
        self.reindex();
    }

    pub(crate) fn forget_pictures(&mut self, gone: &HashSet<PackageKey>) {
        Arc::make_mut(&mut self.data.pictures).retain(|key, _| !gone.contains(key));
        self.reindex();
    }

    pub(crate) fn set_purchases(&mut self, purchases: Purchases) {
        self.data.purchases = Arc::new(purchases);
        self.reindex();
    }

    pub(crate) fn set_tags(&mut self, tags: Vec<Tag>) {
        self.data.catalog.tags = tags;
    }

    pub(crate) fn set_folders(&mut self, folders: Vec<Folder>) {
        self.data.catalog.folders = folders;
    }

    pub(crate) fn set_roots(&mut self, roots: Vec<Root>) {
        self.data.catalog.roots = roots;
    }

    pub(crate) fn set_media(&mut self, media: Vec<Media>) {
        self.data.catalog.media = media;
    }

    pub(crate) fn set_conditions(&mut self, conditions: Vec<Condition>) {
        self.data.conditions = Arc::new(conditions);
    }

    pub(crate) fn set_last_edit(&mut self, edit: Option<Edit>) {
        self.data.last_edit = edit;
    }

    pub(crate) fn save_lookup(&mut self, id: ItemId, state: LookupState) {
        Arc::make_mut(&mut self.data.lookups).insert(id, state);
    }

    pub(crate) fn forget_lookup(&mut self, id: ItemId) {
        Arc::make_mut(&mut self.data.lookups).remove(&id);
    }

    pub(crate) fn note_page(&mut self, product: u64) {
        Arc::make_mut(&mut self.data.pages).insert(product);
    }

    pub(crate) fn save_gallery(&mut self, page: u64, pictures: Vec<GalleryPicture>) {
        Arc::make_mut(&mut self.data.gallery).insert(page, pictures);
    }

    pub(crate) fn clear_gallery(&mut self) {
        self.data.gallery = Arc::default();
    }

    pub(crate) fn set_projects(&mut self, projects: Vec<Project>) {
        self.data.projects = Arc::new(projects);
    }

    pub(crate) fn set_uses(&mut self, uses: Uses) {
        self.data.uses = Arc::new(uses);
    }

    pub(crate) fn set_project_checks(&mut self, checks: ProjectChecks) {
        self.data.project_checks = Some(Arc::new(checks));
    }

    pub(crate) fn save_project_scan(&mut self, scan: ProjectScan) {
        if let Some(checks) = &mut self.data.project_checks {
            Arc::make_mut(checks).outdated.remove(&scan.path);
        }
        Arc::make_mut(&mut self.data.project_scans).insert(scan.path.clone(), Arc::new(scan));
    }

    pub(crate) fn move_project_scan(&mut self, from: &str, to: &str) {
        let scans = Arc::make_mut(&mut self.data.project_scans);
        if let Some(scan) = scans.remove(from) {
            scans.insert(to.to_owned(), Arc::new(ProjectScan { path: to.to_owned(), ..(*scan).clone() }));
        }
    }

    pub(crate) fn forget_project_scan(&mut self, path: &str) {
        Arc::make_mut(&mut self.data.project_scans).remove(path);
    }
}

impl Data {
    fn replace_items(&mut self, ids: &[ItemId], rows: Catalog) {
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
    }
}

fn upsert<T, K: Ord>(rows: &mut Vec<T>, changed: Vec<T>, key: impl Fn(&T) -> K) {
    for row in changed {
        match rows.binary_search_by_key(&key(&row), &key) {
            Ok(ix) => rows[ix] = row,
            Err(ix) => rows.insert(ix, row),
        }
    }
}
