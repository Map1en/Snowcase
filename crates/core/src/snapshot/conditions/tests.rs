use std::fs;
use std::io::Write;

use flate2::Compression;
use flate2::write::GzEncoder;
use snowcase_store::{ConditionId, ConditionKind};

use super::Rule;
use crate::ingest::names::CodePage;
use crate::ingest::vn3::{Vn3Answer, Vn3Item};
use crate::library::{Library, Outcome, run};
use crate::snapshot::{Filter, Hit, LicenseCondition, SortKey, item_node};

fn library(items: &[(&str, &[&str])]) -> (tempfile::TempDir, tempfile::TempDir, Library) {
    let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (title, paths) in items {
        let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (n, path) in paths.iter().enumerate() {
            for (name, bytes) in [("pathname", path.as_bytes()), ("asset", b"data".as_slice())] {
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                builder.append_data(&mut header, format!("{n:032x}/{name}"), bytes).unwrap();
            }
        }
        let bytes = builder.into_inner().unwrap().finish().unwrap();
        fs::File::create(assets.path().join(format!("{title}.unitypackage"))).unwrap().write_all(&bytes).unwrap();
    }
    let mut library = Library::open(data.path()).unwrap();
    library.scan_root(assets.path(), CodePage::Other).unwrap();
    for pending in [Library::pending_files, Library::pending_contents] {
        let done: Vec<Outcome> = pending(&library).into_iter().map(run).collect();
        library.apply_work(&done).unwrap();
    }
    (data, assets, library)
}

fn words(library: &mut Library, kind: ConditionKind, name: &str, words: &[&str]) -> ConditionId {
    let rule = Rule::Words(words.iter().map(|word| (*word).to_owned()).collect());
    library.save_condition(None, kind, name, rule).unwrap().unwrap()
}

fn found(library: &Library, search: &str, conditions: &[ConditionId]) -> Vec<(String, Vec<String>)> {
    let filter = Filter { search: search.into(), conditions: conditions.to_vec(), ..Filter::default() };
    library
        .query(&filter, SortKey::Name)
        .iter()
        .map(|item| {
            let parts = library.parts(item.id, &filter).iter().map(|part| part.name().to_owned()).collect();
            (item.title.clone(), parts)
        })
        .collect()
}

fn row(title: &str, parts: &[&str]) -> (String, Vec<String>) {
    (title.to_owned(), parts.iter().map(|part| (*part).to_owned()).collect())
}

#[test]
fn conditions_of_one_kind_widen_and_different_kinds_narrow() {
    let (_data, _assets, mut library) = library(&[
        ("Dress", &["Assets/A/Dress/Mafuyu/Dress.prefab", "Assets/A/Dress/Tex/Tights_Black.png"]),
        ("Uniform", &["Assets/A/Uniform/Kikyo/Uniform.prefab", "Assets/A/Uniform/Tex/Socks.png"]),
        ("Hat", &["Assets/A/Hat/Mafuyu/Hat.prefab"]),
        ("Lamp", &["Assets/A/Lamp/Lamp.prefab"]),
    ]);
    let mafuyu = words(&mut library, ConditionKind::Wearer, "真冬", &["Mafuyu", "真冬"]);
    let kikyo = words(&mut library, ConditionKind::Wearer, "桔梗", &["Kikyo"]);
    let legs = words(&mut library, ConditionKind::Part, "Legs", &["tights", "socks"]);

    assert_eq!(found(&library, "", &[mafuyu]), [row("Dress", &[]), row("Hat", &[])]);
    assert_eq!(found(&library, "", &[mafuyu, kikyo]).len(), 3);
    assert_eq!(found(&library, "", &[legs]), [row("Dress", &["Tights_Black.png"]), row("Uniform", &["Socks.png"])]);
    assert_eq!(found(&library, "", &[mafuyu, legs]), [row("Dress", &["Tights_Black.png"])]);
    assert!(!library.looks_for_parts(&Filter { conditions: vec![mafuyu], ..Filter::default() }));
    assert!(library.looks_for_parts(&Filter { conditions: vec![legs], ..Filter::default() }));
}

#[test]
fn a_search_and_a_part_condition_must_meet_in_one_part_unless_one_names_the_whole_item() {
    let (_data, _assets, mut library) = library(&[
        ("Dress", &["Assets/A/Dress/Dress_Black.prefab", "Assets/A/Dress/Socks_White.png"]),
        ("Uniform", &["Assets/A/Uniform/Uniform.prefab", "Assets/A/Uniform/Socks_Black.png", "Assets/A/Uniform/Socks_Red.png"]),
    ]);
    let legs = words(&mut library, ConditionKind::Part, "Legs", &["socks"]);

    assert_eq!(found(&library, "black", &[legs]), [row("Uniform", &["Socks_Black.png"])]);
    assert_eq!(found(&library, "uniform", &[legs]), [row("Uniform", &["Socks_Black.png", "Socks_Red.png"])]);

    let dress = library.items().iter().find(|item| item.title == "Dress").unwrap().id;
    library.tag(&item_node(dress), "socks").unwrap();
    assert_eq!(found(&library, "black", &[legs])[0], row("Dress", &["Dress_Black.prefab"]));

    let dress = library.items().iter().find(|item| item.title == "Dress").unwrap().id;
    let hats = words(&mut library, ConditionKind::Part, "Hats", &["hat"]);
    library.tag(&item_node(dress), "hat").unwrap();
    assert_eq!(found(&library, "dress", &[hats]), [row("Dress", &["Dress_Black.prefab"])], "both name the item, so the search picks the parts");
}

