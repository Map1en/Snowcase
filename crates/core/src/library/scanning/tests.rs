use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use snowcase_store::LocationState;
use zip::write::SimpleFileOptions;

use super::*;
use crate::library::Snapshot;

const PACKAGE: &[u8] = b"package bytes";
const TEXTURE: &[u8] = b"png bytes!";

fn write(root: &Path, rel_path: &str, bytes: &[u8]) {
    let path = root.join(rel_path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn write_zip(root: &Path, rel_path: &str, members: &[(&str, &[u8])]) {
    let path = root.join(rel_path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in members {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

fn write_rar(root: &Path, rel_path: &str, member: &str, bytes: &[u8]) {
    let block = |body: &[u8]| {
        let header = [&[body.len() as u8], body].concat();
        [&crc32fast::hash(&header).to_le_bytes()[..], &header].concat()
    };
    let [low, high] = [bytes.len() as u8 | 0x80, (bytes.len() >> 7) as u8];
    let crc = crc32fast::hash(bytes).to_le_bytes();
    let file = [&[2, 2, low, high, 4, low, high, 0x20][..], &crc, &[0, 0, member.len() as u8], member.as_bytes()].concat();
    let archive = [&b"Rar!\x1a\x07\x01\x00"[..], &block(&[1, 0, 0]), &block(&file), bytes, &block(&[5, 0, 0])].concat();
    write(root, rel_path, &archive);
}

fn outfit(root: &Path) {
    write_zip(root, "Outfit_v1.0.zip", &[("Outfit/Outfit.unitypackage", PACKAGE), ("Outfit/body.png", TEXTURE)]);
    write(root, "Outfit_v1.0/Outfit/Outfit.unitypackage", PACKAGE);
    write(root, "Outfit_v1.0/Outfit/body.png", TEXTURE);
}

struct Fixture {
    _data: tempfile::TempDir,
    assets: tempfile::TempDir,
    library: Library,
}

fn fixture() -> Fixture {
    let data = tempfile::tempdir().unwrap();
    let library = Library::open(data.path()).unwrap();
    Fixture {
        _data: data,
        assets: tempfile::tempdir().unwrap(),
        library,
    }
}

impl Fixture {
    fn root(&self) -> &Path {
        self.assets.path()
    }

    fn scan(&mut self) -> ScanReport {
        let root = self.assets.path().to_path_buf();
        self.library.scan_root(&root, CodePage::SimplifiedChinese).unwrap()
    }

    fn only_item(&self) -> ItemId {
        assert_eq!(self.library.items().len(), 1);
        self.library.items()[0].id
    }

    fn files(&self, item: ItemId) -> Vec<(String, bool, LocationState)> {
        let mut files: Vec<_> = self
            .library
            .files(item)
            .iter()
            .map(|view| {
                let location = view.locations.first().unwrap();
                (location.rel_path.clone(), view.file.extracted_from_blob_id.is_some(), location.state)
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }
}

fn assert_matches_a_full_reload(library: &Library, dir: &Path) {
    let incremental: Arc<Snapshot> = library.snapshot();
    let reloaded = Library::open(dir).unwrap().snapshot();
    assert_eq!(incremental.catalog, reloaded.catalog);
    assert_eq!(incremental.facts, reloaded.facts);
}

#[test]
fn the_first_scan_groups_files_into_items_and_reports_what_it_skipped() {
    let mut fx = fixture();
    outfit(fx.root());
    write(fx.root(), "setup.exe", b"exe");
    write(fx.root(), "SAMPLE_CHOKER.rar", b"rar");
    write(fx.root(), "Proj/Assets/Shop/Outfit.prefab", b"prefab");
    write(fx.root(), "Proj/ProjectSettings/ProjectVersion.txt", b"2022.3");

    let report = fx.scan();

    assert_eq!((report.new_items, report.new_files), (1, 3));
    assert_eq!(report.unity_projects, ["Proj"]);
    assert_eq!(report.unsupported, ["SAMPLE_CHOKER.rar"]);
    let item = fx.only_item();
    assert_eq!(fx.library.item(item).unwrap().title, "Outfit");
    assert_eq!(
        fx.files(item),
        [
            ("Outfit_v1.0.zip".into(), false, LocationState::Present),
            ("Outfit_v1.0/Outfit/Outfit.unitypackage".into(), true, LocationState::Present),
            ("Outfit_v1.0/Outfit/body.png".into(), true, LocationState::Present),
        ]
    );
    assert_eq!(
        fx.library.main_file(item).map(|file| file.file_name.as_str()),
        Some("Outfit_v1.0.zip"),
        "the original wins over its extracted copies"
    );
    let zip = fx.library.files(item).into_iter().find(|view| view.file.file_name == "Outfit_v1.0.zip").unwrap();
    let node = FacetNode {
        item_id: item,
        blob_id: Some(zip.blob.id),
        inner_path: None,
    };
    assert_eq!(fx.library.facets(&node, FacetKey::Version)[0].value, "1.0");
    assert_eq!(
        fx.library.location_path(zip.locations[0]),
        fx.root().join("Outfit_v1.0.zip").to_string_lossy()
    );
}

#[test]
fn scanning_again_without_changes_changes_nothing() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    let before = fx.library.snapshot();

    let report = fx.scan();

    assert_eq!(report, ScanReport::default());
    assert_eq!(before.catalog, fx.library.snapshot().catalog);
}

#[test]
fn a_new_version_becomes_its_own_item_with_its_version() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    let old = fx.only_item();

    write_zip(fx.root(), "Outfit_v1.1.zip", &[("Outfit/Outfit.unitypackage", b"newer package")]);
    let report = fx.scan();

    assert_eq!((report.new_items, report.new_files), (1, 1));
    assert_eq!(fx.library.files(old).len(), 3);
    let mut versions: Vec<String> = fx
        .library
        .items()
        .iter()
        .map(|item| fx.library.facets(&crate::snapshot::item_node(item.id), FacetKey::Version)[0].value.clone())
        .collect();
    versions.sort();
    assert_eq!(versions, ["1.0", "1.1"]);
}

#[test]
fn a_moved_file_keeps_its_blob_and_only_changes_location() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    let item = fx.only_item();
    let blobs: Vec<_> = fx.library.files(item).iter().map(|view| view.blob.id).collect();

    fs::create_dir(fx.root().join("Outfits")).unwrap();
    fs::rename(fx.root().join("Outfit_v1.0.zip"), fx.root().join("Outfits/Outfit_v1.0.zip")).unwrap();
    let report = fx.scan();

    assert_eq!((report.moved, report.new_files, report.missing), (1, 0, 0));
    let mut after: Vec<_> = fx.library.files(item).iter().map(|view| view.blob.id).collect();
    after.sort();
    let mut before = blobs;
    before.sort();
    assert_eq!(after, before);
    assert!(fx.files(item).iter().any(|(path, _, _)| path == "Outfits/Outfit_v1.0.zip"));
}

#[test]
fn deleting_an_extracted_copy_silently_drops_it() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    let item = fx.only_item();

    fs::remove_dir_all(fx.root().join("Outfit_v1.0")).unwrap();
    let report = fx.scan();

    assert_eq!((report.removed_copies, report.missing), (2, 0));
    assert_eq!(fx.files(item), [("Outfit_v1.0.zip".into(), false, LocationState::Present)]);
}

#[test]
fn deleting_the_zip_promotes_its_extracted_copies() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    let item = fx.only_item();

    fs::remove_file(fx.root().join("Outfit_v1.0.zip")).unwrap();
    let report = fx.scan();

    assert_eq!((report.missing, report.removed_copies), (1, 0));
    assert_eq!(
        fx.files(item),
        [
            ("Outfit_v1.0.zip".into(), false, LocationState::Missing),
            ("Outfit_v1.0/Outfit/Outfit.unitypackage".into(), false, LocationState::Present),
            ("Outfit_v1.0/Outfit/body.png".into(), false, LocationState::Present),
        ]
    );
}

#[test]
fn a_tag_on_an_extracted_picture_outlives_the_copy_and_moves_to_it_when_the_zip_goes() {
    for zip_goes in [false, true] {
        let mut fx = fixture();
        outfit(fx.root());
        fx.scan();
        let item = fx.only_item();
        let part = fx.library.parts(item, &crate::snapshot::Filter::search("body")).remove(0);
        assert_eq!(part.node.inner_path.as_deref(), Some("Outfit/body.png"));
        let package = snowcase_store::FacetNode { inner_path: Some("Outfit/Outfit.unitypackage!/Assets/Ring.prefab".into()), ..part.node.clone() };
        let neighbour = snowcase_store::FacetNode { inner_path: Some("Outfit/body.png2".into()), ..part.node.clone() };
        fx.library.tag_all(&[part.node.clone(), package.clone(), neighbour.clone()], &["olive"]).unwrap();

        if zip_goes {
            fs::remove_file(fx.root().join("Outfit_v1.0.zip")).unwrap();
        } else {
            fs::remove_dir_all(fx.root().join("Outfit_v1.0")).unwrap();
        }
        fx.scan();

        let found = fx.library.query(&crate::snapshot::Filter::search("olive"), crate::snapshot::SortKey::Name);
        assert_eq!(found.len(), 1, "zip goes: {zip_goes}");
        assert_eq!(fx.library.has_node(&part.node), !zip_goes);
        assert_eq!(fx.library.tags_on(&part.node).is_empty(), zip_goes);
        if zip_goes {
            let moved = fx.library.parts(item, &crate::snapshot::Filter::search("olive"));
            assert_eq!(moved.iter().map(|part| (part.path.as_str(), part.node.inner_path.as_deref())).collect::<Vec<_>>(), [("body.png", None)]);
            let copy = fx.library.files(item).into_iter().find(|view| view.file.file_name == "Outfit.unitypackage").unwrap().blob.id;
            let inside = snowcase_store::FacetNode { item_id: item, blob_id: Some(copy), inner_path: Some("Assets/Ring.prefab".into()) };
            assert_eq!(fx.library.tags_on(&inside).len(), 1);
            assert_eq!(fx.library.tags_on(&neighbour).len(), 1, "another member of the zip keeps its tag");
        }
        let dir = fx._data.path().to_path_buf();
        assert_matches_a_full_reload(&fx.library, &dir);
    }
}

#[test]
fn a_missing_file_that_comes_back_is_present_again() {
    let mut fx = fixture();
    write(fx.root(), "Hair.unitypackage", PACKAGE);
    fx.scan();
    let item = fx.only_item();
    let outside = tempfile::tempdir().unwrap();
    let saved = outside.path().join("Hair.unitypackage");
    fs::rename(fx.root().join("Hair.unitypackage"), &saved).unwrap();
    assert_eq!(fx.scan().missing, 1);

    fs::rename(&saved, fx.root().join("Hair.unitypackage")).unwrap();
    let report = fx.scan();

    assert_eq!(report.new_files, 0);
    assert_eq!(fx.files(item), [("Hair.unitypackage".into(), false, LocationState::Present)]);
}

#[test]
fn every_rescan_keeps_the_snapshot_equal_to_a_full_reload() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    write_zip(fx.root(), "Outfit_v1.1.zip", &[("Outfit/Outfit.unitypackage", b"newer package")]);
    write(fx.root(), "Gloves.unitypackage", PACKAGE);
    fx.scan();
    fs::remove_dir_all(fx.root().join("Outfit_v1.0")).unwrap();
    fs::remove_file(fx.root().join("Gloves.unitypackage")).unwrap();
    fx.scan();

    assert_matches_a_full_reload(&fx.library, fx._data.path());
}

#[test]
fn a_rar_is_an_item_with_its_extracted_copy() {
    let mut fx = fixture();
    write_rar(fx.root(), "Cape.rar", "Cape/Cape.unitypackage", PACKAGE);
    write(fx.root(), "Cape/Cape.unitypackage", PACKAGE);

    let report = fx.scan();

    assert_eq!((report.new_items, report.unsupported.len()), (1, 0));
    let item = fx.only_item();
    let expected =
        [("Cape.rar".into(), false, LocationState::Present), ("Cape/Cape.unitypackage".into(), true, LocationState::Present)];
    assert_eq!(fx.files(item), expected);
    let work: Vec<_> = fx.library.pending_files().into_iter().map(crate::library::run).collect();
    fx.library.apply_work(&work).unwrap();
    assert_eq!(fx.files(item), expected, "the checksum in the RAR agrees");
}

#[test]
fn what_was_read_and_tagged_in_a_copy_stays_when_its_rar_is_found_and_the_copy_goes() {
    let mut fx = fixture();
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, bytes) in [("pathname", &b"Assets/Shop/Cape/Cape.prefab"[..]), ("asset", b"data")] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, format!("{:032x}/{name}", 7), bytes).unwrap();
    }
    let package = builder.into_inner().unwrap().finish().unwrap();
    write(fx.root(), "Cape/Cape.unitypackage", &package);
    let read = |fx: &mut Fixture| {
        fx.scan();
        for pending in [Library::pending_files, Library::pending_contents] {
            let done: Vec<_> = pending(&fx.library).into_iter().map(crate::library::run).collect();
            fx.library.apply_work(&done).unwrap();
        }
    };
    read(&mut fx);
    let item = fx.only_item();
    let search = crate::snapshot::Filter::search("prefab");
    let part = fx.library.parts(item, &search).remove(0);
    fx.library.tag_all(&[part.node], &["olive"]).unwrap();
    let tagged = crate::snapshot::Filter::search("olive");

    write_rar(fx.root(), "Cape.rar", "Cape/Cape.unitypackage", &package);
    read(&mut fx);
    assert_eq!(fx.files(item).len(), 2);
    assert_eq!(fx.library.parts(item, &tagged).len(), 1, "the tag is shown on the part after the RAR joined");

    fs::remove_dir_all(fx.root().join("Cape")).unwrap();
    read(&mut fx);
    assert_eq!(fx.files(item), [("Cape.rar".into(), false, LocationState::Present)]);
    assert_eq!(fx.library.parts(item, &tagged).len(), 1);
    let library = Library::open(fx._data.path()).unwrap();
    assert_eq!(library.parts(item, &search).len(), 1, "the contents are still known after a restart");
}

