use std::fs;

use super::*;

#[test]
fn what_is_in_a_source_folder_is_scanned_and_only_the_rest_is_imported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("BOOTH");
    fs::create_dir_all(root.join("Coat")).unwrap();
    fs::write(root.join("Coat/Coat.zip"), b"coat").unwrap();
    fs::write(dir.path().join("Hat.zip"), b"hat").unwrap();
    let roots = || vec![(RootId(1), root.clone())];

    let plan = plan_import(roots(), vec![root.join("Coat"), dir.path().join("Hat.zip"), dir.path().join("gone.zip")]);
    assert!(plan.needs_scan() && plan.has_files());
    let read = plan.read();
    assert_eq!(read.files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(), ["Hat.zip"]);
    assert_eq!((read.failures, read.in_roots), (1, false));

    let plan = plan_import(roots(), vec![root.clone()]);
    assert!(plan.needs_scan() && !plan.has_files());

    let plan = plan_import(roots(), vec![dir.path().to_path_buf()]);
    assert!(!plan.needs_scan());
    let read = plan.read();
    assert_eq!((read.files.len(), read.failures, read.in_roots), (1, 0, true), "the folder around a source folder is split");
}
