use std::fs;
use std::path::Path;

use snowcase_store::LocationState;

use super::{check_loose, find_moved, share_found};
use crate::ingest::files::inspect_file;
use crate::ingest::names::CodePage;
use crate::library::{Library, Outcome, run};
use crate::snapshot::item_node;

fn read_files(library: &mut Library) {
    let done: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&done).unwrap();
}

fn state(library: &Library) -> LocationState {
    library.files(library.items()[0].id)[0].locations[0].state
}

#[test]
fn a_moved_source_folder_keeps_its_items_and_their_tags() {
    let (data, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (old, new, wrong) = (disk.path().join("old"), disk.path().join("new"), disk.path().join("wrong"));
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&wrong).unwrap();
    fs::write(old.join("Coat.unitypackage"), b"coat").unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(&old, CodePage::Other).unwrap();
    let id = library.items()[0].id;
    library.tag(&item_node(id), "winter").unwrap();
    let root = library.roots()[0].0.id;
    fs::rename(&old, &new).unwrap();

    let sample = library.sample_of_root(root);
    assert_eq!(share_found(&new, &sample), 1.);
    assert_eq!(share_found(&wrong, &sample), 0.);
    assert!(library.move_root(root, &new).unwrap());
    let report = library.scan_root(&new, CodePage::Other).unwrap();

    assert_eq!((report.new_items, report.missing, library.items().len()), (0, 0, 1));
    assert_eq!(library.item_tags(id)[0].name, "winter");
    library.scan_root(&wrong, CodePage::Other).unwrap();
    assert!(!library.move_root(root, &wrong).unwrap(), "two source folders cannot share a path");
}

#[test]
fn a_loose_file_that_moved_is_missing_until_it_is_found_by_its_content() {
    let (data, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let first = disk.path().join("Coat.unitypackage");
    fs::write(&first, b"coat").unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.import(vec![inspect_file(&first).unwrap()]).unwrap();
    read_files(&mut library);
    assert!(check_loose(library.loose_files()).is_empty());

    let folder = disk.path().join("sorted").join("winter");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("Decoy.unitypackage"), b"boat").unwrap();
    fs::rename(&first, folder.join("Renamed.unitypackage")).unwrap();
    let checked = check_loose(library.loose_files());
    library.mark_loose(&checked).unwrap();
    assert_eq!(state(&library), LocationState::Missing);

    let lost: Vec<_> = library.loose_files().into_iter().filter(|file| !file.present).collect();
    let found = find_moved(disk.path(), &lost);
    assert_eq!(library.relocate(&found).unwrap(), 1);
    assert_eq!(state(&library), LocationState::Present);
    let shown = library.location_path(library.files(library.items()[0].id)[0].locations[0]);
    assert!(Path::new(&shown).ends_with("winter/Renamed.unitypackage"));
}

#[test]
fn a_loose_file_on_a_drive_that_is_not_there_is_not_missing() {
    let data = tempfile::tempdir().unwrap();
    let mut library = Library::open(data.path()).unwrap();
    let away = ('D'..='Z').map(|drive| format!("{drive}:/")).find(|drive| !Path::new(drive).exists());
    let Some(away) = away.filter(|_| cfg!(windows)) else {
        return;
    };
    library
        .import(vec![crate::ingest::files::FileInfo {
            path: format!("{away}Coat.zip"),
            name: "Coat.zip".into(),
            size: 1,
            modified_ms: 1,
            kind: snowcase_formats::FileKind::Archive,
        }])
        .unwrap();

    assert!(check_loose(library.loose_files()).is_empty());
}

#[test]
fn a_move_to_a_drive_with_coarser_times_keeps_the_files_and_their_tags() {
    let (data, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (old, new) = (disk.path().join("old"), disk.path().join("new"));
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&new).unwrap();
    fs::write(old.join("Coat.unitypackage"), b"coat").unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(&old, CodePage::Other).unwrap();
    let id = library.items()[0].id;
    let node = snowcase_store::FacetNode { blob_id: Some(library.files(id)[0].blob.id), ..item_node(id) };
    library.tag(&node, "winter").unwrap();
    let copy = new.join("Coat.unitypackage");
    fs::write(&copy, b"coat").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(90_000);
    fs::File::options().write(true).open(&copy).unwrap().set_modified(long_ago).unwrap();
    fs::remove_dir_all(&old).unwrap();

    library.move_root(library.roots()[0].0.id, &new).unwrap();
    for _ in 0..2 {
        library.scan_root(&new, CodePage::Other).unwrap();
        assert_eq!(library.files(id).len(), 1);
        assert_eq!(library.tags_on(&node)[0].name, "winter");
        assert_eq!(state(&library), LocationState::Present);
    }
}

#[test]
fn a_loose_file_that_ends_up_in_a_source_folder_becomes_that_file_with_its_tags() {
    let (data, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = disk.path().join("BOOTH");
    fs::create_dir_all(&root).unwrap();
    let first = disk.path().join("Coat.unitypackage");
    fs::write(&first, b"coat").unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.import(vec![inspect_file(&first).unwrap()]).unwrap();
    read_files(&mut library);
    let id = library.items()[0].id;
    library.tag(&snowcase_store::FacetNode { blob_id: Some(library.files(id)[0].blob.id), ..item_node(id) }, "winter").unwrap();
    fs::rename(&first, root.join("Coat.unitypackage")).unwrap();
    let checked = check_loose(library.loose_files());
    library.mark_loose(&checked).unwrap();
    library.scan_root(&root, CodePage::Other).unwrap();
    assert_eq!(library.items().len(), 2);

    let lost = library.loose_files();
    library.relocate(&find_moved(disk.path(), &lost)).unwrap();

    assert_eq!(library.items().len(), 1);
    assert!(library.loose_files().is_empty());
    let file = library.files(id)[0].blob.id;
    assert_eq!(library.file_tags(id, file)[0].name, "winter");
    assert!(!library.overlaps_root(&disk.path().join("BOOTH2"), None));
    for overlapping in [disk.path().to_path_buf(), root.join("inner"), root.clone()] {
        assert!(library.overlaps_root(&overlapping, None), "{overlapping:?}");
    }
}
