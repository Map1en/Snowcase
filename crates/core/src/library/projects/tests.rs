use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::{ProjectChanges, changed_projects};
use crate::ingest::names::CodePage;
use crate::ingest::project::read_project;
use crate::library::{Library, Outcome, run};
use crate::snapshot::{Filter, SortKey};

fn package(files: &[(u128, &str)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (guid, path) in files {
        for (name, bytes) in [("pathname", path.as_bytes()), ("asset", b"data")] {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, format!("{guid:032x}/{name}"), bytes).unwrap();
        }
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn read_all(library: &mut Library) {
    let changes = changed_projects(library.known_projects());
    library.note_project_changes(&changes).unwrap();
    for path in changes.changed {
        let Ok(scan) = read_project(&path, &AtomicBool::new(false)) else { panic!("{path:?} can be read") };
        library.save_project_scan(scan).unwrap();
    }
}

fn project(dir: &Path, guids: &[u128]) {
    fs::create_dir_all(dir.join("Assets")).unwrap();
    fs::create_dir_all(dir.join("ProjectSettings")).unwrap();
    fs::write(dir.join("ProjectSettings/ProjectVersion.txt"), "m_EditorVersion: 2022.3.22f1\n").unwrap();
    for guid in guids {
        fs::write(dir.join(format!("Assets/{guid}.png.meta")), format!("fileFormatVersion: 2\nguid: {guid:032x}\n")).unwrap();
    }
}

#[test]
fn an_item_is_used_in_the_projects_that_hold_its_own_files_and_only_the_fitting_version_counts() {
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let shader = (9, "Assets/lilToon/lts.shader");
    let write = |name: &str, files: &[(u128, &str)]| fs::write(assets.path().join(name), package(files)).unwrap();
    write("Coat_v1.0.unitypackage", &[(1, "Assets/Shop/Coat/a.png"), (2, "Assets/Shop/Coat/b.png"), shader]);
    write("Coat_v1.1.unitypackage", &[(1, "Assets/Shop/Coat/a.png"), (2, "Assets/Shop/Coat/b.png"), (3, "Assets/Shop/Coat/c.png")]);
    write("Hat.unitypackage", &[(5, "Assets/Shop/Hat/a.png"), (6, "Assets/Shop/Hat/b.png"), shader]);
    project(&assets.path().join("Old world"), &[1, 2, 9]);
    project(&assets.path().join("New world"), &[1, 2, 3, 6]);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    for pending in [Library::pending_files, Library::pending_contents] {
        let done: Vec<Outcome> = pending(&library).into_iter().map(run).collect();
        library.apply_work(&done).unwrap();
    }
    assert_eq!(library.projects().count(), 2, "projects inside source folders are found by the scan");
    let unused = Filter { unused: true, ..Filter::default() };
    assert!(library.query(&unused, SortKey::Name).is_empty(), "nothing is called unused before every project was read");
    read_all(&mut library);
    assert_eq!(changed_projects(library.known_projects()), ProjectChanges::default(), "a project is read again only after it changed");

    let used = |library: &Library| -> Vec<(String, Vec<(String, usize, usize)>)> {
        let mut rows: Vec<_> = library
            .items()
            .iter()
            .map(|item| {
                let version = library.facts(item.id).unwrap().attribute(snowcase_store::FacetKey::Version).unwrap_or_default().to_owned();
                let mut uses: Vec<_> = library
                    .uses(item.id)
                    .into_iter()
                    .map(|used| {
                        let path = library.project(used.project).unwrap().path.clone();
                        (Path::new(&path).file_name().unwrap().to_string_lossy().into_owned(), used.matched, used.total)
                    })
                    .collect();
                uses.sort();
                (format!("{} {version}", item.title), uses)
            })
            .collect();
        rows.sort();
        rows
    };
    let expected = [
        ("Coat 1.0".to_owned(), vec![("Old world".to_owned(), 2, 2)]),
        ("Coat 1.1".to_owned(), vec![("New world".to_owned(), 3, 3)]),
        ("Hat ".to_owned(), vec![("New world".to_owned(), 1, 2)]),
    ];
    assert_eq!(used(&library), expected);
    fs::write(assets.path().join("Shoes.unitypackage"), package(&[(1, "Assets/Shop/Coat/a.png"), (7, "Assets/Shop/Shoes/b.png"), (10, "Assets/Shop/Shoes/c.png")])).unwrap();
    fs::write(assets.path().join("Bag.unitypackage"), package(&[(8, "Assets/Shop/Bag/a.png")])).unwrap();
    fs::write(assets.path().join("Shaders.unitypackage"), package(&[shader])).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    for pending in [Library::pending_files, Library::pending_contents] {
        let done: Vec<Outcome> = pending(&library).into_iter().map(run).collect();
        library.apply_work(&done).unwrap();
    }
    assert!(library.query(&unused, SortKey::Name).is_empty(), "a package that was not compared yet is not called unused");
    read_all(&mut library);
    let titles: Vec<_> = library.query(&unused, SortKey::Name).iter().map(|item| item.title.clone()).collect();
    assert_eq!(titles, ["Bag", "Shoes"], "one made only of shared files cannot be told");
    let expected = used(&library);
    let old = library.projects().find(|project| project.path.ends_with("Old world")).unwrap().id;
    let inside = Filter { project: Some(old), ..Filter::default() };
    assert_eq!(library.query(&inside, SortKey::Name).len(), 1);
    assert_eq!(library.project_counts()[&old], 1);
    drop(library);

    let mut library = Library::open(data.path()).unwrap();
    library.refresh_uses();
    assert!(!library.usage_is_known(), "projects are checked again after every start");
    assert_eq!(used(&library), expected, "nothing has to be read again after a restart");
    library.forget_project(old).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    assert_eq!(library.projects().count(), 1, "a project the user took off the list stays off");
    library.add_projects(&[assets.path().join("Old world")]).unwrap();
    assert_eq!(used(&library), expected);
}

#[test]
fn projects_move_with_their_source_folder_and_leave_with_their_own() {
    let (data, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (old, new, elsewhere) = (disk.path().join("old"), disk.path().join("new"), disk.path().join("elsewhere"));
    for (dir, guid) in [(old.join("Shown"), 1), (old.join("Taken off"), 2), (elsewhere.clone(), 1)] {
        project(&dir, &[guid]);
    }
    fs::write(old.join("Flat.unitypackage"), package(&[(1, "Assets/Shop/x.prefab"), (3, "Assets/Shop/y.png")])).unwrap();
    fs::copy(old.join("Flat.unitypackage"), old.join("Flat (1).unitypackage")).unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(&old, CodePage::Other).unwrap();
    for pending in [Library::pending_files, Library::pending_contents] {
        let done: Vec<Outcome> = pending(&library).into_iter().map(run).collect();
        library.apply_work(&done).unwrap();
    }
    library.add_projects(&[elsewhere.clone()]).unwrap();
    let off = library.projects().find(|project| project.path.ends_with("Taken off")).unwrap().id;
    library.forget_project(off).unwrap();
    read_all(&mut library);
    let id = library.items()[0].id;
    assert_eq!(library.uses(id).len(), 2, "a package without a folder of its own counts too");

    fs::rename(&old, &new).unwrap();
    library.move_root(library.roots()[0].0.id, &new).unwrap();
    library.scan_root(&new, CodePage::Other).unwrap();
    assert_eq!(changed_projects(library.known_projects()), ProjectChanges::default());
    let paths: Vec<_> = library.projects().map(|project| project.path.clone()).collect();
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(paths.iter().any(|path| Path::new(path) == new.join("Shown")));

    fs::remove_dir_all(new.join("Shown")).unwrap();
    fs::remove_dir_all(&elsewhere).unwrap();
    library.scan_root(&new, CodePage::Other).unwrap();
    read_all(&mut library);
    assert!(library.uses(id).is_empty());
    let left: Vec<_> = library.projects().map(|project| library.is_project_gone(project)).collect();
    assert_eq!(left, [true], "one added by hand stays on the list in case it comes back");
}

#[test]
fn nothing_that_may_be_in_use_is_called_unused() {
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let write = |name: &str, bytes: Vec<u8>| {
        let path = assets.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    };
    write("Coat/Coat.unitypackage", package(&[(1, "Assets/Shop/Coat/a.png"), (2, "Assets/Shop/Coat/b.png")]));
    write("Coat materials/Coat materials.unitypackage", package(&[(1, "Assets/Shop/Coat/a.png")]));
    write("Hat/Hat.unitypackage", package(&[(3, "Assets/Shop/Hat/a.png")]));
    write("Hat/Broken.unitypackage", vec![0x1f, 0x8b, 0]);
    write("Bag/Bag.unitypackage", package(&[(4, "Assets/Shop/Bag/a.png")]));
    let mine = assets.path().join("Unity").join("Mine");
    project(&mine, &[1, 2]);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    for pending in [Library::pending_files, Library::pending_contents] {
        let done: Vec<Outcome> = pending(&library).into_iter().map(run).collect();
        library.apply_work(&done).unwrap();
    }
    read_all(&mut library);
    let unused = |library: &Library| -> Vec<String> {
        let filter = Filter { unused: true, ..Filter::default() };
        library.query(&filter, SortKey::Name).iter().map(|item| item.title.clone()).collect()
    };
    assert_eq!(library.items().len(), 4);
    assert_eq!(unused(&library), ["Bag"], "neither a smaller package next to the full one nor an item with an unreadable package");

    fs::write(mine.join("Assets/4.png.meta"), format!("guid: {:032x}\n", 4)).unwrap();
    let outdated = ProjectChanges { changed: vec![mine.clone()], gone: Vec::new() };
    library.note_project_changes(&outdated).unwrap();
    assert!(!library.usage_is_known() && unused(&library).is_empty(), "a project that changed has to be read first");

    let id = library.projects().next().unwrap().id;
    library.forget_project(id).unwrap();
    let error = |path: &str| path.starts_with("unity");
    library.note_projects(assets.path(), &[], error).unwrap();
    library.note_projects(assets.path(), &["unity/mine".to_owned()], |_| false).unwrap();
    assert_eq!(library.projects().count(), 0, "another spelling of a folder taken off the list does not bring it back");
    library.add_projects(&[mine]).unwrap();
    assert_eq!(library.projects().count(), 1);
}
