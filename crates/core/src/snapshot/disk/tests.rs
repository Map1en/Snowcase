use std::fs;
use std::io::Write;
use std::path::Path;

use zip::write::SimpleFileOptions;

use super::*;
use crate::disk::list_dir;
use crate::ingest::names::CodePage;
use crate::library::{Library, Outcome, run};

fn write_zip(root: &Path, rel_path: &str, members: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(root.join(rel_path)).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in members {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn disk_entries_carry_their_version_newer_version_extracted_source_copies_and_unsupported_archives() {
    let assets = tempfile::tempdir().unwrap();
    let root = assets.path();
    write_zip(root, "Outfit_v1.0.zip", &[("Outfit/Outfit.unitypackage", b"old package")]);
    fs::create_dir_all(root.join("Outfit_v1.0/Outfit")).unwrap();
    fs::write(root.join("Outfit_v1.0/Outfit/Outfit.unitypackage"), b"old package").unwrap();
    write_zip(root, "Outfit_v1.1.zip", &[("Outfit/Outfit.unitypackage", b"new package")]);
    fs::copy(root.join("Outfit_v1.1.zip"), root.join("Outfit_v1.1 (1).zip")).unwrap();
    fs::write(root.join("Broken.rar"), b"rar").unwrap();
    let data = tempfile::tempdir().unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(root, CodePage::Other).unwrap();
    let work: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&work).unwrap();

    let entries = list_dir(root).unwrap();
    let marks = library.disk_marks(library.roots()[0].0.id, "", &entries);
    let shown: Vec<(&str, &[DiskMark])> = entries.iter().zip(&marks).map(|(entry, marks)| (entry.name.as_str(), marks.marks.as_slice())).collect();
    let version = |v: &str| DiskMark::Version(v.to_owned());
    let newer = DiskMark::Newer("1.1".to_owned());

    assert_eq!(
        shown,
        [
            ("Outfit_v1.0", &[version("1.0"), newer.clone(), DiskMark::Extracted("Outfit_v1.0.zip".to_owned())][..]),
            ("Broken.rar", &[DiskMark::Unsupported][..]),
            ("Outfit_v1.0.zip", &[version("1.0"), newer][..]),
            ("Outfit_v1.1 (1).zip", &[version("1.1"), DiskMark::Duplicate(1)][..]),
            ("Outfit_v1.1.zip", &[version("1.1"), DiskMark::Duplicate(1)][..]),
        ]
    );
    assert_eq!(marks[0].item, marks[2].item, "the extracted folder opens the item its archive belongs to");
}
