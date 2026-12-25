use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use snowcase_store::{BlobId, FacetKey, ItemId, LocationId, LocationState, RootId, StoreError};

use super::Library;
use super::places::{below, comparable};
use crate::ingest::scan::{is_unity_project, readable};
use crate::snapshot::Snapshot;

const LOGS: &str = "moves";
const LONGEST_NAME: usize = 80;
const LONGEST_PATH: usize = 259;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMove {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMove {
    pub item: ItemId,
    pub title: String,
    pub from: String,
    pub to: String,
    pub files: Vec<FileMove>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TidyPlan {
    pub moves: Vec<ItemMove>,
    pub no_shop: usize,
    pub shared: usize,
    pub too_long: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moved {
    Done,
    Failed { error: String, left: Vec<FileMove> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveLog {
    #[serde(skip)]
    pub at_ms: i64,
    root: String,
    pub items: usize,
    files: Vec<FileMove>,
}

fn folder_name(text: &str) -> String {
    let safe: String = text.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let short: String = safe.trim().chars().take(LONGEST_NAME).collect();
    let name = short.trim_end_matches(['.', ' ']);
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| stem.strip_prefix(prefix).is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit());
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT");
    if name.is_empty() || reserved { format!("_{name}") } else { name.to_owned() }
}

fn common_folder<'a>(mut paths: impl Iterator<Item = &'a str>) -> String {
    let parent = |path: &'a str| path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let mut common = paths.next().map_or("", parent);
    for path in paths {
        while !common.is_empty() && path.strip_prefix(common).is_none_or(|rest| !rest.starts_with('/')) {
            common = parent(common);
        }
    }
    common.to_owned()
}

fn place_of<'a>(path: &'a str, homes: &[String]) -> Option<&'a str> {
    let shop = path.find('/')?;
    let folder = &path[..shop + 1 + path[shop + 1..].find('/')?];
    let place = comparable(folder);
    let numbered = |rest: &str| {
        let number = rest.strip_prefix(" (").and_then(|rest| rest.strip_suffix(')'));
        rest.is_empty() || number.is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
    };
    homes.iter().any(|home| place.strip_prefix(&comparable(home)).is_some_and(numbered)).then_some(folder)
}

impl Snapshot {
    pub(crate) fn shop_folders(&self, root: &Path) -> HashSet<String> {
        let root = comparable(&root.to_string_lossy());
        let Some(root) = self.catalog.roots.iter().find(|known| comparable(&known.path) == root).map(|root| root.id) else {
            return HashSet::new();
        };
        let mut owners: HashMap<BlobId, Vec<ItemId>> = HashMap::new();
        for file in &self.catalog.files {
            owners.entry(file.blob_id).or_default().push(file.item_id);
        }
        let homes: HashMap<ItemId, Vec<String>> = self.items().iter().map(|item| (item.id, self.homes(item.id))).collect();
        let inside = self.catalog.locations.iter().filter(|location| location.root_id == Some(root));
        inside
            .filter_map(|location| {
                let mut items = owners.get(&location.blob_id)?.iter();
                let place = items.find_map(|item| place_of(&location.rel_path, homes.get(item)?))?;
                Some(place.split_once('/')?.0.to_lowercase())
            })
            .collect()
    }

    fn homes(&self, id: ItemId) -> Vec<String> {
        let (Some(item), Some(facts)) = (self.item(id), self.facts(id)) else {
            return Vec::new();
        };
        let version = facts.attribute(FacetKey::Version).map(|version| format!("{} v{version}", item.title));
        let names: Vec<String> = version.iter().chain([&item.title]).map(|name| folder_name(name)).collect();
        let shops = facts.shop.as_deref().into_iter().chain(facts.attribute(FacetKey::Shop)).map(folder_name);
        shops.flat_map(|shop| names.iter().map(move |name| format!("{shop}/{name}")).collect::<Vec<_>>()).collect()
    }

    pub fn plan_tidy(&self, root: RootId) -> TidyPlan {
        let mut plan = TidyPlan::default();
        let Some(dir) = self.catalog.roots.iter().find(|known| known.id == root).map(|root| Path::new(&root.path)) else {
            return plan;
        };
        let mut owners: HashMap<BlobId, HashSet<ItemId>> = HashMap::new();
        for file in &self.catalog.files {
            owners.entry(file.blob_id).or_default().insert(file.item_id);
        }
        let mut paths: BTreeMap<ItemId, Vec<&str>> = BTreeMap::new();
        let mut shared = HashSet::new();
        let mut taken: HashMap<String, HashSet<Option<ItemId>>> = HashMap::new();
        for location in self.catalog.locations.iter().filter(|location| location.root_id == Some(root)) {
            let items = owners.get(&location.blob_id);
            let only = items.filter(|items| items.len() == 1).and_then(|items| items.iter().next()).copied();
            let mut folder = comparable(&location.rel_path);
            while !folder.is_empty() {
                taken.entry(folder.clone()).or_default().insert(only);
                folder = folder.rsplit_once('/').map_or(String::new(), |(folder, _)| folder.to_owned());
            }
            if only.is_none() {
                shared.extend(items.into_iter().flatten().copied());
            }
            if let Some(item) = only.filter(|_| location.state == LocationState::Present) {
                paths.entry(item).or_default().push(&location.rel_path);
            }
        }
        plan.shared = shared.len();
        let mut spelled: HashMap<String, String> = HashMap::new();
        for location in self.catalog.locations.iter().filter(|location| location.root_id == Some(root)) {
            for (end, _) in location.rel_path.match_indices('/').take(2) {
                let folder = &location.rel_path[..end];
                spelled.entry(comparable(folder)).or_insert_with(|| folder.to_owned());
            }
        }
        for (id, mut files) in paths.into_iter().filter(|(id, _)| !shared.contains(id)) {
            let Some(item) = self.item(id) else {
                continue;
            };
            let homes = self.homes(id);
            let Some(wanted) = homes.first() else {
                plan.no_shop += 1;
                continue;
            };
            let place = files.iter().find_map(|path| place_of(path, &homes));
            let mut to = place.unwrap_or(wanted).to_owned();
            let mut n = 2;
            while place.is_none() && taken.get(&comparable(&to)).is_some_and(|items| items.iter().any(|other| *other != Some(id))) {
                to = format!("{wanted} ({n})");
                n += 1;
            }
            let there = comparable(&to);
            let (shop, name) = to.split_once('/').unwrap_or_default();
            let shop = spelled.entry(comparable(shop)).or_insert_with(|| shop.to_owned()).clone();
            let to = spelled.entry(there.clone()).or_insert_with(|| format!("{shop}/{name}")).clone();
            files.retain(|path| below(&comparable(path), &there).is_none());
            if files.is_empty() {
                continue;
            }
            files.sort_unstable();
            let from = common_folder(files.iter().copied());
            taken.entry(there).or_default().insert(Some(id));
            let moves: Vec<FileMove> = files
                .iter()
                .map(|path| FileMove { from: (*path).to_owned(), to: format!("{to}/{}", path[from.len()..].trim_start_matches('/')) })
                .collect();
            let length = |path: &str| dir.join(path).to_string_lossy().encode_utf16().count();
            if moves.iter().any(|file| length(&file.to) > LONGEST_PATH) {
                plan.too_long += 1;
                continue;
            }
            plan.moves.push(ItemMove { item: id, title: item.title.clone(), from, to, files: moves });
        }
        plan.moves.sort_by(|a, b| a.to.cmp(&b.to));
        plan
    }
}

#[cfg(windows)]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both paths end in a zero and outlive the call.
    match unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    if to.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

fn is_plain_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|entry| entry.is_dir())
}

