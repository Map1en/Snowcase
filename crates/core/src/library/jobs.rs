use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use snowcase_formats::{
    FileKind, PackageAsset, QUICK_SPAN, crc32, is_blank_preview, is_junk, list_unitypackage, list_zipped_unitypackage, pdf_text,
    quick_fingerprint, read_zip_member, shrink_picture,
};
use snowcase_store::{
    BlobId, FacetKey, FacetOrigin, FacetValue, ItemId, LocationState, PackageKey, ScannedLicense, ScannedPackage, ScannedPicture, ScannedShortcut,
    StoreError,
};

use snowcase_booth::shortcut_item_id;
use unicode_normalization::UnicodeNormalization;

use super::Library;
use super::edit::write_once;
use crate::ingest::avatars::AVATAR_RULES;
use crate::ingest::vn3::{PARSER_VERSION, Vn3License, parse_vn3};
use crate::disk::natural_cmp;
use crate::snapshot::{PackageSummary, item_node, record, thumb_path};

const LICENSE_LIMIT: u64 = 4 * 1024 * 1024;
const SHORTCUT_LIMIT: u64 = 64 * 1024;
const PICTURE_LIMIT: u64 = 64 * 1024 * 1024;
const PICTURE_SIDE: u32 = 480;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    Fingerprint,
    Crc { expected: u32 },
    Package { member: Option<String>, bytes: u64, fingerprint: String, thumbs: PathBuf },
    License { member: Option<String>, bytes: u64, fingerprint: String },
    Shortcut { member: Option<String>, bytes: u64, fingerprint: String },
    Picture { member: Option<String>, bytes: u64, fingerprint: String, thumbs: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub blob_id: BlobId,
    pub path: PathBuf,
    pub size: u64,
    pub task: Task,
}

