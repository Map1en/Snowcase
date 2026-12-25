use std::io::Write;

use super::*;
use crate::ingest::names::CodePage;
use crate::library::Library;

fn write(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn only_copies_that_equal_their_zip_member_byte_by_byte_are_offered_for_removal() {
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = assets.path();
    let large: Vec<u8> = (0..700_000u32).map(|n| (n % 251) as u8).collect();
    let mut zip = zip::ZipWriter::new(File::create(root.join("Hat.zip")).unwrap());
    for (name, bytes) in [("Hat/Hat.unitypackage", large.as_slice()), ("Hat/a.png", b"picture a"), ("Hat/b.png", b"picture b")] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
        write(root, name, bytes);
    }
    zip.finish().unwrap();
    write(root, "Hat/mine.txt", b"my own notes");
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(root, CodePage::Other).unwrap();
    let item = library.items()[0].id;
    assert_eq!(library.extracted_copies()[0].cleanable, large.len() as i64 + 18);

    write(root, "Hat/b.png", b"picture B");
    let sources = library.copies_from_zips(item);
    let stopped = check_copies(&sources, &AtomicBool::new(true));
    assert!(stopped.same.is_empty());
    let checked = check_copies(&sources, &AtomicBool::new(false));
    let mut same: Vec<_> = checked.same.iter().map(|path| path.file_name().unwrap().to_str().unwrap()).collect();
    same.sort();
    assert_eq!(same, ["Hat.unitypackage", "a.png"]);
    assert_eq!(checked.kept.len(), 1, "the changed file stays");

    for path in &checked.same {
        fs::remove_file(path).unwrap();
    }
    remove_empty_folders(&[root.to_path_buf()], &checked.same);
    assert!(root.join("Hat/mine.txt").exists() && root.join("Hat/b.png").exists());
    let report = library.scan_root(root, CodePage::Other).unwrap();
    assert_eq!((report.removed_copies, report.missing), (2, 0));

    fs::remove_file(root.join("Hat.zip")).unwrap();
    assert_eq!(check_copies(&sources, &AtomicBool::new(false)).same.len(), 0, "without the archive nothing is offered");
}

#[test]
fn emptied_folders_go_but_never_the_source_folder() {
    let assets = tempfile::tempdir().unwrap();
    let root = assets.path().join("root");
    write(&root, "a/b/c.png", b"c");
    fs::remove_file(root.join("a/b/c.png")).unwrap();
    remove_empty_folders(std::slice::from_ref(&root), &[root.join("a/b/c.png")]);
    assert!(root.exists() && !root.join("a").exists());
}

#[test]
fn an_archive_inside_the_archive_stays_and_its_own_copies_are_compared_with_it() {
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = assets.path();
    let zipped = |members: &[(&str, &[u8])]| {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in members {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    };
    let inner = zipped(&[("Textures/coat.psd", b"a large picture of a coat")]);
    write(root, "Coat.zip", &zipped(&[("Coat/Coat.unitypackage", b"package"), ("Coat/Textures.zip", &inner)]));
    write(root, "Coat/Coat.unitypackage", b"package");
    write(root, "Coat/Textures.zip", &inner);
    write(root, "Coat/Textures/coat.psd", b"a large picture of a coat");
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(root, CodePage::Other).unwrap();

    let sources: Vec<_> = library.items().iter().flat_map(|item| library.copies_from_zips(item.id)).collect();
    let same = check_copies(&sources, &AtomicBool::new(false)).same;
    assert!(same.iter().any(|path| path.ends_with("Coat.unitypackage")));
    assert!(same.iter().all(|path| !path.ends_with("Textures.zip")));
}

#[test]
fn only_files_that_are_really_gone_count_as_removed() {
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = assets.path();
    let mut zip = zip::ZipWriter::new(File::create(root.join("Hat.zip")).unwrap());
    for name in ["Hat/Hat.unitypackage", "Hat/a/a.png", "Hat/b/b.png", "Hat/c/c.png"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(name.as_bytes()).unwrap();
        write(root, name, name.as_bytes());
    }
    zip.finish().unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(root, CodePage::Other).unwrap();
    let item = library.items()[0].id;
    let short = |path: &Path| !path.ends_with("c.png");
    let locked = |files: &[PathBuf]| {
        assert!(files.iter().all(|file| short(file)), "a path that is too long is never handed over");
        files.iter().filter(|file| !file.ends_with("b.png")).for_each(|file| fs::remove_file(file).unwrap());
        Err("one file is in use".to_owned())
    };

    assert_eq!(clean_copies(&library, item, short, locked, &AtomicBool::new(true)), Cleaned::default(), "stopped before anything moves");
    let cleaned = clean_copies(&library, item, short, locked, &AtomicBool::new(false));

    assert_eq!((cleaned.removed, cleaned.kept.len(), cleaned.kept[0].as_str()), (2, 3, "one file is in use"));
    assert!(cleaned.kept[1].ends_with("b.png") && cleaned.kept[2].ends_with("c.png"));
    assert!(!root.join("Hat/a").exists() && root.join("Hat/b/b.png").exists() && root.join("Hat/c/c.png").exists());
}
