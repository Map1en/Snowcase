use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use super::scan::{is_system_folder, is_unity_project};

const DEPTH: usize = 3;
const META_HEAD: u64 = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectScan {
    pub path: String,
    pub stamp: i64,
    pub unity: Option<String>,
    pub guids: Vec<u128>,
}

pub fn find_projects(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(dir.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        if is_unity_project(&dir) {
            found.push(dir);
        } else if depth < DEPTH {
            let children = fs::read_dir(&dir).into_iter().flatten().flatten();
            let folders = children.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
            let folders = folders.filter(|entry| !is_system_folder(&entry.file_name().to_string_lossy()));
            pending.extend(folders.map(|entry| (entry.path(), depth + 1)));
        }
    }
    found.sort();
    found
}

pub fn is_gone(project: &Path) -> bool {
    let missing = |name: &str| project.join(name).metadata().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    project.ancestors().last().is_some_and(Path::exists) && (missing("Assets") || missing("ProjectSettings/ProjectVersion.txt"))
}

pub fn project_stamp(project: &Path) -> Option<i64> {
    if !is_unity_project(project) {
        return None;
    }
    let imported = project.join("Library").join("SourceAssetDB");
    let changed = imported.metadata().or_else(|_| project.join("Assets").metadata()).ok()?.modified().ok()?;
    i64::try_from(changed.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

pub enum ReadError {
    Stopped,
    Unreadable(String),
}

impl From<std::io::Error> for ReadError {
    fn from(error: std::io::Error) -> Self {
        Self::Unreadable(error.to_string())
    }
}

pub fn read_project(project: &Path, stop: &AtomicBool) -> Result<ProjectScan, ReadError> {
    let gone = || ReadError::Unreadable("this is no Unity project any more".to_owned());
    let stamp = project_stamp(project).ok_or_else(gone)?;
    let version = fs::read_to_string(project.join("ProjectSettings").join("ProjectVersion.txt"))?;
    let unity = version.lines().find_map(|line| line.strip_prefix("m_EditorVersion:")).map(|version| version.trim().to_owned());
    let mut guids = Vec::new();
    let mut pending = vec![project.join("Assets")];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            if stop.load(Ordering::Relaxed) {
                return Err(ReadError::Stopped);
            }
            let entry = entry?;
            let (kind, path) = (entry.file_type()?, entry.path());
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|extension| extension == "meta") {
                match file_guid(&path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    read => guids.extend(read?),
                }
            }
        }
    }
    guids.sort_unstable();
    guids.dedup();
    project_stamp(project).ok_or_else(gone)?;
    let path = project.to_str().ok_or_else(gone)?.to_owned();
    Ok(ProjectScan { path, stamp, unity, guids })
}

fn file_guid(meta: &Path) -> std::io::Result<Option<u128>> {
    let mut head = Vec::new();
    File::open(meta)?.take(META_HEAD).read_to_end(&mut head)?;
    let head = String::from_utf8_lossy(&head);
    if head.contains("folderAsset: yes") {
        return Ok(None);
    }
    Ok(head.lines().find_map(|line| line.strip_prefix("guid:")).and_then(|guid| parse_guid(guid.trim())))
}

pub fn parse_guid(text: &str) -> Option<u128> {
    (text.len() == 32).then(|| u128::from_str_radix(text, 16).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_found_and_read_without_its_library_folder() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("Unity").join("Avatars").join("Mafuyu");
        let write = |path: &str, text: &str| {
            let path = project.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("ProjectSettings/ProjectVersion.txt", "m_EditorVersion: 2022.3.22f1\nm_EditorVersionWithRevision: x\n");
        write("Assets/Shop.meta", "fileFormatVersion: 2\nguid: 00000000000000000000000000000001\nfolderAsset: yes\n");
        write("Assets/Shop/Coat.prefab.meta", "fileFormatVersion: 2\r\nguid: 0000000000000000000000000000000a\r\nPrefabImporter:\r\n");
        write("Assets/Shop/Broken.png.meta", "nothing here");
        write("Library/Artifact.meta", "guid: 0000000000000000000000000000000b\n");

        assert_eq!(find_projects(dir.path()), [project.clone()]);
        let Ok(scan) = read_project(&project, &AtomicBool::new(false)) else { panic!("the project can be read") };
        assert_eq!((scan.unity.as_deref(), scan.guids.as_slice()), (Some("2022.3.22f1"), [10].as_slice()));
        assert_eq!(project_stamp(&project), Some(scan.stamp));
        assert!(matches!(read_project(dir.path(), &AtomicBool::new(false)), Err(ReadError::Unreadable(_))));
        assert!(matches!(read_project(&project, &AtomicBool::new(true)), Err(ReadError::Stopped)));
        write("$RECYCLE.BIN/x", "");
        fs::rename(project.join("$RECYCLE.BIN"), dir.path().join("$RECYCLE.BIN")).unwrap();
        fs::rename(&project, dir.path().join("$RECYCLE.BIN").join("$R1")).unwrap();
        assert!(find_projects(dir.path()).is_empty(), "the recycle bin is no place for projects");
    }
}
