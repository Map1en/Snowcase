use std::fs;
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::GzEncoder;
use zip::write::SimpleFileOptions;

use super::*;
use snowcase_store::FacetKey;
use crate::ingest::names::CodePage;

const PACKAGE: &[u8] = b"package bytes";

fn write(root: &Path, rel_path: &str, bytes: &[u8]) {
    let path = root.join(rel_path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn write_zip(root: &Path, rel_path: &str, members: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(root.join(rel_path)).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in members {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

fn scanned(copy: &[u8]) -> (tempfile::TempDir, tempfile::TempDir, Library) {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    write_zip(assets.path(), "Outfit.zip", &[("Outfit/Outfit.unitypackage", PACKAGE)]);
    write(assets.path(), "Outfit/Outfit/Outfit.unitypackage", copy);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    (data, assets, library)
}

fn tasks(library: &Library) -> Vec<(String, Task)> {
    library
        .pending_files()
        .into_iter()
        .chain(library.pending_contents())
        .map(|work| (work.path.file_name().unwrap().to_string_lossy().into_owned(), work.task))
        .collect()
}

fn run_all(library: &mut Library) -> Vec<Outcome> {
    let files: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&files).unwrap();
    let packages: Vec<Outcome> = library.pending_contents().into_iter().map(run).collect();
    library.apply_work(&packages).unwrap();
    files.into_iter().chain(packages).collect()
}

fn idle(library: &Library) -> bool {
    library.pending_files().is_empty() && library.pending_contents().is_empty()
}

fn copy_is_extracted(library: &Library) -> bool {
    let item = library.items()[0].id;
    library
        .files(item)
        .iter()
        .any(|view| view.file.file_name == "Outfit.unitypackage" && view.file.extracted_from_blob_id.is_some())
}

#[test]
fn a_scan_leaves_fingerprints_for_every_file_and_a_crc_for_each_extracted_copy() {
    let (_data, _assets, library) = scanned(PACKAGE);

    let mut found = tasks(&library);
    found.sort_by(|a, b| a.0.cmp(&b.0));

    assert_eq!(
        found,
        [
            ("Outfit.unitypackage".into(), Task::Fingerprint),
            ("Outfit.unitypackage".into(), Task::Crc { expected: crc32fast::hash(PACKAGE) }),
            ("Outfit.zip".into(), Task::Fingerprint),
        ]
    );
    assert!(library.pending_contents().is_empty(), "packages wait for their fingerprints");
}

#[test]
fn packages_are_read_after_the_files_and_reuse_their_fingerprints() {
    let (data, _assets, mut library) = scanned(PACKAGE);

    let files: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&files).unwrap();

    let fingerprint = |name: &str| {
        let item = library.items()[0].id;
        let view = library.files(item).into_iter().find(|view| view.file.file_name == name).unwrap();
        view.blob.fingerprint.clone().unwrap()
    };
    assert!(library.pending_files().is_empty());
    assert_eq!(
        tasks(&library),
        [(
            "Outfit.unitypackage".into(),
            Task::Package { member: None, bytes: PACKAGE.len() as u64, fingerprint: fingerprint("Outfit.unitypackage"), thumbs: data.path().join("thumbs") },
        )]
    );
}

#[test]
fn applied_results_are_kept_so_nothing_is_left_to_do_even_after_reopening() {
    let (data, _assets, mut library) = scanned(PACKAGE);

    let outcomes = run_all(&mut library);

    assert!(outcomes.iter().all(|outcome| outcome.result.is_ok()));
    assert!(idle(&library));
    assert!(copy_is_extracted(&library));
    let reopened = Library::open(data.path()).unwrap();
    assert!(reopened.snapshot.catalog.blobs.iter().all(|blob| blob.fingerprint.is_some()));
    assert_eq!(reopened.snapshot.catalog, library.snapshot.catalog);
}

#[test]
fn a_copy_whose_crc_differs_is_no_longer_treated_as_extracted() {
    let (_data, _assets, mut library) = scanned(b"PACKAGE BYTES");
    assert!(copy_is_extracted(&library));

    let outcomes = run_all(&mut library);

    assert!(!copy_is_extracted(&library));
    let zipped = outcomes.iter().any(|outcome| {
        outcome.work.path.ends_with("Outfit.zip")
            && matches!(&outcome.work.task, Task::Package { member: Some(member), .. } if member == "Outfit/Outfit.unitypackage")
    });
    assert!(zipped, "the zip's own package is read instead");
    assert!(idle(&library));
}

#[test]
fn a_file_that_cannot_be_read_fails_alone_and_stays_pending() {
    let (_data, assets, mut library) = scanned(PACKAGE);
    fs::remove_file(assets.path().join("Outfit.zip")).unwrap();

    let outcomes = run_all(&mut library);

    let failed: Vec<_> = outcomes.iter().filter(|outcome| outcome.result.is_err()).collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].work.path.file_name().unwrap(), "Outfit.zip");
    assert_eq!(tasks(&library), [("Outfit.zip".into(), Task::Fingerprint)]);
}