#[test]
fn scanning_every_root_picks_up_new_files_and_skips_a_root_that_is_not_there() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    let unplugged = tempfile::tempdir().unwrap();
    write(unplugged.path(), "Gloves.unitypackage", PACKAGE);
    fx.library.scan_root(unplugged.path(), CodePage::SimplifiedChinese).unwrap();
    let unplugged_path = unplugged.path().to_path_buf();
    drop(unplugged);
    write(fx.root(), "SAMPLE_CHOKER.rar", b"rar");
    write(fx.root(), "Hair.unitypackage", PACKAGE);

    let report = scan_all(&mut fx.library, None);

    assert_eq!((report.new_items, report.missing), (1, 0), "the missing root's files are not marked missing");
    assert_eq!(report.unsupported, [fx.root().join("SAMPLE_CHOKER.rar").to_string_lossy()]);
    assert!(!unplugged_path.exists());
    let states: Vec<LocationState> = fx
        .library
        .items()
        .iter()
        .flat_map(|item| fx.library.files(item.id))
        .map(|view| view.locations[0].state)
        .collect();
    assert!(states.iter().all(|state| *state == LocationState::Present));
}

#[test]
fn removing_a_root_drops_items_that_live_only_there_and_keeps_the_rest() {
    let mut fx = fixture();
    write(fx.root(), "Hair.unitypackage", PACKAGE);
    write(fx.root(), "Gloves.unitypackage", b"gloves bytes");
    fx.scan();
    let other = tempfile::tempdir().unwrap();
    write(other.path(), "Ribbon.unitypackage", TEXTURE);
    fx.library.scan_root(other.path(), CodePage::SimplifiedChinese).unwrap();
    let id = |library: &Library, title: &str| library.items().iter().find(|item| item.title == title).unwrap().id;
    let (hair, ribbon) = (id(&fx.library, "Hair"), id(&fx.library, "Ribbon"));
    fx.library.merge_items(ribbon, hair).unwrap();
    let root = fx.library.roots()[0].0.id;
    assert_eq!(fx.library.only_in_root(root), 1, "only Gloves lives entirely in the first root");

    fx.library.remove_root(root).unwrap();

    let titles: Vec<&str> = fx.library.items().iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Ribbon"]);
    assert_eq!(fx.library.files(ribbon).len(), 1, "the merged file from the removed root is gone");
    assert_eq!(fx.library.roots().len(), 1);
    assert!(fx.root().join("Hair.unitypackage").exists(), "files on disk are left alone");
    assert_matches_a_full_reload(&fx.library, fx._data.path());
}

