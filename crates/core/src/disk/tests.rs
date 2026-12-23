use super::*;

fn entry(name: &str, is_dir: bool) -> DiskEntry {
    DiskEntry { name: name.to_owned(), is_dir, size: 0 }
}

#[test]
fn entries_sort_like_explorer_with_folders_first_and_numbers_by_value() {
    let mut entries = vec![
        entry("b.zip", false),
        entry("Item10", true),
        entry("A.zip", false),
        entry("item2", true),
        entry("v1.10.zip", false),
        entry("v1.9.zip", false),
    ];
    sort_entries(&mut entries);
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();

    assert_eq!(names, ["item2", "Item10", "A.zip", "b.zip", "v1.9.zip", "v1.10.zip"]);
}

#[test]
fn listing_a_folder_reads_names_kinds_and_file_sizes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("Outfit")).unwrap();
    std::fs::write(dir.path().join("Outfit.zip"), b"zip").unwrap();

    assert_eq!(list_dir(dir.path()).unwrap(), [entry("Outfit", true), DiskEntry { size: 3, ..entry("Outfit.zip", false) }]);
}
