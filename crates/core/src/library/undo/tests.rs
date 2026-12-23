use std::fs;

use snowcase_formats::FileKind;
use snowcase_store::{Catalog, ConditionKind, FacetKey, FacetNode, FacetValue, ItemChanges, ItemId};

use super::{Edit, today};
use crate::ingest::files::FileInfo;
use crate::library::{Library, NewPicture, Picture};
use crate::snapshot::{Condition, Rule, item_node};

fn library() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let file = |name: &str| FileInfo { path: format!("D:/{name}"), name: name.into(), size: 1, modified_ms: 1, kind: FileKind::Archive };
    library.import(vec![file("Coat.zip"), file("Hat.zip"), file("Boots.zip")]).unwrap();
    (dir, library)
}

fn picture(name: &str) -> NewPicture {
    let picture = |bytes: &str| Picture { bytes: bytes.as_bytes().to_vec(), mime: "image/png".into() };
    NewPicture { full: picture(name), small: picture(&format!("{name} small")) }
}

fn everything(library: &Library) -> (Catalog, Vec<Condition>) {
    (library.snapshot().catalog.clone(), library.conditions().to_vec())
}

type Change = Box<dyn FnOnce(&mut Library)>;

#[test]
fn every_kind_of_edit_goes_back_to_exactly_what_was_there() {
    let (dir, mut library) = library();
    let ids: Vec<ItemId> = library.items().iter().map(|item| item.id).collect();
    let (coat, hat, boots) = (ids[0], ids[1], ids[2]);
    let file = FacetNode { blob_id: Some(library.files(hat)[0].blob.id), ..item_node(hat) };
    let tag = library.tag(&item_node(hat), "winter").unwrap().unwrap();
    let other = library.tag(&file, "Winter wear").unwrap().unwrap();
    library.tag(&item_node(coat), "winter").unwrap();
    library.update_item(hat, &ItemChanges { note: Some("it's \"warm\"\n".into()), title: None }).unwrap();
    library.set_user_facets(&item_node(hat), FacetKey::Category, &[FacetValue { value: "hat".into(), target_item_id: None }]).unwrap();
    library.add_pictures(hat, &[picture("hat")]).unwrap();
    let folder = library.create_folder(None, "Coats").unwrap().unwrap();
    library.put_in_folder(hat, folder).unwrap();
    let condition = library.save_condition(None, ConditionKind::Part, "Socks", Rule::Words(vec!["socks".into()])).unwrap().unwrap();
    let hash = library.pictures(hat)[0].hash.clone().unwrap();
    let edits: Vec<(Edit, Change)> = vec![
        (Edit::Tag, Box::new(move |library| drop(library.tag_all(&[item_node(coat), item_node(boots)], &["new", "winter"]).unwrap()))),
        (Edit::Tag, Box::new(move |library| library.untag(&item_node(hat), tag).unwrap())),
        (Edit::Folder, Box::new(move |library| library.put_all_in_folder(&[coat, hat], folder).unwrap())),
        (Edit::Attribute, Box::new(move |library| library.remove_facet(&item_node(hat), FacetKey::Category, "hat").unwrap())),
        (Edit::Merge, Box::new(move |library| library.merge_all(coat, &[hat, boots]).unwrap())),
        (Edit::Tags, Box::new(move |library| library.merge_tags(&[other], tag).unwrap())),
        (Edit::Tags, Box::new(move |library| library.rename_tag(tag, "cold").unwrap())),
        (Edit::Tags, Box::new(move |library| library.delete_tag(tag).unwrap())),
        (Edit::Condition, Box::new(move |library| library.delete_condition(condition).unwrap())),
        (Edit::Picture, Box::new(move |library| library.remove_picture(hat, &hash).unwrap())),
        (Edit::Picture, Box::new(move |library| library.add_pictures(hat, &[picture("second")]).unwrap())),
    ];

    for (edit, change) in edits {
        let before = everything(&library);
        let cover = library.cover_path(hat).unwrap();
        library.undoable(edit, |library| {
            change(library);
            Ok(())
        })
        .unwrap();
        assert_ne!(everything(&library), before, "{edit:?}");
        assert_eq!(library.last_edit(), Some(edit));

        assert!(library.undo().unwrap(), "{edit:?}");

        assert_eq!(everything(&library), before, "{edit:?}");
        assert_eq!(library.last_edit(), None);
        assert_eq!(library.conditions().len(), 1);
        assert_eq!(fs::read(&cover).unwrap(), b"hat");
    }
    drop(library);
    assert_eq!(Library::open(dir.path()).unwrap().items().len(), 3);
}

