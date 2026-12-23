use std::fs;
use std::io::Write;
use std::path::Path;

use snowcase_booth::{BoothItem, Card, ListedPage, Listing};
use zip::write::SimpleFileOptions;

use super::*;
use crate::ingest::names::CodePage;
use crate::library::{Done, Outcome, Picture, Task, Work, run};
use crate::lookup::Status;

fn write(root: &Path, rel_path: &str, bytes: &[u8]) {
    let path = root.join(rel_path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn library_with(files: &[(&str, &[u8])]) -> (tempfile::TempDir, tempfile::TempDir, Library) {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    for (path, bytes) in files {
        write(assets.path(), path, bytes);
    }
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    let done: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&done).unwrap();
    (data, assets, library)
}

fn id_of(library: &Library, title: &str) -> ItemId {
    library.items().iter().find(|item| item.title == title).unwrap().id
}

fn listing(id: u64, files: &[&str]) -> Listing {
    Listing {
        page: ListedPage { id, description: format!("About {id}"), ..ListedPage::default() },
        item: BoothItem {
            id,
            name: format!("Item {id}"),
            shop: "Shop".into(),
            url: format!("https://shop.booth.pm/items/{id}"),
        },
        images: Vec::new(),
        files: files.iter().map(|file| (*file).to_owned()).collect(),
    }
}

fn picture(bytes: &[u8]) -> Picture {
    Picture { bytes: bytes.to_vec(), mime: "image/jpeg".into() }
}

#[test]
fn only_unlinked_items_with_a_usable_name_are_looked_up_once_until_their_title_changes() {
    let (_data, _assets, mut library) = library_with(&[
        ("MarbleEvening/MarbleEvening.unitypackage", b"moon"),
        ("Seashell/Seashell_v1.0.0.unitypackage", b"seashell"),
        ("1/1.unitypackage", b"one"),
    ]);
    let moon = id_of(&library, "MarbleEvening");
    let seashell = id_of(&library, "Seashell");

    let pending = library.pending_lookups();
    assert_eq!(pending.iter().map(|lookup| lookup.item_id).collect::<Vec<_>>(), [seashell, moon], "newest first");
    assert_eq!(pending[1].queries, ["Marble Evening"]);
    let cards = |shops: [&str; 2]| shops.map(|shop| Card { id: 1, name: String::new(), shop: shop.into() }).to_vec();
    let lookup = Lookup { shop: Some("[sample-farm]".into()), ..pending[1].clone() };
    assert_eq!(lookup.same_shop_first(cards(["Other", "Sample Farm"])), cards(["Sample Farm", "Other"]));
    assert!(pending[0].confirms(&listing(1, &["Seashell_v1.0.2.zip"])));
    assert!(!pending[0].confirms(&listing(1, &["Other.zip"])));

    library.apply_lookup(pending[0].clone(), LookupResult::NotFound).unwrap();
    library.apply_lookup(pending[1].clone(), LookupResult::Failed).unwrap();
    assert_eq!(library.pending_lookups().iter().map(|lookup| lookup.item_id).collect::<Vec<_>>(), [moon]);

    library.update_item(seashell, &snowcase_store::ItemChanges { title: Some("Seashell Reef".into()), note: None }).unwrap();
    assert!(library.pending_lookups().iter().any(|lookup| lookup.item_id == seashell));
}

#[test]
fn a_confirmed_lookup_links_automatically_with_both_cover_sizes_and_survives_reopening() {
    let (data, _assets, mut library) = library_with(&[("Seashell/Seashell_v1.0.0.unitypackage", b"seashell")]);
    let seashell = id_of(&library, "Seashell");
    let lookup = library.pending_lookups().remove(0);

    let confirmed = LookupResult::Confirmed {
        listing: Box::new(listing(1234567, &["Seashell_v1.0.0.zip"])),
        cover: Some(picture(b"large")),
        small: Some(picture(b"small")),
    };
    library.apply_lookup(lookup, confirmed).unwrap();

    assert_eq!(library.booth_page(seashell).map(|(url, _)| url), Some("https://shop.booth.pm/items/1234567"));
    let source = library.snapshot().catalog.sources.iter().find(|source| source.item_id == seashell).unwrap().clone();
    assert_eq!(source.linked_by, LinkedBy::Auto);
    assert_eq!(fs::read(library.cover_path(seashell).unwrap()).unwrap(), b"large");
    assert_eq!(fs::read(library.cover_small_path(seashell).unwrap()).unwrap(), b"small");
    assert!(library.pending_lookups().is_empty());
    drop(library);

    let reopened = Library::open(data.path()).unwrap();
    assert_eq!(reopened.lookup(seashell).map(|state| state.status), Some(Status::Confirmed));
    assert!(reopened.cover_small_path(seashell).is_some());
}

#[test]
fn an_automatic_link_never_replaces_a_cover_the_item_already_has() {
    let (_data, _assets, mut library) = library_with(&[("Seashell/Seashell_v1.0.0.unitypackage", b"seashell")]);
    let seashell = id_of(&library, "Seashell");
    let lookup = library.pending_lookups().remove(0);
    let page = StorePage { external_id: "1".into(), name: "Mine".into(), shop: "Shop".into(), url: "https://booth.pm/items/1".into(), images: Vec::new() };
    library.link_booth(seashell, &page, Some(&picture(b"chosen")), None).unwrap();

    let confirmed = LookupResult::Confirmed { listing: Box::new(listing(2, &[])), cover: Some(picture(b"other")), small: None };
    library.apply_lookup(lookup, confirmed).unwrap();

    assert_eq!(fs::read(library.cover_path(seashell).unwrap()).unwrap(), b"chosen");
}

#[test]
fn unlinking_removes_the_stored_cover_and_keeps_the_item_from_being_linked_automatically_again() {
    let (data, _assets, mut library) = library_with(&[("Seashell/Seashell_v1.0.0.unitypackage", b"seashell")]);
    let seashell = id_of(&library, "Seashell");
    let lookup = library.pending_lookups().remove(0);
    let confirmed = LookupResult::Confirmed {
        listing: Box::new(listing(7, &["Seashell_v1.0.0.zip"])),
        cover: Some(picture(b"large")),
        small: Some(picture(b"small")),
    };
    library.apply_lookup(lookup.clone(), confirmed.clone()).unwrap();
    let files = [library.cover_path(seashell).unwrap(), library.cover_small_path(seashell).unwrap()];

    library.unlink_booth(seashell).unwrap();

    assert_eq!(library.booth_page(seashell), None);
    assert_eq!(library.cover_path(seashell), None);
    assert_eq!(library.cover_small_path(seashell), None);
    assert!(files.iter().all(|file| !file.exists()));
    library.apply_lookup(lookup, confirmed).unwrap();
    assert_eq!(library.booth_page(seashell), None, "a result that was already on its way changes nothing");
    drop(library);

    snowcase_store::Cache::remove(data.path()).unwrap();
    let mut reopened = Library::open(data.path()).unwrap();
    assert!(reopened.pending_lookups().is_empty(), "the choice survives a rebuilt cache");

    let page = StorePage { external_id: "8".into(), name: "Right one".into(), shop: "Shop".into(), url: "https://booth.pm/items/8".into(), images: Vec::new() };
    reopened.link_booth(seashell, &page, Some(&picture(b"right")), None).unwrap();
    assert_eq!(reopened.booth_page(seashell).map(|(_, title)| title), Some("Right one"));
    assert!(reopened.cover_path(seashell).unwrap().exists());
}

#[test]
fn an_item_whose_folder_was_removed_and_added_again_is_looked_up_again() {
    let (_data, assets, mut library) = library_with(&[("Seashell/Seashell_v1.0.0.unitypackage", b"seashell")]);
    let seashell = id_of(&library, "Seashell");
    let lookup = library.pending_lookups().remove(0);
    let confirmed = LookupResult::Confirmed { listing: Box::new(listing(7, &[])), cover: None, small: None };
    library.apply_lookup(lookup, confirmed).unwrap();
    assert!(library.pending_lookups().is_empty());

    let root = library.roots()[0].0.id;
    library.remove_root(root).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();

    assert_ne!(id_of(&library, "Seashell"), seashell, "an id is never used again");
    assert_eq!(library.pending_lookups().len(), 1);
}

#[test]
fn an_unreadable_shortcut_is_read_only_once() {
    let (_data, _assets, library) =
        library_with(&[("Seashell/Seashell.unitypackage", b"seashell"), ("Seashell/BOOTH.url", b"URL=https://booth.pm/items/7")]);
    let work = library.pending_contents().into_iter().find(|work| matches!(work.task, Task::Shortcut { .. })).unwrap();
    let Task::Shortcut { bytes, fingerprint, .. } = work.task.clone() else { unreachable!() };
    let broken = Work { task: Task::Shortcut { member: Some("inside.url".into()), bytes, fingerprint }, ..work };

    assert_eq!(run(broken).result, Ok(Done::Shortcut(None)));
}

#[test]
fn unlinking_keeps_a_picture_another_item_still_uses() {
    let (_data, _assets, mut library) = library_with(&[
        ("Seashell/Seashell_v1.0.0.unitypackage", b"seashell"),
        ("Coral/Coral_v1.0.0.unitypackage", b"coral"),
    ]);
    let (seashell, coral) = (id_of(&library, "Seashell"), id_of(&library, "Coral"));
    let page = StorePage { external_id: "7".into(), name: "Both".into(), shop: "Shop".into(), url: "https://booth.pm/items/7".into(), images: Vec::new() };
    for id in [seashell, coral] {
        library.link_booth(id, &page, Some(&picture(b"large")), Some(&picture(b"small"))).unwrap();
    }

    library.unlink_booth(seashell).unwrap();

    assert_eq!(library.cover_path(seashell), None);
    assert_eq!(fs::read(library.cover_path(coral).unwrap()).unwrap(), b"large");
    assert_eq!(fs::read(library.cover_small_path(coral).unwrap()).unwrap(), b"small");
}

#[test]
fn a_shortcut_found_while_reading_details_sends_the_item_back_with_its_booth_id() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    fs::create_dir(assets.path().join("lilToon")).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(assets.path().join("lilToon/lilToon.zip")).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("lilToon/lilToon.unitypackage", options).unwrap();
    zip.write_all(b"not really a package").unwrap();
    zip.start_file("lilToon/lilToon - BOOTH.url", options).unwrap();
    zip.write_all(b"[InternetShortcut]\r\nURL=https://booth.pm/ja/items/3087170\r\n").unwrap();
    zip.finish().unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    let done: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&done).unwrap();
    let item = id_of(&library, "lilToon");

    let first = library.pending_lookups().remove(0);
    assert_eq!(first.hint, None);
    let card = Card { id: 1, name: "Something else".into(), shop: "x".into() };
    library.apply_lookup(first, LookupResult::Candidates(vec![card])).unwrap();
    assert!(library.pending_lookups().is_empty());

    let read: Vec<Outcome> = library.pending_contents().into_iter().map(run).collect();
    library.apply_work(&read).unwrap();
    let again = library.pending_lookups();
    assert_eq!(again.iter().map(|lookup| (lookup.item_id, lookup.hint)).collect::<Vec<_>>(), [(item, Some(3087170))]);
    assert!(library.pending_contents().is_empty(), "the shortcut is read only once");
    library.apply_lookup(again[0].clone(), LookupResult::NotFound).unwrap();
    assert!(library.pending_lookups().is_empty(), "a shortcut to something else is tried once");
}