fn check_target(root: &Path, target: &str) -> io::Result<()> {
    let folders = Path::new(target).ancestors().skip(1).filter(|folder| !folder.as_os_str().is_empty());
    for folder in folders.map(|folder| root.join(folder)) {
        match folder.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(_) if !is_plain_folder(&folder) || is_unity_project(&folder) => {
                return Err(io::Error::other(format!("{} is no plain folder", folder.display())));
            }
            Ok(_) => {}
        }
    }
    Ok(())
}

fn clear_empty<'a>(root: &Path, paths: impl Iterator<Item = &'a str>) {
    let folders = paths.flat_map(|path| Path::new(path).ancestors().skip(1)).filter(|folder| !folder.as_os_str().is_empty());
    let mut folders: Vec<&Path> = folders.collect::<HashSet<_>>().into_iter().collect();
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));
    for folder in folders.into_iter().map(|folder| root.join(folder)).filter(|folder| is_plain_folder(folder)) {
        fs::remove_dir(folder).ok();
    }
}

fn move_all(root: &Path, files: &[FileMove]) -> Moved {
    for (ix, file) in files.iter().enumerate() {
        let (from, to) = (root.join(&file.from), root.join(&file.to));
        let ready = check_target(root, &file.to).and_then(|()| to.parent().map_or(Ok(()), fs::create_dir_all));
        if let Err(error) = ready.and_then(|()| rename(&from, &to)) {
            let left = move_back(root, &files[..ix]);
            clear_empty(root, [file.to.as_str()].into_iter());
            return Moved::Failed { error: format!("{}: {error}", file.from), left };
        }
    }
    Moved::Done
}

