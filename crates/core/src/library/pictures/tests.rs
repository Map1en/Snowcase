use std::fs;
use std::path::Path;

use snowcase_store::ImageOrigin;

use crate::ingest::names::CodePage;
use crate::library::{Library, NewPicture, Outcome, Picture, StorePage, run};
use crate::snapshot::PictureSource;

fn library() -> (tempfile::TempDir, tempfile::TempDir, Library) {
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, bytes) in [("pathname", b"Assets/Shop/Ring/Ring.prefab".as_slice()), ("asset", b"data"), ("preview.png", b"preview")] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, format!("{:032x}/{name}", 1), bytes).unwrap();
    }
    fs::write(assets.path().join("Ring.unitypackage"), builder.into_inner().unwrap().finish().unwrap()).unwrap();
    let mut library = Library::open(data.path()).unwrap();
    scan(&mut library, assets.path());
    (data, assets, library)
}

fn scan(library: &mut Library, assets: &Path) {
    library.scan_root(assets, CodePage::Other).unwrap();
    for pending in [Library::pending_files, Library::pending_contents] {
        let done: Vec<Outcome> = pending(library).into_iter().map(run).collect();
        library.apply_work(&done).unwrap();
    }
}

fn picture(name: &str) -> Picture {
    Picture { bytes: name.as_bytes().to_vec(), mime: "image/png".into() }
}

fn new(name: &str) -> NewPicture {
    NewPicture { full: picture(name), small: picture(&format!("{name} small")) }
}

fn page(images: &[&str]) -> StorePage {
    StorePage {
        external_id: "7".into(),
        name: "Ring".into(),
        shop: "Shop".into(),
        url: "https://booth.pm/items/7".into(),
        images: images.iter().map(|image| (*image).to_owned()).collect(),
    }
}

fn stored(data: &Path) -> usize {
    fs::read_dir(data.join("media")).into_iter().flatten().flatten().map(|dir| fs::read_dir(dir.path()).unwrap().count()).sum()
}

#[test]
fn the_users_pictures_and_cover_survive_a_store_link_and_are_dropped_when_removed() {
    let (data, _assets, mut library) = library();
    let id = library.items()[0].id;
    let cover = |library: &Library| fs::read(library.cover_path(id).unwrap()).unwrap();

    library.add_pictures(id, &[new("first"), new("second")]).unwrap();
    assert_eq!(cover(&library), b"first", "the first picture becomes the cover");
    library.link_booth(id, &page(&[]), Some(&picture("store")), Some(&picture("store small"))).unwrap();
    assert_eq!(cover(&library), b"first", "a picture the user chose is not replaced");
    library.choose_cover(id, &new("second"), ImageOrigin::User).unwrap();
    assert_eq!(cover(&library), b"second");
    assert_eq!(library.pictures(id).iter().filter(|picture| picture.cover).count(), 1);
    assert_eq!(stored(data.path()), 3, "the small copy of the old cover is gone");

    let PictureSource::Kept { hash, .. } = library.pictures(id)[1].source.clone() else { panic!("a kept picture") };
    library.remove_picture(id, &hash).unwrap();
    assert_eq!(cover(&library), b"first");
    assert_eq!(stored(data.path()), 1);
    library.add_pictures(id, &[new("third")]).unwrap();
    assert_eq!(library.pictures(id).len(), 3, "two kept pictures and the preview found in the package");
    drop(library);
    assert_eq!(cover(&Library::open(data.path()).unwrap()), b"first");
}

#[test]
fn store_pictures_are_cached_until_the_cache_is_cleared_unless_kept() {
    let (data, assets, mut library) = library();
    let id = library.items()[0].id;
    let urls = ["https://booth.pximg.net/a.jpg", "https://booth.pximg.net/b.jpg", "https://booth.pximg.net/c.jpg", "https://example.com/d.jpg"];
    library.link_booth(id, &page(&urls), Some(&picture("a")), Some(&picture("a small"))).unwrap();
    let shown = |library: &Library| -> Vec<(bool, bool)> {
        let pictures = library.pictures(id);
        pictures.iter().map(|picture| (matches!(picture.source, PictureSource::Store { .. }), picture.path.is_some())).collect()
    };
    let (kept, found) = ((false, true), (false, true));
    assert_eq!(shown(&library), [kept, (true, false), (true, false), found], "the cover is listed once and other sites are ignored");

    library.gallery_fetched(id, urls[1], Some(&picture("b"))).unwrap();
    library.gallery_fetched(id, urls[2], None).unwrap();
    assert_eq!(shown(&library), [kept, (true, true), (true, false), found]);
    library.keep_picture(id, &picture("b"), ImageOrigin::Store).unwrap();
    assert_eq!(shown(&library), [kept, kept, (true, false), found]);

    library.clear_cache().unwrap();
    assert!(!data.path().join("gallery").exists() && !data.path().join("thumbs").exists());
    assert_eq!(shown(&library), [kept, kept], "kept pictures stay");
    assert!(!library.gallery_known(id), "the list is asked for again when the user looks");
    assert_eq!(library.query(&crate::snapshot::Filter::search("ring.prefab"), crate::snapshot::SortKey::Name).len(), 1);
    drop(library);
    let mut library = Library::open(data.path()).unwrap();
    library.check_thumbs();
    scan(&mut library, assets.path());
    assert!(library.found_cover_path(id).is_some(), "previews are made again");
    assert!(library.pending_contents().is_empty());
}

#[test]
fn merging_brings_the_other_items_pictures_and_its_cover() {
    let (data, assets, mut library) = library();
    let id = library.items()[0].id;
    library.add_pictures(id, &[new("ring")]).unwrap();
    let ring = library.pictures(id)[0].hash.clone().unwrap();
    library.remove_picture(id, &ring).unwrap();
    fs::write(assets.path().join("Hat.unitypackage"), b"hat").unwrap();
    scan(&mut library, assets.path());
    let hat = library.items().iter().map(|item| item.id).max().unwrap();
    library.add_pictures(hat, &[new("hat"), new("hat back")]).unwrap();

    library.merge_items(id, hat).unwrap();

    assert_eq!(library.pictures(id).len(), 3);
    assert_eq!(fs::read(library.cover_path(id).unwrap()).unwrap(), b"hat");
    assert_eq!(stored(data.path()), 3);
    let root = library.roots()[0].0.id;
    library.remove_root(root).unwrap();
    assert_eq!(stored(data.path()), 0, "pictures of items that are gone leave with them");
}

#[test]
fn previews_deleted_while_packages_are_read_are_made_again() {
    let (data, assets) = (tempfile::tempdir().unwrap(), library());
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.1.path(), CodePage::Other).unwrap();
    let files: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&files).unwrap();
    let read: Vec<Outcome> = library.pending_contents().into_iter().map(run).collect();

    library.clear_cache().unwrap();
    library.apply_work(&read).unwrap();

    let again: Vec<Outcome> = library.pending_contents().into_iter().map(run).collect();
    assert_eq!(again.len(), 1);
    library.apply_work(&again).unwrap();
    assert!(library.pending_contents().is_empty());
    assert!(library.found_cover_path(library.items()[0].id).is_some());
}
