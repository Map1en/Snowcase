use std::collections::HashSet;
use std::path::PathBuf;

use snowcase_store::{ImageOrigin, ItemId, StoreKind};

use super::{Snapshot, media_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalleryPicture {
    pub url: String,
    pub file: Option<(String, String)>,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureSource {
    Kept { hash: String, origin: ImageOrigin },
    Store { url: String, missing: bool },
    Found,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemPicture {
    pub source: PictureSource,
    pub hash: Option<String>,
    pub path: Option<PathBuf>,
    pub cover: bool,
}

impl ItemPicture {
    pub fn url(&self) -> Option<&str> {
        match &self.source {
            PictureSource::Store { url, .. } => Some(url),
            _ => None,
        }
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.hash.is_some() && self.hash == other.hash
            || self.url().is_some() && self.url() == other.url()
            || self.source == PictureSource::Found && other.source == PictureSource::Found
    }
}

impl Snapshot {
    pub fn booth_id(&self, id: ItemId) -> Option<u64> {
        let source = self.catalog.sources.iter().find(|source| source.item_id == id && source.store == StoreKind::Booth)?;
        source.external_id.as_deref()?.parse().ok()
    }

    pub fn gallery_known(&self, id: ItemId) -> bool {
        self.booth_id(id).is_none_or(|page| self.gallery.contains_key(&page))
    }

    pub fn library_dir(&self) -> PathBuf {
        self.dirs.media.parent().map(PathBuf::from).unwrap_or_default()
    }

    pub fn cache_dirs(&self) -> [PathBuf; 2] {
        [self.dirs.thumbs.clone(), self.dirs.gallery.clone()]
    }

    pub fn pictures(&self, id: ItemId) -> Vec<ItemPicture> {
        let cover = self.item(id).and_then(|item| item.cover_media.as_deref());
        let mut images: Vec<_> = self.catalog.images.iter().filter(|image| image.item_id == id).collect();
        images.sort_by_key(|image| image.position);
        let kept: HashSet<&str> = images.iter().map(|image| image.media_hash.as_str()).collect();
        let mut pictures: Vec<ItemPicture> = images
            .iter()
            .map(|image| ItemPicture {
                source: PictureSource::Kept { hash: image.media_hash.clone(), origin: image.origin },
                hash: Some(image.media_hash.clone()),
                path: self.media_file(&image.media_hash),
                cover: cover == Some(&image.media_hash),
            })
            .collect();
        let gallery = self.booth_id(id).and_then(|page| self.gallery.get(&page)).into_iter().flatten();
        for picture in gallery {
            if picture.file.as_ref().is_some_and(|(hash, _)| kept.contains(hash.as_str())) {
                continue;
            }
            pictures.push(ItemPicture {
                source: PictureSource::Store { url: picture.url.clone(), missing: picture.missing },
                hash: picture.file.as_ref().map(|(hash, _)| hash.clone()),
                path: picture.file.as_ref().map(|(hash, mime)| media_path(&self.dirs.gallery, hash, mime)).filter(|path| path.exists()),
                cover: false,
            });
        }
        if let Some(path) = self.found_cover_path(id) {
            pictures.push(ItemPicture { source: PictureSource::Found, hash: None, path: Some(path), cover: false });
        }
        pictures
    }
}