fn move_back(root: &Path, files: &[FileMove]) -> Vec<FileMove> {
    let stuck = |file: &&FileMove| rename(&root.join(&file.to), &root.join(&file.from)).is_err();
    let left = files.iter().rev().filter(stuck).cloned().collect();
    clear_empty(root, files.iter().map(|file| file.to.as_str()));
    left
}

impl Library {
    fn root_dir(&self, root: RootId) -> Option<PathBuf> {
        self.snapshot.root_paths().into_iter().find(|(id, _)| *id == root).map(|(_, dir)| dir)
    }

    fn save_log(&self, log: &MoveLog) -> io::Result<()> {
        let folder = self.dir.join(LOGS);
        let target = folder.join(format!("{}.json", log.at_ms));
        if log.files.is_empty() {
            return fs::remove_file(target);
        }
        fs::create_dir_all(&folder)?;
        let text = serde_json::to_vec(log)?;
        let draft = folder.join("draft");
        let mut file = fs::File::create(&draft)?;
        file.write_all(&text)?;
        file.sync_all()?;
        fs::rename(draft, target)
    }

    pub fn log_moves(&self, root: RootId, moves: &[ItemMove], now_ms: i64) -> io::Result<()> {
        let dir = self.root_dir(root).ok_or(io::ErrorKind::NotFound)?;
        let files = moves.iter().flat_map(|item| item.files.iter().cloned()).collect();
        self.save_log(&MoveLog { at_ms: now_ms, root: dir.to_string_lossy().into_owned(), items: moves.len(), files })
    }

    fn move_logs(&self) -> Vec<MoveLog> {
        let logs = fs::read_dir(self.dir.join(LOGS)).into_iter().flatten().flatten();
        let mut logs: Vec<MoveLog> = logs
            .filter_map(|log| {
                let at_ms = log.file_name().to_str()?.strip_suffix(".json")?.parse().ok()?;
                let log: MoveLog = serde_json::from_slice(&fs::read(log.path()).ok()?).ok()?;
                Some(MoveLog { at_ms, ..log })
            })
            .collect();
        logs.sort_by_key(|log| std::cmp::Reverse(log.at_ms));
        logs
    }

    fn root_of(&self, log: &MoveLog) -> Option<(RootId, PathBuf)> {
        let dir = comparable(&log.root);
        self.snapshot.root_paths().into_iter().find(|(_, path)| comparable(&path.to_string_lossy()) == dir)
    }

    pub fn last_moves(&self) -> Option<MoveLog> {
        self.move_logs().into_iter().find(|log| self.root_of(log).is_some())
    }

    pub(super) fn follow_root(&self, old: &str, new: &str) -> io::Result<()> {
        let old = comparable(old);
        self.move_logs()
            .into_iter()
            .filter(|log| comparable(&log.root) == old)
            .try_for_each(|log| self.save_log(&MoveLog { root: new.to_owned(), ..log }))
    }

