use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use snowcase_store::{Cache, ItemId, PackageKey, RootId, Store, StoreError};

use crate::ingest::scan::ArchiveCache;
use crate::ingest::vn3::PARSER_VERSION;
use crate::purchases::Purchases;
use crate::snapshot::{Contents, Data, Dirs, GalleryPicture, Snapshot};

mod backup;
mod cleanup;
mod edit;
mod importing;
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
pub use cleanup::{Cleaned, clean_copies};
pub use edit::{Picture, StorePage};
pub use importing::{ImportPlan, ReadImport, plan_import};
pub use pages::KeptPage;
pub use jobs::{Done, Outcome, Task, Work, run};
pub use projects::{ProjectChanges, changed_projects};
pub use places::{FoundAgain, LooseFile, check_loose, comparable, find_moved, share_found};
pub use pictures::{NewPicture, folder_size, prepare_picture};
pub use scanning::{ReadRoots, ScanPlan, ScanReport, changed_root};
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
        let mut galleries: HashMap<u64, Vec<GalleryPicture>> = HashMap::new();
        for (page, picture) in gallery {
            galleries.entry(u64::try_from(page).unwrap_or_default()).or_default().push(GalleryPicture {
                url: picture.url,
                file: picture.hash.zip(picture.mime),
                missing: picture.missing,
            });
        }
        let readable = scanned_licenses.into_iter().filter(|scanned| scanned.parser == PARSER_VERSION);
        let licenses = readable.filter_map(|scanned| match &scanned.result {
            Ok(Some(json)) => Some((scanned.key, Some(Arc::new(serde_json::from_str(json).ok()?)))),
            _ => Some((scanned.key, None)),
        });
        let contents = Contents::of(&packages, pictures, licenses.collect(), shortcuts);
        let dirs = Dirs { media: dir.join(MEDIA), thumbs: dir.join(THUMBS), gallery: dir.join(GALLERY), pages: dir.join(PAGES) };
        let data = Data {
            catalog,
            conditions: Arc::new(edit::load_conditions(&mut store)?),
            projects: Arc::new(store.load_projects()?),
            project_scans: Arc::new(project_scans.into_iter().map(projects::restore).map(|scan| (scan.path.clone(), Arc::new(scan))).collect()),
            pages: Arc::new(pages::kept_products(&dirs.pages)),
            gallery: Arc::new(galleries),
            purchases: Arc::new(purchases),
            dirs,
            ..Data::default()
        };
        let mut snapshot = Snapshot::new(data, contents);
        for (id, state) in lookups.into_iter().filter_map(lookup::restore) {
            if snapshot.item(id).is_some_and(|item| state.title.lines().next() == Some(item.title.as_str())) {
                snapshot.save_lookup(id, state);
            }
        }
        let mut library = Self {
            dir: dir.to_path_buf(),
            store,
            cache,
            snapshot: Arc::new(snapshot),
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

    fn shown(&mut self) -> &mut Snapshot {
        Arc::make_mut(&mut self.snapshot)
    }

    fn refresh_items(&mut self, ids: &[ItemId]) -> Result<(), StoreError> {
        if ids.is_empty() {
            return Ok(());
        }
        let rows = self.store.load_items(ids)?;
        self.shown().apply_items(ids, rows);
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