fn unitypackage(paths: &[&str]) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (n, path) in paths.iter().enumerate() {
        let guid = format!("{n:032x}");
        for (name, data) in [("pathname", path.as_bytes()), ("asset", b"data".as_slice())] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, format!("{guid}/{name}"), data).unwrap();
        }
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn summaries(library: &Library) -> Vec<(String, usize, Option<String>)> {
    let mut found: Vec<_> = library
        .items()
        .iter()
        .flat_map(|item| library.files(item.id))
        .flat_map(|view| {
            let own = library.package_of(view.file).map(|summary| (view.file.file_name.clone(), summary.clone()));
            let inside = library
                .packages_in(view.blob.id)
                .into_iter()
                .map(|(member, summary)| (member.to_owned(), summary.clone()));
            own.into_iter().chain(inside).collect::<Vec<_>>()
        })
        .map(|(name, summary)| (name, summary.files, summary.root))
        .collect();
    found.sort();
    found
}

#[test]
fn packages_are_read_once_whether_loose_zipped_or_extracted_and_survive_reopening() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    let hair = unitypackage(&["Assets/Shop/Hair/Hair.prefab", "Assets/Shop/Hair/Tex/Hair.png", "Assets/lilToon/Shader/lts.shader"]);
    let outfit = unitypackage(&["Assets/Shop/Outfit/Outfit.prefab"]);
    let ring = unitypackage(&["Assets/Shop/Ring/Ring.prefab"]);
    write(assets.path(), "Hair.unitypackage", &hair);
    write_zip(assets.path(), "Outfit.zip", &[("Outfit/Outfit.unitypackage", &outfit)]);
    write(assets.path(), "Outfit/Outfit/Outfit.unitypackage", &outfit);
    write_zip(assets.path(), "Ring.zip", &[("Ring/Ring.unitypackage", &ring)]);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();

    let reads = run_all(&mut library)
        .iter()
        .filter(|outcome| matches!(outcome.work.task, Task::Package { .. }))
        .count();

    assert_eq!(reads, 3, "the extracted copy stands in for its zip member");
    let expected = vec![
        ("Hair.unitypackage".to_owned(), 3, Some("Assets/Shop/Hair".to_owned())),
        ("Outfit.unitypackage".to_owned(), 1, Some("Assets/Shop/Outfit".to_owned())),
        ("Ring/Ring.unitypackage".to_owned(), 1, Some("Assets/Shop/Ring".to_owned())),
    ];
    assert_eq!(summaries(&library), expected);
    assert!(idle(&library));
    drop(library);
    let mut reopened = Library::open(data.path()).unwrap();
    reopened.scan_root(assets.path(), CodePage::Other).unwrap();
    assert_eq!(summaries(&reopened), expected);
    assert!(idle(&reopened));
}

#[test]
fn a_broken_package_is_remembered_as_failed_and_not_read_again() {
    let (_data, _assets, mut library) = scanned(PACKAGE);

    run_all(&mut library);

    let item = library.items()[0].id;
    let copy = library.files(item).into_iter().find(|view| view.file.file_name == "Outfit.unitypackage").unwrap();
    assert!(library.package_of(copy.file).unwrap().error.is_some());
    assert!(idle(&library));
}