    pub fn tidy(&mut self, root: RootId, item: &ItemMove) -> Result<Moved, StoreError> {
        let missing = |file: &str| Moved::Failed { error: format!("{file}: {}", io::Error::from(io::ErrorKind::NotFound)), left: Vec::new() };
        let Some(dir) = self.root_dir(root) else {
            return Ok(missing(&item.title));
        };
        let known: HashSet<&str> = self.present_in(root).into_keys().collect();
        if let Some(file) = item.files.iter().find(|file| !known.contains(file.from.as_str())) {
            return Ok(missing(&file.from));
        }
        let moved = move_all(&dir, &item.files);
        if moved == Moved::Done
            && let Err(error) = self.write_moves(root, &dir, &item.files)
        {
            return Ok(Moved::Failed { error: format!("{}: {error}", item.title), left: move_back(&dir, &item.files) });
        }
        Ok(moved)
    }

    pub fn untidy(&mut self, log: &MoveLog) -> Result<Vec<String>, StoreError> {
        let Some((root, dir)) = self.root_of(log).filter(|(_, dir)| readable(dir)) else {
            return Ok(vec![format!("{}: {}", log.root, io::Error::from(io::ErrorKind::NotFound))]);
        };
        let (mut back, mut stuck, mut errors) = (Vec::new(), Vec::new(), Vec::new());
        for file in log.files.iter().rev() {
            let reverse = FileMove { from: file.to.clone(), to: file.from.clone() };
            match dir.join(&file.to).symlink_metadata() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if dir.join(&file.from).symlink_metadata().is_err() {
                        errors.push(format!("{}: {error}", file.to));
                        stuck.push(file.clone());
                    }
                }
                Err(error) => {
                    errors.push(format!("{}: {error}", file.to));
                    stuck.push(file.clone());
                }
                Ok(_) => match move_all(&dir, std::slice::from_ref(&reverse)) {
                    Moved::Done => back.push(reverse),
                    Moved::Failed { error, .. } => {
                        errors.push(error);
                        stuck.push(file.clone());
                    }
                },
            }
        }
        if let Err(error) = self.write_moves(root, &dir, &back) {
            move_back(&dir, &back);
            return Err(error);
        }
        stuck.reverse();
        self.save_log(&MoveLog { files: stuck, ..log.clone() })?;
        Ok(errors)
    }

    pub fn forget_moves(&self, at_ms: i64) -> io::Result<()> {
        fs::remove_file(self.dir.join(LOGS).join(format!("{at_ms}.json")))
    }

    fn present_in(&self, root: RootId) -> HashMap<&str, (LocationId, i64)> {
        let locations = self.snapshot.catalog.locations.iter();
        locations
            .filter(|location| location.root_id == Some(root) && location.state == LocationState::Present)
            .map(|location| (location.rel_path.as_str(), (location.id, location.modified_ms)))
            .collect()
    }

    fn write_moves(&mut self, root: RootId, dir: &Path, files: &[FileMove]) -> Result<(), StoreError> {
        let known = self.present_in(root);
        let moved: Vec<(LocationId, i64, &str)> =
            files.iter().filter_map(|file| known.get(file.from.as_str()).map(|(id, modified)| (*id, *modified, file.to.as_str()))).collect();
        self.store.transaction(|store| {
            moved.iter().try_for_each(|(id, modified, to)| {
                store.step_aside(root, to)?;
                store.move_location(*id, to, *modified)
            })
        })?;
        clear_empty(dir, files.iter().map(|file| file.from.as_str()));
        let targets: HashSet<&str> = moved.iter().map(|(.., to)| *to).collect();
        let locations = self.snapshot.catalog.locations.iter().filter(|location| location.root_id == Some(root));
        let replaced = locations.filter(|location| targets.contains(location.rel_path.as_str())).map(|location| location.id);
        let changed = moved.iter().map(|(id, ..)| *id).chain(replaced).collect();
        self.refresh_locations(changed)
    }
}

#[cfg(test)]
mod tests;
