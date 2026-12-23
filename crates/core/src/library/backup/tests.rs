use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use snowcase_store::{ItemChanges, StoreError, list_backups};

use super::{DAY_MS, finish_export};
use crate::ingest::files::FileInfo;
use crate::library::{Library, NewPicture, Picture};
use snowcase_formats::FileKind;

fn library(dir: &Path, title: &str) -> Library {
    let mut library = Library::open(dir).unwrap();
    library
        .import(vec![FileInfo {
            path: format!("D:/{title}.zip"),
            name: format!("{title}.zip"),
            size: 1,
            modified_ms: 1,
            kind: FileKind::Archive,
        }])
        .unwrap();
    library
}

fn titles(library: &Library) -> Vec<&str> {
    library.items().iter().map(|item| item.title.as_str()).collect()
}

#[test]
fn a_backup_is_made_once_a_day_and_the_oldest_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut empty = Library::open(dir.path()).unwrap();
    assert!(!empty.back_up_if_due(0).unwrap(), "an empty library is not worth a backup");
    drop(empty);
    let mut library = library(dir.path(), "Coat");
    let folder = dir.path().join("backups");
    fs::create_dir_all(&folder).unwrap();
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap() + 1000;
    for days in 1..=12 {
        fs::write(folder.join(format!("library.{}.bak", now - days * DAY_MS)), b"old").unwrap();
    }
    let ahead = folder.join(format!("library.{}.bak", now + DAY_MS * 30));
    fs::write(&ahead, b"made while the clock was wrong").unwrap();
    fs::write(folder.join("my own.bak"), b"mine").unwrap();

    assert!(library.back_up_if_due(now).unwrap());
    let kept: Vec<_> = list_backups(dir.path()).into_iter().filter(|backup| backup.made_at <= now).collect();
    assert_eq!(kept.len(), 10);
    assert_eq!(kept.last().unwrap().made_at, now - 9 * DAY_MS);
    assert!(folder.join("my own.bak").exists() && ahead.exists());
    let last = kept[0].made_at;
    assert!(!library.back_up_if_due(last + DAY_MS - 1).unwrap());
    assert!(library.back_up_if_due(last + DAY_MS).unwrap());
}

#[test]
fn an_export_brings_items_notes_and_pictures_into_another_library() {
    let (from, to, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut source = library(from.path(), "Coat");
    let id = source.items()[0].id;
    source.update_item(id, &ItemChanges { note: Some("winter".into()), title: None }).unwrap();
    let picture = |name: &str| Picture { bytes: name.as_bytes().to_vec(), mime: "image/png".into() };
    source.add_pictures(id, &[NewPicture { full: picture("full"), small: picture("small") }]).unwrap();
    let archive = out.path().join("Snowcase.zip");
    let export = source.start_export().unwrap();
    finish_export(&export, &archive).unwrap();
    assert!(!from.path().join("export.db").exists());

    let mut target = library(to.path(), "Hat");
    target.restore(&archive).unwrap();

    assert_eq!(titles(&target), ["Coat"]);
    assert_eq!(target.item(id).unwrap().note, "winter");
    assert_eq!(fs::read(target.cover_path(id).unwrap()).unwrap(), b"full");
    assert!(!to.path().join("restore").exists());
    target.update_item(id, &ItemChanges { note: Some("written after".into()), title: None }).unwrap();
    drop(target);
    let mut target = Library::open(to.path()).unwrap();
    assert_eq!(target.item(id).unwrap().note, "written after");
    let before = list_backups(to.path())[0].path.clone();
    target.restore(&before).unwrap();
    assert_eq!(titles(&target), ["Hat"], "the library from before the restore can be brought back");
}

#[test]
fn a_file_that_is_no_backup_changes_nothing() {
    let (dir, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut library = library(dir.path(), "Coat");
    let zip = |name: &str, member: &str| {
        let path = out.path().join(name);
        let mut archive = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        archive.start_file(member, zip::write::SimpleFileOptions::default()).unwrap();
        archive.finish().unwrap();
        path
    };
    let text = out.path().join("notes.bak");
    fs::write(&text, vec![b'x'; 4096]).unwrap();

    let nothing = out.path().join("empty.bak");
    fs::write(&nothing, b"").unwrap();
    for source in [text, nothing, dir.path().join("cache.db"), zip("other.zip", "readme.txt"), zip("hollow.zip", "library.db")] {
        assert!(matches!(library.restore(&source), Err(StoreError::NotABackup)), "{source:?}");
        assert_eq!(titles(&library), ["Coat"]);
    }
    assert!(matches!(library.restore(&out.path().join("gone.bak")), Err(StoreError::Io(_))));
    library.update_item(library.items()[0].id, &ItemChanges { note: Some("still works".into()), title: None }).unwrap();
    assert!(list_backups(dir.path()).is_empty());
}

#[test]
fn a_damaged_picture_in_an_export_does_not_stop_the_restore() {
    let (from, to, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut source = library(from.path(), "Coat");
    let id = source.items()[0].id;
    let picture = |name: &str| Picture { bytes: name.as_bytes().to_vec(), mime: "image/png".into() };
    source.add_pictures(id, &[NewPicture { full: picture("a whole picture"), small: picture("small") }]).unwrap();
    let archive = out.path().join("Snowcase.zip");
    finish_export(&source.start_export().unwrap(), &archive).unwrap();
    let mut bytes = fs::read(&archive).unwrap();
    let at = bytes.windows(15).position(|part| part == b"a whole picture").unwrap();
    bytes[at] = b'X';
    fs::write(&archive, bytes).unwrap();

    let mut target = library(to.path(), "Hat");
    target.restore(&archive).unwrap();

    assert_eq!(titles(&target), ["Coat"]);
    assert!(!target.cover_path(id).unwrap().exists());
    assert!(target.cover_small_path(id).unwrap().exists());
}

#[test]
fn a_library_that_does_not_open_is_set_aside_for_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let mut good = library(dir.path(), "Coat");
    good.store.backup().unwrap();
    drop(good);
    fs::write(dir.path().join("library.db"), vec![b'x'; 8192]).unwrap();
    assert!(Library::open(dir.path()).is_err());

    let backup = list_backups(dir.path())[0].path.clone();
    let library = Library::open_from_backup(dir.path(), &backup).unwrap();

    assert_eq!(titles(&library), ["Coat"]);
    let aside = fs::read_dir(dir.path().join("backups")).unwrap().flatten().filter(|file| file.file_name().to_string_lossy().starts_with("unreadable."));
    assert_eq!(aside.count(), 1);
}