fn shop_of_only_item(library: &Library) -> Vec<String> {
    let item = library.items()[0].id;
    library
        .facets(&item_node(item), FacetKey::Shop)
        .into_iter()
        .map(|facet| facet.value)
        .collect()
}

fn read_one_package(paths: &[&str]) -> (tempfile::TempDir, tempfile::TempDir, Library) {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    write(assets.path(), "Thing.unitypackage", &unitypackage(paths));
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    (data, assets, library)
}

#[test]
fn the_shop_is_the_folder_above_the_one_product_a_package_installs() {
    let (_data, _assets, library) = read_one_package(&[
        "Assets/SampleShop/Mafuyu/Mafuyu.prefab",
        "Assets/SampleShop/Mafuyu/Textures/Body.png",
        "Assets/SampleShop/Mafuyu/Textures/Hair.png",
        "Assets/lilToon/Shader/lts.shader",
    ]);

    assert_eq!(shop_of_only_item(&library), ["SampleShop"]);
    assert_eq!(library.facts(library.items()[0].id).unwrap().shop.as_deref(), Some("SampleShop"));
}

#[test]
fn a_product_folder_split_into_role_folders_names_no_shop() {
    let (_data, _assets, library) = read_one_package(&[
        "Assets/Shinano/Texture/Body.png",
        "Assets/Shinano/FBX/Shinano.fbx",
        "Assets/Shinano/Prefab/Shinano.prefab",
        "Assets/Shinano/Material/Body.mat",
    ]);

    assert!(shop_of_only_item(&library).is_empty());
}

#[test]
fn a_shop_the_user_removed_stays_removed_when_the_package_is_read_again() {
    let (data, assets, mut library) = read_one_package(&["Assets/Shop/Hair/Hair.prefab"]);
    let item = library.items()[0].id;
    library.remove_facet(&item_node(item), FacetKey::Shop, "Shop").unwrap();
    drop(library);
    std::fs::remove_file(data.path().join("cache.db")).unwrap();

    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);

    assert!(shop_of_only_item(&library).is_empty());
}

#[test]
fn items_installing_the_same_package_root_are_offered_for_merging_unless_their_versions_differ() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    let outfit = |file: &str| unitypackage(&[&format!("Assets/Shop/Outfit/{file}")]);
    write(assets.path(), "Outfit_Body.unitypackage", &outfit("Outfit.prefab"));
    write(assets.path(), "Textures/Kisekae_tex.unitypackage", &outfit("Tex.png"));
    write(assets.path(), "Ribbon_v1.0.unitypackage", &unitypackage(&["Assets/Shop/Ribbon/Ribbon.prefab"]));
    write(assets.path(), "Ribbon_v2.0.unitypackage", &unitypackage(&["Assets/Shop/Ribbon/Ribbon2.prefab"]));
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    let id = |title: &str| library.items().iter().find(|item| item.title == title).unwrap().id;

    assert_eq!(library.merge_candidates(id("Outfit_Body")), [id("Textures")]);
    let ribbons: Vec<_> = library.items().iter().filter(|item| item.title == "Ribbon").map(|item| item.id).collect();
    assert_eq!(ribbons.len(), 2);
    assert!(library.merge_candidates(ribbons[0]).is_empty());
}

