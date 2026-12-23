use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use snowcase_formats::{picture_mime, shrink_picture};
use snowcase_store::{ImageOrigin, ItemId, Media, PackageKey, StoreError, StoredPicture};

use super::Library;
use super::edit::{Picture, write_once};
use crate::snapshot::{GalleryPicture, media_path};

const COVER_SIDE: u32 = 480;
const STORE_PICTURES: &str = "https://booth.pximg.net/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPicture {
    pub full: Picture,
    pub small: Picture,
}

pub fn prepare_picture(bytes: Vec<u8>) -> Result<NewPicture, String> {
    let mime = picture_mime(&bytes).ok_or("not a picture")?.to_owned();
    let small = Picture { bytes: shrink_picture(&bytes, COVER_SIDE)?, mime: "image/png".to_owned() };
    Ok(NewPicture { full: Picture { bytes, mime }, small })
}

impl Library {
    pub fn add_pictures(&mut self, id: ItemId, pictures: &[NewPicture]) -> Result<(), StoreError> {
        for picture in pictures {
            if self.item(id).is_some_and(|item| item.cover_media.is_none()) {
                self.choose_cover(id, picture, ImageOrigin::User)?;
            } else {
                self.keep_picture(id, &picture.full, ImageOrigin::User)?;
            }
        }
        Ok(())
    }

    pub fn choose_cover(&mut self, id: ItemId, picture: &NewPicture, origin: ImageOrigin) -> Result<(), StoreError> {
        let full = self.save_picture(&picture.full)?;
        let small = self.save_picture(&picture.small)?;
        let replaced = self.store.set_cover(id, &full, Some(&small), origin)?;
        self.pictures_changed(&[id], &replaced)
    }

    pub fn keep_picture(&mut self, id: ItemId, picture: &Picture, origin: ImageOrigin) -> Result<(), StoreError> {
        let media = self.save_picture(picture)?;
        self.store.add_image(id, &media, origin)?;
        self.pictures_changed(&[id], &[])
    }

    pub fn remove_picture(&mut self, id: ItemId, hash: &str) -> Result<(), StoreError> {
        let unused = self.store.remove_image(id, hash)?;
        self.pictures_changed(&[id], &unused)
    }

    pub(super) fn pictures_changed(&mut self, ids: &[ItemId], unused: &[Media]) -> Result<(), StoreError> {
        let media = self.store.load_media()?;
        Arc::make_mut(&mut self.snapshot).catalog.media = media;
        self.refresh_items(ids)?;
        for media in unused {
            if media.hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                std::fs::remove_file(media_path(&self.snapshot.media_dir, &media.hash, &media.mime)).ok();
            }
        }
        Ok(())
    }

    pub fn remember_gallery(&mut self, id: ItemId, urls: &[String]) -> Result<(), StoreError> {
        let Some(page) = self.booth_id(id) else {
            return Ok(());
        };
        let cover = self.snapshot.catalog.images.iter().find(|image| image.item_id == id && image.origin == ImageOrigin::Store);
        let cover = cover.and_then(|image| self.snapshot.catalog.media.iter().find(|media| media.hash == image.media_hash));
        let known = self.snapshot.gallery.get(&page);
        let pictures: Vec<GalleryPicture> = urls
            .iter()
            .filter(|url| url.starts_with(STORE_PICTURES))
            .enumerate()
            .map(|(ix, url)| {
                let mut picture = known
                    .and_then(|known| known.iter().find(|picture| picture.url == *url))
                    .cloned()
                    .unwrap_or_else(|| GalleryPicture { url: url.clone(), file: None, missing: false });
                if ix == 0 && picture.file.is_none() {
                    picture.file = cover.map(|media| (media.hash.clone(), media.mime.clone()));
                }
                picture
            })
            .collect();
        self.save_gallery(page, pictures)
    }

    pub fn gallery_fetched(&mut self, id: ItemId, url: &str, picture: Option<&Picture>) -> Result<(), StoreError> {
        let Some(page) = self.booth_id(id) else {
            return Ok(());
        };
        let Some(mut pictures) = self.snapshot.gallery.get(&page).cloned() else {
            return Ok(());
        };
        let file = match picture {
            Some(picture) => {
                let hash = blake3::hash(&picture.bytes).to_hex().to_string();
                write_once(&media_path(&self.snapshot.gallery_dir, &hash, &picture.mime), &picture.bytes)?;
                Some((hash, picture.mime.clone()))
            }
            None => None,
        };
        for shown in pictures.iter_mut().filter(|shown| shown.url == url) {
            shown.missing = file.is_none();
            shown.file = file.clone();
        }
        self.save_gallery(page, pictures)
    }

    fn save_gallery(&mut self, page: u64, pictures: Vec<GalleryPicture>) -> Result<(), StoreError> {
        let stored: Vec<StoredPicture> = pictures
            .iter()
            .map(|picture| StoredPicture {
                url: picture.url.clone(),
                hash: picture.file.as_ref().map(|(hash, _)| hash.clone()),
                mime: picture.file.as_ref().map(|(_, mime)| mime.clone()),
                missing: picture.missing,
            })
            .collect();
        self.cache.save_gallery(i64::try_from(page).unwrap_or_default(), &stored)?;
        Arc::make_mut(&mut Arc::make_mut(&mut self.snapshot).gallery).insert(page, pictures);
        Ok(())
    }

    pub fn clear_cache(&mut self) -> Result<(), StoreError> {
        for dir in [&self.snapshot.thumbs_dir, &self.snapshot.gallery_dir] {
            if dir.exists() {
                std::fs::remove_dir_all(dir)?;
            }
        }
        self.cache.forget_gallery()?;
        Arc::make_mut(&mut self.snapshot).gallery = Arc::default();
        self.check_thumbs();
        Ok(())
    }

    pub fn check_thumbs(&mut self) {
        let folders = std::fs::read_dir(&self.snapshot.thumbs_dir).into_iter().flatten().flatten();
        let made: HashSet<String> = folders
            .flat_map(|folder| std::fs::read_dir(folder.path()).into_iter().flatten().flatten())
            .filter_map(|file| file.file_name().to_str()?.strip_suffix(".png").map(str::to_owned))
            .collect();
        let lost = |hash: &String| !made.contains(hash);
        self.repaint = self
            .snapshot
            .packages
            .iter()
            .filter(|(_, summary)| summary.previews.iter().flatten().any(lost))
            .map(|(key, _)| key.clone())
            .collect();
        let gone: HashSet<PackageKey> = self
            .snapshot
            .pictures
            .iter()
            .filter(|(_, thumb)| thumb.as_ref().is_some_and(lost))
            .map(|(key, _)| key.clone())
            .collect();
        if !gone.is_empty() {
            let snapshot = Arc::make_mut(&mut self.snapshot);
            Arc::make_mut(&mut snapshot.pictures).retain(|key, _| !gone.contains(key));
            snapshot.reindex();
        }
    }
}

pub fn folder_size(dir: &Path) -> u64 {
    let mut pending = vec![PathBuf::from(dir)];
    let mut size = 0;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(metadata) if metadata.is_dir() => pending.push(entry.path()),
                Ok(metadata) => size += metadata.len(),
                Err(_) => {}
            }
        }
    }
    size
}

#[cfg(test)]
mod tests;
