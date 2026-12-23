use std::fs;

use snowcase_store::LocationState;

use super::*;
use crate::ingest::files::*;
use crate::snapshot::*;
use snowcase_formats::FileKind;
use snowcase_store::*;

fn file(name: &str, size: u64, kind: FileKind) -> FileInfo {
    FileInfo {
        path: format!("D:/BOOTH/{name}"),
        name: name.to_owned(),
        size,
        modified_ms: 1,
        kind,
    }
}

fn sample() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    library
        .import(vec![
            file("Gloves.unitypackage", 30, FileKind::UnityPackage),
            file("Hair.zip", 50, FileKind::Archive),
            file("cover.png", 10, FileKind::Image),
        ])
        .unwrap();
    (dir, library)
}

fn id_of(library: &Library, title: &str) -> ItemId {
    library.items().iter().find(|item| item.title == title).unwrap().id
}

fn titles<'a>(items: &[&'a Item]) -> Vec<&'a str> {
    items.iter().map(|item| item.title.as_str()).collect()
}

#[test]
fn inspect_file_reads_size_name_kind_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Outfit.unitypackage");
    fs::write(&path, [0x1f, 0x8b, 0x08, 0x00, 0x00]).unwrap();

    let info = inspect_file(&path).unwrap();

    assert_eq!(info.name, "Outfit.unitypackage");
    assert_eq!(info.size, 5);
    assert_eq!(info.kind, FileKind::UnityPackage);
    assert!(info.modified_ms > 0);
}

#[test]
fn inspect_file_rejects_directories_and_missing_paths() {
    let dir = tempfile::tempdir().unwrap();

    assert!(matches!(inspect_file(dir.path()), Err(InspectError::NotAFile(_))));
    assert!(matches!(
        inspect_file(&dir.path().join("missing.zip")),
        Err(InspectError::Io { .. })
    ));
}

#[test]
fn collect_files_walks_folders_in_name_order() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("Gloves");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("b.png"), b"").unwrap();
    fs::write(nested.join("a.unitypackage"), b"").unwrap();
    let loose = dir.path().join("hair.zip");
    fs::write(&loose, b"").unwrap();

    let files = collect_files(&[loose.clone(), dir.path().join("Gloves")]);

    assert_eq!(files, [loose, nested.join("a.unitypackage"), nested.join("b.png")]);
}

#[test]
fn import_creates_one_item_per_new_file_and_persists_it() {
    let (dir, mut library) = sample();

    let again = library
        .import(vec![
            file("Hair.zip", 50, FileKind::Archive),
            file("Boots.fbx", 5, FileKind::Model),
            file("Boots.fbx", 5, FileKind::Model),
        ])
        .unwrap();
    assert_eq!(again, 1);
    drop(library);

    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.count(&Scope::All), 4);
    let gloves = id_of(&library, "Gloves");
    let files = library.files(gloves);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].file.file_name, "Gloves.unitypackage");
    assert_eq!(files[0].file.extracted_from_blob_id, None);
    assert_eq!(files[0].blob.kind, BlobKind::UnityPackage);
    assert_eq!(library.location_path(files[0].locations[0]), "D:/BOOTH/Gloves.unitypackage");
    assert_eq!(files[0].locations[0].state, LocationState::Present);
}

fn values(names: &[&str]) -> Vec<FacetValue> {
    names
        .iter()
        .map(|name| FacetValue {
            value: (*name).to_owned(),
            target_item_id: None,
        })
        .collect()
}

fn shown(library: &Library, node: &FacetNode, key: FacetKey) -> Vec<(String, FacetOrigin)> {
    library
        .facets(node, key)
        .into_iter()
        .map(|facet| (facet.value, facet.origin))
        .collect()
}

fn outfit() -> (tempfile::TempDir, Library, FacetNode, FacetNode, FacetNode) {
    let (dir, library) = sample();
    let gloves = id_of(&library, "Gloves");
    let blob_id = library.files(gloves)[0].blob.id;
    let item = item_node(gloves);
    let file = FacetNode {
        item_id: gloves,
        blob_id: Some(blob_id),
        inner_path: None,
    };
    let prefab = FacetNode {
        inner_path: Some("Gloves.unitypackage!/Assets/Shop/Black.prefab".into()),
        ..file.clone()
    };
    (dir, library, item, file, prefab)
}

