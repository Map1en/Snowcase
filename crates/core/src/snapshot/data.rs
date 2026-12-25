use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use snowcase_store::{Catalog, ItemId, PackageKey, Project, ScannedPackage, ScannedPicture, ScannedShortcut};

use super::licenses::{Licenses, record};
use super::projects::{ProjectChecks, Uses};
use super::{Condition, GalleryPicture, ItemFacts, PackageSummary};
use crate::ingest::project::ProjectScan;
use crate::ingest::vn3::Vn3License;
use crate::library::Edit;
use crate::lookup::LookupState;
use crate::purchases::Purchases;

#[derive(Clone, Default)]
pub struct Data {
    pub(crate) catalog: Catalog,
    pub(crate) facts: HashMap<ItemId, ItemFacts>,
    pub(crate) packages: Arc<HashMap<PackageKey, Arc<PackageSummary>>>,
    pub(crate) pictures: Arc<HashMap<PackageKey, Option<String>>>,
    pub(crate) licenses: Arc<Licenses>,
    pub(crate) lookups: Arc<HashMap<ItemId, LookupState>>,
    pub(crate) shortcuts: Arc<HashMap<PackageKey, Option<u64>>>,
    pub(crate) purchases: Arc<Purchases>,
    pub(crate) conditions: Arc<Vec<Condition>>,
    pub(crate) dirs: Dirs,
    pub(crate) pages: Arc<HashSet<u64>>,
    pub(crate) gallery: Arc<HashMap<u64, Vec<GalleryPicture>>>,
    pub(crate) last_edit: Option<Edit>,
    pub(crate) projects: Arc<Vec<Project>>,
    pub(crate) project_scans: Arc<HashMap<String, Arc<ProjectScan>>>,
    pub(crate) uses: Arc<Uses>,
    pub(crate) project_checks: Option<Arc<ProjectChecks>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Dirs {
    pub(crate) media: PathBuf,
    pub(crate) thumbs: PathBuf,
    pub(crate) gallery: PathBuf,
    pub(crate) pages: PathBuf,
}

pub(crate) struct Contents {
    packages: Vec<(PackageKey, PackageSummary)>,
    pictures: Vec<(PackageKey, Option<String>)>,
    licenses: Vec<(PackageKey, Option<Arc<Vn3License>>)>,
    shortcuts: Vec<(PackageKey, Option<u64>)>,
}

impl Contents {
    pub(crate) fn of(
        packages: &[ScannedPackage],
        pictures: Vec<ScannedPicture>,
        licenses: Vec<(PackageKey, Option<Arc<Vn3License>>)>,
        shortcuts: Vec<ScannedShortcut>,
    ) -> Self {
        Self {
            packages: packages.iter().map(|scanned| (scanned.key.clone(), PackageSummary::of(scanned))).collect(),
            pictures: pictures.into_iter().map(|picture| (picture.key, picture.thumb)).collect(),
            licenses,
            shortcuts: shortcuts.into_iter().map(|scanned| (scanned.key, scanned.booth_id.and_then(|id| u64::try_from(id).ok()))).collect(),
        }
    }
}

impl Data {
    pub(super) fn absorb(&mut self, contents: Contents) {
        let Contents { packages, pictures, licenses, shortcuts } = contents;
        if !packages.is_empty() {
            Arc::make_mut(&mut self.packages).extend(packages.into_iter().map(|(key, summary)| (key, Arc::new(summary))));
        }
        if !pictures.is_empty() {
            Arc::make_mut(&mut self.pictures).extend(pictures);
        }
        if !licenses.is_empty() {
            let known = Arc::make_mut(&mut self.licenses);
            licenses.into_iter().for_each(|(key, license)| record(known, key, license));
        }
        if !shortcuts.is_empty() {
            Arc::make_mut(&mut self.shortcuts).extend(shortcuts);
        }
    }

    pub(super) fn copy(&mut self, from: &PackageKey, to: &PackageKey) {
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
}
