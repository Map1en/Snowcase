use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use snowcase_store::{Cache, ItemId, PackageKey, RootId, Store, StoreError};

use crate::ingest::scan::ArchiveCache;
use crate::ingest::vn3::PARSER_VERSION;
use crate::purchases::Purchases;
use crate::snapshot::{Condition, GalleryPicture, Licenses, PackageSummary, Snapshot, record};

mod backup;
mod cleanup;
mod edit;
mod jobs;
mod lookup;
mod pictures;
mod pages;
mod places;
mod projects;
mod scanning;
mod tidy;
mod undo;

pub use backup::{Export, finish_export};
pub use cleanup::{CheckedCopies, check_copies, remove_empty_folders};
pub use edit::{Picture, StorePage};
pub use pages::KeptPage;
pub use jobs::{Done, Outcome, Task, Work, run};
pub use projects::{ProjectChanges, changed_projects};
pub use places::{FoundAgain, LooseFile, below, check_loose, comparable, find_moved, share_found};
pub use pictures::{NewPicture, folder_size, prepare_picture};
pub use scanning::ScanReport;
pub use tidy::{ItemMove, MoveLog, Moved, TidyPlan};
pub use undo::Edit;

const MEDIA: &str = "media";
const PAGES: &str = "pages";
const THUMBS: &str = "thumbs";
const GALLERY: &str = "gallery";


pub struct Library {
    dir: PathBuf,
    store: Store,
    cache: Cache,
    snapshot: Arc<Snapshot>,
    archives: ArchiveCache,
    repaint: HashSet<PackageKey>,
    moved_roots: HashSet<RootId>,
    steps: Vec<undo::Step>,
    uses_basis: Option<u64>,
}

impl Library {
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        let mut store = Store::open(dir)?;
        let catalog = store.load()?;
        let opened = Cache::open(dir).and_then(|mut cache| {
            let packages = cache.load_packages()?;
            let gallery = cache.load_gallery()?;
            let project_scans = cache.load_projects()?;
            let pictures = cache.load_pictures()?;
            let licenses = cache.load_licenses()?;
            let shortcuts = cache.load_shortcuts()?;
            let lookups = cache.load_lookups()?;
            let purchases = lookup::load_purchases(&mut cache)?;
            Ok((cache, project_scans, packages, gallery, pictures, licenses, shortcuts, lookups, purchases))
        });
        let (cache, project_scans, packages, gallery, pictures, scanned_licenses, shortcuts, lookups, purchases) = match opened {
            Ok(opened) => opened,
            Err(_) => {
                Cache::remove(dir)?;
                (Cache::open(dir)?, Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Purchases::default())
            }
        };
        let mut snapshot = Snapshot::new(catalog);
        snapshot.conditions = Arc::new(store.load_conditions()?.into_iter().filter_map(Condition::restore).collect());
        snapshot.projects = Arc::new(store.load_projects()?);
        snapshot.project_scans =
            Arc::new(project_scans.into_iter().map(projects::restore).map(|scan| (scan.path.clone(), Arc::new(scan))).collect());
        snapshot.media_dir = dir.join(MEDIA);
        snapshot.thumbs_dir = dir.join(THUMBS);
        snapshot.gallery_dir = dir.join(GALLERY);
        snapshot.pages_dir = dir.join(PAGES);
        snapshot.pages = Arc::new(pages::kept_products(&snapshot.pages_dir));
        let mut galleries: HashMap<u64, Vec<GalleryPicture>> = HashMap::new();
        for (page, picture) in gallery {
            galleries.entry(u64::try_from(page).unwrap_or_default()).or_default().push(GalleryPicture {
                url: picture.url,
                file: picture.hash.zip(picture.mime),
                missing: picture.missing,
            });
        }
        snapshot.gallery = Arc::new(galleries);
        snapshot.packages = Arc::new(
            packages
                .iter()
                .map(|scanned| (scanned.key.clone(), Arc::new(PackageSummary::of(scanned))))
                .collect(),
        );
        snapshot.pictures = Arc::new(pictures.into_iter().map(|picture| (picture.key, picture.thumb)).collect());
        let mut licenses = Licenses::new();
        for scanned in scanned_licenses.into_iter().filter(|scanned| scanned.parser == PARSER_VERSION) {
            let license = match &scanned.result {
                Ok(Some(json)) => match serde_json::from_str(json) {
                    Ok(license) => Some(Arc::new(license)),
                    Err(_) => continue,
                },
                _ => None,
            };
            record(&mut licenses, scanned.key, license);
        }
        snapshot.licenses = Arc::new(licenses);
        snapshot.shortcuts = Arc::new(
            shortcuts
                .into_iter()
                .map(|scanned| (scanned.key, scanned.booth_id.and_then(|id| u64::try_from(id).ok())))
                .collect(),
        );
        snapshot.purchases = Arc::new(purchases);
        let lookups = lookups.into_iter().filter_map(lookup::restore);
        let current = lookups.filter(|(id, state)| snapshot.item(*id).is_some_and(|item| state.title.lines().next() == Some(item.title.as_str()))).collect();
        snapshot.lookups = Arc::new(current);
        let mut library = Self {
            dir: dir.to_path_buf(),
            store,
            cache,
            snapshot: Arc::new({
                snapshot.reindex();
                snapshot
            }),
            archives: ArchiveCache::default(),
            repaint: HashSet::new(),
            moved_roots: HashSet::new(),
            steps: Vec::new(),
            uses_basis: None,
        };
        library.recognize_once()?;
        Ok(library)
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.clone()
    }

    fn refresh_items(&mut self, ids: &[ItemId]) -> Result<(), StoreError> {
        if ids.is_empty() {
            return Ok(());
        }
        let rows = self.store.load_items(ids)?;
        Arc::make_mut(&mut self.snapshot).apply_items(ids, rows);
        Ok(())
    }
}

impl Deref for Library {
    type Target = Snapshot;

    fn deref(&self) -> &Snapshot {
        &self.snapshot
    }
}

#[cfg(test)]
mod tests;