#[test]
fn facets_inherit_down_the_tree_and_the_nearest_node_wins_as_a_whole() {
    let (_dir, mut library, item, file, prefab) = outfit();
    library.set_auto_facets(&item, FacetKey::Target, &values(&["Manuka", "Kikyo"])).unwrap();

    let inherited = library.facets(&prefab, FacetKey::Target);
    assert_eq!(inherited.len(), 2);
    assert_eq!(inherited[0].from, item);

    library.set_auto_facets(&file, FacetKey::Target, &values(&["Karin"])).unwrap();
    assert_eq!(shown(&library, &prefab, FacetKey::Target), [("Karin".into(), FacetOrigin::Auto)]);
    assert_eq!(library.facets(&prefab, FacetKey::Target)[0].from, file);
    assert_eq!(shown(&library, &item, FacetKey::Target).len(), 2);
    assert!(library.facets(&prefab, FacetKey::Color).is_empty());
}

#[test]
fn recognising_again_never_overrides_a_user_value() {
    let (_dir, mut library, item, _file, prefab) = outfit();
    library.set_auto_facets(&item, FacetKey::Color, &values(&["black"])).unwrap();
    library.set_user_facets(&item, FacetKey::Color, &values(&["navy"])).unwrap();

    library.set_auto_facets(&item, FacetKey::Color, &values(&["white"])).unwrap();

    assert_eq!(shown(&library, &prefab, FacetKey::Color), [("navy".into(), FacetOrigin::User)]);
}

#[test]
fn a_removed_value_does_not_come_back_when_recognising_again() {
    let (_dir, mut library, item, file, _prefab) = outfit();
    library.set_auto_facets(&item, FacetKey::Target, &values(&["Manuka", "Kikyo"])).unwrap();

    library.remove_facet(&item, FacetKey::Target, "Manuka").unwrap();
    library.set_auto_facets(&item, FacetKey::Target, &values(&["Manuka", "Kikyo"])).unwrap();

    assert_eq!(shown(&library, &file, FacetKey::Target), [("Kikyo".into(), FacetOrigin::Auto)]);
}

#[test]
fn removing_an_inherited_value_on_a_child_hides_it_only_below_that_child() {
    let (_dir, mut library, item, file, prefab) = outfit();
    library.set_auto_facets(&item, FacetKey::Target, &values(&["Manuka", "Kikyo"])).unwrap();

    library.remove_facet(&file, FacetKey::Target, "Manuka").unwrap();

    assert_eq!(shown(&library, &prefab, FacetKey::Target), [("Kikyo".into(), FacetOrigin::Auto)]);
    assert_eq!(shown(&library, &item, FacetKey::Target).len(), 2);
}

#[test]
#[should_panic(expected = "takes a single value")]
fn a_single_valued_key_rejects_several_values() {
    let (_dir, mut library, item, _file, _prefab) = outfit();
    library.set_auto_facets(&item, FacetKey::Color, &values(&["black", "white"])).unwrap();
}

#[test]
fn a_new_library_starts_with_one_default_folder_and_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    {
        let library = Library::open(dir.path()).unwrap();
        let names: Vec<_> = library.folder_tree().iter().map(|row| row.folder.name.clone()).collect();
        assert_eq!(names, [DEFAULT_FOLDER]);
        assert!(library.items().is_empty());
    }

    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.folder_tree().len(), 1);
}

#[test]
fn query_sorts_by_newest_name_or_size() {
    let (_dir, library) = sample();

    assert_eq!(
        titles(&library.query(&Filter::default(), SortKey::Added)),
        ["cover", "Hair", "Gloves"]
    );
    assert_eq!(
        titles(&library.query(&Filter::default(), SortKey::Name)),
        ["cover", "Gloves", "Hair"]
    );
    assert_eq!(
        titles(&library.query(&Filter::default(), SortKey::Size)),
        ["Hair", "Gloves", "cover"]
    );
    assert_eq!(
        titles(&library.query(&Filter::default(), SortKey::Kind)),
        ["cover", "Gloves", "Hair"]
    );
}

