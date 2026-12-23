use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use snowcase_store::{BlobId, FacetKey, ItemFile, ItemId, PackageKey, ScannedPackage};

use super::{Snapshot, record};
use crate::ingest::avatars::{avatars_in, only_certain};
use crate::ingest::project::parse_guid;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackageSummary {
    pub files: usize,
    pub root: Option<String>,
    pub shop: Option<String>,
    pub error: Option<String>,
    pub paths: Vec<String>,
    pub(crate) lower: Vec<String>,
    pub previews: Vec<Option<String>>,
    pub(crate) face: Option<(String, String)>,
    pub(crate) guids: Vec<u128>,
}

const SHOP_SHARE: f64 = 0.6;
const NAMED_AFTER_AVATARS: [&str; 7] = [".zip", ".unitypackage", ".7z", ".rar", ".fbx", ".blend", ".prefab"];

pub(crate) fn shop_of(files: &[&str]) -> Option<String> {
    let mut by_top: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    for path in files {
        let parts: Vec<&str> = path.split('/').collect();
        if let ["Assets", top, product, _, ..] = parts.as_slice() {
            *by_top.entry(top).or_default().entry(product).or_default() += 1;
        }
    }
    let (top, products) = by_top
        .into_iter()
        .max_by(|a, b| a.1.values().sum::<usize>().cmp(&b.1.values().sum()).then_with(|| b.0.cmp(a.0)))?;
    let under_top: usize = products.values().sum();
    let largest = products.values().copied().max().unwrap_or(0);
    let dominant = under_top as f64 >= files.len() as f64 * SHOP_SHARE;
    let one_product = largest as f64 >= under_top as f64 * SHOP_SHARE;
    (dominant && one_product).then(|| top.to_owned())
}

impl PackageSummary {
    pub(crate) fn of(scanned: &ScannedPackage) -> Self {
        match &scanned.result {
            Err(error) => Self {
                error: Some(error.clone()),
                ..Self::default()
            },
            Ok(assets) => {
                let files: Vec<&str> = assets.iter().filter(|asset| asset.is_file).map(|asset| asset.path.as_str()).collect();
                let mut roots: HashMap<String, usize> = HashMap::new();
                for path in &files {
                    let depth = if path.starts_with("Packages/") { 2 } else { 3 };
                    let parts: Vec<&str> = path.split('/').collect();
                    if parts.len() > depth {
                        *roots.entry(parts[..depth].join("/")).or_default() += 1;
                    }
                }
                let face = assets
                    .iter()
                    .filter(|asset| asset.is_file && asset.path.to_lowercase().ends_with(".prefab"))
                    .filter_map(|asset| Some((asset.path.clone(), asset.preview.clone()?)))
                    .min_by_key(|(path, _)| (path.chars().count(), path.clone()));
                Self {
                    guids: assets.iter().filter(|asset| asset.is_file).filter_map(|asset| parse_guid(&asset.guid)).collect(),
                    face,
                    files: files.len(),
                    root: roots
                        .into_iter()
                        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
                        .map(|(root, _)| root),
                    shop: shop_of(&files),
                    error: None,
                    paths: files.iter().map(|path| (*path).to_owned()).collect(),
                    lower: files.iter().map(|path| path.to_lowercase()).collect(),
                    previews: assets.iter().filter(|asset| asset.is_file).map(|asset| asset.preview.clone()).collect(),
                }
            }
        }
    }
}

impl Snapshot {
    pub(crate) fn fingerprint(&self, blob: BlobId) -> Option<&str> {
        self.blob(blob).and_then(|blob| blob.fingerprint.as_deref())
    }

    pub(crate) fn package_key(&self, blob: BlobId, member: &str) -> Option<PackageKey> {
        Some(PackageKey {
            fingerprint: self.fingerprint(blob)?.to_owned(),
            member: member.to_owned(),
        })
    }

    pub fn package_of(&self, file: &ItemFile) -> Option<&PackageSummary> {
        let own = self.package_key(file.blob_id, "").and_then(|key| self.packages.get(&key));
        own.or_else(|| {
            let (archive, member) = (file.extracted_from_blob_id?, file.extracted_from_path.as_deref()?);
            self.packages.get(&self.package_key(archive, member)?)
        })
        .map(Arc::as_ref)
    }