#[test]
fn files_under_a_folder_that_could_not_be_read_are_not_called_missing() {
    let mut fixture = fixture();
    outfit(fixture.root());
    write(fixture.root(), "Other/Lamp.unitypackage", b"lamp");
    fixture.scan();
    let files = |library: &Library| -> Vec<(usize, usize)> {
        let views = library.items().iter().map(|item| library.files(item.id));
        views.map(|files| (files.len(), files.iter().flat_map(|file| &file.locations).filter(|l| l.state == LocationState::Present).count())).collect()
    };
    let before = files(&fixture.library);

    for unread in ["", "Outfit_v1.0"] {
        let mut scan = scan::read_root(fixture.root(), CodePage::Other, &fixture.library.archives, &HashSet::new());
        scan.walk.files.retain(|file| !unread.is_empty() && !file.rel_path.starts_with("Outfit_v1.0/"));
        scan.plan.groups.clear();
        scan.walk.errors.push(WalkError { rel_path: unread.into(), message: "gone".into() });
        let copied = fixture.library.snapshot.catalog.locations.iter().find(|location| location.rel_path.ends_with("body.png")).unwrap();
        let (path, modified_ms) = (format!("Copy{}/body.png", unread.len()), copied.modified_ms);
        scan.walk.files.push(FoundFile { rel_path: path, size: TEXTURE.len() as u64, modified_ms, kind: snowcase_formats::FileKind::Image });
        let report = fixture.library.apply_scan(scan).unwrap();
        assert_eq!((report.missing, report.removed_copies, report.moved), (0, 0, 0), "{unread:?}");
        assert_eq!(files(&fixture.library), before);
    }
}