#[test]
fn query_sorts_items_without_a_shop_or_version_last_and_by_name() {
    let (_dir, mut library) = sample();
    let hair = id_of(&library, "Hair");
    library.set_user_facets(&item_node(hair), FacetKey::Version, &values(&["2"])).unwrap();

    assert_eq!(
        titles(&library.query(&Filter::default(), SortKey::Version)),
        ["Hair", "cover", "Gloves"]
    );
    assert_eq!(
        titles(&library.query(&Filter::default(), SortKey::Shop)),
        ["cover", "Gloves", "Hair"]
    );
}

#[test]
fn query_combines_scope_with_search_over_titles_tags_and_file_names() {
    let (_dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    let hair = id_of(&library, "Hair");
    let kikyo = library.tag(&item_node(hair), " Kikyo ").unwrap().unwrap();
    let folder = library.create_folder(None, "Avatars").unwrap().unwrap();
    library.put_in_folder(gloves, folder).unwrap();

    let query = |filter: Filter| titles(&library.query(&filter, SortKey::Name));
    assert_eq!(query(Filter::search(" KIKYO ")), ["Hair"]);
    assert_eq!(query(Filter::search(".unitypackage")), ["Gloves"]);
    assert_eq!(query(Filter { tag: Some(kikyo), ..Filter::default() }), ["Hair"]);
    assert_eq!(query(Filter::scope(Scope::Folder(folder))), ["Gloves"]);
}

#[test]
fn blank_tags_and_folders_are_ignored_and_sibling_folders_are_unique() {
    let (_dir, mut library) = sample();
    let hair = id_of(&library, "Hair");

    assert_eq!(library.tag(&item_node(hair), "   ").unwrap(), None);
    assert_eq!(library.create_folder(None, " ").unwrap(), None);
    let avatars = library.create_folder(None, "Avatars").unwrap();
    assert_eq!(library.create_folder(None, " avatars ").unwrap(), avatars);
    let kikyo = library.create_folder(avatars, "Kikyo").unwrap();
    library.create_folder(None, "Shaders").unwrap();

    let tree: Vec<_> = library
        .folder_tree()
        .iter()
        .map(|row| (row.folder.name.as_str(), row.depth))
        .collect();
    assert_eq!(tree, [("Default", 0), ("Avatars", 0), ("Kikyo", 1), ("Shaders", 0)]);
    assert_ne!(kikyo, avatars);
}

#[test]
fn tag_counts_skip_tags_no_item_uses_any_more() {
    let (_dir, mut library) = sample();
    let hair = id_of(&library, "Hair");
    let gloves = id_of(&library, "Gloves");
    let outfit = library.tag(&item_node(hair), "outfit").unwrap().unwrap();
    library.tag(&item_node(gloves), "outfit").unwrap();

    library.untag(&item_node(hair), outfit).unwrap();
    assert_eq!(library.tag_counts().len(), 1);
    library.untag(&item_node(gloves), outfit).unwrap();

    assert!(library.tag_counts().is_empty());
}

fn assert_matches_a_full_reload(library: &Library, dir: &std::path::Path) {
    let incremental = library.snapshot();
    let reloaded = Library::open(dir).unwrap().snapshot();
    assert_eq!(incremental.catalog, reloaded.catalog);
    assert_eq!(incremental.facts, reloaded.facts);
}

#[test]
fn every_write_keeps_the_snapshot_equal_to_a_full_reload() {
    let (dir, mut library) = sample();
    assert_matches_a_full_reload(&library, dir.path());
    let gloves = id_of(&library, "Gloves");
    let hair = id_of(&library, "Hair");

    let outfit = library.tag(&item_node(gloves), "outfit").unwrap().unwrap();
    library.tag(&item_node(hair), "outfit").unwrap();
    assert_matches_a_full_reload(&library, dir.path());
    library.untag(&item_node(gloves), outfit).unwrap();
    let folder = library.create_folder(None, "Avatars").unwrap().unwrap();
    library.put_in_folder(hair, folder).unwrap();
    library.put_in_folder(gloves, folder).unwrap();
    library.remove_from_folder(gloves, folder).unwrap();
    library
        .update_item(
            hair,
            &ItemChanges {
                title: Some("Long Hair".into()),
                ..Default::default()
            },
        )
        .unwrap();
    library
        .set_auto_facets(&item_node(hair), FacetKey::Target, &values(&["Manuka", "Kikyo"]))
        .unwrap();
    library.remove_facet(&item_node(hair), FacetKey::Target, "Kikyo").unwrap();
    library
        .import(vec![
            file("Boots.fbx", 5, FileKind::Model),
            file("Hair.zip", 50, FileKind::Archive),
        ])
        .unwrap();

    assert_matches_a_full_reload(&library, dir.path());
}

#[test]
fn a_tag_on_a_file_finds_its_item_and_spellings_share_one_tag() {
    let (_dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    let blob_id = library.files(gloves)[0].blob.id;
    let file = FacetNode {
        item_id: gloves,
        blob_id: Some(blob_id),
        inner_path: None,
    };

    let olive = library.tag(&file, "Olive Branch").unwrap().unwrap();
    let again = library.tag(&item_node(gloves), " ＯＬＩＶＥ branch ").unwrap().unwrap();

    assert_eq!(olive, again);
    assert_eq!(library.snapshot().catalog.tags[0].name, "Olive Branch");
    let tagged = Filter { tag: Some(olive), ..Filter::default() };
    assert_eq!(titles(&library.query(&tagged, SortKey::Name)), ["Gloves"]);
    assert_eq!(titles(&library.query(&Filter::search("olive"), SortKey::Name)), ["Gloves"]);
    assert_eq!(
        library.hit(gloves, "oliv"),
        Some(Hit::Tag { name: "Olive Branch".into(), file: Some("Gloves.unitypackage".into()) })
    );
    library.untag(&item_node(gloves), olive).unwrap();
    assert!(library.item_tags(gloves).is_empty());
    assert_eq!(titles(&library.query(&tagged, SortKey::Name)), ["Gloves"]);
}

#[test]
fn several_items_and_files_are_tagged_and_filed_in_one_go() {
    let (dir, mut library) = sample();
    let (gloves, hair) = (id_of(&library, "Gloves"), id_of(&library, "Hair"));
    let file = FacetNode { item_id: gloves, blob_id: Some(library.files(gloves)[0].blob.id), inner_path: None };

    library.tag_all(&[item_node(hair), file.clone()], &["winter", " ", "Black"]).unwrap();
    let folder = library.create_folder(None, "Ready").unwrap().unwrap();
    library.put_all_in_folder(&[gloves, hair], folder).unwrap();

    let tags = |node: &FacetNode| library.tags_on(node).iter().map(|tag| tag.name.clone()).collect::<Vec<_>>();
    assert_eq!(tags(&item_node(hair)), ["winter", "Black"]);
    assert_eq!(tags(&file), ["winter", "Black"]);
    assert!(tags(&item_node(gloves)).is_empty());
    assert_eq!(library.count(&Scope::Folder(folder)), 2);
    assert_matches_a_full_reload(&library, dir.path());

    let gone = FacetNode { item_id: gloves, blob_id: Some(snowcase_store::BlobId(9999)), inner_path: None };
    assert!(!library.has_node(&gone));
    assert!(library.tag_all(&[item_node(hair), gone], &["summer"]).is_err());
    assert_eq!(library.tags_on(&item_node(hair)).len(), 2, "a failed batch changes nothing");
}

fn facet(value: &str) -> FacetValue {
    FacetValue {
        value: value.into(),
        target_item_id: None,
    }
}

#[test]
fn attributes_are_found_by_search_until_they_are_removed() {
    let (_dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    library
        .set_auto_facets(&item_node(gloves), FacetKey::Target, &[facet("Mafuyu"), facet("Cian")])
        .unwrap();
    let found = |library: &Library| library.query(&Filter::search("cian"), SortKey::Name).len();

    assert_eq!(found(&library), 1);
    assert_eq!(library.hit(gloves, "cia"), Some(Hit::Attribute("Cian".into())));
    library.remove_facet(&item_node(gloves), FacetKey::Target, "Cian").unwrap();
    assert_eq!(found(&library), 0);
}

#[test]
fn hints_name_other_versions_of_the_same_title() {
    let (_dir, mut library) = sample();
    library
        .import(vec![FileInfo {
            path: "D:/BOOTH/old/Gloves.unitypackage".into(),
            ..file("Gloves.unitypackage", 31, FileKind::UnityPackage)
        }])
        .unwrap();
    let ids: Vec<ItemId> = library.items().iter().filter(|item| item.title == "Gloves").map(|item| item.id).collect();
    library.set_auto_facets(&item_node(ids[0]), FacetKey::Version, &[facet("1.0")]).unwrap();
    library.set_auto_facets(&item_node(ids[1]), FacetKey::Version, &[facet("1.1")]).unwrap();

    assert_eq!(library.hints(ids[0]).versions, [(ids[1], "1.1".to_owned())]);
    assert_eq!(library.hints(ids[1]).versions, [(ids[0], "1.0".to_owned())]);
    assert!(library.hints(id_of(&library, "Hair")).versions.is_empty());
}

#[test]
fn tag_suggestions_offer_close_spellings_most_used_first() {
    let (_dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    let hair = id_of(&library, "Hair");
    library.tag(&item_node(gloves), "Black Tights").unwrap();
    library.tag(&item_node(hair), "Black Tights").unwrap();
    library.tag(&item_node(hair), "Black").unwrap();
    library.tag(&item_node(hair), "Olive").unwrap();

    let names = |draft: &str| -> Vec<String> {
        library.suggest_tags(draft, id_of(&library, "cover")).iter().map(|(tag, _)| tag.name.clone()).collect()
    };
    assert_eq!(names("black tights long"), ["Black Tights", "Black"]);
    assert_eq!(names("ＢＬＡＣＫ"), ["Black Tights"]);
    assert_eq!(names("o"), Vec::<String>::new());
    assert_eq!(names(""), ["Black Tights", "Black", "Olive"]);
}

#[test]
fn merging_moves_files_tags_folders_and_user_values_and_drops_the_other_item() {
    let (dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    let hair = id_of(&library, "Hair");
    let hair_blob = library.files(hair)[0].blob.id;
    let hair_file = FacetNode {
        item_id: hair,
        blob_id: Some(hair_blob),
        inner_path: None,
    };
    let value = |text: &str| FacetValue {
        value: text.into(),
        target_item_id: None,
    };
    library.tag(&item_node(hair), "winter").unwrap();
    library.tag(&hair_file, "olive").unwrap();
    let folder = library.create_folder(None, "Avatars").unwrap().unwrap();
    library.put_in_folder(hair, folder).unwrap();
    library.set_user_facets(&item_node(hair), FacetKey::Category, &[value("hair")]).unwrap();
    library.set_auto_facets(&item_node(hair), FacetKey::Shop, &[value("Old Shop")]).unwrap();
    library.set_auto_facets(&item_node(gloves), FacetKey::Shop, &[value("Shop")]).unwrap();

    let noted = |text: &str| ItemChanges { note: Some(text.into()), title: None };
    library.update_item(hair, &noted("goes with the coat")).unwrap();
    library.update_item(gloves, &noted("winter")).unwrap();

    library.merge_items(gloves, hair).unwrap();

    assert_eq!(library.item(gloves).unwrap().note, "winter\ngoes with the coat");
    assert!(library.item(hair).is_none());
    assert_eq!(library.files(gloves).len(), 2);
    assert!(library.item_tags(gloves).iter().any(|tag| tag.name == "winter"));
    assert_eq!(library.file_tags(gloves, hair_blob)[0].name, "olive");
    assert_eq!(library.folders_of(gloves)[0].name, "Avatars");
    let values = |key| -> Vec<String> { library.facets(&item_node(gloves), key).into_iter().map(|facet| facet.value).collect() };
    assert_eq!(values(FacetKey::Category), ["hair"]);
    assert_eq!(values(FacetKey::Shop), ["Shop"], "the other item's automatic values are dropped");
    assert_matches_a_full_reload(&library, dir.path());
}

#[test]
fn linking_a_booth_page_sets_title_shop_link_and_a_stored_cover() {
    let (dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    let booth = StorePage {
        external_id: "7".into(),
        name: "Sample Gloves".into(),
        shop: "Sample Shop".into(),
        url: "https://shop.booth.pm/items/7".into(),
        images: Vec::new(),
    };
    let picture = Picture {
        bytes: b"jpeg bytes".to_vec(),
        mime: "image/jpeg".into(),
    };

    let only = Filter { unlinked: true, ..Filter::default() };
    let unlinked = |library: &Library| library.query(&only, SortKey::Name).iter().any(|item| item.id == gloves);
    assert!(unlinked(&library));

    library.link_booth(gloves, &booth, Some(&picture), None).unwrap();
    library.link_booth(gloves, &booth, Some(&picture), None).unwrap();

    assert!(!unlinked(&library), "a linked item leaves the unlinked view");

    assert_eq!(library.item(gloves).unwrap().title, "Gloves", "the title stays the user's");
    assert_eq!(library.facts(gloves).unwrap().shop.as_deref(), Some("Sample Shop"));
    assert_eq!(library.booth_page(gloves), Some(("https://shop.booth.pm/items/7", "Sample Gloves")));
    assert_eq!(titles(&library.query(&Filter::search("sample glo"), SortKey::Name)), ["Gloves"]);
    assert_eq!(library.snapshot().catalog.sources.len(), 1, "linking again replaces the link");
    let cover = library.cover_path(gloves).unwrap();
    assert!(cover.starts_with(dir.path().join("media")));
    assert_eq!(std::fs::read(&cover).unwrap(), b"jpeg bytes");
    assert_matches_a_full_reload(&library, dir.path());
}

#[test]
fn a_broken_cache_is_rebuilt_and_the_library_still_opens() {
    let (dir, library) = sample();
    let titles_before: Vec<String> = titles(&library.query(&Filter::default(), SortKey::Name)).into_iter().map(str::to_owned).collect();
    drop(library);
    std::fs::write(dir.path().join("cache.db"), b"this is not a database").unwrap();

    let library = Library::open(dir.path()).unwrap();

    assert_eq!(titles(&library.query(&Filter::default(), SortKey::Name)), titles_before);
}

#[test]
fn recent_and_unsorted_views_follow_dates_tags_and_collections() {
    let (_dir, mut library) = sample();
    let (gloves, hair) = (id_of(&library, "Gloves"), id_of(&library, "Hair"));
    let shown = |library: &Library, scope: Scope| titles(&library.query(&Filter::scope(scope), SortKey::Name)).join(" ");
    assert_eq!(library.count(&Scope::Recent), 3);

    let snapshot = Arc::make_mut(&mut library.snapshot);
    snapshot.catalog.items.iter_mut().find(|item| item.id == hair).unwrap().created_at -= 8 * 24 * 60 * 60 * 1000;
    snapshot.reindex();
    assert_eq!(shown(&library, Scope::Recent), "cover Gloves", "counted back from the newest item, not from today");

    let folder = library.create_folder(None, "Winter").unwrap().unwrap();
    library.put_in_folder(hair, folder).unwrap();
    let blob = library.files(gloves)[0].blob.id;
    library.tag(&FacetNode { blob_id: Some(blob), ..item_node(gloves) }, "black").unwrap();
    assert_eq!(shown(&library, Scope::Unsorted), "cover");
}

#[test]
fn a_note_is_kept_and_found_by_search() {
    let (_dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    library.update_item(gloves, &ItemChanges { note: Some("Winter commission".into()), title: None }).unwrap();

    let filter = Filter::search("commission");
    assert_eq!(titles(&library.query(&filter, SortKey::Name)), ["Gloves"]);
    assert_eq!(library.reason(gloves, &filter), Some(Hit::Note("Winter commission".into())));
}

#[test]
fn tags_are_renamed_merged_and_deleted_wherever_they_are_used() {
    let (dir, mut library) = sample();
    let (gloves, hair) = (id_of(&library, "Gloves"), id_of(&library, "Hair"));
    let file = FacetNode { blob_id: Some(library.files(gloves)[0].blob.id), ..item_node(gloves) };
    let tights = library.tag(&item_node(gloves), "Tights").unwrap().unwrap();
    let black = library.tag(&item_node(gloves), "Black Tights").unwrap().unwrap();
    library.tag(&file, "Black Tights").unwrap();
    let olive = library.tag(&item_node(hair), "Olive").unwrap().unwrap();

    let uses = library.tag_uses();
    let row = uses.iter().find(|row| row.tag.id == black).unwrap();
    assert_eq!((row.items, row.files), (1, 1));
    assert_eq!(row.near.iter().map(|tag| tag.id).collect::<Vec<_>>(), [tights]);
    assert!(uses.iter().find(|row| row.tag.id == olive).unwrap().near.is_empty());

    library.merge_tags(&[black, tights], tights).unwrap();
    assert_eq!(library.tags_on(&item_node(gloves)).len(), 1);
    assert_eq!(library.tags_on(&file)[0].name, "Tights");
    library.rename_tag(tights, " Stockings ").unwrap();
    assert_eq!(library.tag_with_name("stockings").unwrap().id, tights);
    assert_eq!(library.query(&Filter::search("stockings"), SortKey::Name).len(), 1);
    library.delete_tag(olive).unwrap();
    assert!(library.item_tags(hair).is_empty());
    assert_eq!(library.tags().len(), 1);
    assert_matches_a_full_reload(&library, dir.path());
}

#[test]
fn tags_from_similar_items_are_suggested_first() {
    let (_dir, mut library) = sample();
    library.import(vec![file("Winter_Gloves.unitypackage", 5, FileKind::UnityPackage)]).unwrap();
    let (gloves, hair, cover) = (id_of(&library, "Gloves"), id_of(&library, "Hair"), id_of(&library, "cover"));
    let winter = library.items().iter().map(|item| item.id).max().unwrap();
    library.tag(&item_node(hair), "Popular").unwrap();
    library.tag(&item_node(cover), "Popular").unwrap();
    library.tag(&item_node(gloves), "Leather").unwrap();

    let names = |id| library.suggest_tags("", id).iter().map(|(tag, _)| tag.name.as_str()).collect::<Vec<_>>();
    assert_eq!(names(winter), ["Leather", "Popular"]);
    assert_eq!(names(hair), ["Popular", "Leather"]);
}

#[test]
fn an_attribute_the_user_adds_replaces_the_old_value_and_only_fits_take_several() {
    let (_dir, mut library) = sample();
    let gloves = id_of(&library, "Gloves");
    library.set_auto_facets(&item_node(gloves), FacetKey::Version, &[facet("1.0")]).unwrap();
    library.add_attribute(gloves, FacetKey::Version, " v1.1 ").unwrap();
    for name in ["Mafuyu", "Kikyo", "mafuyu", " "] {
        library.add_attribute(gloves, FacetKey::Target, name).unwrap();
    }

    let values = |key| library.facets(&item_node(gloves), key).into_iter().map(|facet| facet.value).collect::<Vec<_>>();
    assert_eq!(values(FacetKey::Version), ["1.1"]);
    assert_eq!(values(FacetKey::Target), ["Kikyo", "mafuyu"]);
    library.set_auto_facets(&item_node(gloves), FacetKey::Version, &[facet("1.2")]).unwrap();
    assert_eq!(values_of(&library, gloves), ["1.1"], "reading the files again does not take it back");
    let wanted = Filter { attribute: Some((FacetKey::Target, "Kikyo".into())), ..Filter::default() };
    assert_eq!(titles(&library.query(&wanted, SortKey::Name)), ["Gloves"]);

    let hair = id_of(&library, "Hair");
    library.add_attribute(hair, FacetKey::Target, "Manuka").unwrap();
    library.add_attribute(hair, FacetKey::Version, "2.0").unwrap();
    library.remove_facet(&item_node(gloves), FacetKey::Version, "1.1").unwrap();
    library.merge_items(gloves, hair).unwrap();
    let mut fits = library.facets(&item_node(gloves), FacetKey::Target).into_iter().map(|facet| facet.value).collect::<Vec<_>>();
    fits.sort();
    assert_eq!(fits, ["Kikyo", "Manuka", "mafuyu"], "both items' values come together");
    assert_eq!(values_of(&library, gloves), ["2.0"]);
}

fn values_of(library: &Library, id: ItemId) -> Vec<String> {
    library.facets(&item_node(id), FacetKey::Version).into_iter().map(|facet| facet.value).collect()
}