#[test]
fn searching_finds_a_part_inside_a_package_and_says_where_it_is() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    let bikini = unitypackage(&[
        "Assets/Shop/Bikini/Bikini_Top.prefab",
        "Assets/Shop/Bikini/Anim/Tights_ON.anim",
        "Assets/Shop/Bikini/Tights_Black.prefab",
    ]);
    write_zip(assets.path(), "Sample_Bikini.zip", &[("Sample/Bikini.unitypackage", &bikini)]);
    write(assets.path(), "Hair.unitypackage", &unitypackage(&["Assets/Shop/Hair/Hair.prefab"]));
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);

    let found = library.query(&crate::snapshot::Filter::search("tights"), crate::snapshot::SortKey::Name);

    assert_eq!(found.iter().map(|item| item.title.as_str()).collect::<Vec<_>>(), ["Sample_Bikini"]);
    assert_eq!(
        library.hit(found[0].id, "tights"),
        Some(crate::snapshot::Hit::Package {
            file: "Sample_Bikini.zip".into(),
            package: "Bikini.unitypackage".into(),
            path: "Assets/Shop/Bikini/Tights_Black.prefab".into(),
        })
    );
    let hair = library.items().iter().find(|item| item.title == "Hair").unwrap().id;
    assert_eq!(
        library.hit(hair, "shop"),
        Some(crate::snapshot::Hit::PackageFolder { package: "Hair.unitypackage".into(), folder: "Shop".into() }),
        "a match in the path names the folder, not a file without the word"
    );
    let rank = |id, search: &str| library.relevance(id, search, &library.parts(id, &crate::snapshot::Filter::search(search)));
    assert!(rank(hair, "hair") < rank(found[0].id, "tights") && rank(found[0].id, "tights") < rank(hair, "shop"));
    assert_eq!(
        library.hit(hair, "hair.prefab"),
        Some(crate::snapshot::Hit::Package {
            file: "Hair.unitypackage".into(),
            package: "Hair.unitypackage".into(),
            path: "Assets/Shop/Hair/Hair.prefab".into(),
        })
    );
}

#[test]
fn every_matching_part_is_listed_once_with_the_picture_stored_while_reading() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    let paths = ["Assets/Shop/Ring/Textures/Ring.png", "Assets/Shop/Ring/Ring_10.prefab", "Assets/Shop/Ring/Ring_2.prefab", "Assets/Shop/Ring/Box.prefab"];
    for (n, path) in paths.iter().enumerate() {
        let mut members = vec![("pathname", path.as_bytes()), ("asset", b"data".as_slice())];
        if path.ends_with(".prefab") {
            members.push(("preview.png", path.as_bytes()));
        }
        for (name, bytes) in members {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, format!("{n:032x}/{name}"), bytes).unwrap();
        }
    }
    let package = builder.into_inner().unwrap().finish().unwrap();
    write_zip(assets.path(), "Rings.zip", &[("Rings/Rings.unitypackage", &package)]);
    write(assets.path(), "Rings/Rings/Rings.unitypackage", &package);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    let id = library.items()[0].id;
    let parts = |library: &Library, search: &str| {
        library.parts(id, &crate::snapshot::Filter::search(search)).into_iter().map(|part| (part.name().to_owned(), part.stands_alone)).collect::<Vec<_>>()
    };

    assert_eq!(library.items().len(), 1);
    let expected = [("Ring_2.prefab".to_owned(), true), ("Ring_10.prefab".to_owned(), true), ("Ring.png".to_owned(), false)];
    assert_eq!(parts(&library, " ring"), expected, "the folder name alone does not make Box.prefab a match");
    assert!(parts(&library, "").is_empty());
    let picture = |library: &Library| {
        let part = library.parts(id, &crate::snapshot::Filter::search("Ring_2")).remove(0);
        fs::read(library.preview_path(&part.preview.unwrap())).unwrap()
    };
    assert_eq!(picture(&library), paths[2].as_bytes());
    drop(library);

    let reopened = Library::open(data.path()).unwrap();
    assert_eq!(parts(&reopened, "ring"), expected);
    assert_eq!(picture(&reopened), paths[2].as_bytes());
}

#[test]
fn files_with_the_same_name_are_all_listed_and_of_two_equal_paths_the_tagged_one_is_shown() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    write(assets.path(), "Rings/Black/body.png", b"black");
    write(assets.path(), "Rings/White/body.png", b"white");
    write(assets.path(), "Rings/A.unitypackage", &unitypackage(&["Assets/Shop/Rings/Ring.prefab", "Assets/Shop/Rings/A.mat"]));
    write(assets.path(), "Rings/B.unitypackage", &unitypackage(&["Assets/Shop/Rings/Ring.prefab", "Assets/Shop/Rings/B.mat"]));
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    let id = library.items()[0].id;

    assert_eq!(library.parts(id, &crate::snapshot::Filter::search("body")).len(), 2);
    let shown = library.parts(id, &crate::snapshot::Filter::search("ring.prefab"));
    assert_eq!(shown.len(), 1);
    let packages = library.files(id).into_iter().filter(|view| view.file.file_name.ends_with(".unitypackage")).map(|view| view.blob.id);
    let other = packages.filter(|blob| Some(*blob) != shown[0].node.blob_id).next().unwrap();
    let hidden = snowcase_store::FacetNode { blob_id: Some(other), ..shown[0].node.clone() };
    library.tag(&hidden, "olive").unwrap();

    let shown = library.parts(id, &crate::snapshot::Filter::search("ring.prefab"));
    assert_eq!((shown.len(), &shown[0].node), (1, &hidden));
}