#[test]
fn splitting_an_archive_off_takes_its_extracted_copies_and_tags_and_a_rescan_leaves_it_alone() {
    let mut fx = fixture();
    write_zip(fx.root(), "Set/Coat_v1.2.zip", &[("Coat/Coat.unitypackage", PACKAGE), ("Coat/body.png", TEXTURE)]);
    write(fx.root(), "Set/Coat_v1.2/Coat/Coat.unitypackage", PACKAGE);
    write(fx.root(), "Set/Coat_v1.2/Coat/body.png", TEXTURE);
    write(fx.root(), "Set/Hat.unitypackage", b"hat");
    fx.scan();
    assert_eq!(fx.library.items().len(), 1);
    let set = fx.library.items()[0].id;
    let archive = fx.library.files(set).iter().find(|file| file.file.file_name == "Coat_v1.2.zip").unwrap().blob.id;
    let node = FacetNode { item_id: set, blob_id: Some(archive), inner_path: Some("Coat/Coat.unitypackage!/Assets/Coat.prefab".into()) };
    fx.library.tag(&node, "winter").unwrap();

    let coat = fx.library.split_file(set, archive).unwrap().unwrap();

    assert_eq!(fx.library.item(coat).unwrap().title, "Coat");
    assert_eq!((fx.library.files(set).len(), fx.library.files(coat).len()), (1, 3));
    assert_eq!(fx.library.tags_on(&FacetNode { item_id: coat, ..node }).len(), 1);
    let hat = fx.library.files(set)[0].blob.id;
    assert_eq!(fx.library.split_file(set, hat).unwrap(), None, "the last file stays");
    let report = fx.scan();
    assert_eq!((report.new_items, report.new_files, fx.library.items().len()), (0, 0, 2));
    write_zip(fx.root(), "Set/Coat_v1.2.zip", &[("Coat/Coat.unitypackage", PACKAGE), ("Coat/body.png", TEXTURE), ("Coat/more.png", b"more")]);
    write(fx.root(), "Set/Coat_v1.2/Coat/more.png", b"more");
    fx.scan();
    assert_eq!((fx.library.files(set).len(), fx.library.files(coat).len()), (1, 5), "a new download and a new copy follow the split item");
    fx.library.merge_all(set, &[coat]).unwrap();
    assert_eq!((fx.library.items().len(), fx.library.files(set).len()), (1, 6));
}