#[test]
fn steps_go_back_one_at_a_time_and_other_writes_in_between_stay() {
    let (_dir, mut library) = library();
    let id = library.items()[0].id;
    for name in ["one", "two"] {
        library.undoable(Edit::Tag, |library| library.tag(&item_node(id), name)).unwrap();
    }
    library.update_item(id, &ItemChanges { note: Some("in between".into()), title: None }).unwrap();

    assert!(library.undo().unwrap());
    assert_eq!(library.item_tags(id).iter().map(|tag| tag.name.as_str()).collect::<Vec<_>>(), ["one"]);
    assert!(library.undo().unwrap());
    assert!(library.item_tags(id).is_empty() && library.tags().is_empty());
    assert_eq!(library.item(id).unwrap().note, "in between");
    assert!(!library.undo().unwrap());
}

#[test]
fn an_undo_that_no_longer_fits_changes_nothing() {
    let (_dir, mut library) = library();
    let (coat, hat) = (library.items()[0].id, library.items()[1].id);
    let tag = library.tag(&item_node(coat), "winter").unwrap().unwrap();
    library.undoable(Edit::Tag, |library| library.untag(&item_node(coat), tag)).unwrap();
    library.merge_items(hat, coat).unwrap();
    let before = everything(&library);

    assert!(!library.undo().unwrap());
    assert_eq!(everything(&library), before);
}

#[test]
fn discarded_pictures_wait_a_month() {
    let (dir, mut library) = library();
    let id = library.items()[0].id;
    library.add_pictures(id, &[picture("coat")]).unwrap();
    let hash = library.pictures(id)[0].hash.clone().unwrap();
    library.remove_picture(id, &hash).unwrap();
    let trash = dir.path().join("trash");
    assert_eq!(fs::read_dir(trash.join(today().to_string())).unwrap().count(), 2);
    fs::create_dir_all(trash.join((today() - 31).to_string())).unwrap();

    library.check_thumbs();

    assert!(trash.join(today().to_string()).exists() && !trash.join((today() - 31).to_string()).exists());
}

#[test]
fn undoing_leaves_later_background_writes_and_typing_alone() {
    let (dir, mut library) = library();
    let (coat, boots) = (library.items()[0].id, library.items()[2].id);
    let note = |text: &str| ItemChanges { note: Some(text.into()), title: None };
    library.update_item(boots, &note("from the boots")).unwrap();
    library.undoable(Edit::Merge, |library| library.merge_items(coat, boots)).unwrap();
    let file = |name: &str| FileInfo { path: format!("D:/{name}"), name: name.into(), size: 9, modified_ms: 1, kind: FileKind::Archive };
    library.import(vec![file("Later.zip")]).unwrap();
    library.update_item(coat, &note("typed after the merge")).unwrap();

    assert!(library.undo().unwrap());

    assert_eq!(library.items().len(), 4);
    assert_eq!(library.item(boots).unwrap().note, "from the boots");
    assert_eq!(library.item(coat).unwrap().note, "typed after the merge");
    library.undoable(Edit::Picture, |library| library.add_pictures(coat, &[picture("coat")])).unwrap();
    library.undo().unwrap();
    let stored = fs::read_dir(dir.path().join("media")).unwrap().flatten().flat_map(|folder| fs::read_dir(folder.path()).unwrap());
    assert_eq!(stored.count(), 0, "an undone picture does not stay behind");
}

#[test]
fn the_avatars_items_fit_follow_merging_undoing_and_what_the_user_took_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let file = |name: &str| FileInfo { path: format!("D:/{name}"), name: name.into(), size: 1, modified_ms: 1, kind: FileKind::Archive };
    library.import(vec![file("Coat_for_Kikyo.zip"), file("Scarf_Mafuyu_Cian.zip")]).unwrap();
    let (coat, hat) = (library.items()[0].id, library.items()[1].id);
    let fits = |library: &Library, id: ItemId| -> Vec<String> {
        library.facets(&item_node(id), FacetKey::Target).into_iter().map(|facet| facet.value).collect()
    };
    assert_eq!((fits(&library, coat), fits(&library, hat)), (vec!["Kikyo".into()], vec!["Cian".into(), "Mafuyu".into()]));

    library.remove_facet(&item_node(hat), FacetKey::Target, "Cian").unwrap();
    library.recognize(&[hat]).unwrap();
    assert_eq!(fits(&library, hat), ["Mafuyu"]);

    library.undoable(Edit::Merge, |library| library.merge_items(coat, hat)).unwrap();
    assert!(fits(&library, coat).contains(&"Kikyo".to_owned()) && fits(&library, coat).contains(&"Mafuyu".to_owned()));
    library.recognize(&[coat]).unwrap();
    assert!(library.undo().unwrap());
    assert_eq!((fits(&library, coat), fits(&library, hat)), (vec!["Kikyo".into()], vec!["Mafuyu".into()]));
}