#[test]
fn pictures_deleted_from_the_cache_folder_are_read_again_after_reopening() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, bytes) in [("pathname", b"Assets/Shop/Ring/Ring.prefab".as_slice()), ("asset", b"data"), ("preview.png", b"picture")] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, format!("{:032x}/{name}", 1), bytes).unwrap();
    }
    write(assets.path(), "Ring.unitypackage", &builder.into_inner().unwrap().finish().unwrap());
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    let id = library.items()[0].id;
    let picture = |library: &Library| library.preview_path(library.parts(id, &crate::snapshot::Filter::search("ring"))[0].preview.as_deref().unwrap());
    assert!(picture(&library).exists());
    drop(library);

    fs::remove_dir_all(data.path().join("thumbs")).unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.check_thumbs();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    assert!(picture(&library).exists());
    drop(library);
    assert!(Library::open(data.path()).unwrap().pending_contents().is_empty());

    fs::write(data.path().join("blocked"), b"a file where the folder should be").unwrap();
    let work = Work {
        blob_id: BlobId(1),
        path: assets.path().join("Ring.unitypackage"),
        size: 1,
        task: Task::Package { member: None, bytes: 1, fingerprint: "x".into(), thumbs: data.path().join("blocked") },
    };
    assert!(run(work).result.is_err(), "a package whose pictures could not be saved is not done");
}

#[test]
fn a_tag_on_one_part_finds_that_part_and_outlives_the_extracted_copy() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    let rings = unitypackage(&["Assets/Shop/Rings/Ring_01.prefab", "Assets/Shop/Rings/Ring_07.prefab"]);
    write_zip(assets.path(), "Rings.zip", &[("Rings/Rings.unitypackage", &rings)]);
    write(assets.path(), "Rings/Rings/Rings.unitypackage", &rings);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    let id = library.items()[0].id;
    let names = |library: &Library, search: &str| library.parts(id, &crate::snapshot::Filter::search(search)).iter().map(|part| part.name().to_owned()).collect::<Vec<_>>();
    let seventh = library.parts(id, &crate::snapshot::Filter::search("Ring_07")).remove(0).node;
    assert_eq!(seventh.inner_path.as_deref(), Some("Rings/Rings.unitypackage!/Assets/Shop/Rings/Ring_07.prefab"));

    library.tag(&seventh, "olive branch").unwrap();

    assert_eq!(names(&library, "olive"), ["Ring_07.prefab"]);
    assert_eq!(library.parts(id, &crate::snapshot::Filter::search("olive"))[0].tags, ["olive branch"]);
    assert!(library.item_tags(id).is_empty());
    let found = library.query(&crate::snapshot::Filter::search("olive"), crate::snapshot::SortKey::Name);
    assert_eq!(found.iter().map(|item| item.id).collect::<Vec<_>>(), [id]);

    fs::remove_dir_all(assets.path().join("Rings")).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    assert_eq!(library.files(id).len(), 1);
    assert_eq!(names(&library, "olive"), ["Ring_07.prefab"]);

    let tag = library.tags_on(&seventh)[0].id;
    library.untag(&seventh, tag).unwrap();
    assert!(names(&library, "olive").is_empty());
}

fn license_reads(outcomes: &[Outcome]) -> Vec<(String, Option<String>)> {
    let mut reads: Vec<_> = outcomes
        .iter()
        .filter_map(|outcome| match &outcome.work.task {
            Task::License { member, .. } => {
                Some((outcome.work.path.file_name().unwrap().to_string_lossy().into_owned(), member.clone()))
            }
            _ => None,
        })
        .collect();
    reads.sort();
    reads
}

