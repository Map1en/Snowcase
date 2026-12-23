use snowcase_booth::{ListedPage, ListedVariation};

use super::is_page_name;
use crate::library::{Library, finish_export};

#[test]
fn a_page_is_kept_again_only_when_it_changed_and_travels_with_an_export() {
    let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut library = Library::open(dir.path()).unwrap();
    let variation = ListedVariation { name: "Full set".into(), price: Some(1200), files: vec!["Hair_v1.zip".into()] };
    let page = ListedPage { id: 7, name: "Hair".into(), description: "Fits Mafuyu\nNo resale".into(), variations: vec![variation], ..ListedPage::default() };
    let sale = ListedPage { description: "Fits Mafuyu".into(), ..page.clone() };

    assert!(library.keep_page_at(&page, 100).unwrap());
    assert!(!library.keep_page_at(&page, 200).unwrap());
    assert!(library.keep_page_at(&sale, 300).unwrap());
    library.note_missing_page(8).unwrap();

    let kept = |library: &Library| library.kept_pages(7).into_iter().map(|kept| (kept.kept_at, kept.page)).collect::<Vec<_>>();
    assert_eq!(kept(&library), [(300, sale), (100, page)]);
    let again = Library::open(dir.path()).unwrap();
    assert!(again.has_page(7) && again.has_page(8) && !again.has_page(9) && again.kept_pages(8).is_empty());

    let target = other.path().join("export.zip");
    let export = library.start_export().unwrap();
    finish_export(&export, &target).unwrap();
    let mut restored = Library::open(&other.path().join("library")).unwrap();
    restored.restore(&target).unwrap();
    assert_eq!(kept(&restored), kept(&library));
}

#[test]
fn only_page_files_are_taken_from_an_export() {
    assert!(is_page_name("pages/7/300.json"));
    for name in ["pages/7/../../x.json", "pages/7/300.exe", "pages/a/300.json", "pages/+7/3.json", "media/7/300.json", "pages/7/3/4.json"] {
        assert!(!is_page_name(name), "{name}");
    }
}
