use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use snowcase_booth::BoothItem;
use snowcase_store::{BlobId, BlobKind, ConditionId, ConditionKind, FacetKey, FacetNode, FacetOrigin, FacetValue, FileImport, FolderId, ImageOrigin, ItemChanges, ItemId, LinkedBy, Media, RootId, Store, StoreError, StoreKind, TagId};

use super::Library;
use crate::ingest::files::FileInfo;
use crate::ingest::names::{tag_key, version_of};
use crate::snapshot::{Condition, Rule, item_node, media_path, shown_name};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePage {
    pub external_id: String,
    pub name: String,
    pub shop: String,
    pub url: String,
    pub images: Vec<String>,
}

impl StorePage {
    pub fn new(item: &BoothItem, images: &[String]) -> Self {
        Self { external_id: item.id.to_string(), name: item.name.clone(), shop: item.shop.clone(), url: item.url.clone(), images: images.to_vec() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub mime: String,
}

impl Library {
    pub fn import(&mut self, files: Vec<FileInfo>) -> Result<usize, StoreError> {
        let mut known: BTreeSet<String> = self
            .snapshot
            .catalog
            .locations
            .iter()
            .filter(|location| location.root_id.is_none())
            .map(|location| location.rel_path.clone())
            .collect();
        let fresh: Vec<FileInfo> = files
            .into_iter()
            .filter(|file| known.insert(file.path.replace('\\', "/")))
            .collect();
        let added = fresh.len();
        let ids = self.store.transaction(|store| {
            fresh
                .into_iter()
                .map(|file| import_file(store, file))
                .collect::<Result<Vec<_>, _>>()
        })?;
        self.refresh_items(&ids)?;
        self.recognize(&ids)?;
        Ok(added)
    }

    pub fn update_item(&mut self, id: ItemId, changes: &ItemChanges) -> Result<(), StoreError> {
        self.store.update_item(id, changes)?;
        self.refresh_items(&[id])
    }

    pub fn tag(&mut self, node: &FacetNode, name: &str) -> Result<Option<TagId>, StoreError> {
        let tags = self.tag_all(std::slice::from_ref(node), &[name])?;
        Ok(tags.first().copied())
    }

    pub fn tag_all(&mut self, nodes: &[FacetNode], names: &[impl AsRef<str>]) -> Result<Vec<TagId>, StoreError> {
        let names: Vec<&str> = names.iter().map(|name| name.as_ref().trim()).filter(|name| !name.is_empty()).collect();
        if nodes.is_empty() || names.is_empty() {
            return Ok(Vec::new());
        }
        let added = self.store.transaction(|store| {
            let mut added = Vec::new();
            for name in names {
                let key = tag_key(name);
                for node in nodes {
                    added.push(store.tag_node(node, name, &key)?);
                }
            }
            Ok(added)
        })?;
        let tags = self.store.load_tags()?;
        Arc::make_mut(&mut self.snapshot).catalog.tags = tags;
        let items: BTreeSet<ItemId> = nodes.iter().map(|node| node.item_id).collect();
        self.refresh_items(&items.into_iter().collect::<Vec<_>>())?;
        Ok(added)
    }

    pub fn rename_tag(&mut self, tag: TagId, name: &str) -> Result<(), StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        self.store.rename_tag(tag, name, &tag_key(name))?;
        self.refresh_tags(&[tag])
    }

    pub fn merge_tags(&mut self, tags: &[TagId], into: TagId) -> Result<(), StoreError> {
        let others: Vec<TagId> = tags.iter().copied().filter(|tag| *tag != into).collect();
        self.store.transaction(|store| others.iter().try_for_each(|tag| store.merge_tag(*tag, into)))?;
        self.refresh_tags(&others)
    }

    pub fn delete_tag(&mut self, tag: TagId) -> Result<(), StoreError> {
        self.store.delete_tag(tag)?;
        self.refresh_tags(&[tag])
    }

    fn refresh_tags(&mut self, changed: &[TagId]) -> Result<(), StoreError> {
        let links = self.snapshot.catalog.node_tags.iter().filter(|link| changed.contains(&link.tag_id));
        let items: BTreeSet<ItemId> = links.map(|link| link.item_id).collect();
        let tags = self.store.load_tags()?;
        Arc::make_mut(&mut self.snapshot).catalog.tags = tags;
        self.refresh_items(&items.into_iter().collect::<Vec<_>>())
    }

    pub fn untag(&mut self, node: &FacetNode, tag: TagId) -> Result<(), StoreError> {
        self.store.untag_node(node, tag)?;
        self.refresh_items(&[node.item_id])
    }

    pub fn create_folder(
        &mut self,
        parent: Option<FolderId>,
        name: &str,
    ) -> Result<Option<FolderId>, StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(None);
        }
        if let Some(existing) = self.snapshot.catalog.folders.iter().find(|folder| {
            folder.parent_id == parent && folder.name.to_lowercase() == name.to_lowercase()
        }) {
            return Ok(Some(existing.id));
        }
        let folder = self.store.create_folder(parent, name)?;
        self.reload_folders()?;
        Ok(Some(folder))
    }

    pub fn rename_folder(&mut self, id: FolderId, name: &str) -> Result<(), StoreError> {
        let name = name.trim();
        let folders = &self.snapshot.catalog.folders;
        let Some(folder) = folders.iter().find(|folder| folder.id == id) else {
            return Ok(());
        };
        let taken = folders.iter().any(|other| {
            other.id != id && other.parent_id == folder.parent_id && other.name.to_lowercase() == name.to_lowercase()
        });
        if name.is_empty() || taken {
            return Ok(());
        }
        self.store.rename_folder(id, name)?;
        self.reload_folders()
    }

    pub fn delete_folder(&mut self, id: FolderId) -> Result<(), StoreError> {
        let items: Vec<ItemId> = self.items().iter().map(|item| item.id).filter(|item| !self.folders_of(*item).is_empty()).collect();
        self.store.delete_folder(id)?;
        self.reload_folders()?;
        self.refresh_items(&items)
    }

    fn reload_folders(&mut self) -> Result<(), StoreError> {
        let folders = self.store.load_folders()?;
        Arc::make_mut(&mut self.snapshot).catalog.folders = folders;
        Ok(())
    }

    pub fn put_in_folder(&mut self, id: ItemId, folder: FolderId) -> Result<(), StoreError> {
        self.put_all_in_folder(&[id], folder)
    }

    pub fn put_all_in_folder(&mut self, ids: &[ItemId], folder: FolderId) -> Result<(), StoreError> {
        self.store.transaction(|store| ids.iter().try_for_each(|id| store.put_in_folder(*id, folder)))?;
        self.refresh_items(ids)
    }

    pub fn remove_from_folder(&mut self, id: ItemId, folder: FolderId) -> Result<(), StoreError> {
        self.store.remove_from_folder(id, folder)?;
        self.refresh_items(&[id])
    }

    pub fn save_condition(
        &mut self,
        id: Option<ConditionId>,
        kind: ConditionKind,
        name: &str,
        rule: Rule,
    ) -> Result<Option<ConditionId>, StoreError> {
        let name = name.trim();
        let rule = rule.cleaned();
        if name.is_empty() || rule.is_empty() {
            return Ok(None);
        }
        let id = self.store.save_condition(id, kind, name, &rule.to_text())?;
        self.reload_conditions()?;
        Ok(Some(id))
    }

    pub fn delete_condition(&mut self, id: ConditionId) -> Result<(), StoreError> {
        self.store.delete_condition(id)?;
        self.reload_conditions()
    }

    fn reload_conditions(&mut self) -> Result<(), StoreError> {
        let stored = self.store.load_conditions()?;
        Arc::make_mut(&mut self.snapshot).conditions = Arc::new(stored.into_iter().filter_map(Condition::restore).collect());
        Ok(())
    }

    pub fn link_booth(
        &mut self,
        id: ItemId,
        page: &StorePage,
        cover: Option<&Picture>,
        small: Option<&Picture>,
    ) -> Result<(), StoreError> {
        self.link_store(id, page, cover, small, LinkedBy::User)?;
        self.refresh_items(&[id])
    }

    pub fn unlink_booth(&mut self, id: ItemId) -> Result<(), StoreError> {
        let unused = self.store.decline_store_source(id, StoreKind::Booth)?;
        self.pictures_changed(&[id], &unused)
    }

    pub(crate) fn link_store(
        &mut self,
        id: ItemId,
        page: &StorePage,
        cover: Option<&Picture>,
        small: Option<&Picture>,
        linked_by: LinkedBy,
    ) -> Result<(), StoreError> {
        let shown = self.item(id).and_then(|item| item.cover_media.as_ref());
        let chosen = shown.is_some_and(|cover| {
            let images = &self.snapshot.catalog.images;
            images.iter().any(|image| image.item_id == id && image.media_hash == *cover && image.origin == ImageOrigin::User)
        });
        let keep_cover = chosen || linked_by == LinkedBy::Auto && shown.is_some();
        let cover = cover.filter(|_| !keep_cover).map(|picture| self.save_picture(picture)).transpose()?;
        let small = small.filter(|_| cover.is_some()).map(|picture| self.save_picture(picture)).transpose()?;
        let replaced = self.store.transaction(|store| {
            store.set_store_source(id, StoreKind::Booth, &page.url, &page.external_id, &page.name, &page.shop, linked_by)?;
            match &cover {
                Some(cover) => store.set_cover(id, cover, small.as_ref(), ImageOrigin::Store),
                None => Ok(Vec::new()),
            }
        })?;
        self.pictures_changed(&[id], &replaced)?;
        self.remember_gallery(id, &page.images)
    }

    pub(super) fn save_picture(&self, picture: &Picture) -> Result<Media, StoreError> {
        let hash = blake3::hash(&picture.bytes).to_hex().to_string();
        let path = media_path(&self.snapshot.media_dir, &hash, &picture.mime);
        write_once(&path, &picture.bytes)?;
        Ok(Media {
            hash,
            mime: picture.mime.clone(),
            width: None,
            height: None,
            bytes: i64::try_from(picture.bytes.len()).unwrap_or(i64::MAX),
        })
    }

    pub fn remove_root(&mut self, root: RootId) -> Result<(), StoreError> {
        let affected = self.items_in_root(root);
        let unused = self.store.remove_root(root)?;
        let roots = self.store.load_roots()?;
        Arc::make_mut(&mut self.snapshot).catalog.roots = roots;
        self.pictures_changed(&affected, &unused)
    }

    pub fn merge_items(&mut self, into: ItemId, from: ItemId) -> Result<(), StoreError> {
        if into == from {
            return Ok(());
        }
        let unused = self.store.merge_items(into, from)?;
        self.pictures_changed(&[into, from], &unused)?;
        self.recognize(&[into])
    }

    pub fn merge_all(&mut self, into: ItemId, others: &[ItemId]) -> Result<(), StoreError> {
        others.iter().try_for_each(|other| self.merge_items(into, *other))
    }

    pub fn split_file(&mut self, id: ItemId, blob: BlobId) -> Result<Option<ItemId>, StoreError> {
        let files = self.item_files(id);
        let Some(file) = files.iter().find(|file| file.blob_id == blob) else {
            return Ok(None);
        };
        let moved: Vec<BlobId> = std::iter::once(blob)
            .chain(files.iter().filter(|copy| copy.extracted_from_blob_id == Some(blob)).map(|copy| copy.blob_id))
            .collect();
        if moved.len() == files.len() {
            return Ok(None);
        }
        let name = shown_name(file).to_owned();
        let version = version_of(&name);
        let split = self.store.transaction(|store| {
            let split = store.create_item(&crate::ingest::names::title_of(&name))?;
            store.move_files(id, split, &moved)?;
            store.set_extracted_from(split, blob, None)?;
            if let Some(value) = version {
                let version = FacetValue { value, target_item_id: None };
                store.replace_facets(&item_node(split), FacetKey::Version, FacetOrigin::Auto, &[version])?;
            }
            Ok(split)
        })?;
        self.refresh_items(&[id, split])?;
        self.recognize(&[id, split])?;
        Ok(Some(split))
    }

    pub fn set_auto_facets(
        &mut self,
        node: &FacetNode,
        key: FacetKey,
        values: &[FacetValue],
    ) -> Result<(), StoreError> {
        self.write_facets(node, key, FacetOrigin::Auto, values)
    }

    pub fn set_user_facets(
        &mut self,
        node: &FacetNode,
        key: FacetKey,
        values: &[FacetValue],
    ) -> Result<(), StoreError> {
        self.write_facets(node, key, FacetOrigin::User, values)
    }

    pub fn add_attribute(&mut self, id: ItemId, key: FacetKey, value: &str) -> Result<(), StoreError> {
        let value = match key {
            FacetKey::Version => value.trim().trim_start_matches(['v', 'V']).trim_start(),
            _ => value.trim(),
        };
        if value.is_empty() {
            return Ok(());
        }
        let node = item_node(id);
        let several = key == FacetKey::Target;
        let mut values: Vec<FacetValue> = self
            .facets(&node, key)
            .into_iter()
            .filter(|facet| several && facet.value.to_lowercase() != value.to_lowercase())
            .map(|facet| FacetValue { value: facet.value, target_item_id: facet.target_item_id })
            .collect();
        values.push(FacetValue { value: value.to_owned(), target_item_id: None });
        self.set_user_facets(&node, key, &values)
    }

    pub fn remove_facet(
        &mut self,
        node: &FacetNode,
        key: FacetKey,
        value: &str,
    ) -> Result<(), StoreError> {
        self.store.remove_facet(node, key, value)?;
        self.refresh_items(&[node.item_id])
    }

    fn write_facets(
        &mut self,
        node: &FacetNode,
        key: FacetKey,
        origin: FacetOrigin,
        values: &[FacetValue],
    ) -> Result<(), StoreError> {
        assert!(
            key.multi_valued() || values.len() <= 1,
            "{key} takes a single value, got {}",
            values.len()
        );
        self.store.replace_facets(node, key, origin, values)?;
        self.refresh_items(&[node.item_id])
    }
}

pub(super) fn write_once(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("part");
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path)
}

fn import_file(store: &mut Store, file: FileInfo) -> Result<ItemId, StoreError> {
    let item = store.create_item(&title_of(&file.name))?;
    store.add_file(&FileImport {
        item_id: item,
        root_id: None,
        rel_path: file.path.replace('\\', "/"),
        file_name: file.name,
        display_name: None,
        size: i64::try_from(file.size).unwrap_or(i64::MAX),
        modified_ms: file.modified_ms,
        crc32: None,
        kind: BlobKind::from(file.kind),
    })?;
    Ok(item)
}

fn title_of(file_name: &str) -> String {
    Path::new(file_name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| file_name.to_owned())
}
