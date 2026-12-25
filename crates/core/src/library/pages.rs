use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use snowcase_booth::{ListedPage, Listing};
use snowcase_store::{ItemId, StoreError, StoreKind};

use super::edit::write_once;
use super::{Library, PAGES, Picture, StorePage};
use crate::lookup::PageRead;
use crate::snapshot::Snapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptPage {
    pub kept_at: i64,
    pub page: ListedPage,
}

pub(super) fn is_page_name(name: &str) -> bool {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let parts = name.strip_prefix(PAGES).and_then(|rest| rest.strip_prefix('/')?.strip_suffix(".json")?.split_once('/'));
    parts.is_some_and(|(product, kept_at)| is_number(product) && is_number(kept_at))
}

pub(super) fn is_page(bytes: &[u8]) -> bool {
    serde_json::from_slice::<ListedPage>(bytes).is_ok()
}

pub(super) fn kept_products(folder: &Path) -> HashSet<u64> {
    let folders = std::fs::read_dir(folder).into_iter().flatten().flatten();
    folders.filter_map(|folder| folder.file_name().to_str()?.parse().ok()).collect()
}

impl Snapshot {
    fn page_folder(&self, product: u64) -> PathBuf {
        self.dirs.pages.join(product.to_string())
    }

    pub fn has_page(&self, product: u64) -> bool {
        self.pages.contains(&product)
    }

    pub fn products_without_page(&self) -> Vec<u64> {
        let mut seen = HashSet::new();
        let linked = self.catalog.sources.iter().filter(|source| source.store == StoreKind::Booth);
        let products = linked.filter_map(|source| source.external_id.as_ref()?.parse().ok());
        products.filter(|product| !self.has_page(*product) && seen.insert(*product)).collect()
    }

    pub fn kept_pages(&self, product: u64) -> Vec<KeptPage> {
        let files = std::fs::read_dir(self.page_folder(product)).into_iter().flatten().flatten();
        let mut pages: Vec<KeptPage> = files
            .filter_map(|file| {
                let kept_at = file.file_name().to_str()?.strip_suffix(".json")?.parse().ok()?;
                Some(KeptPage { kept_at, page: serde_json::from_slice(&std::fs::read(file.path()).ok()?).ok()? })
            })
            .collect();
        pages.sort_by_key(|page| std::cmp::Reverse(page.kept_at));
        pages
    }
}

impl Library {
    pub fn keep_page(&mut self, page: &ListedPage) -> Result<bool, StoreError> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        self.keep_page_at(page, i64::try_from(now).unwrap_or(i64::MAX))
    }

    fn keep_page_at(&mut self, page: &ListedPage, now_ms: i64) -> Result<bool, StoreError> {
        let latest = self.kept_pages(page.id).into_iter().next();
        let changed = latest.is_none_or(|latest| latest.page != *page);
        if changed {
            let bytes = serde_json::to_vec_pretty(page).map_err(std::io::Error::other)?;
            let folder = self.snapshot.page_folder(page.id);
            if let Err(error) = write_once(&folder.join(format!("{now_ms}.json")), &bytes) {
                if !self.has_page(page.id) {
                    std::fs::remove_dir_all(folder).ok();
                }
                return Err(error.into());
            }
        }
        self.note_page(page.id);
        Ok(changed)
    }

    pub fn link_listing(&mut self, id: ItemId, listing: &Listing, cover: Option<&Picture>, small: Option<&Picture>) -> Result<(), StoreError> {
        self.keep_page(&listing.page).ok();
        self.link_booth(id, &StorePage::new(&listing.item, &listing.images), cover, small)
    }

    pub fn remember_listing(&mut self, id: ItemId, listing: &Listing) -> Result<(), StoreError> {
        self.keep_page(&listing.page).ok();
        self.remember_gallery(id, &listing.images)
    }

    pub fn apply_page_read(&mut self, product: u64, read: &PageRead) -> Result<(), StoreError> {
        match read {
            PageRead::Listed(listing) => self.keep_page(&listing.page).map(|_| ()),
            PageRead::Gone => self.note_missing_page(product),
            PageRead::Unread | PageRead::Halted(..) => Ok(()),
        }
    }

    fn note_missing_page(&mut self, product: u64) -> Result<(), StoreError> {
        std::fs::create_dir_all(self.snapshot.page_folder(product))?;
        self.note_page(product);
        Ok(())
    }

    fn note_page(&mut self, product: u64) {
        if !self.has_page(product) {
            self.shown().note_page(product);
        }
    }
}

#[cfg(test)]
mod tests;
