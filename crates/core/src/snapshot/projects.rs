use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use snowcase_formats::FileKind;
use snowcase_store::{BlobId, ItemId, PackageKey, Project, ProjectId};

use super::{PackageSummary, Snapshot};
use crate::ingest::project::ProjectScan;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectUse {
    pub project: ProjectId,
    pub matched: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Uses {
    projects: Vec<(ProjectId, i64)>,
    packages: HashMap<PackageKey, PackageUse>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProjectChecks {
    pub(crate) outdated: HashSet<String>,
    pub(crate) gone: HashSet<String>,
    pub(crate) read: HashSet<BlobId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PackageUse {
    own: usize,
    found: bool,
    projects: Vec<ProjectUse>,
}

fn family_of(summary: &PackageSummary) -> String {
    if let Some(root) = &summary.root {
        return root.clone();
    }
    let mut folders: HashMap<&str, usize> = HashMap::new();
    for path in &summary.paths {
        *folders.entry(path.rsplit_once('/').map_or("", |(folder, _)| folder)).or_default() += 1;
    }
    folders.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0))).map(|(folder, _)| folder.to_owned()).unwrap_or_default()
}

pub(crate) fn find_uses(
    packages: &HashMap<PackageKey, Arc<PackageSummary>>,
    projects: &[Project],
    scans: &HashMap<String, Arc<ProjectScan>>,
    live: &HashSet<&str>,
) -> Uses {
    if projects.is_empty() {
        return Uses::default();
    }
    let mut owners: HashMap<u128, HashSet<&str>> = HashMap::new();
    let packages: Vec<_> = packages.iter().filter(|(key, _)| live.contains(key.fingerprint.as_str())).collect();
    let families: HashMap<&PackageKey, String> = packages.iter().map(|(key, summary)| (*key, family_of(summary))).collect();
    for (key, summary) in &packages {
        for guid in &summary.guids {
            owners.entry(*guid).or_default().insert(&families[key]);
        }
    }
    let own: HashMap<&PackageKey, Vec<u128>> = packages
        .iter()
        .map(|(key, summary)| (*key, summary.guids.iter().copied().filter(|guid| owners[guid].len() == 1).collect()))
        .collect();
    let counted = own.iter().map(|(key, guids)| ((*key).clone(), PackageUse { own: guids.len(), ..PackageUse::default() }));
    let mut uses = Uses { projects: Vec::new(), packages: counted.collect() };
    for project in projects {
        let Some(scan) = scans.get(&project.path) else {
            continue;
        };
        uses.projects.push((project.id, scan.stamp));
        let mut groups: HashMap<&str, Vec<(&PackageKey, BTreeSet<u128>)>> = HashMap::new();
        for (key, guids) in &own {
            let matched: BTreeSet<u128> = guids.iter().copied().filter(|guid| scan.guids.binary_search(guid).is_ok()).collect();
            if !matched.is_empty() {
                groups.entry(&families[*key]).or_default().push((*key, matched));
            }
        }
        for group in groups.values() {
            for (key, matched) in group {
                let total = own[*key].len();
                let outdone = group.iter().any(|(other, more)| {
                    other != key
                        && matched.is_subset(more)
                        && (more.len() > matched.len() || more.len() * total > matched.len() * own[*other].len())
                });
                if let Some(package) = uses.packages.get_mut(*key) {
                    package.found = true;
                    if !outdone {
                        package.projects.push(ProjectUse { project: project.id, matched: matched.len(), total });
                    }
                }
            }
        }
    }
    uses
}

impl Snapshot {
    pub fn projects(&self) -> impl Iterator<Item = &Project> {
        self.projects.iter().filter(|project| !project.hidden)
    }

    pub fn project(&self, id: ProjectId) -> Option<&Project> {
        self.projects().find(|project| project.id == id)
    }

    pub fn project_scan(&self, id: ProjectId) -> Option<&ProjectScan> {
        self.project_scans.get(&self.project(id)?.path).map(Arc::as_ref)
    }

    fn package_keys(&self, id: ItemId) -> HashSet<PackageKey> {
        let mut keys = HashSet::new();
        for file in self.item_files(id) {
            if let (Some(archive), Some(member)) = (file.extracted_from_blob_id, file.extracted_from_path.as_deref()) {
                keys.extend(self.package_key(archive, member));
            }
            if let Some(key) = self.package_key(file.blob_id, "") {
                let members = self.index.members.get(&key.fingerprint).into_iter().flatten();
                keys.extend(members.map(|(member, _)| PackageKey { member: member.clone(), ..key.clone() }));
                keys.insert(key);
            }
        }
        keys.retain(|key| self.packages.get(key).is_some_and(|summary| !summary.guids.is_empty()));
        keys
    }

    pub fn uses(&self, id: ItemId) -> Vec<ProjectUse> {
        let mut found: Vec<ProjectUse> = Vec::new();
        for new in self.package_keys(id).iter().filter_map(|key| self.uses.packages.get(key)).flat_map(|package| &package.projects) {
            match found.iter_mut().find(|known| known.project == new.project) {
                Some(known) if known.matched < new.matched => *known = new.clone(),
                Some(_) => {}
                None => found.push(new.clone()),
            }
        }
        found.sort_by_key(|used| std::cmp::Reverse(used.matched));
        found
    }

    pub fn usage_is_known(&self) -> bool {
        let Some(checks) = &self.project_checks else {
            return false;
        };
        let counted = |project: &Project| {
            let scan = self.project_scans.get(&project.path).filter(|_| !checks.outdated.contains(&project.path));
            scan.is_some_and(|scan| self.uses.projects.contains(&(project.id, scan.stamp)))
        };
        let mut present = self.projects().filter(|project| !checks.gone.contains(&project.path)).peekable();
        present.peek().is_some() && present.all(counted)
    }

    pub fn is_project_gone(&self, project: &Project) -> bool {
        self.project_checks.as_ref().is_some_and(|checks| checks.gone.contains(&project.path))
    }

    pub(super) fn is_unused(&self, id: ItemId) -> bool {
        let holds_packages = |blob: BlobId| {
            let kind = self.blob(blob).map(|blob| FileKind::from(blob.kind));
            matches!(kind, Some(FileKind::UnityPackage | FileKind::Archive))
        };
        let read = |blob: BlobId| self.project_checks.as_ref().is_some_and(|checks| checks.read.contains(&blob));
        if self.item_files(id).iter().any(|file| holds_packages(file.blob_id) && !read(file.blob_id)) {
            return false;
        }
        let keys = self.package_keys(id);
        let counted: Option<Vec<&PackageUse>> = keys.iter().map(|key| self.uses.packages.get(key)).collect();
        counted.is_some_and(|packages| {
            packages.iter().all(|package| !package.found) && packages.iter().any(|package| package.own > 0)
        })
    }

    pub fn project_counts(&self) -> HashMap<ProjectId, usize> {
        let mut counts = HashMap::new();
        for used in self.items().iter().flat_map(|item| self.uses(item.id)) {
            *counts.entry(used.project).or_default() += 1;
        }
        counts
    }
}