#[test]
fn copies_next_to_their_archive_in_one_folder_are_linked_also_for_files_already_known() {
    let mut fx = fixture();
    write(fx.root(), "Coat/Coat/Coat.unitypackage", PACKAGE);
    write(fx.root(), "Coat/Coat/body.png", TEXTURE);
    write(fx.root(), "Coat/readme.txt", b"mine");
    fx.scan();
    let coat = fx.library.items()[0].id;
    let copies = |library: &Library| library.files(coat).iter().filter(|file| file.file.extracted_from_blob_id.is_some()).count();
    assert_eq!(copies(&fx.library), 0);

    write_zip(fx.root(), "Coat/Coat.zip", &[("Coat/Coat.unitypackage", PACKAGE), ("Coat/body.png", TEXTURE)]);
    fx.scan();

    assert_eq!((fx.library.items().len(), fx.library.files(coat).len(), copies(&fx.library)), (1, 4, 2));
    fx.scan();
    assert_eq!(copies(&fx.library), 2);
}

#[test]
fn deleting_an_archive_together_with_its_tagged_copy_does_not_break_the_scan() {
    let mut fx = fixture();
    outfit(fx.root());
    fx.scan();
    let item = fx.library.items()[0].id;
    let archive = fx.library.files(item).iter().find(|file| file.file.file_name == "Outfit_v1.0.zip").unwrap().blob.id;
    let part = FacetNode { item_id: item, blob_id: Some(archive), inner_path: Some("Outfit/Outfit.unitypackage!/Assets/a.prefab".into()) };
    fx.library.tag(&part, "winter").unwrap();
    fs::remove_file(fx.root().join("Outfit_v1.0.zip")).unwrap();
    fs::remove_dir_all(fx.root().join("Outfit_v1.0")).unwrap();

    let report = fx.scan();

    assert_eq!((report.missing, report.removed_copies), (1, 2));
    assert_eq!(fx.library.tags_on(&part)[0].name, "winter", "the tag waits with the missing archive");
    fx.scan();
}