impl Work {
    pub fn bytes(&self) -> u64 {
        match self.task {
            Task::Fingerprint => self.size.min(2 * QUICK_SPAN),
            Task::Crc { .. } => self.size,
            Task::Package { bytes, .. }
            | Task::License { bytes, .. }
            | Task::Shortcut { bytes, .. }
            | Task::Picture { bytes, .. } => bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    Fingerprint(String),
    Crc(u32),
    Package(Result<Vec<PackageAsset>, String>),
    License(Result<Option<Vn3License>, String>),
    Shortcut(Option<u64>),
    Picture(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub work: Work,
    pub result: Result<Done, String>,
}

pub fn run(work: Work) -> Outcome {
    let result = File::open(&work.path)
        .and_then(|file| match &work.task {
            Task::Fingerprint => quick_fingerprint(file, work.size).map(Done::Fingerprint),
            Task::Crc { .. } => crc32(BufReader::new(file)).map(Done::Crc),
            Task::Package { member, thumbs, .. } => {
                let reader = BufReader::new(file);
                let mut unsaved = None;
                let keep = |bytes: &[u8]| match is_blank_preview(bytes) {
                    true => None,
                    false => save_preview(thumbs, bytes).map_err(|error| unsaved = Some(error)).ok(),
                };
                let assets = match member {
                    None => list_unitypackage(reader, keep),
                    Some(member) => list_zipped_unitypackage(reader, member, keep),
                };
                match unsaved {
                    Some(error) => Err(error),
                    None => Ok(Done::Package(assets.map_err(|error| error.to_string()))),
                }
            }
            Task::License { member, .. } => {
                let text = read_limited(file, member.as_deref(), LICENSE_LIMIT).map_err(|error| error.to_string()).and_then(|bytes| pdf_text(&bytes));
                Ok(Done::License(text.map(|text| parse_vn3(&text))))
            }
            Task::Picture { member, thumbs, .. } => {
                let bytes = read_limited(file, member.as_deref(), PICTURE_LIMIT).map_err(|error| error.to_string());
                match bytes.and_then(|bytes| shrink_picture(&bytes, PICTURE_SIDE)) {
                    Ok(small) => save_preview(thumbs, &small).map(|hash| Done::Picture(Some(hash))),
                    Err(_) => Ok(Done::Picture(None)),
                }
            }
            Task::Shortcut { member, .. } => {
                let bytes = read_limited(file, member.as_deref(), SHORTCUT_LIMIT).ok();
                Ok(Done::Shortcut(bytes.and_then(|bytes| shortcut_item_id(&String::from_utf8_lossy(&bytes)))))
            }
        })
        .map_err(|error| error.to_string());
    Outcome { work, result }
}

fn is_promotion(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).nfkc().collect::<String>().to_lowercase();
    let Some((stem, "jpg" | "jpeg" | "png" | "webp")) = name.rsplit_once('.') else {
        return false;
    };
    !is_junk(path) && ["サムネ", "samune", "thumbnail", "商品画像", "宣伝"].iter().any(|word| stem.contains(word))
}

fn save_preview(thumbs: &Path, bytes: &[u8]) -> std::io::Result<String> {
    let hash = blake3::hash(bytes).to_hex().to_string();
    write_once(&thumb_path(thumbs, &hash), bytes)?;
    Ok(hash)
}

fn read_limited(file: File, member: Option<&str>, limit: u64) -> std::io::Result<Vec<u8>> {
    let reader = BufReader::new(file);
    if let Some(member) = member {
        return read_zip_member(reader, member, limit);
    }
    let mut bytes = Vec::new();
    reader.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl Library {
    pub(super) fn present_paths(&self) -> HashMap<BlobId, PathBuf> {
        let mut present: HashMap<BlobId, PathBuf> = HashMap::new();
        for location in &self.snapshot.catalog.locations {
            if location.state == LocationState::Present {
                present
                    .entry(location.blob_id)
                    .or_insert_with(|| PathBuf::from(self.location_path(location)));
            }
        }
        present
    }

    pub fn pending_files(&self) -> Vec<Work> {
        let catalog = &self.snapshot.catalog;
        let present = self.present_paths();
        let mut expected: HashMap<BlobId, u32> = HashMap::new();
        for file in &catalog.files {
            let (Some(archive), Some(member)) = (file.extracted_from_blob_id, &file.extracted_from_path) else {
                continue;
            };
            let crc = present
                .get(&archive)
                .and_then(|path| self.archives.get(&path.to_string_lossy()))
                .and_then(|entries| entries.iter().find(|entry| &entry.path == member))
                .and_then(|entry| entry.crc32);
            if let Some(crc) = crc {
                expected.insert(file.blob_id, crc);
            }
        }
        let mut work = Vec::new();
        for blob in &catalog.blobs {
            let Some(path) = present.get(&blob.id) else {
                continue;
            };
            let size = u64::try_from(blob.size).unwrap_or(0);
            if blob.fingerprint.is_none() {
                work.push(Work {
                    blob_id: blob.id,
                    path: path.clone(),
                    size,
                    task: Task::Fingerprint,
                });
            }
            if blob.crc32.is_none()
                && let Some(&crc) = expected.get(&blob.id)
            {
                work.push(Work {
                    blob_id: blob.id,
                    path: path.clone(),
                    size,
                    task: Task::Crc { expected: crc },
                });
            }
        }
        work.sort_by(|a, b| a.path.cmp(&b.path));
        work
    }

    pub fn pending_contents(&self) -> Vec<Work> {
        let catalog = &self.snapshot.catalog;
        let present = self.present_paths();
        let scanned = |blob: BlobId, member: &str| {
            self.package_key(blob, member)
                .is_some_and(|key| self.packages.contains_key(&key) && !self.repaint.contains(&key))
        };
        let mut unpacked: HashMap<BlobId, HashSet<&str>> = HashMap::new();
        for file in &catalog.files {
            if let (Some(archive), Some(member)) = (file.extracted_from_blob_id, &file.extracted_from_path) {
                unpacked.entry(archive).or_default().insert(member);
            }
        }
        let mut work = Vec::new();
        for blob in &catalog.blobs {
            let (Some(path), Some(fingerprint)) = (present.get(&blob.id), &blob.fingerprint) else {
                continue;
            };
            let size = u64::try_from(blob.size).unwrap_or(0);
            let mut push = |task: Task| {
                work.push(Work {
                    blob_id: blob.id,
                    path: path.clone(),
                    size,
                    task,
                });
            };
            let package = |member: Option<String>, bytes: u64| Task::Package {
                member,
                bytes,
                fingerprint: fingerprint.clone(),
                thumbs: self.thumbs_dir.clone(),
            };
            let license = |member: Option<String>, bytes: u64| Task::License {
                member,
                bytes,
                fingerprint: fingerprint.clone(),
            };
            let shortcut = |member: Option<String>, bytes: u64| Task::Shortcut {
                member,
                bytes,
                fingerprint: fingerprint.clone(),
            };
            let small = |path: &str, bytes: u64, extension: &str, limit: u64| {
                bytes <= limit && path.to_lowercase().ends_with(extension) && !is_junk(path)
            };
            let picture = |member: Option<String>, bytes: u64| Task::Picture {
                member,
                bytes,
                fingerprint: fingerprint.clone(),
                thumbs: self.thumbs_dir.clone(),
            };
            let picture_scanned = |member: &str| {
                self.package_key(blob.id, member).is_some_and(|key| self.pictures.contains_key(&key))
            };
            let is_shortcut = |path: &str, bytes: u64| small(path, bytes, ".url", SHORTCUT_LIMIT);
            let is_license = |path: &str, bytes: u64| small(path, bytes, ".pdf", LICENSE_LIMIT);
            let shortcut_scanned = |member: &str| {
                self.package_key(blob.id, member).is_some_and(|key| self.shortcuts.contains_key(&key))
            };
            if FileKind::from(blob.kind) == FileKind::UnityPackage {
                let copy_of = catalog
                    .files
                    .iter()
                    .find(|file| file.blob_id == blob.id && file.extracted_from_blob_id.is_some())
                    .and_then(|file| Some((file.extracted_from_blob_id?, file.extracted_from_path.as_deref()?)));
                let known = scanned(blob.id, "") || copy_of.is_some_and(|(archive, member)| scanned(archive, member));
                if !known {
                    push(package(None, size));
                }
            }
            let path_text = path.to_string_lossy();
            if is_license(&path_text, size) && !self.license_scanned(blob.id, "") {
                push(license(None, size));
            }
            if is_shortcut(&path_text, size) && !shortcut_scanned("") {
                push(shortcut(None, size));
            }
            if is_promotion(&path_text) && size <= PICTURE_LIMIT && !picture_scanned("") {
                push(picture(None, size));
            }
            if path_text.to_lowercase().ends_with(".zip")
                && let Some(entries) = self.archives.get(&path_text)
            {
                let promoted = entries
                    .iter()
                    .filter(|entry| is_promotion(&entry.path) && entry.size <= PICTURE_LIMIT)
                    .min_by(|a, b| {
                        let depth = |path: &str| path.matches('/').count();
                        depth(&a.path).cmp(&depth(&b.path)).then_with(|| natural_cmp(&a.path, &b.path))
                    });
                if let Some(entry) = promoted.filter(|entry| !picture_scanned(&entry.path)) {
                    push(picture(Some(entry.path.clone()), entry.size));
                }
                for entry in entries {
                    let is_package = entry.path.to_lowercase().ends_with(".unitypackage") && !is_junk(&entry.path);
                    let covered = unpacked.get(&blob.id).is_some_and(|members| members.contains(entry.path.as_str()));
                    if covered {
                        continue;
                    }
                    if is_package && !scanned(blob.id, &entry.path) {
                        push(package(Some(entry.path.clone()), entry.size));
                    }
                    if is_license(&entry.path, entry.size) && !self.license_scanned(blob.id, &entry.path) {
                        push(license(Some(entry.path.clone()), entry.size));
                    }
                    if is_shortcut(&entry.path, entry.size) && !shortcut_scanned(&entry.path) {
                        push(shortcut(Some(entry.path.clone()), entry.size));
                    }
                }
            }
        }
        work.sort_by(|a, b| a.path.cmp(&b.path));
        work
    }

    pub fn apply_work(&mut self, outcomes: &[Outcome]) -> Result<(), StoreError> {
        let catalog = &self.snapshot.catalog;
        let mut owners: HashMap<BlobId, Vec<(ItemId, bool)>> = HashMap::new();
        for file in &catalog.files {
            owners
                .entry(file.blob_id)
                .or_default()
                .push((file.item_id, file.extracted_from_blob_id.is_some()));
        }
        let mut touched = HashSet::new();
        let mut packages = Vec::new();
        let mut licenses = Vec::new();
        let mut shortcuts = Vec::new();
        let mut pictures = Vec::new();
        self.store.transaction(|store| {
            for outcome in outcomes {
                let blob_id = outcome.work.blob_id;
                match (&outcome.result, &outcome.work.task) {
                    (Ok(Done::Fingerprint(fingerprint)), _) => store.set_fingerprint(blob_id, fingerprint)?,
                    (Ok(Done::Package(assets)), Task::Package { member, fingerprint, .. }) => {
                        packages.push(ScannedPackage {
                            key: PackageKey {
                                fingerprint: fingerprint.clone(),
                                member: member.clone().unwrap_or_default(),
                            },
                            result: assets.clone(),
                        });
                    }
                    (Ok(Done::License(result)), Task::License { member, fingerprint, .. }) => {
                        let key = PackageKey {
                            fingerprint: fingerprint.clone(),
                            member: member.clone().unwrap_or_default(),
                        };
                        licenses.push((key, result.clone()));
                    }
                    (Ok(Done::Picture(thumb)), Task::Picture { member, fingerprint, .. }) => {
                        pictures.push(ScannedPicture {
                            key: PackageKey {
                                fingerprint: fingerprint.clone(),
                                member: member.clone().unwrap_or_default(),
                            },
                            thumb: thumb.clone(),
                        });
                    }
                    (Ok(Done::Shortcut(booth_id)), Task::Shortcut { member, fingerprint, .. }) => {
                        shortcuts.push(ScannedShortcut {
                            key: PackageKey {
                                fingerprint: fingerprint.clone(),
                                member: member.clone().unwrap_or_default(),
                            },
                            booth_id: booth_id.and_then(|id| i64::try_from(id).ok()),
                        });
                    }
                    (Ok(Done::Crc(crc)), Task::Crc { expected }) => {
                        store.set_crc32(blob_id, *crc)?;
                        if crc != expected {
                            for (item, extracted) in owners.get(&blob_id).into_iter().flatten() {
                                if *extracted {
                                    store.set_extracted_from(*item, blob_id, None)?;
                                }
                            }
                        }
                    }
                    _ => continue,
                }
                for (item, _) in owners.get(&blob_id).into_iter().flatten() {
                    touched.insert(*item);
                }
            }
            Ok(())
        })?;
        self.cache.save_packages(&packages)?;
        let lost = |hash: &String| !self.snapshot.preview_path(hash).exists();
        pictures.retain(|picture| !picture.thumb.as_ref().is_some_and(lost));
        for scanned in &packages {
            if scanned.result.iter().flatten().filter_map(|asset| asset.preview.as_ref()).any(lost) {
                self.repaint.insert(scanned.key.clone());
            } else {
                self.repaint.remove(&scanned.key);
            }
        }
        let scanned: Vec<ScannedLicense> = licenses
            .iter()
            .map(|(key, result)| ScannedLicense {
                key: key.clone(),
                parser: PARSER_VERSION,
                result: result
                    .as_ref()
                    .map(|license| license.as_ref().and_then(|license| serde_json::to_string(license).ok()))
                    .map_err(Clone::clone),
            })
            .collect();
        self.cache.save_licenses(&scanned)?;
        self.cache.save_shortcuts(&shortcuts)?;
        self.cache.save_pictures(&pictures)?;
        let snapshot = Arc::make_mut(&mut self.snapshot);
        if !shortcuts.is_empty() {
            let known = Arc::make_mut(&mut snapshot.shortcuts);
            for scanned in shortcuts {
                known.insert(scanned.key, scanned.booth_id.and_then(|id| u64::try_from(id).ok()));
            }
        }
        let known = Arc::make_mut(&mut snapshot.pictures);
        known.extend(pictures.into_iter().map(|picture| (picture.key, picture.thumb)));
        let known = Arc::make_mut(&mut snapshot.licenses);
        for (key, result) in licenses {
            record(known, key, result.ok().flatten().map(Arc::new));
        }
        let summaries = Arc::make_mut(&mut snapshot.packages);
        for scanned in &packages {
            summaries.insert(scanned.key.clone(), Arc::new(PackageSummary::of(scanned)));
        }
        let mut touched: Vec<ItemId> = touched.into_iter().collect();
        touched.sort();
        self.refresh_items(&touched)?;
        self.recognize(&touched)
    }

    pub(super) fn recognize(&mut self, touched: &[ItemId]) -> Result<(), StoreError> {
        let mut known: HashMap<(ItemId, FacetKey), BTreeSet<&str>> = HashMap::new();
        let mut decided: HashSet<(ItemId, FacetKey, &str)> = HashSet::new();
        for facet in self.snapshot.catalog.facets.iter().filter(|facet| facet.blob_id.is_none() && facet.inner_path.is_none()) {
            match facet.origin {
                FacetOrigin::Auto => _ = known.entry((facet.item_id, facet.key)).or_default().insert(&facet.value),
                FacetOrigin::User => _ = decided.insert((facet.item_id, facet.key, &facet.value)),
            }
        }
        let mut changed: Vec<(ItemId, FacetKey, Vec<FacetValue>)> = Vec::new();
        for id in touched.iter().copied().filter(|id| self.item(*id).is_some()) {
            let shop = (!self.located_packages(id).is_empty()).then(|| self.shop_from_packages(id));
            let shop = shop.as_ref().map(|shop| shop.as_deref().into_iter().collect::<BTreeSet<&str>>());
            for (key, mut values) in shop.map(|shop| (FacetKey::Shop, shop)).into_iter().chain([(FacetKey::Target, self.avatars_of(id))]) {
                values.retain(|value| !decided.contains(&(id, key, *value)));
                if known.get(&(id, key)).map_or(!values.is_empty(), |known| *known != values) {
                    let values = values.into_iter().map(|value| FacetValue { value: value.to_owned(), target_item_id: None });
                    changed.push((id, key, values.collect()));
                }
            }
        }
        self.store.transaction(|store| {
            for (id, key, values) in &changed {
                store.replace_facets(&item_node(*id), *key, FacetOrigin::Auto, values)?;
            }
            Ok(())
        })?;
        let mut items: Vec<ItemId> = changed.into_iter().map(|(id, ..)| id).collect();
        items.dedup();
        self.refresh_items(&items)
    }

    pub(super) fn recognize_all(&mut self) -> Result<(), StoreError> {
        let all: Vec<ItemId> = self.items().iter().map(|item| item.id).collect();
        self.recognize(&all)
    }

    pub(super) fn recognize_once(&mut self) -> Result<(), StoreError> {
        if self.store.avatar_rules()? != AVATAR_RULES {
            self.recognize_all()?;
            self.store.set_avatar_rules(AVATAR_RULES)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