#[test]
fn license_pdfs_are_read_once_loose_or_zipped_and_unreadable_ones_are_not_retried() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    write_zip(
        assets.path(),
        "Outfit.zip",
        &[
            ("Outfit/Outfit.unitypackage", PACKAGE),
            ("Outfit/利用規約.pdf", b"not a pdf"),
            ("Outfit/Readme.txt", b"readme"),
            ("__MACOSX/Outfit/._利用規約.pdf", b"resource fork"),
        ],
    );
    write(assets.path(), "Hair/Hair.unitypackage", PACKAGE);
    write(assets.path(), "Hair/TermsOfUse_ja.PDF", b"not a pdf either");
    write(assets.path(), "Hair/._TermsOfUse_ja.PDF", b"resource fork");
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();

    let outcomes = run_all(&mut library);

    assert_eq!(
        license_reads(&outcomes),
        [
            ("Outfit.zip".to_owned(), Some("Outfit/利用規約.pdf".to_owned())),
            ("TermsOfUse_ja.PDF".to_owned(), None),
        ]
    );
    assert!(library.items().iter().all(|item| library.licenses_of(item.id).is_empty()));
    assert!(idle(&library));
    drop(library);
    let mut reopened = Library::open(data.path()).unwrap();
    reopened.scan_root(assets.path(), CodePage::Other).unwrap();
    assert!(idle(&reopened));
}

#[test]
fn a_recognized_license_belongs_to_its_item_and_survives_reopening() {
    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    write(assets.path(), "Hair/Hair.unitypackage", PACKAGE);
    write(assets.path(), "Hair/利用規約.pdf", b"stand-in for a license pdf");
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    let files: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&files).unwrap();
    let text = "2. 利用条件\n A. 個人による利用\n 非営利目的に限り許可します\n3. 特記事項\n X. 特記事項\n なし\n\
                4. 権利者\nこの利用規約は、VN3ライセンスVer.1.10のテンプレートを利用して、サンプルによって作成されました。";
    let license = parse_vn3(text).unwrap();
    let work = library
        .pending_contents()
        .into_iter()
        .find(|work| matches!(work.task, Task::License { .. }))
        .unwrap();
    assert!(matches!(work.task, Task::License { member: None, .. }));

    library
        .apply_work(&[Outcome { work, result: Ok(Done::License(Ok(Some(license.clone())))) }])
        .unwrap();

    let item = library.items()[0].id;
    assert_eq!(library.licenses_of(item).iter().map(|found| found.license).collect::<Vec<_>>(), [&license]);
    drop(library);
    let reopened = Library::open(data.path()).unwrap();
    assert_eq!(reopened.licenses_of(item).iter().map(|found| found.license).collect::<Vec<_>>(), [&license]);
    assert!(!reopened.pending_contents().iter().any(|work| matches!(work.task, Task::License { .. })));
}