#[test]
fn only_finished_files_of_a_source_folder_outside_unity_projects_ask_for_a_scan() {
    let roots = [(RootId(1), "d:/booth".to_owned()), (RootId(2), "d:/other".to_owned())];
    let projects = ["d:/booth/my world".to_owned()];
    for (path, expected) in [
        ("D:\\BOOTH\\Coat.zip", Some(RootId(1))),
        ("d:/other", Some(RootId(2))),
        ("d:/booth/coat.zip.crdownload", None),
        ("d:/booth/my world/library/x.bin", None),
        ("d:/booth/my world 2/coat.zip", Some(RootId(1))),
        ("d:/booth 2/coat.zip", None),
    ] {
        assert_eq!(changed_root(Path::new(path), &roots, &projects), expected, "{path}");
    }
}

fn scan_all(library: &mut Library, added: Option<PathBuf>) -> ScanReport {
    let mut plan = library.plan_scan(None, added);
    plan.leave_offline();
    let read = plan.read(CodePage::SimplifiedChinese);
    library.apply_scans(read).unwrap()
}

#[test]
fn a_folder_removed_during_the_scan_or_inside_another_one_is_not_written() {
    let mut fx = fixture();
    write(fx.assets.path(), "BOOTH/Hat.unitypackage", PACKAGE);
    write(fx.assets.path(), "Other/Coat.unitypackage", b"coat");
    let (booth, other) = (fx.assets.path().join("BOOTH"), fx.assets.path().join("Other"));
    assert_eq!(scan_all(&mut fx.library, Some(booth.clone())).new_items, 1);
    assert_eq!(scan_all(&mut fx.library, Some(booth.join("Sub"))), ScanReport::default(), "a folder that cannot be read is left out");
    assert_eq!(scan_all(&mut fx.library, Some(fx.assets.path().to_path_buf())).new_items, 0, "it holds a folder that is already there");

    let mut plan = fx.library.plan_scan(None, Some(other));
    let root = fx.library.roots()[0].0.id;
    assert_eq!(plan.asked(), HashSet::from([root]));
    fs::rename(&booth, fx.assets.path().join("Away")).unwrap();
    assert_eq!(plan.leave_offline(), [(root, booth.clone())]);
    fs::rename(fx.assets.path().join("Away"), &booth).unwrap();
    fx.library.apply_scans(plan.read(CodePage::Other)).unwrap();
    assert_eq!((fx.library.items().len(), fx.library.roots().len()), (2, 2));

    let read = fx.library.plan_scan(None, None).read(CodePage::Other);
    fx.library.remove_root(root).unwrap();
    fx.library.apply_scans(read).unwrap();
    assert_eq!((fx.library.items().len(), fx.library.roots().len()), (1, 1), "the removed folder does not come back");
}