#[test]
fn the_other_candidates_are_compared_once_and_a_forgotten_lookup_starts_over() {
    let (data, _assets, mut library) = library_with(&[("Seashell/Seashell_v1.0.0.unitypackage", b"seashell")]);
    let seashell = id_of(&library, "Seashell");
    let card = |id| Card { id, name: format!("Item {id}"), shop: "Shop".into() };
    let first = library.pending_lookups().remove(0);
    assert!(first.others.is_empty());

    library.apply_lookup(first.clone(), LookupResult::Candidates(vec![card(1)])).unwrap();
    assert!(library.pending_lookups().is_empty(), "there is no second candidate to compare");
    library.apply_lookup(first.clone(), LookupResult::Candidates(vec![card(1), card(2)])).unwrap();
    assert_eq!(library.pending_lookups()[0].others, [card(1), card(2)]);
    library.apply_lookup(first.clone(), LookupResult::Compared(vec![card(1), card(2)])).unwrap();
    drop(library);
    let mut library = Library::open(data.path()).unwrap();
    assert!(library.pending_lookups().is_empty());
    assert!(library.may_be_on_booth(seashell));
    assert_eq!(library.lookup_summary().maybe, 1);

    library.forget_lookup(seashell).unwrap();
    assert!(!library.may_be_on_booth(seashell));
    assert!(library.pending_lookups()[0].others.is_empty());
    library.apply_lookup(first.clone(), LookupResult::Candidates(vec![card(1), card(2)])).unwrap();
    library.unlink_booth(seashell).unwrap();
    assert!(library.pending_lookups().is_empty());
    assert!(!library.may_be_on_booth(seashell), "a refused item is not waiting for anything");
    let late = LookupResult::Confirmed { listing: Box::new(listing(2, &[])), cover: None, small: None };
    assert!(!library.apply_lookup(first, late).unwrap());
    library.forget_lookup(seashell).unwrap();
    assert_eq!(library.pending_lookups().len(), 1, "asking again overrides an earlier refusal");
}