    pub(crate) fn copy_contents(&mut self, from: &PackageKey, to: &PackageKey) {
        if let Some(package) = self.packages.get(from).cloned() {
            Arc::make_mut(&mut self.packages).entry(to.clone()).or_insert(package);
        }
        if let Some(shortcut) = self.shortcuts.get(from).copied() {
            Arc::make_mut(&mut self.shortcuts).entry(to.clone()).or_insert(shortcut);
        }
        if let Some(picture) = self.pictures.get(from).cloned() {
            Arc::make_mut(&mut self.pictures).entry(to.clone()).or_insert(picture);
        }
        let licenses = self.licenses.get(&from.fingerprint).into_iter().flatten();
        if let Some(license) = licenses.filter(|(member, _)| *member == from.member).map(|(_, license)| license.clone()).next() {
            let known = self.licenses.get(&to.fingerprint).is_some_and(|rows| rows.iter().any(|(member, _)| *member == to.member));
            if !known {
                record(Arc::make_mut(&mut self.licenses), to.clone(), license);
            }
        }
    }

    pub(crate) fn home_of<'a>(&self, file: &'a ItemFile) -> (BlobId, Option<&'a str>) {
        file.extracted_from_blob_id
            .filter(|archive| self.item_file(file.item_id, *archive).is_some())
            .zip(file.extracted_from_path.as_deref())
            .map_or((file.blob_id, None), |(archive, member)| (archive, Some(member)))
    }

    pub(crate) fn located_packages(&self, id: ItemId) -> Vec<(BlobId, Option<&str>, &PackageSummary)> {
        self.item_files(id)
            .iter()
            .flat_map(|file| {
                let (blob, member) = self.home_of(file);
                let own = self.package_of(file).map(|summary| (blob, member, summary));
                let inside = self.packages_in(file.blob_id).into_iter().map(|(member, summary)| (file.blob_id, Some(member), summary));
                own.into_iter().chain(inside)
            })
            .collect()
    }

    pub(crate) fn package_roots(&self, id: ItemId) -> HashSet<&str> {
        self.located_packages(id).into_iter().filter_map(|(_, _, summary)| summary.root.as_deref()).collect()
    }

    pub fn merge_candidates(&self, id: ItemId) -> Vec<ItemId> {
        let roots = self.package_roots(id);
        if roots.is_empty() {
            return Vec::new();
        }
        let version = |item: ItemId| self.facts.get(&item).and_then(|facts| facts.attribute(FacetKey::Version));
        let mine = version(id);
        let mut others: Vec<ItemId> = roots
            .iter()
            .filter_map(|root| self.index.roots.get(*root))
            .flatten()
            .copied()
            .filter(|other| *other != id)
            .filter(|other| match (mine, version(*other)) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            })
            .collect();
        others.sort();
        others.dedup();
        others
    }

    pub(crate) fn shop_from_packages(&self, id: ItemId) -> Option<String> {
        let mut shops: HashMap<&str, usize> = HashMap::new();
        for (_, _, summary) in self.located_packages(id) {
            if let Some(shop) = &summary.shop {
                *shops.entry(shop).or_default() += summary.files;
            }
        }
        shops
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
            .map(|(shop, _)| shop.to_owned())
    }

    pub(crate) fn avatars_of(&self, id: ItemId) -> BTreeSet<&'static str> {
        let mut found = BTreeSet::new();
        let named = |name: &str| NAMED_AFTER_AVATARS.iter().any(|extension| name.to_lowercase().ends_with(extension));
        for name in self.item(id).map(|item| &item.title).into_iter().chain(self.download_names(id).iter().filter(|name| named(name))) {
            avatars_in(name, &mut found);
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for path in self.located_packages(id).into_iter().flat_map(|(_, _, summary)| &summary.paths) {
            let (folder, file) = path.rsplit_once('/').unwrap_or_default();
            if seen.insert(folder) {
                avatars_in(folder, &mut found);
            }
            if named(file) {
                avatars_in(file, &mut found);
            }
        }
        only_certain(found)
    }

    pub fn packages_in(&self, blob: BlobId) -> Vec<(&str, &PackageSummary)> {
        self.fingerprint(blob)
            .and_then(|fingerprint| self.index.members.get(fingerprint))
            .into_iter()
            .flatten()
            .map(|(member, summary)| (member.as_str(), summary.as_ref()))
            .collect()
    }
}