#[test]
fn saved_conditions_are_cleaned_kept_changed_and_deleted() {
    let (data, _assets, mut library) = library(&[("Lamp", &["Assets/A/Lamp/Lamp.prefab"])]);
    let blank = Rule::Words(vec![" ".into()]);
    assert_eq!(library.save_condition(None, ConditionKind::Part, "Empty", blank).unwrap(), None);
    assert_eq!(library.save_condition(None, ConditionKind::Part, " ", Rule::Words(vec!["x".into()])).unwrap(), None);
    let id = words(&mut library, ConditionKind::Part, " Light ", &[" lamp", "LAMP", "", "灯"]);
    assert_eq!(library.conditions()[0].name, "Light");
    assert_eq!(library.conditions()[0].rule, Rule::Words(vec!["lamp".into(), "灯".into()]));

    library.save_condition(Some(id), ConditionKind::Wearer, "Table", Rule::Words(vec!["table".into()])).unwrap();
    drop(library);
    let mut library = Library::open(data.path()).unwrap();
    let kept = library.conditions();
    assert_eq!((kept.len(), kept[0].id, kept[0].kind, kept[0].name.as_str()), (1, id, ConditionKind::Wearer, "Table"));
    assert!(found(&library, "", &[id]).is_empty());

    library.delete_condition(id).unwrap();
    assert!(library.conditions().is_empty());
    assert_eq!(found(&library, "", &[id]).len(), 1, "a deleted condition no longer narrows anything");
}

#[test]
fn a_saved_license_condition_keeps_items_without_a_license_and_marks_them() {
    let (_data, _assets, mut library) = library(&[("Lamp", &["Assets/A/Lamp/Lamp.prefab"])]);
    let terms = vec![LicenseCondition { item: Vn3Item::PersonalUse, accepted: vec![Vn3Answer::AnyPurpose] }];
    let id = library.save_condition(None, ConditionKind::License, "Personal", Rule::License(terms.clone())).unwrap().unwrap();
    let filter = Filter { conditions: vec![id], ..Filter::default() };
    let lamp = library.items()[0].id;

    assert_eq!(library.query(&filter, SortKey::Name).len(), 1);
    assert!(library.license_fit(lamp, &filter).unwrap().unsure);
    assert!(!library.license_fit(lamp, &Filter::default()).unwrap().unsure);
    assert_eq!(library.conditions()[0].rule, Rule::License(terms));
}

#[test]
fn a_tag_filter_lists_the_tagged_files_and_meets_the_search_in_the_same_file() {
    let (_data, _assets, mut library) = library(&[
        ("Dress", &["Assets/Shop/Mafuyu/Dress_Black.prefab", "Assets/Shop/Mafuyu/Tights_White.png"]),
        ("Lamp", &["Assets/Shop/Cafe/Lamp_Black.prefab"]),
    ]);
    let id = |library: &Library, title: &str| library.items().iter().find(|item| item.title == title).unwrap().id;
    let (dress, lamp) = (id(&library, "Dress"), id(&library, "Lamp"));
    let tights = library.parts(dress, &Filter::search("tights"))[0].node.clone();
    let tag = library.tag(&tights, "Legs").unwrap().unwrap();
    library.tag(&item_node(lamp), "Legs").unwrap();
    let found = |library: &Library, search: &str| -> Vec<(String, Vec<String>)> {
        let filter = Filter { search: search.into(), tag: Some(tag), ..Filter::default() };
        assert!(library.looks_for_parts(&filter));
        let names = |item| library.parts(item, &filter).iter().map(|part| part.name().to_owned()).collect();
        library.query(&filter, SortKey::Name).iter().map(|item| (item.title.clone(), names(item.id))).collect()
    };

    assert_eq!(found(&library, ""), [row("Dress", &["Tights_White.png"]), row("Lamp", &[])]);
    let tagged = Filter { tag: Some(tag), ..Filter::default() };
    assert_eq!(library.reason(lamp, &tagged), Some(Hit::Tag { name: "Legs".into(), file: None }));
    assert_eq!(found(&library, "black"), [row("Lamp", &["Lamp_Black.prefab"])], "the tagged file of the dress is not black");
    assert_eq!(found(&library, "white"), [row("Dress", &["Tights_White.png"])]);
    assert_eq!(found(&library, "mafuyu"), [row("Dress", &["Tights_White.png"])], "the folder names the whole item");
}

#[test]
fn a_search_a_part_condition_and_a_tag_meet_on_one_file_when_the_search_names_the_item() {
    let (_data, _assets, mut library) =
        library(&[("Mafuyu Dress", &["Assets/Shop/Dress/Socks_Mafuyu.png", "Assets/Shop/Dress/Socks_Black.prefab", "Assets/Shop/Dress/Ribbon.png"])]);
    let dress = library.items()[0].id;
    let node = |library: &Library, name: &str| library.parts(dress, &Filter::search(name))[0].node.clone();
    let (black, ribbon) = (node(&library, "socks_black"), node(&library, "ribbon"));
    let tag = library.tag(&black, "Legs").unwrap().unwrap();
    let other = library.tag(&ribbon, "Hair").unwrap().unwrap();
    let socks = words(&mut library, ConditionKind::Part, "Socks", &["socks"]);
    let found = |tag| {
        let filter = Filter { search: "mafuyu".into(), conditions: vec![socks], tag: Some(tag), ..Filter::default() };
        let rows = library.query(&filter, SortKey::Name).len();
        (rows, library.parts(dress, &filter).iter().map(|part| part.name().to_owned()).collect::<Vec<_>>())
    };

    assert_eq!(found(tag), (1, vec!["Socks_Black.prefab".to_owned()]));
    assert_eq!(found(other), (0, vec![]), "the ribbon is no sock");
}