#[test]
fn a_purchase_with_the_same_file_name_says_which_product_an_item_is() {
    let (data, _assets, mut library) =
        library_with(&[("Shinano/Shinano.unitypackage", b"a"), ("Bobcut/Bob_v1.0.unitypackage", b"b"), ("Coat/Coat_v1.0.unitypackage", b"c"), ("Other/Other.unitypackage", b"d")]);
    let purchase = |id, files: &[&str]| Purchase { id, files: files.iter().map(|file| (*file).to_owned()).collect(), ..Purchase::default() };
    let hint = |library: &Library, title: &str| library.pending_lookup(id_of(library, title)).unwrap().hint;

    let matched = library
        .set_purchases(&[
            purchase(1, &["Shinano.unitypackage"]),
            purchase(2, &["Shinano_v1.02.unitypackage"]),
            purchase(3, &["Bob_v2.0.unitypackage"]),
            purchase(4, &["Coat_v2.0.unitypackage"]),
            purchase(5, &["Coat_v3.0.unitypackage"]),
        ])
        .unwrap();

    assert_eq!(matched.len(), 2);
    drop(library);
    let library = Library::open(data.path()).unwrap();
    assert_eq!(hint(&library, "Shinano"), Some(1));
    assert_eq!(hint(&library, "Bobcut"), Some(3));
    assert_eq!(hint(&library, "Coat"), None);
    assert_eq!(hint(&library, "Other"), None);
}

