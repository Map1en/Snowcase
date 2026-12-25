use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use snowcase_formats::copy_zip_member;

use super::scan::{is_system_folder, is_unity_project};

const DEPTH: usize = 3;
const META_HEAD: u64 = 512;
const UNPACKED_KEPT: Duration = Duration::from_secs(24 * 60 * 60);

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

pub(crate) fn is_gone(project: &Path) -> bool {
    let missing = |name: &str| project.join(name).metadata().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    project.ancestors().last().is_some_and(Path::exists) && (missing("Assets") || missing("ProjectSettings/ProjectVersion.txt"))
}

pub(crate) fn project_stamp(project: &Path) -> Option<i64> {
    if !is_unity_project(project) {
        return None;
    }
    let imported = project.join("Library").join("SourceAssetDB");
    let changed = imported.metadata().or_else(|_| project.join("Assets").metadata()).ok()?.modified().ok()?;
    i64::try_from(changed.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

pub fn editor_version(project: &Path) -> std::io::Result<Option<String>> {
    let version = fs::read_to_string(project.join("ProjectSettings").join("ProjectVersion.txt"))?;
    Ok(version.lines().find_map(|line| line.strip_prefix("m_EditorVersion:")).map(|version| version.trim().to_owned()))
}

pub fn is_open(project: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    let lock = fs::OpenOptions::new().write(true).open(project.join("Temp").join("UnityLockfile"));
    lock.is_err_and(|error| error.raw_os_error() == Some(SHARING_VIOLATION))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotImported {
    NoEditor(String),
    OtherEditor,
    Starting,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Editors {
    pub running: usize,
    pub ready: bool,
}

pub fn import_arguments(project: &Path, package: &Path, is_open: bool, editors: Editors) -> Result<Vec<OsString>, NotImported> {
    let send = ["-openfile".into(), package.into()];
    match (is_open, editors.running) {
        (true, 1) if editors.ready => Ok(send.into()),
        (true, 0 | 1) => Err(NotImported::Starting),
        (false, 0) => Ok(["-projectPath".into(), project.into()].into_iter().chain(send).collect()),
        _ => Err(NotImported::OtherEditor),
    }
}

fn unpacked_folder() -> PathBuf {
    std::env::temp_dir().join("Snowcase").join("import")
}

pub fn forget_unpacked_packages() {
    for old in fs::read_dir(unpacked_folder()).into_iter().flatten().flatten() {
        let age = old.metadata().and_then(|file| file.modified()).ok().and_then(|modified| modified.elapsed().ok());
        if age.is_some_and(|age| age > UNPACKED_KEPT) {
            fs::remove_dir_all(old.path()).ok();
        }
    }
}

pub fn unpack_package(archive: &Path, member: &str) -> std::io::Result<PathBuf> {
    let name = member.rsplit('/').next().unwrap_or(member).replace(['<', '>', ':', '"', '|', '?', '*'], "_");
    let folder = unpacked_folder().join(blake3::hash(format!("{}\n{member}", archive.display()).as_bytes()).to_hex().as_str());
    fs::create_dir_all(&folder)?;
    let package = folder.join(name);
    copy_zip_member(BufReader::new(File::open(archive)?), member, &mut File::create(&package)?)?;
    Ok(package)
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
    let unity = editor_version(project)?;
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

pub(crate) fn parse_guid(text: &str) -> Option<u128> {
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

    #[test]
    fn a_package_is_only_sent_when_it_can_not_end_up_in_another_project() {
        let (project, package) = (Path::new("D:/My Avatar"), Path::new("D:/Coat.unitypackage"));
        let arguments = |is_open, running, ready| import_arguments(project, package, is_open, Editors { running, ready });
        assert_eq!(arguments(true, 1, true).unwrap(), ["-openfile", "D:/Coat.unitypackage"]);
        assert_eq!(arguments(false, 0, false).unwrap(), ["-projectPath", "D:/My Avatar", "-openfile", "D:/Coat.unitypackage"]);
        assert_eq!(arguments(false, 1, true), Err(NotImported::OtherEditor));
        assert_eq!(arguments(false, 1, false), Err(NotImported::OtherEditor), "another project that is still opening counts");
        assert_eq!(arguments(true, 2, true), Err(NotImported::OtherEditor));
        assert_eq!(arguments(true, 1, false), Err(NotImported::Starting));
    }

    #[cfg(windows)]
    #[test]
    fn a_project_is_open_while_unity_holds_its_lock_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_open(dir.path()));
        fs::create_dir(dir.path().join("Temp")).unwrap();
        let lock = dir.path().join("Temp").join("UnityLockfile");
        let held = fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(&lock).unwrap();
        assert!(is_open(dir.path()));
        drop(held);
        assert!(!is_open(dir.path()), "a lock file left behind by a crash does not count");
    }
}