#[test]
fn a_license_filter_drops_only_items_whose_every_license_says_no() {
    use crate::ingest::vn3::{Vn3Answer, Vn3Item};
    use crate::snapshot::{Filter, LicenseCondition, LicenseMarks, SortKey};

    let data = tempfile::tempdir().unwrap();
    let assets = tempfile::tempdir().unwrap();
    write(assets.path(), "Hair/Hair.unitypackage", PACKAGE);
    write(assets.path(), "Hair/terms_a.pdf", b"first license");
    write(assets.path(), "Hair/terms_b.pdf", b"second license");
    write(assets.path(), "Shoes/Shoes.unitypackage", b"other package");
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    let files: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&files).unwrap();
    let vn3 = |personal: &str, notes: &str| {
        parse_vn3(&format!(
            "2. 利用条件\n A. 個人による利用\n {personal}\n3. 特記事項\n X. 特記事項\n {notes}\n\
             4. 権利者\nこの利用規約は、VN3ライセンスVer.1.10のテンプレートを利用して、サンプルによって作成されました。"
        ))
        .unwrap()
    };
    let outcomes: Vec<Outcome> = library
        .pending_contents()
        .into_iter()
        .filter(|work| matches!(work.task, Task::License { .. }))
        .map(|work| {
            let license = if work.path.ends_with("terms_a.pdf") {
                vn3("非営利目的に限り許可します", "なし")
            } else {
                vn3("営利・非営利の目的問わず利用を許可します", "NFTとしての利用は禁止します")
            };
            Outcome { work, result: Ok(Done::License(Ok(Some(license)))) }
        })
        .collect();
    library.apply_work(&outcomes).unwrap();
    let find = |title: &str| library.items().iter().find(|item| item.title.contains(title)).unwrap().id;
    let (hair, shoes) = (find("Hair"), find("Shoes"));
    let personal = |accepted: &[Vn3Answer]| {
        vec![LicenseCondition { item: Vn3Item::PersonalUse, accepted: accepted.to_vec() }]
    };
    let shown = |conditions: Vec<LicenseCondition>| {
        let filter = Filter { license: conditions, ..Filter::default() };
        library.query(&filter, SortKey::Name).iter().map(|item| item.id).collect::<Vec<_>>()
    };

    assert_eq!(library.licenses_of(hair).len(), 2);
    assert_eq!(
        library.license_marks(hair, &personal(&[Vn3Answer::AnyPurpose])),
        Some(LicenseMarks { unsure: false, notes: true, multiple: true })
    );
    assert_eq!(
        library.license_marks(hair, &personal(&[Vn3Answer::NonCommercialOnly])),
        Some(LicenseMarks { unsure: false, notes: false, multiple: true })
    );
    let corporate = vec![LicenseCondition { item: Vn3Item::CorporateUse, accepted: vec![Vn3Answer::AnyPurpose] }];
    assert_eq!(library.license_marks(hair, &corporate).map(|marks| marks.unsure), Some(true));
    assert_eq!(
        library.license_marks(shoes, &personal(&[Vn3Answer::Deny])),
        Some(LicenseMarks { unsure: true, ..LicenseMarks::default() })
    );
    assert_eq!(shown(personal(&[Vn3Answer::Deny])), [shoes]);
    assert_eq!(shown(personal(&[Vn3Answer::AnyPurpose])).len(), 2);
}

#[test]
fn an_item_without_a_store_picture_shows_its_promotion_picture_or_the_preview_of_a_prefab() {
    const PIXEL: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0,
        0x90, 0x77, 0x53, 0xde, 0, 0, 0, 12, b'I', b'D', b'A', b'T', 8, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0, 0, 3, 1, 1, 0, 0x18, 0xdd,
        0x8d, 0xb0, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
    ];
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (n, path, preview) in [(1, "Assets/Shop/Ring/Ring_Black.prefab", b"black".as_slice()), (2, "Assets/Shop/Ring/Ring.prefab", b"plain")] {
        for (name, bytes) in [("pathname", path.as_bytes()), ("asset", b"data"), ("preview.png", preview)] {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, format!("{n:032x}/{name}"), bytes).unwrap();
        }
    }
    let package = builder.into_inner().unwrap().finish().unwrap();
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(assets.path(), "Ring.unitypackage", &package);
    write_zip(assets.path(), "Coat.zip", &[("Coat/Coat.unitypackage", &package), ("Coat/Tex/thumbnail_old.png", b"x"), ("Coat/サムネイル.png", PIXEL)]);
    write_zip(assets.path(), "Hat.zip", &[("Hat/Hat.unitypackage", &package), ("Hat/avatar thumbnail.jpg", b"broken")]);
    write(assets.path(), "Shoes/Shoes.fbx", b"fbx");
    write(assets.path(), "Shoes/Shoes_Thumbnail.PNG", PIXEL);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    run_all(&mut library);
    let cover = |library: &Library, title: &str| {
        let id = library.items().iter().find(|item| item.title == title).unwrap().id;
        assert_eq!(library.cover_path(id), None, "a found picture is not the user's cover");
        fs::read(library.found_cover_path(id).unwrap()).unwrap()
    };

    assert_eq!(cover(&library, "Ring"), b"plain");
    assert!(cover(&library, "Coat").starts_with(b"\x89PNG"));
    assert!(cover(&library, "Shoes").starts_with(b"\x89PNG"));
    assert_eq!(cover(&library, "Hat"), b"plain", "a picture that does not open falls back to the preview");
    assert!(idle(&library));
    drop(library);
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    assert!(idle(&library), "nothing is read twice");
    assert_eq!(cover(&library, "Ring"), b"plain");
}
