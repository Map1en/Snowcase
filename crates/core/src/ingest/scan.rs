use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use snowcase_formats::{ArchiveEntry, ArchiveError, FileKind, guess_kind, is_junk, list_7z, list_rar, list_zip};

use super::group::{self, Plan};
use super::names::CodePage;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FoundFile {
    pub rel_path: String,
    pub size: u64,
    pub modified_ms: i64,
    pub kind: FileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkError {
    pub rel_path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Walk {
    pub files: Vec<FoundFile>,
    pub unity_projects: Vec<String>,
    pub errors: Vec<WalkError>,
}

impl Walk {
    pub(crate) fn unread(&self, path: &str) -> bool {
        self.errors.iter().any(|error| {
            let rest = path.strip_prefix(error.rel_path.as_str());
            error.rel_path.is_empty() || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }
}

pub(crate) fn readable(root: &Path) -> bool {
    fs::read_dir(root).is_ok()
}

pub(crate) fn walk(root: &Path) -> Walk {
    let mut walk = Walk::default();
    if is_unity_project(root) {
        walk.unity_projects.push(String::new());
        return walk;
    }
    let mut pending = vec![String::new()];
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(root.join(&dir)) {
            Ok(entries) => entries,
            Err(error) => {
                walk.errors.push(WalkError {
                    rel_path: dir,
                    message: error.to_string(),
                });
                continue;
            }
        };
        let mut children = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    walk.errors.push(WalkError {
                        rel_path: dir.clone(),
                        message: error.to_string(),
                    });
                    continue;
                }
            };
            let name = match entry.file_name().into_string() {
                Ok(name) => name,
                Err(raw) => {
                    walk.errors.push(WalkError {
                        rel_path: join(&dir, &raw.to_string_lossy()),
                        message: "the name is not valid UTF-8".into(),
                    });
                    continue;
                }
            };
            children.push((name, entry));
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));
        let mut subdirs = Vec::new();
        for (name, entry) in children {
            let rel_path = join(&dir, &name);
            if is_junk(&name) {
                continue;
            }
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    walk.errors.push(WalkError {
                        rel_path,
                        message: error.to_string(),
                    });
                    continue;
                }
            };
            if metadata.is_dir() && is_system_folder(&name) {
                continue;
            }
            if metadata.is_dir() {
                if is_unity_project(&entry.path()) {
                    walk.unity_projects.push(rel_path);
                } else {
                    subdirs.push(rel_path);
                }
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let extension = Path::new(&name).extension().and_then(|ext| ext.to_str());
            walk.files.push(FoundFile {
                rel_path,
                size: metadata.len(),
                modified_ms: metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)),
                kind: guess_kind(extension),
            });
        }
        pending.extend(subdirs.into_iter().rev());
    }
    walk
}

pub(crate) fn is_system_folder(name: &str) -> bool {
    ["$recycle.bin", "system volume information"].contains(&name.to_lowercase().as_str())
}

pub(crate) fn is_unity_project(dir: &Path) -> bool {
    dir.join("Assets").is_dir() && dir.join("ProjectSettings").join("ProjectVersion.txt").is_file()
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ArchiveCache(HashMap<String, (u64, i64, Option<Vec<ArchiveEntry>>)>);

impl ArchiveCache {
    pub(crate) fn get(&self, path: &str) -> Option<&[ArchiveEntry]> {
        self.0.get(path).and_then(|(_, _, entries)| entries.as_deref())
    }

    pub(crate) fn absorb(&mut self, fresh: ArchiveCache) {
        self.0.extend(fresh.0);
    }
}

pub(crate) struct RootScan {
    pub root: PathBuf,
    pub walk: Walk,
    pub plan: Plan,
    pub fresh: ArchiveCache,
}

pub(crate) fn read_root(root: &Path, code_page: CodePage, cache: &ArchiveCache, shops: &HashSet<String>) -> RootScan {
    let walk = walk(root);
    let (listings, fresh) = probe(root, &walk.files, cache);
    let plan = group::plan(&walk.files, &listings, shops, code_page);
    RootScan {
        root: root.to_path_buf(),
        walk,
        plan,
        fresh,
    }
}

fn probe(root: &Path, files: &[FoundFile], cache: &ArchiveCache) -> (HashMap<String, Vec<ArchiveEntry>>, ArchiveCache) {
    let mut fresh = ArchiveCache::default();
    let mut listings = HashMap::new();
    for file in files.iter().filter(|file| file.kind == FileKind::Archive) {
        let path = root.join(&file.rel_path).to_string_lossy().into_owned();
        if let Some((size, modified_ms, entries)) = cache.0.get(&path)
            && *size == file.size
            && *modified_ms == file.modified_ms
        {
            if let Some(entries) = entries {
                listings.insert(file.rel_path.clone(), entries.clone());
            }
            continue;
        }
        let lower = file.rel_path.to_ascii_lowercase();
        let Ok(handle) = File::open(&path) else {
            continue;
        };
        let reader = BufReader::new(handle);
        let listed = if lower.ends_with(".zip") {
            list_zip(reader).ok()
        } else if lower.ends_with(".7z") {
            list_7z(reader).ok()
        } else if lower.ends_with(".rar") {
            match list_rar(reader) {
                Err(ArchiveError::Rar(_)) => {
                    fresh.0.insert(path, (file.size, file.modified_ms, None));
                    continue;
                }
                listed => listed.ok(),
            }
        } else {
            None
        };
        if let Some(entries) = listed {
            fresh.0.insert(path, (file.size, file.modified_ms, Some(entries.clone())));
            listings.insert(file.rel_path.clone(), entries);
        }
    }
    (listings, fresh)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownFile {
    pub rel_path: String,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub new: Vec<FoundFile>,
    pub changed: Vec<FoundFile>,
    pub unchanged: usize,
    pub missing: Vec<String>,
}

pub(crate) fn diff(known: &[KnownFile], found: &[FoundFile]) -> Changes {
    let mut by_path: HashMap<&str, &KnownFile> =
        known.iter().map(|file| (file.rel_path.as_str(), file)).collect();
    let mut changes = Changes::default();
    for file in found {
        match by_path.remove(file.rel_path.as_str()) {
            None => changes.new.push(file.clone()),
            Some(old) if old.size == file.size && old.modified_ms == file.modified_ms => {
                changes.unchanged += 1;
            }
            Some(_) => changes.changed.push(file.clone()),
        }
    }
    changes.missing = by_path.into_keys().map(str::to_owned).collect();
    changes.missing.sort();
    changes
}

#[cfg(test)]
mod tests;