#[test]
fn an_update_is_offered_only_for_a_newer_release_of_the_same_file_that_is_not_here_yet() {
    let names = ["Coat_v1.7.2", "Hat_v2.0", "Shoes_v1.0", "Shoes_v1.1", "Bag_v1.0", "Ring_v1.0", "Belt_v1.1"];
    let files: Vec<(String, &[u8])> = names.iter().map(|name| (format!("{name}/{name}.unitypackage"), name.as_bytes())).collect();
    let files: Vec<(&str, &[u8])> = files.iter().map(|(path, bytes)| (path.as_str(), *bytes)).collect();
    let (_data, _assets, mut library) = library_with(&files);
    let sold = [
        (1, &["Coat_v1.9.zip", "Coat_v1.10.6_20260101.zip", "Coat_Texture_v3.0.zip"][..]),
        (2, &["Hat_v1.80.zip"]),
        (3, &["Shoes_v1.1.zip"]),
        (4, &["Bag_v2026.08.24.zip"]),
        (5, &["Ring_v1.0.0.zip"]),
    ];
    let purchases = sold.map(|(id, files)| Purchase { id, files: files.iter().map(|file| (*file).to_owned()).collect(), ..Purchase::default() });
    library.set_purchases(&purchases).unwrap();
    assert_eq!(library.update_count(), 0);

    for (prefix, product) in [("Coat", 1), ("Hat", 2), ("Shoes", 3), ("Bag", 4), ("Ring", 5), ("Belt", 6)] {
        let ids: Vec<ItemId> = library.items().iter().filter(|item| item.title.starts_with(prefix)).map(|item| item.id).collect();
        for id in ids {
            library.link_booth(id, &StorePage::new(&listing(product, &[]).item, &[]), None, None).unwrap();
        }
    }

    let coat = library.items().iter().find(|item| item.title.starts_with("Coat")).unwrap().id;
    let update = library.update_of(coat).unwrap();
    assert_eq!((update.have.as_str(), update.latest.as_str(), update.file.as_str()), ("1.7.2", "1.10.6", "Coat_v1.10.6_20260101.zip"));
    assert_eq!(library.update_count(), 1);
    library.set_purchases(&[]).unwrap();
    assert_eq!(library.update_count(), 0);
}

#[test]
fn purchases_without_a_local_file_are_listed_with_the_link_to_their_order() {
    let (data, assets, mut library) = library_with(&[
        ("Hat_v1.0/Hat_v1.0.unitypackage", b"hat"),
        ("Unpacked Dress/Unpacked Dress.fbx", b"dress"),
        ("PSD/PSD.unitypackage", b"psd"),
        ("star&sea brooch!/star&sea brooch!.unitypackage", b"ring"),
        ("Deleted/Deleted.unitypackage", b"deleted"),
    ]);
    let sold = |id: u64, files: &[&str]| Purchase {
        id,
        name: format!("Product {id}"),
        shop: "Shop".into(),
        link: "https://accounts.booth.pm/library?page=1".into(),
        files: files.iter().map(|file| (*file).to_owned()).collect(),
    };
    library
        .set_purchases(&[
            sold(1, &["Hat_v2.0.zip", "Hat_PSD.zip"]),
            sold(2, &["Unpacked_Dress_v1.0.zip"]),
            sold(3, &["Shoes.zip", "PSD.zip"]),
            sold(4, &["Bag.zip", "PSD.zip"]),
            sold(5, &[]),
            sold(6, &["Deleted.zip"]),
            sold(7, &["star_sea_brooch_.zip"]),
        ])
        .unwrap();
    assert_eq!(library.unread_orders(&[31, 32]), [31, 32]);
    library.save_order(31, &[3]).unwrap();
    library.save_order(32, &[1, 2]).unwrap();
    assert!(library.missing_purchases().iter().all(|product| product.id != 6));
    fs::remove_file(assets.path().join("Deleted/Deleted.unitypackage")).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    drop(library);

    let mut library = Library::open(data.path()).unwrap();
    assert!(library.unread_orders(&[31, 32]).is_empty());
    let missing: Vec<(u64, String)> = library.missing_purchases().into_iter().map(|product| (product.id, product.link)).collect();
    let page = "https://accounts.booth.pm/library?page=1".to_owned();
    assert_eq!(missing, [(3, "https://accounts.booth.pm/orders/31".to_owned()), (4, page.clone()), (6, page)]);

    library.forget_purchases().unwrap();
    assert!(library.missing_purchases().is_empty() && library.unread_orders(&[31]) == [31]);
}
