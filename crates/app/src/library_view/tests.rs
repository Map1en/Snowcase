use gpui_kit::{AnyWindowHandle, AppContext, Entity, EntityInputHandler, TestAppContext};
use snowcase_core::FacetKey;
use snowcase_core::library::Library;
use snowcase_core::snapshot::{Filter, Scope, SortKey, item_node};
use snowcase_testing::fixtures::{self, Fixture};
use snowcase_testing::ui::{activate, advance, choose, clear, click, count, double_click, drag_by, drop_paths, exists, open, press, scroll_down, type_into, width};

use super::LibraryView;
use crate::i18n;
use crate::library_store::LibraryStore;
use crate::utils::prefs;

fn open_library(
    library: Library,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<LibraryView>) {
    open(cx, |window, cx| {
        let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));
        cx.new(|cx| LibraryView::new(store, window, cx))
    })
}

fn read<T>(view: &Entity<LibraryView>, cx: &mut TestAppContext, read: impl FnOnce(&LibraryView, &snowcase_core::snapshot::Snapshot) -> T) -> T {
    view.read_with(cx, |view, cx| read(view, view.store.read(cx).snapshot().unwrap()))
}

#[gpui_kit::test]
fn a_new_library_is_empty_and_offers_to_pick_a_folder(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, _) = open_library(library, cx);

    assert!(exists(window, "empty-state", cx));
    assert_eq!(count(window, "asset", cx), 0);
    assert!(!exists(window, "scope-folder-1", cx));
    assert!(exists(window, "add-root", cx) && exists(window, "welcome-pick", cx));
}

#[gpui_kit::test]
fn adding_a_library_folder_scans_it_and_lists_it_on_the_left(cx: &mut TestAppContext) {
    let assets = fixtures::packages(3);
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, view) = open_library(library, cx);

    click(window, "add-root", cx);
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![assets.path().to_path_buf()])
    });

    assert_eq!(count(window, "asset", cx), 3);
    assert!(exists(window, "scope-root-1", cx));
    click(window, "add-folder", cx);
    press(window, "enter", cx);
    click(window, "scope-folder-1", cx);
    assert!(exists(window, "no-results", cx));
    click(window, "scope-root-1", cx);
    assert_eq!(count(window, "asset", cx), 3);
    read(&view, cx, |_, library| {
        let fingerprinted = library.files(library.items()[0].id)[0].blob.fingerprint.is_some();
        assert!(fingerprinted, "adding a folder starts the background work");
    });
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, ("package", 0usize), cx), "the package was read in the background");
    read(&view, cx, |_, library| {
        assert_eq!(library.shops(), [("Shop".to_owned(), 3)], "the shop comes from the package root");
    });
    click(window, "more-filters", cx);
    choose(window, "filter-shop", 0, cx);
    assert_eq!(count(window, "asset", cx), 3);
}

#[gpui_kit::test]
fn dropping_a_folder_imports_it_once_and_counts_failures(cx: &mut TestAppContext) {
    let assets = fixtures::asset_dir();
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, view) = open_library(library, cx);

    drop_paths(window, vec![assets.path().to_path_buf(), assets.path().join("missing.zip")], cx);
    view.read_with(cx, |view, _| assert_eq!(view.status.last_failures, 1));
    drop_paths(window, vec![assets.path().to_path_buf()], cx);

    assert_eq!(count(window, "asset", cx), fixtures::ASSET_FILES.len());
    view.read_with(cx, |view, _| assert_eq!(view.status.last_failures, 0));
}

#[gpui_kit::test]
fn a_filter_select_narrows_the_grid_and_clears_again(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    std::fs::write(assets.path().join("Lamp.unitypackage"), fixtures::unitypackage(&["Assets/Corner/Cafe/Lamp.prefab"])).unwrap();
    let (window, view) = open_library(library, cx);
    assert_eq!(count(window, "asset", cx), 3);

    click(window, "more-filters", cx);
    assert!(!exists(window, "filter-category", cx));
    choose(window, "filter-shop", 0, cx);
    assert_eq!(count(window, "asset", cx), 2);
    read(&view, cx, |view, _| assert_eq!(view.filter.shop.as_deref(), Some("Shop")));

    clear(window, "filter-shop", cx);
    assert_eq!(count(window, "asset", cx), 3);
    choose(window, "filter-shop", 0, cx);
    click(window, "active-filter-shop", cx);
    assert_eq!(count(window, "asset", cx), 3, "the chip next to the filter button clears it too");
    assert!(!exists(window, "active-filter-shop", cx));
}

#[gpui_kit::test]
fn the_avatars_an_item_fits_are_read_from_its_package_and_can_be_filtered_and_searched(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(1);
    let write = |name: &str, paths: &[&str]| std::fs::write(assets.path().join(name), fixtures::unitypackage(paths)).unwrap();
    write("Dress.unitypackage", &["Assets/Shop/Dress/Mafuyu/Dress.prefab", "Assets/Shop/Dress/Kikyo/Dress.prefab"]);
    write("Coat_for_Kikyo.unitypackage", &["Assets/Shop/Coat/Coat.prefab"]);
    let (window, view) = open_library(library, cx);
    assert_eq!(count(window, "asset", cx), 3);
    read(&view, cx, |_, library| assert_eq!(library.avatars(), [("Kikyo".to_owned(), 2), ("Mafuyu".to_owned(), 1)]));

    click(window, "more-filters", cx);
    choose(window, "filter-target", 0, cx);
    assert_eq!(count(window, "asset", cx), 2);
    click(window, "active-filter-attribute", cx);
    assert_eq!(count(window, "asset", cx), 3);
    choose(window, "filter-target", 1, cx);
    assert_eq!(count(window, "asset", cx), 1);

    click(window, ("asset", 0usize), cx);
    click(window, "remove-attribute-1", cx);
    assert_eq!(count(window, "asset", cx), 3, "nothing fits it any more, so the filter goes away");
    click(window, "rescan", cx);
    read(&view, cx, |_, library| assert_eq!(library.avatars(), [("Kikyo".to_owned(), 2)], "what the user took off stays off"));
    type_into(window, "search", "桔梗", cx);
    assert_eq!(count(window, "asset", cx), 2);
}

#[gpui_kit::test]
fn a_search_is_kept_as_a_condition_with_other_spellings_then_edited_and_removed(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(1);
    let write = |name: &str, paths: &[&str]| std::fs::write(assets.path().join(name), fixtures::unitypackage(paths)).unwrap();
    write("Dress.unitypackage", &["Assets/Shop/Dress/Mafuyu/Dress.prefab", "Assets/Shop/Dress/Tights.png"]);
    write("Uniform.unitypackage", &["Assets/Shop/Uniform/Kikyo/Uniform.prefab", "Assets/Shop/Uniform/Socks.png"]);
    let (window, view) = open_library(library, cx);
    assert_eq!(count(window, "asset", cx), 3);
    assert!(!exists(window, "conditions", cx));

    type_into(window, "search", "tights", cx);
    click(window, "save-condition", cx);
    type_into(window, "condition-words", "，socks", cx);
    click(window, "condition-save", cx);
    assert!(!exists(window, "condition-draft", cx));
    assert_eq!(count(window, "asset", cx), 2, "the new condition replaces the search and finds both spellings");
    assert!(exists(window, "part-0-0", cx) && exists(window, "part-1-0", cx));
    view.read_with(cx, |view, cx| assert_eq!(view.top_bar.search.read(cx).value(), ""));

    type_into(window, "search", "Mafuyu", cx);
    click(window, "save-condition", cx);
    click(window, "condition-kind-wearer", cx);
    click(window, "condition-save", cx);
    assert_eq!(count(window, "asset", cx), 1);
    click(window, ("condition", 1usize), cx);
    assert_eq!(count(window, "asset", cx), 1);
    assert!(!exists(window, "part-0-0", cx), "who it is for narrows the items without listing parts");
    click(window, "conditions-clear", cx);
    assert_eq!(count(window, "asset", cx), 3);

    click(window, "conditions-edit", cx);
    click(window, ("condition", 2usize), cx);
    click(window, "condition-delete", cx);
    assert!(!exists(window, ("condition", 2usize), cx));
    click(window, "conditions-edit", cx);
    click(window, ("condition", 1usize), cx);
    assert_eq!(count(window, "asset", cx), 2);

    click(window, "conditions-edit", cx);
    click(window, ("condition", 1usize), cx);
    click(window, "condition-delete", cx);
    assert!(!exists(window, "conditions", cx));
    assert_eq!(count(window, "asset", cx), 3, "deleting an active condition stops it from narrowing");
    type_into(window, "search", "dress", cx);
    click(window, "save-condition", cx);
    click(window, "condition-save", cx);
    view.read_with(cx, |view, _| assert!(!view.conditions.editing, "a new condition can be switched right away"));
}

#[gpui_kit::test]
fn saving_a_condition_keeps_what_was_typed_meanwhile_and_needs_a_name_and_a_spelling(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(2);
    let (window, view) = open_library(library, cx);

    type_into(window, "search", "outfit", cx);
    click(window, "save-condition", cx);
    type_into(window, "search", "00", cx);
    click(window, "condition-save", cx);
    view.read_with(cx, |view, cx| {
        assert_eq!((view.top_bar.search.read(cx).value().as_ref(), view.filter.search.as_str()), ("outfit00", "outfit00"));
        assert_eq!(view.filter.conditions.len(), 1);
    });

    click(window, "save-condition", cx);
    for field in ["condition-name", "condition-words"] {
        click(window, field, cx);
        press(window, "ctrl-a", cx);
        press(window, "backspace", cx);
        press(window, "enter", cx);
        click(window, "condition-save", cx);
        assert!(exists(window, "condition-draft", cx));
        type_into(window, field, "outfit", cx);
    }
    click(window, "condition-cancel", cx);
    read(&view, cx, |_, library| assert_eq!(library.conditions().len(), 1));
}

#[gpui_kit::test]
fn more_filters_reveal_the_tag_select(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 40);
    let (_, tagged) = library.tag_counts()[0];
    let (window, _) = open_library(library, cx);

    assert!(!exists(window, "filter-tag", cx));
    click(window, "more-filters", cx);
    choose(window, "filter-tag", 0, cx);

    assert_eq!(count(window, "asset", cx), tagged);
}

#[gpui_kit::test]
fn searching_a_file_name_shows_where_it_matched(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 20);
    let found = library.query(&Filter::search(".unitypackage"), SortKey::Added).len();
    let (window, _) = open_library(library, cx);

    assert!(!exists(window, ("hit", 0usize), cx));
    type_into(window, "search", ".unitypackage", cx);

    assert_eq!(count(window, "asset", cx), found);
    assert_eq!(count(window, "hit", cx), found);
}

#[gpui_kit::test]
fn the_sidebar_folds_away_and_comes_back(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 10);
    let (window, _) = open_library(library, cx);

    click(window, "toggle-nav", cx);
    assert!(!exists(window, "filters", cx));
    click(window, "toggle-nav", cx);
    assert!(exists(window, "filters", cx));
}

#[gpui_kit::test]
fn the_plus_button_adds_a_folder(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, view) = open_library(library, cx);

    click(window, "add-folder", cx);
    click(window, "add-folder", cx);

    read(&view, cx, |_, library| {
        let names: Vec<_> = library.folder_tree().iter().map(|row| row.folder.name.clone()).collect();
        assert_eq!(names, ["New collection 1", "New collection 2"]);
    });
}

#[gpui_kit::test]
fn the_detail_drawer_adds_tags_by_enter_comma_or_suggestion(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 40);
    let (window, view) = open_library(library, cx);
    let id = read(&view, cx, |view, _| view.grid.rows[0]);
    let names = |view: &Entity<LibraryView>, cx: &mut TestAppContext| -> Vec<String> {
        read(view, cx, |_, library| library.item_tags(id).iter().map(|tag| tag.name.clone()).collect())
    };
    let before = names(&view, cx);

    assert!(!exists(window, "detail", cx));
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, "detail", cx));
    type_into(window, "tag-input", "wishlist", cx);
    press(window, "enter", cx);
    type_into(window, "tag-input", "black tights，winter, ", cx);
    let added = names(&view, cx);
    for tag in ["wishlist", "black tights", "winter"] {
        assert!(added.contains(&tag.to_owned()), "{tag} in {added:?}");
    }

    let other = read(&view, cx, |view, _| view.grid.rows[1]);
    click(window, ("asset", 1usize), cx);
    type_into(window, "tag-input", "Black", cx);
    assert!(exists(window, "tag-suggestions", cx));
    click(window, ("suggest-tag", 0usize), cx);
    read(&view, cx, |_, library| {
        assert!(library.item_tags(other).iter().any(|tag| tag.name == "black tights"));
    });

    click(window, "close-detail", cx);
    assert!(!exists(window, "detail", cx));
    assert!(before.len() < names(&view, cx).len());
}

#[gpui_kit::test]
fn removing_a_recognized_attribute_takes_it_out_of_the_filters(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 40);
    let (window, view) = open_library(library, cx);
    let id = read(&view, cx, |view, library| {
        *view
            .grid.rows
            .iter()
            .find(|id| library.facets(&item_node(**id), FacetKey::Category).len() == 1)
            .unwrap()
    });
    let ix = read(&view, cx, |view, _| view.grid.rows.iter().position(|row| *row == id).unwrap());

    click(window, ("asset", ix), cx);
    click(window, "remove-attribute-0", cx);

    read(&view, cx, |_, library| {
        assert!(library.facets(&item_node(id), FacetKey::Category).is_empty());
    });
}

#[gpui_kit::test]
fn the_detail_drawer_puts_the_item_in_a_folder(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 40);
    let (window, view) = open_library(library, cx);
    let id = read(&view, cx, |view, _| view.grid.rows[0]);

    click(window, ("asset", 0usize), cx);
    type_into(window, "folder-input", "Gloves", cx);
    press(window, "enter", cx);

    read(&view, cx, |view, library| {
        assert!(library.folders_of(id).iter().any(|folder| folder.name == "Gloves"));
        assert!(view.grid.rows.contains(&id));
    });
}

#[gpui_kit::test]
fn switching_language_relabels_the_inputs(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 10);
    let (window, view) = open_library(library, cx);
    let placeholder = |view: &LibraryView, cx: &gpui_kit::App| view.top_bar.search.read(cx).presentation().placeholder().to_string();
    view.read_with(cx, |view, cx| assert_eq!(placeholder(view, cx), "Search titles, tags and files"));

    cx.update(|cx| i18n::set_locale("ja", cx));

    assert!(exists(window, "filters", cx));
    view.read_with(cx, |view, cx| assert_eq!(placeholder(view, cx), "タイトル・タグ・ファイルを検索"));
}

#[gpui_kit::test]
fn the_top_bar_stays_one_row_so_nothing_covers_the_sidebar_or_the_cards(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 10);
    let (window, view) = open_library(library, cx);

    click(window, "scope-folder-2", cx);
    click(window, "scope-all", cx);
    click(window, ("asset", 0usize), cx);

    assert!(exists(window, "detail", cx));
    view.read_with(cx, |view, _| assert_eq!(view.filter.scope, Scope::All));
}

#[gpui_kit::test]
fn items_from_the_same_package_folder_can_be_merged_from_the_detail(cx: &mut TestAppContext) {
    let assets = tempfile::tempdir().unwrap();
    let outfit = |file: &str| fixtures::unitypackage(&[&format!("Assets/Shop/Outfit/{file}")]);
    std::fs::write(assets.path().join("Outfit_Body.unitypackage"), outfit("Outfit.prefab")).unwrap();
    std::fs::create_dir(assets.path().join("Textures")).unwrap();
    std::fs::write(assets.path().join("Textures/Kisekae_tex.unitypackage"), outfit("Tex.png")).unwrap();
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, _) = open_library(library, cx);
    click(window, "add-root", cx);
    cx.simulate_path_prompt_response(|_| Some(vec![assets.path().to_path_buf()]));
    assert_eq!(count(window, "asset", cx), 2);

    click(window, ("asset", 0usize), cx);
    click(window, ("merge", 0usize), cx);

    assert_eq!(count(window, "asset", cx), 1);
    assert!(exists(window, "detail", cx));
    assert_eq!(count(window, "file", cx), 2);
    assert_eq!(count(window, "open-file", cx), 2);
}

#[gpui_kit::test]
fn opening_the_library_scans_its_folders_and_the_button_scans_again(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    std::fs::write(assets.path().join("Added.unitypackage"), fixtures::unitypackage(&["Assets/Shop/Added/Added.prefab"])).unwrap();
    let (window, _) = open_library(library, cx);

    assert_eq!(count(window, "asset", cx), 3, "files added while Snowcase was closed show up");
    std::fs::write(assets.path().join("Later.unitypackage"), fixtures::unitypackage(&["Assets/Shop/Later/Later.prefab"])).unwrap();
    click(window, "rescan", cx);
    assert_eq!(count(window, "asset", cx), 4);
}

#[gpui_kit::test]
fn coming_back_to_the_window_rescans_at_most_once_a_minute(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(1);
    let (window, _) = open_library(library, cx);
    let (other, _) = snowcase_testing::ui::open(cx, |_, cx| cx.new(|_| gpui_kit::Empty));
    let come_back = |cx: &mut TestAppContext| {
        activate(other, cx);
        activate(window, cx);
    };
    assert_eq!(count(window, "asset", cx), 1);
    std::fs::write(assets.path().join("New.unitypackage"), fixtures::unitypackage(&["Assets/Shop/New/New.prefab"])).unwrap();

    come_back(cx);
    assert_eq!(count(window, "asset", cx), 1, "scanned less than a minute ago");

    cx.background_executor.advance_clock(std::time::Duration::from_secs(61));
    come_back(cx);
    assert_eq!(count(window, "asset", cx), 2);
}

#[gpui_kit::test]
fn unsupported_archives_are_counted_in_the_status_bar(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(1);
    std::fs::write(assets.path().join("SAMPLE_CHOKER.rar"), b"rar").unwrap();
    let (window, view) = open_library(library, cx);

    assert!(exists(window, "unsupported", cx));
    view.read_with(cx, |view, cx| {
        assert_eq!(view.store.read(cx).unsupported(), [assets.path().join("SAMPLE_CHOKER.rar").to_string_lossy()]);
    });
}

#[gpui_kit::test]
fn searching_a_part_finds_the_item_whose_package_holds_it(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    let bikini = fixtures::unitypackage(&["Assets/Shop/Bikini/Bikini_Top.prefab", "Assets/Shop/Bikini/Tights_Black.prefab"]);
    std::fs::write(assets.path().join("Sample_Bikini.unitypackage"), bikini).unwrap();
    let (window, view) = open_library(library, cx);
    assert_eq!(count(window, "asset", cx), 3);

    type_into(window, "search", "Tights", cx);

    assert_eq!(count(window, "asset", cx), 1);
    assert!(exists(window, "part-0-0", cx));
    assert!(!exists(window, "part-0-1", cx));
    assert!(!exists(window, ("hit", 0usize), cx));
    read(&view, cx, |view, library| assert_eq!(library.item(view.grid.rows[0]).unwrap().title, "Sample_Bikini"));
}

#[gpui_kit::test]
fn a_product_with_many_matching_parts_opens_up_and_a_picked_part_is_found_in_its_package(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(0);
    let mut paths: Vec<String> = (1..=30).map(|n| format!("Assets/Shop/Rings/Ring_{n}.prefab")).collect();
    paths.push("Assets/Shop/Rings/Textures/Ring_Gold.png".into());
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    std::fs::write(assets.path().join("Rings.unitypackage"), fixtures::unitypackage_with_previews(&paths)).unwrap();
    let (window, view) = open_library(library, cx);
    assert_eq!(count(window, "asset", cx), 1);

    type_into(window, "search", "ring_", cx);
    assert!(exists(window, "part-0-0", cx));
    assert!(!exists(window, "part-0-30", cx));
    click(window, ("more-parts", 0usize), cx);
    assert!(exists(window, "part-0-30", cx));
    assert!(!exists(window, ("more-parts", 0usize), cx));
    read(&view, cx, |view, library| {
        assert!(view.grid.parts[0].iter().all(|part| library.preview_path(part.preview.as_deref().unwrap()).exists()));
    });

    click(window, "part-0-30", cx);
    assert!(exists(window, "detail", cx));
    view.read_with(cx, |view, _| assert_eq!(view.part.as_ref().unwrap().path, "Assets/Shop/Rings/Textures/Ring_Gold.png"));
    assert_eq!(count(window, "tree-file", cx), 31, "the folder of the picked texture is open");

    type_into(window, "search", "x", cx);
    assert!(exists(window, "no-results", cx));
}

#[gpui_kit::test]
fn a_part_far_down_a_large_folder_is_still_shown_in_the_tree(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(0);
    let paths: Vec<String> = (1..=250).map(|n| format!("Assets/Shop/Rings/Ring_{n:03}.prefab")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    std::fs::write(assets.path().join("Rings.unitypackage"), fixtures::unitypackage(&paths)).unwrap();
    let (window, _) = open_library(library, cx);

    type_into(window, "search", "ring_24", cx);
    click(window, "part-0-0", cx);

    assert_eq!(count(window, "tree-file", cx), 201, "the first 200 and the picked one");
}

fn ring_library(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<LibraryView>, (tempfile::TempDir, tempfile::TempDir)) {
    let (Fixture { library, dir }, assets) = fixtures::scanned(2);
    let rings = fixtures::unitypackage(&["Assets/Shop/Rings/Ring_01.prefab", "Assets/Shop/Rings/Ring_07.prefab"]);
    std::fs::write(assets.path().join("Rings.unitypackage"), rings).unwrap();
    let (window, view) = open_library(library, cx);
    (window, view, (dir, assets))
}

#[gpui_kit::test]
fn a_tag_added_with_a_part_open_sits_on_that_part_and_finds_it_again(cx: &mut TestAppContext) {
    let (window, view, _keep) = ring_library(cx);

    type_into(window, "search", "ring_", cx);
    click(window, "part-0-1", cx);
    type_into(window, "tag-input", "wedding", cx);
    press(window, "enter", cx);
    let tags = |view: &Entity<LibraryView>, cx: &mut TestAppContext| {
        read(view, cx, |view, library| {
            let part = view.grid.parts[0].iter().map(|part| part.tags.len()).collect::<Vec<_>>();
            (part, library.item_tags(view.grid.rows[0]).len())
        })
    };
    assert_eq!(tags(&view, cx), (vec![0, 1], 0));

    click(window, "tag-item", cx);
    view.read_with(cx, |view, _| assert!(view.part.is_none()));
    click(window, "part-0-1", cx);
    click(window, "view-list", cx);
    click(window, ("asset", 0usize), cx);
    view.read_with(cx, |view, _| assert!(view.part.is_none(), "a row stands for the whole item"));
    click(window, "view-grid", cx);
    type_into(window, "tag-input", "favorite", cx);
    press(window, "enter", cx);
    assert_eq!(tags(&view, cx), (vec![0, 1], 1));

    click(window, "search", cx);
    press(window, "ctrl-a", cx);
    press(window, "backspace", cx);
    type_into(window, "search", "wedding", cx);
    assert!(exists(window, "part-0-0", cx));
    assert!(!exists(window, "part-0-1", cx));
    view.read_with(cx, |view, _| assert_eq!(view.grid.parts[0][0].name(), "Ring_07.prefab"));
}

#[gpui_kit::test]
fn chosen_parts_and_items_are_tagged_and_filed_together(cx: &mut TestAppContext) {
    let (window, view, _keep) = ring_library(cx);
    assert!(!exists(window, "batch", cx));

    click(window, ("choose", 0usize), cx);
    view.read_with(cx, |view, _| assert_eq!((view.chosen.len(), view.selected), (1, None), "choosing does not open the detail"));
    click(window, "batch-clear", cx);
    assert!(!exists(window, "batch", cx));

    type_into(window, "search", "ring_", cx);
    click(window, "choose-all", cx);
    view.read_with(cx, |view, _| assert_eq!(view.chosen.len(), 2));
    click(window, "choose-part-0-0", cx);
    view.read_with(cx, |view, _| assert_eq!(view.chosen.len(), 1));
    type_into(window, "batch-tags", "wedding，gold", cx);
    click(window, "batch-tag", cx);
    assert!(!exists(window, "batch", cx));
    read(&view, cx, |view, _| {
        assert!(view.grid.parts[0][0].tags.is_empty());
        assert_eq!(view.grid.parts[0][1].tags, ["wedding", "gold"]);
    });

    click(window, "choose-part-0-1", cx);
    choose(window, "batch-folder", 0, cx);
    assert!(!exists(window, "batch", cx));
    read(&view, cx, |view, library| assert_eq!(library.folders_of(view.grid.rows[0]).len(), 1));
}

fn bikini_library(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<LibraryView>, (tempfile::TempDir, tempfile::TempDir)) {
    let (Fixture { library, dir }, assets) = fixtures::scanned(0);
    let bikini = fixtures::unitypackage(&[
        "Assets/Shop/Bikini/Bikini.prefab",
        "Assets/Shop/Bikini/Parts/Tights_Black.prefab",
        "Assets/Shop/Bikini/Textures/Body.png",
    ]);
    std::fs::write(assets.path().join("Sample_Bikini.unitypackage"), bikini).unwrap();
    let (window, view) = open_library(library, cx);
    (window, view, (dir, assets))
}

#[gpui_kit::test]
fn a_package_opens_into_a_folder_tree(cx: &mut TestAppContext) {
    let (window, _, _keep) = bikini_library(cx);

    click(window, ("asset", 0usize), cx);
    assert!(!exists(window, ("tree-folder", 0usize), cx));
    click(window, ("package", 0usize), cx);

    assert_eq!(count(window, "tree-folder", cx), 2, "Parts and Textures under the collapsed Assets/Shop/Bikini");
    assert_eq!(count(window, "tree-file", cx), 1, "Bikini.prefab");
    click(window, ("tree-folder", 0usize), cx);
    assert_eq!(count(window, "tree-file", cx), 2);
    click(window, ("package", 0usize), cx);
    assert!(!exists(window, ("tree-folder", 0usize), cx));
}

#[gpui_kit::test]
fn a_search_hit_inside_a_package_opens_the_tree_down_to_it(cx: &mut TestAppContext) {
    let (window, _, _keep) = bikini_library(cx);

    type_into(window, "search", "Tights", cx);
    click(window, ("asset", 0usize), cx);

    assert_eq!(count(window, "tree-file", cx), 2, "Bikini.prefab and the Tights inside the opened Parts folder");
}

#[gpui_kit::test]
fn removing_a_library_folder_asks_first_and_then_drops_its_items(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    let (window, _) = open_library(library, cx);
    assert_eq!(count(window, "asset", cx), 2);

    click(window, ("remove-root", 1usize), cx);
    cx.simulate_prompt_answer("Cancel");
    assert_eq!(count(window, "asset", cx), 2);

    click(window, ("remove-root", 1usize), cx);
    cx.simulate_prompt_answer("Remove source folder");
    assert!(exists(window, "empty-state", cx));
    assert!(!exists(window, "scope-root-1", cx));
    assert!(assets.path().join("Outfit00.unitypackage").exists());
}

#[gpui_kit::test]
fn a_link_that_is_not_booth_is_refused_without_going_online(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 5);
    let (window, view) = open_library(library, cx);

    click(window, ("asset", 0usize), cx);
    type_into(window, "booth-input", "https://example.com/items/7", cx);
    press(window, "enter", cx);

    assert!(exists(window, "booth-error", cx));
    assert!(!exists(window, "open-booth", cx));
    read(&view, cx, |view, library| assert!(library.booth_page(view.grid.rows[0]).is_none()));
}

#[gpui_kit::test]
fn a_linked_item_shows_its_booth_page_shop_and_cover(cx: &mut TestAppContext) {
    let Fixture { mut library, dir: _dir } = fixtures::library(3, 5);
    let id = library.items()[0].id;
    let booth = snowcase_core::library::StorePage {
        external_id: "7".into(),
        name: "Sample Outfit".into(),
        shop: "Sample Shop".into(),
        url: "https://shop.booth.pm/items/7".into(),
        images: Vec::new(),
    };
    let picture = snowcase_core::library::Picture { bytes: b"not really a jpeg".to_vec(), mime: "image/jpeg".into() };
    library.link_booth(id, &booth, Some(&picture), None).unwrap();
    let (window, view) = open_library(library, cx);
    let ix = read(&view, cx, |view, _| view.grid.rows.iter().position(|row| *row == id).unwrap());

    click(window, ("asset", ix), cx);

    assert!(exists(window, "open-booth", cx));
    read(&view, cx, |_, library| {
        assert_eq!(library.booth_page(id).map(|(_, title)| title), Some("Sample Outfit"));
        assert_eq!(library.shops(), [("Sample Shop".to_owned(), 1)]);
        assert!(library.cover_path(id).is_some());
    });
}

#[gpui_kit::test]
fn scrolling_the_grid_moves_past_the_first_rows(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(7, 300);
    let (window, _) = open_library(library, cx);

    assert!(exists(window, ("asset", 0usize), cx));
    scroll_down(window, ("asset", 0usize), 3000., cx);

    assert!(!exists(window, ("asset", 0usize), cx));
    assert!((60usize..300).any(|ix| exists(window, ("asset", ix), cx)));
}

#[gpui_kit::test]
fn the_list_view_shows_the_same_items_and_the_order_can_be_reversed(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 20);
    let (window, view) = open_library(library, cx);
    let (first, last) = read(&view, cx, |view, _| (view.grid.rows[0], *view.grid.rows.last().unwrap()));

    click(window, "view-list", cx);
    assert_eq!(count(window, "asset", cx), 20);
    click(window, "sort-direction", cx);
    read(&view, cx, |view, _| assert_eq!((view.grid.rows[0], *view.grid.rows.last().unwrap()), (last, first)));

    click(window, ("asset", 0usize), cx);
    read(&view, cx, |view, _| assert_eq!(view.selected, Some(last)));
    click(window, "view-grid", cx);
    assert!(exists(window, "detail", cx));
}

#[gpui_kit::test]
fn items_without_a_booth_link_are_a_filter_and_link_from_one_line_in_the_detail(cx: &mut TestAppContext) {
    let Fixture { mut library, dir: _dir } = fixtures::library(3, 5);
    let id = library.items()[0].id;
    let booth = snowcase_core::library::StorePage {
        external_id: "7".into(),
        name: "Sample Outfit".into(),
        shop: "Sample Shop".into(),
        url: "https://shop.booth.pm/items/7".into(),
        images: Vec::new(),
    };
    library.link_booth(id, &booth, None, None).unwrap();
    let (window, view) = open_library(library, cx);
    assert!(!exists(window, "scope-unlinked", cx));

    click(window, "more-filters", cx);
    click(window, "filter-unlinked", cx);

    assert_eq!(count(window, "asset", cx), 4);
    read(&view, cx, |view, _| assert!(!view.grid.rows.contains(&id)));
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, "booth-input", cx));
    click(window, "active-filter-unlinked", cx);
    assert_eq!(count(window, "asset", cx), 5);
}

#[gpui_kit::test]
fn the_sidebar_lists_unsorted_items_and_my_tags_and_a_tag_shows_the_tagged_files(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    std::fs::write(assets.path().join("Dress.unitypackage"), fixtures::unitypackage(&["Assets/Shop/Dress/Dress.prefab", "Assets/Shop/Dress/Tights.png"])).unwrap();
    let (window, view) = open_library(library, cx);
    click(window, "scope-recent", cx);
    assert_eq!(count(window, "asset", cx), 3);
    click(window, "scope-unsorted", cx);
    assert_eq!(count(window, "asset", cx), 3);
    assert!(!exists(window, "nav-tag-1", cx));

    type_into(window, "search", "tights", cx);
    click(window, "part-0-0", cx);
    type_into(window, "tag-input", "Legs", cx);
    press(window, "enter", cx);
    assert_eq!(count(window, "asset", cx), 0, "a tag on one file already counts as sorted");
    click(window, "search", cx);
    press(window, "ctrl-a", cx);
    press(window, "backspace", cx);
    assert_eq!(count(window, "asset", cx), 2);

    click(window, "nav-tag-1", cx);
    assert_eq!(count(window, "asset", cx), 1);
    assert!(exists(window, "part-0-0", cx) && !exists(window, "part-0-1", cx));
    assert!(exists(window, "active-filter-tag", cx), "the filter bar shows the same tag");
    click(window, "nav-tag-1", cx);
    assert_eq!(count(window, "asset", cx), 3, "a second click shows everything again");
    click(window, "nav-tag-1", cx);
    click(window, "scope-all", cx);
    assert_eq!(count(window, "asset", cx), 3);
    read(&view, cx, |view, _| assert_eq!(view.filter, Filter::default()));
}

#[gpui_kit::test]
fn a_note_saves_itself_and_stays_with_its_item(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 5);
    let (window, view) = open_library(library, cx);
    let (first, second) = read(&view, cx, |view, _| (view.grid.rows[0], view.grid.rows[1]));
    let note = |view: &Entity<LibraryView>, cx: &mut TestAppContext, id| read(view, cx, |_, library| library.item(id).unwrap().note.clone());
    let shown = |view: &Entity<LibraryView>, cx: &mut TestAppContext| view.read_with(cx, |view, cx| view.note.input.read(cx).value().to_string());

    click(window, ("asset", 0usize), cx);
    type_into(window, "note", "for Kikyo ", cx);
    assert_eq!(note(&view, cx, first), "");
    advance(window, super::detail::NOTE_PAUSE, cx);
    assert_eq!(note(&view, cx, first), "for Kikyo ");
    cx.update_window(window, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "in winter", cx)).unwrap();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let (first, second) = (view.grid.rows[0], view.grid.rows[1]);
            view.select(Some(second), window, cx);
            view.select(Some(first), window, cx);
            assert_eq!(view.note.input.read(cx).value(), "for Kikyo in winter", "the text waits for its write, it is not lost");
        });
    })
    .unwrap();
    click(window, ("asset", 1usize), cx);
    assert_eq!((note(&view, cx, first).as_str(), note(&view, cx, second).as_str()), ("for Kikyo in winter", ""));
    assert_eq!(shown(&view, cx), "");
    click(window, ("asset", 0usize), cx);
    assert_eq!(shown(&view, cx), "for Kikyo in winter");

    type_into(window, "search", "kikyo in", cx);
    assert_eq!(count(window, "asset", cx), 1);
    assert!(exists(window, ("hit", 0usize), cx));
}

#[gpui_kit::test]
fn a_write_in_the_background_does_not_interrupt_an_input_method_in_the_note(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 5);
    let (window, view) = open_library(library, cx);
    click(window, ("asset", 0usize), cx);
    type_into(window, "note", "abc", cx);
    advance(window, super::detail::NOTE_PAUSE, cx);

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.note.input.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "zhen", None, window, cx));
            let other = view.grid.rows[1];
            view.change(cx, move |library| library.tag(&item_node(other), "winter"));
        });
    })
    .unwrap();
    assert!(exists(window, "nav-tag-1", cx));
    view.read_with(cx, |view, cx| assert_eq!(view.note.input.read(cx).value(), "abczhen"));
}

#[gpui_kit::test]
fn closing_the_window_waits_for_the_last_note(cx: &mut TestAppContext) {
    let Fixture { library, dir } = fixtures::library(3, 5);
    let (window, view) = open_library(library, cx);
    let id = read(&view, cx, |view, _| view.grid.rows[0]);
    click(window, ("asset", 0usize), cx);
    type_into(window, "note", "last words", cx);

    assert!(!gpui_kit::VisualTestContext::from_window(window, cx).simulate_close(), "the note is written first");
    cx.run_until_parked();

    assert!(cx.windows().is_empty());
    assert_eq!(Library::open(dir.path()).unwrap().snapshot().item(id).unwrap().note, "last words");
}

#[gpui_kit::test]
fn a_source_folder_that_cannot_be_read_is_offline_and_its_files_are_not_missing(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    let away = assets.path().with_extension("away");
    std::fs::rename(assets.path(), &away).unwrap();
    let (window, view) = open_library(library, cx);

    assert!(exists(window, ("root-offline", 1usize), cx));
    click(window, ("asset", 0usize), cx);
    let states = |view: &Entity<LibraryView>, cx: &mut TestAppContext| {
        read(view, cx, |view, library| library.files(view.grid.rows[0])[0].locations.iter().map(|location| location.state).collect::<Vec<_>>())
    };
    assert_eq!(states(&view, cx), [snowcase_core::LocationState::Present]);
    view.read_with(cx, |view, cx| {
        let progress = view.store.read(cx).progress();
        assert_eq!((progress.done, progress.failures.len()), (0, 0), "nothing is read from an offline folder");
    });

    std::fs::rename(&away, assets.path()).unwrap();
    click(window, "rescan", cx);
    assert!(!exists(window, ("root-offline", 1usize), cx));
    read(&view, cx, |view, library| assert!(library.files(view.grid.rows[0])[0].blob.fingerprint.is_some()));
}

#[gpui_kit::test]
fn list_columns_sort_and_resize_and_the_layout_is_remembered(cx: &mut TestAppContext) {
    let prefs_dir = tempfile::tempdir().unwrap();
    let path = prefs_dir.path().join("prefs.json");
    cx.update(|cx| prefs::init(Some(path.clone()), cx));
    let Fixture { library, dir: _dir } = fixtures::library(3, 20);
    let (window, view) = open_library(library, cx);
    let sizes = |view: &LibraryView, library: &snowcase_core::snapshot::Snapshot| -> Vec<i64> {
        view.grid.rows.iter().map(|id| library.facts(*id).map_or(0, |facts| facts.size)).collect()
    };

    click(window, "view-list", cx);
    click(window, ("column", 4usize), cx);
    read(&view, cx, |view, library| assert!(sizes(view, library).is_sorted_by(|a, b| a >= b)));
    click(window, ("column", 4usize), cx);
    read(&view, cx, |view, library| assert!(sizes(view, library).is_sorted()));

    let shop = width(window, ("column", 1usize), cx);
    drag_by(window, ("resize-column", 1usize), 40., cx);
    let resized = width(window, ("column", 1usize), cx);
    assert!((resized - shop - 40.).abs() < 1., "{shop} -> {resized}");
    drag_by(window, ("resize-column", 0usize), 30., cx);
    assert!((width(window, ("column", 1usize), cx) - resized + 30.).abs() < 1.);
    let remembered = width(window, ("column", 1usize), cx);

    cx.update(|cx| prefs::init(Some(path.clone()), cx));
    let Fixture { library: again, dir: _again } = fixtures::library(3, 20);
    let (window, view) = open_library(again, cx);

    assert!(exists(window, ("column", 0usize), cx), "the list view is remembered");
    read(&view, cx, |view, library| {
        assert_eq!((view.grid.view.sort, view.grid.view.reversed), (SortKey::Size, true));
        assert!(sizes(view, library).is_sorted());
    });
    assert!((width(window, ("column", 1usize), cx) - remembered).abs() < 1.);
}

#[gpui_kit::test]
fn a_license_is_one_attribute_line_that_opens_into_every_term(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::licensed();
    let (window, _) = open_library(library, cx);

    click(window, ("asset", 0usize), cx);
    assert!(exists(window, "license-summary", cx));
    assert!(!exists(window, "license", cx));

    click(window, "license-summary", cx);
    assert!(exists(window, "license", cx));
    assert!(exists(window, "license-notes", cx));
    assert!(exists(window, ("license-term", 0usize), cx));
    assert!(exists(window, ("license-term", 22usize), cx));
    assert!(exists(window, "open-license", cx));

    click(window, "license-summary", cx);
    assert!(!exists(window, "license", cx));
}

#[gpui_kit::test]
fn a_license_filter_drops_only_items_whose_license_clearly_says_no(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::licensed();
    let (window, _) = open_library(library, cx);

    click(window, "more-filters", cx);
    click(window, "license-filter-toggle", cx);
    assert!(exists(window, "license-filter", cx));
    choose(window, "license-item", 0, cx);
    assert_eq!(count(window, "license-option", cx), 5);

    click(window, ("license-option", 3usize), cx);
    assert_eq!(count(window, "asset", cx), 0);
    assert!(exists(window, ("active-filter-license", 0usize), cx));

    click(window, ("license-option", 1usize), cx);
    assert_eq!(count(window, "asset", cx), 1);
    assert!(exists(window, ("hit", 0usize), cx));

    click(window, "save-license-condition", cx);
    type_into(window, "condition-name", "Personal", cx);
    press(window, "enter", cx);
    assert!(!exists(window, ("active-filter-license", 0usize), cx));
    assert_eq!(count(window, "asset", cx), 1);
    assert!(exists(window, ("hit", 0usize), cx), "the saved condition marks the item too");
    click(window, ("condition", 1usize), cx);
    assert_eq!(count(window, "asset", cx), 1);
    assert!(!exists(window, ("hit", 0usize), cx));
}

fn open_with_booth(library: Library, site: Vec<(String, Vec<u8>)>, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<LibraryView>) {
    use snowcase_booth::{FetchError, Fetched};

    let site: std::collections::HashMap<String, Vec<u8>> = site.into_iter().collect();
    let fetch = move |url: &str, _referer: bool| match site.get(url) {
        Some(bytes) => Ok(Fetched { bytes: bytes.clone(), mime: "image/jpeg".into() }),
        None => Err(FetchError::Status { code: 404, retry_after: None }),
    };
    open_with_fetch(library, fetch, cx)
}

fn open_with_fetch(
    library: Library,
    fetch: impl Fn(&str, bool) -> Result<snowcase_booth::Fetched, snowcase_booth::FetchError> + Send + Sync + 'static,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<LibraryView>) {
    use std::sync::Arc;
    use std::time::Duration;

    use crate::library_store::BoothAccess;

    let access = BoothAccess { fetch: Arc::new(fetch), account: None, start: Duration::ZERO, floor: Duration::ZERO, pictures: Duration::ZERO };
    open(cx, |window, cx| {
        let store = cx.new(|cx| {
            let mut store = LibraryStore::new(Ok(library), cx);
            store.set_booth(access);
            store
        });
        cx.new(|cx| LibraryView::new(store, window, cx))
    })
}

#[gpui_kit::test]
fn after_scanning_an_item_whose_download_matches_on_booth_is_linked_with_both_cover_sizes(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::licensed();
    let (window, view) = open_with_booth(library, fixtures::booth_site("Hair", "Hair_v1.2.unitypackage"), cx);

    assert_eq!(count(window, "asset", cx), 1);
    read(&view, cx, |view, library| {
        let id = view.grid.rows[0];
        assert_eq!(library.booth_page(id).map(|(_, title)| title), Some("Hair (BOOTH)"));
        assert_eq!(std::fs::read(library.cover_path(id).unwrap()).unwrap(), b"large picture");
        assert_eq!(std::fs::read(library.cover_small_path(id).unwrap()).unwrap(), b"small picture");
    });
    assert!(!exists(window, "lookup-progress", cx));

    click(window, ("asset", 0usize), cx);
    click(window, "kept-page", cx);
    assert!(exists(window, "page-text", cx) && !exists(window, "page-note", cx));
    read(&view, cx, |view, _| {
        let page = &view.detail.page.as_ref().unwrap().pages[0].page;
        assert_eq!((page.description.as_str(), page.variations[0].price), ("Comes with Hair.", Some(1200)));
    });
    click(window, "keep-page-again", cx);
    assert!(exists(window, "page-note", cx));
    read(&view, cx, |view, _| assert_eq!(view.detail.page.as_ref().unwrap().pages.len(), 1, "the same page is kept once"));
}

#[gpui_kit::test]
fn a_wrong_booth_link_can_be_removed_and_does_not_come_back(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::licensed();
    let (window, view) = open_with_booth(library, fixtures::booth_site("Hair", "Hair_v1.2.unitypackage"), cx);
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, "open-booth", cx));
    assert!(!exists(window, "booth-input", cx));

    click(window, "unlink-booth", cx);

    assert!(!exists(window, "open-booth", cx));
    assert!(!exists(window, "unlink-booth", cx));
    assert!(exists(window, "booth-input", cx));
    click(window, "rescan", cx);
    read(&view, cx, |view, library| {
        let id = view.grid.rows[0];
        assert!(library.booth_page(id).is_none());
        assert!(library.cover_path(id).is_none());
    });
}

#[gpui_kit::test]
fn without_a_connection_the_lookup_stops_but_not_for_the_day(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use snowcase_core::lookup::Halt;

    use crate::library_store::LookupPhase;

    let (Fixture { library, dir }, _assets) = fixtures::scanned(5);
    let requests = Arc::new(AtomicUsize::new(0));
    let sent = requests.clone();
    let offline = move |_: &str, _: bool| {
        sent.fetch_add(1, Ordering::SeqCst);
        Err(snowcase_booth::FetchError::Network("offline".into()))
    };
    let (window, view) = open_with_fetch(library, offline, cx);

    for _ in 0..20 {
        advance(window, Duration::from_secs(10), cx);
    }

    assert!(exists(window, "lookup-progress", cx));
    assert!(!exists(window, "pause-lookup", cx));
    view.read_with(cx, |view, cx| assert_eq!(view.store.read(cx).lookup_progress().phase, LookupPhase::Halted(Halt::Offline)));
    assert_eq!(requests.load(Ordering::SeqCst), 4);
    assert_eq!(Library::open(dir.path()).unwrap().lookups_stopped_until().unwrap(), None);
}

#[gpui_kit::test]
fn an_item_booth_keeps_failing_on_is_not_asked_for_again_by_the_next_scan(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(1);
    let requests = Arc::new(AtomicUsize::new(0));
    let sent = requests.clone();
    let broken = move |_: &str, _: bool| {
        sent.fetch_add(1, Ordering::SeqCst);
        Err(snowcase_booth::FetchError::Status { code: 500, retry_after: None })
    };
    let (window, _) = open_with_fetch(library, broken, cx);
    for _ in 0..10 {
        advance(window, Duration::from_secs(10), cx);
    }
    assert_eq!(requests.load(Ordering::SeqCst), 3);

    click(window, "rescan", cx);
    for _ in 0..10 {
        advance(window, Duration::from_secs(10), cx);
    }

    assert_eq!(requests.load(Ordering::SeqCst), 3);
}

#[gpui_kit::test]
fn a_refusal_stops_lookups_for_a_day_even_after_a_restart(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use snowcase_core::lookup::Halt;

    use crate::library_store::LookupPhase;

    let (Fixture { library, dir }, _assets) = fixtures::scanned(5);
    let requests = Arc::new(AtomicUsize::new(0));
    let refuse = |requests: &Arc<AtomicUsize>| {
        let sent = requests.clone();
        move |_: &str, _: bool| {
            sent.fetch_add(1, Ordering::SeqCst);
            Err(snowcase_booth::FetchError::Status { code: 403, retry_after: None })
        }
    };
    let (window, view) = open_with_fetch(library, refuse(&requests), cx);
    assert!(exists(window, "lookup-progress", cx));
    view.read_with(cx, |view, cx| assert_eq!(view.store.read(cx).lookup_progress().phase, LookupPhase::Halted(Halt::Refused)));
    assert_eq!(requests.load(Ordering::SeqCst), 2);

    let (window, view) = open_with_fetch(Library::open(dir.path()).unwrap(), refuse(&requests), cx);

    assert!(exists(window, "lookup-progress", cx));
    view.read_with(cx, |view, cx| assert_eq!(view.store.read(cx).lookup_progress().phase, LookupPhase::Halted(Halt::Refused)));
    assert_eq!(requests.load(Ordering::SeqCst), 2);
}

#[gpui_kit::test]
fn an_item_is_not_linked_when_the_connection_drops_during_its_cover(cx: &mut TestAppContext) {
    use snowcase_booth::{FetchError, Fetched};

    let (Fixture { library, dir: _dir }, _assets) = fixtures::licensed();
    let site: std::collections::HashMap<String, Vec<u8>> =
        fixtures::booth_site("Hair", "Hair_v1.2.unitypackage").into_iter().collect();
    let fetch = move |url: &str, _: bool| match site.get(url) {
        Some(bytes) if !url.contains("pximg") => Ok(Fetched { bytes: bytes.clone(), mime: "text/html".into() }),
        _ => Err(FetchError::Network("dropped".into())),
    };
    let (window, view) = open_with_fetch(library, fetch, cx);

    assert_eq!(count(window, "asset", cx), 1);
    read(&view, cx, |view, library| assert!(library.booth_page(view.grid.rows[0]).is_none()));
}

#[gpui_kit::test]
fn disk_mode_follows_the_source_folders_as_they_come_and_go(cx: &mut TestAppContext) {
    let (first, second) = (fixtures::packages(1), fixtures::packages(2));
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, view) = open_library(library, cx);
    let add = |path: &std::path::Path, cx: &mut TestAppContext| {
        click(window, "add-root", cx);
        let path = path.to_path_buf();
        cx.simulate_path_prompt_response(move |_| Some(vec![path]));
    };

    click(window, "mode-disk", cx);
    assert!(exists(window, "empty-state", cx));
    add(first.path(), cx);
    assert_eq!(count(window, "disk-entry", cx), 1);
    add(second.path(), cx);

    click(window, ("remove-root", 1usize), cx);
    cx.simulate_prompt_answer("Remove source folder");
    assert_eq!(count(window, "disk-entry", cx), 2);
    read(&view, cx, |view, library| assert_eq!(view.disk.open.as_ref().unwrap().0, library.roots()[0].0.id));
}

#[gpui_kit::test]
fn a_rescan_shows_new_subfolders_in_the_open_tree(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::on_disk();
    let (window, _) = open_library(library, cx);
    click(window, "fold-dir-1-", cx);
    assert!(exists(window, "dir-1-Outfits", cx));

    std::fs::create_dir(assets.path().join("New")).unwrap();
    click(window, "rescan", cx);

    assert!(exists(window, "dir-1-New", cx));
}

#[gpui_kit::test]
fn an_unconfirmed_booth_match_waits_as_a_candidate_the_user_can_link(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::licensed();
    let (window, view) = open_with_booth(library, fixtures::booth_site("Hair", "Other_v1.0.zip"), cx);

    click(window, ("asset", 0usize), cx);
    read(&view, cx, |view, library| assert!(library.booth_page(view.grid.rows[0]).is_none()));
    assert!(exists(window, ("booth-candidate", 0usize), cx));

    click(window, ("booth-candidate", 0usize), cx);

    read(&view, cx, |view, library| {
        let id = view.grid.rows[0];
        assert_eq!(library.booth_page(id).map(|(_, title)| title), Some("Hair (BOOTH)"));
        assert!(library.cover_small_path(id).is_some());
    });
    assert!(!exists(window, ("booth-candidate", 0usize), cx));
}

#[gpui_kit::test]
fn disk_mode_lists_a_source_folder_as_it_is_on_disk_and_marks_how_entries_relate(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::on_disk();
    let (window, view) = open_library(library, cx);
    let names = |view: &Entity<LibraryView>, cx: &mut TestAppContext| {
        view.read_with(cx, |view, _| {
            view.disk.listings[view.disk.open.as_ref().unwrap()].as_ref().unwrap().iter().map(|entry| entry.name.clone()).collect::<Vec<_>>()
        })
    };

    click(window, "mode-disk", cx);
    assert!(!exists(window, "search", cx));
    assert_eq!(names(&view, cx), ["Outfits", "Broken.rar", "Hair.zip"], "folders first, then files by name");
    assert!(exists(window, "disk-mark-1-0", cx), "the rar is marked as not supported");

    click(window, "fold-dir-1-", cx);
    click(window, "dir-1-Outfits", cx);
    assert_eq!(names(&view, cx), ["Coat_v1.0", "Coat_v1.0.zip", "Coat_v1.1.zip", "Knit.zip"]);
    view.read_with(cx, |view, _| {
        use snowcase_core::snapshot::DiskMark;
        let extracted = &view.disk.marks[0];
        assert!(extracted.marks.contains(&DiskMark::Extracted("Coat_v1.0.zip".to_owned())));
        assert!(extracted.outdated(), "a newer version sits next to it");
        assert!(!view.disk.marks[2].outdated(), "the newest version is not dimmed");
    });

    click(window, ("disk-entry", 0usize), cx);
    view.read_with(cx, |view, _| assert_eq!(view.selected, view.disk.marks[1].item, "the extracted folder opens its archive's item"));
    double_click(window, ("disk-entry", 0usize), cx);
    assert_eq!(names(&view, cx), ["Coat"]);

    click(window, ("crumb", 0usize), cx);
    assert_eq!(names(&view, cx).len(), 3);
    view.read_with(cx, |_, cx| {
        let saved: Vec<(i64, String)> = prefs::get(super::nav::DIR_PREFS, cx).unwrap();
        assert_eq!(saved, [(1, String::new())], "the open folders are remembered");
    });

    click(window, "mode-library", cx);
    assert!(exists(window, "search", cx));
    assert_eq!(count(window, "asset", cx), 4);
}

#[gpui_kit::test]
fn the_tag_manager_renames_merges_close_tags_and_deletes(cx: &mut TestAppContext) {
    let (Fixture { mut library, dir: _dir }, _assets) = fixtures::scanned(3);
    let ids: Vec<_> = library.items().iter().map(|item| item.id).collect();
    for (id, name) in [(ids[0], "Tights"), (ids[1], "Black Tights"), (ids[2], "Olive")] {
        library.tag(&item_node(id), name).unwrap();
    }
    let (window, view) = open_library(library, cx);
    let names = |view: &Entity<LibraryView>, cx: &mut TestAppContext| -> Vec<String> {
        read(view, cx, |_, library| library.tags().iter().map(|tag| tag.name.clone()).collect())
    };
    click(window, "nav-tag-2", cx);
    click(window, "manage-tags", cx);
    assert_eq!(count(window, "tag-row", cx), 3);
    assert!(!exists(window, "search", cx), "nothing in the top bar would act on the list of tags");

    type_into(window, "tag-find", "black", cx);
    assert_eq!(count(window, "tag-row", cx), 1);
    click(window, "near-tag-0-1", cx);
    click(window, ("keep-tag", 1usize), cx);
    cx.simulate_prompt_answer("Merge");
    assert!(!exists(window, "merge-tags", cx));
    assert_eq!(names(&view, cx), ["Tights", "Olive"]);
    read(&view, cx, |view, _| assert_eq!(view.filter.tag, Some(snowcase_core::TagId(1)), "the filter follows the merge"));

    click(window, "tag-find", cx);
    press(window, "ctrl-a", cx);
    press(window, "backspace", cx);
    click(window, "tag-sort-name", cx);
    click(window, ("rename-tag", 0usize), cx);
    press(window, "ctrl-a", cx);
    cx.update_window(window, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "Leaf", cx)).unwrap();
    press(window, "enter", cx);
    assert_eq!(names(&view, cx), ["Tights", "Leaf"]);

    let (item, leaf) = read(&view, cx, |_, library| {
        let leaf = library.tags()[1].id;
        (library.items().iter().find(|item| library.item_tags(item.id).iter().any(|tag| tag.id == leaf)).unwrap().id, leaf)
    });
    view.update(cx, |view, cx| view.change(cx, move |library| library.untag(&item_node(item), leaf)));
    click(window, ("tag-name", 0usize), cx);
    view.update(cx, |view, cx| view.change(cx, move |library| library.tag(&item_node(item), "Other")));
    assert!(exists(window, "no-results", cx));
    read(&view, cx, |view, _| assert_eq!(view.filter.tag, Some(leaf), "an unused tag stays the filter until it is cleared"));
    click(window, "manage-tags", cx);
    click(window, ("delete-tag", 1usize), cx);
    cx.simulate_prompt_answer("Delete");
    click(window, "tag-sort-name", cx);
    assert_eq!(names(&view, cx), ["Tights", "Leaf"]);

    click(window, ("rename-tag", 0usize), cx);
    press(window, "ctrl-a", cx);
    cx.update_window(window, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "tights", cx)).unwrap();
    press(window, "enter", cx);
    cx.simulate_prompt_answer("Cancel");
    assert_eq!(names(&view, cx).len(), 2, "taking a name in use asks before merging");

    click(window, ("delete-tag", 0usize), cx);
    cx.simulate_prompt_answer("Delete");
    assert_eq!(count(window, "tag-row", cx), 1);
    assert_eq!(names(&view, cx), ["Tights"]);
    click(window, ("tag-name", 0usize), cx);
    assert!(!exists(window, ("tag-row", 0usize), cx));
    assert_eq!(count(window, "asset", cx), 2);
}

#[gpui_kit::test]
fn the_cover_opens_every_picture_and_store_pictures_load_only_when_looked_at(cx: &mut TestAppContext) {
    let (Fixture { library, dir }, _assets) = fixtures::licensed();
    let (window, view) = open_with_booth(library, fixtures::booth_site("Hair", "Hair_v1.2.unitypackage"), cx);
    click(window, ("asset", 0usize), cx);
    assert!(!dir.path().join("gallery").exists());

    click(window, "detail-cover", cx);
    assert!(exists(window, "viewer", cx));
    assert!(!exists(window, "picture-cover", cx), "the picture shown first is the cover");
    assert!(!dir.path().join("gallery").exists(), "nothing is downloaded before it is looked at");
    press(window, "left", cx);
    assert!(dir.path().join("gallery").exists());
    let third = [fixtures::PNG, b"third"].concat();
    let shown = |view: &Entity<LibraryView>, cx: &mut TestAppContext| {
        view.read_with(cx, |view, _| std::fs::read(view.viewer.open.as_ref().unwrap().shown.as_ref().unwrap().path.as_ref().unwrap()).unwrap())
    };
    assert_eq!(shown(&view, cx), third);
    click(window, "picture-keep", cx);
    assert_eq!(shown(&view, cx), third, "keeping a picture stays on it although it moves forward in the list");
    press(window, "right", cx);
    assert_eq!(shown(&view, cx), fixtures::PNG);
    click(window, "picture-keep", cx);
    assert!(!exists(window, "picture-keep", cx) && exists(window, "picture-remove", cx));
    click(window, "picture-cover", cx);
    read(&view, cx, |view, library| {
        assert_eq!(std::fs::read(library.cover_path(view.grid.rows[0]).unwrap()).unwrap(), fixtures::PNG);
    });

    let own = dir.path().join("own.png");
    std::fs::write(&own, [fixtures::PNG, b"different"].concat()).unwrap();
    let broken = dir.path().join("broken.png");
    std::fs::write(&broken, b"no picture").unwrap();
    click(window, "picture-add", cx);
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple);
        Some(vec![own, broken])
    });
    assert!(exists(window, "viewer", cx));
    view.read_with(cx, |view, _| assert_eq!(view.viewer.open.as_ref().unwrap().unreadable, 1));
    read(&view, cx, |view, library| assert_eq!(library.pictures(view.grid.rows[0]).len(), 4));
    press(window, "right", cx);
    click(window, "picture-remove", cx);
    read(&view, cx, |view, library| assert_eq!(library.pictures(view.grid.rows[0]).len(), 3));
    press(window, "escape", cx);
    assert!(!exists(window, "viewer", cx));
}

#[gpui_kit::test]
fn the_second_search_result_links_when_the_first_does_not_match_and_a_lookup_can_be_repeated(cx: &mut TestAppContext) {
    use std::sync::{Arc, Mutex};

    use snowcase_booth::{FetchError, Fetched, listing_url, search_url};

    let (Fixture { library, dir: _dir }, _assets) = fixtures::licensed();
    let cards = |ids: &[u64]| {
        let cards: Vec<String> =
            ids.iter().map(|id| format!(r#"<li class="item-card" data-product-id="{id}" data-product-name="Item {id}" data-product-brand="s"></li>"#)).collect();
        cards.concat().into_bytes()
    };
    let page = |id: u64, file: &str| {
        format!(
            r#"{{"id": {id}, "name": "Item {id}", "url": "https://s.booth.pm/items/{id}", "shop": {{"name": "S"}},
                "variations": [{{"downloadables": [{{"name": "{file}"}}]}}]}}"#
        )
        .into_bytes()
    };
    let site = Arc::new(Mutex::new(std::collections::HashMap::from([
        (search_url("Hair"), cards(&[1, 2, 3])),
        (listing_url(1), page(1, "Other.zip")),
        (listing_url(2), page(2, "Another.zip")),
    ])));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (served, log) = (site.clone(), asked.clone());
    let fetch = move |url: &str, _: bool| {
        log.lock().unwrap().push(url.to_owned());
        let bytes = served.lock().unwrap().get(url).cloned().ok_or(FetchError::Status { code: 404, retry_after: None })?;
        Ok(Fetched { bytes, mime: "text/html".into() })
    };
    let (window, view) = open_with_fetch(library, fetch, cx);

    assert!(exists(window, "lookup-summary", cx));
    assert_eq!(*asked.lock().unwrap(), [search_url("Hair"), listing_url(1), listing_url(2), listing_url(3)]);
    click(window, "show-maybe", cx);
    assert_eq!(count(window, "asset", cx), 1);
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, ("booth-candidate", 2usize), cx));

    site.lock().unwrap().insert(listing_url(3), page(3, "Hair_v1.3.zip"));
    click(window, "look-up-again", cx);
    read(&view, cx, |view, library| {
        assert_eq!(library.booth_page(view.selected.unwrap()).map(|(_, title)| title), Some("Item 3"));
        assert!(view.grid.rows.is_empty(), "it is no longer waiting to be confirmed");
    });
    click(window, "active-filter-maybe", cx);
    click(window, "dismiss-summary", cx);
    assert!(!exists(window, "lookup-summary", cx));
}

#[gpui_kit::test]
fn a_listing_that_needs_signing_in_is_asked_for_once_even_when_two_versions_share_it(cx: &mut TestAppContext) {
    use std::sync::{Arc, Mutex};

    use snowcase_booth::{FetchError, Fetched, listing_url, search_url};

    let assets = tempfile::tempdir().unwrap();
    for version in ["1.0", "1.1"] {
        std::fs::write(assets.path().join(format!("Hair_v{version}.unitypackage")), fixtures::unitypackage(&["Assets/S/Hair/Hair.prefab"])).unwrap();
    }
    let Fixture { mut library, dir: _dir } = fixtures::empty();
    library.scan_root(assets.path(), snowcase_core::CodePage::Other).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let fetch = move |url: &str, _: bool| {
        log.lock().unwrap().push(url.to_owned());
        let card = r#"<li class="item-card" data-product-id="1" data-product-name="Hair" data-product-brand="s"></li>"#;
        match url == search_url("Hair") {
            true => Ok(Fetched { bytes: card.into(), mime: "text/html".into() }),
            false => Err(FetchError::Status { code: 403, retry_after: None }),
        }
    };
    let (window, view) = open_with_fetch(library, fetch, cx);

    assert_eq!(count(window, "asset", cx), 2);
    assert_eq!(*asked.lock().unwrap(), [search_url("Hair"), listing_url(1)]);
    assert!(exists(window, "lookup-summary", cx), "two versions sharing one listing are no refusal");
    read(&view, cx, |_, library| assert_eq!(library.lookup_summary().needs_login, 2));
}

#[gpui_kit::test]
fn an_offline_source_folder_gets_a_new_place_and_a_doubtful_one_is_asked_about(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    let away = assets.path().with_extension("moved");
    std::fs::rename(assets.path(), &away).unwrap();
    let empty = tempfile::tempdir().unwrap();
    let (window, view) = open_library(library, cx);

    click(window, ("move-root", 1usize), cx);
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories);
        Some(vec![empty.path().to_path_buf()])
    });
    cx.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    assert!(exists(window, ("root-offline", 1usize), cx));
    click(window, ("move-root", 1usize), cx);
    cx.simulate_path_prompt_response(|_| Some(vec![away.clone()]));

    assert!(!exists(window, ("root-offline", 1usize), cx));
    assert_eq!(count(window, "asset", cx), 2);
    read(&view, cx, |view, library| {
        assert!(library.files(view.grid.rows[0])[0].locations[0].state == snowcase_core::LocationState::Present);
    });
    std::fs::remove_dir_all(&away).unwrap();
}

#[gpui_kit::test]
fn a_dropped_file_that_moves_later_is_found_again_and_drops_from_a_source_folder_only_scan(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(1);
    let loose = tempfile::tempdir().unwrap();
    let file = loose.path().join("Lamp.unitypackage");
    std::fs::write(&file, fixtures::unitypackage(&["Assets/Shop/Lamp/Lamp.prefab"])).unwrap();
    let (window, view) = open_library(library, cx);

    let inside = assets.path().join("New.unitypackage");
    std::fs::write(&inside, fixtures::unitypackage(&["Assets/Shop/New/New.prefab"])).unwrap();
    drop_paths(window, vec![inside], cx);
    assert_eq!(count(window, "asset", cx), 2);
    read(&view, cx, |view, library| assert_eq!((view.status.outside, library.loose_files().len()), (0, 0)));
    drop_paths(window, vec![file.clone()], cx);
    assert_eq!(count(window, "asset", cx), 3);
    view.read_with(cx, |view, _| assert_eq!(view.status.outside, 1));

    std::fs::rename(&file, loose.path().join("Lamp (1).unitypackage")).unwrap();
    click(window, "rescan", cx);
    click(window, ("asset", 0usize), cx);
    click(window, ("find-file", 0usize), cx);
    cx.simulate_path_prompt_response(|_| Some(vec![loose.path().to_path_buf()]));
    assert!(!exists(window, ("find-file", 0usize), cx));
    view.read_with(cx, |view, _| assert_eq!(view.status.notice, None));
}

#[gpui_kit::test]
fn ticked_items_merge_into_the_largest_one_and_a_file_splits_off_again(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(3);
    let (window, view) = open_library(library, cx);
    for ix in [0usize, 1] {
        click(window, ("choose", ix), cx);
    }
    click(window, "batch-merge", cx);
    cx.simulate_prompt_answer("Merge");
    assert_eq!(count(window, "asset", cx), 2);
    assert!(!exists(window, "batch", cx));

    assert!(exists(window, ("split-file", 1usize), cx));
    click(window, ("split-file", 0usize), cx);
    assert_eq!(count(window, "asset", cx), 3);
    assert!(!exists(window, ("split-file", 0usize), cx), "one file is left");
    read(&view, cx, |view, library| assert_eq!(library.files(view.selected.unwrap()).len(), 1));
}

#[gpui_kit::test]
fn edits_are_undone_one_by_one_from_the_status_bar_or_the_keyboard(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(3);
    let (window, view) = open_library(library, cx);
    assert!(!exists(window, "undo", cx));
    click(window, ("asset", 0usize), cx);
    for tag in ["winter", "coat"] {
        type_into(window, "tag-input", tag, cx);
        press(window, "enter", cx);
    }
    let tags = |view: &Entity<LibraryView>, cx: &mut TestAppContext| read(view, cx, |_, library| library.tags().len());
    assert_eq!(tags(&view, cx), 2);

    type_into(window, "search", "Outfit", cx);
    press(window, "ctrl-z", cx);
    assert_eq!(tags(&view, cx), 2, "inside a text box the key belongs to the text");
    click(window, "undo", cx);
    assert_eq!(tags(&view, cx), 1);
    click(window, "status-bar", cx);
    press(window, "ctrl-z", cx);
    assert_eq!(tags(&view, cx), 0);
    assert!(!exists(window, "undo", cx));

    click(window, ("remove-root", 1usize), cx);
    cx.simulate_prompt_answer("Remove source folder");
    assert_eq!(count(window, "asset", cx), 0);
    click(window, "undo", cx);
    read(&view, cx, |_, library| assert_eq!((library.items().len(), library.roots().len()), (3, 1)));
}

#[gpui_kit::test]
fn an_attribute_is_added_filtered_by_its_name_and_removed_by_its_cross(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(3);
    let (window, view) = open_library(library, cx);
    click(window, ("asset", 0usize), cx);
    click(window, "add-attribute", cx);
    choose(window, "attribute-key", 1, cx);
    type_into(window, "attribute-value", "Kikyo", cx);
    press(window, "enter", cx);
    assert!(!exists(window, "attribute-value", cx));

    click(window, "add-attribute", cx);
    type_into(window, "attribute-value", "half typed", cx);
    click(window, ("asset", 1usize), cx);
    click(window, "add-attribute", cx);
    view.read_with(cx, |view, cx| assert_eq!(view.detail.attribute_value.read(cx).value(), ""));
    click(window, ("asset", 0usize), cx);
    click(window, "scope-unsorted", cx);
    click(window, ("filter-by-attribute", 0usize), cx);
    assert_eq!(count(window, "asset", cx), 1);
    read(&view, cx, |view, _| assert_eq!(view.filter.scope, Scope::All));
    assert!(exists(window, "active-filter-attribute", cx));
    click(window, "remove-attribute-0", cx);
    assert_eq!(count(window, "asset", cx), 3, "a filter nothing carries any more goes away");
    click(window, "undo", cx);
    read(&view, cx, |_, library| assert_eq!(library.attribute_values(snowcase_core::FacetKey::Target).count(), 1));

    type_into(window, "tag-input", "winter", cx);
    press(window, "enter", cx);
    click(window, "filter-by-tag-1", cx);
    assert_eq!(count(window, "asset", cx), 1);
    assert!(exists(window, "remove-tag-1", cx), "looking for a tag does not take it off");
}

#[gpui_kit::test]
fn a_new_search_starts_at_the_top_and_a_clicked_card_stays_in_view(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(7, 90);
    let (window, view) = open_library(library, cx);
    exists(window, ("asset", 0usize), cx);
    view.update(cx, |view, cx| {
        view.scroll_to_row(60);
        cx.notify();
    });
    assert!(!exists(window, ("asset", 0usize), cx) && exists(window, ("asset", 60usize), cx));

    click(window, ("asset", 60usize), cx);
    assert!(exists(window, "detail", cx) && exists(window, ("asset", 60usize), cx));
    click(window, ("asset", 60usize), cx);

    view.update(cx, |view, cx| {
        view.grid.view.reversed = !view.grid.view.reversed;
        view.refresh(cx);
    });
    assert!(exists(window, ("asset", 0usize), cx));
}

#[gpui_kit::test]
fn a_collection_is_named_when_it_is_made_and_can_be_renamed_and_deleted(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(7, 3);
    let (window, view) = open_library(library, cx);
    let names = |cx: &mut TestAppContext| {
        read(&view, cx, |_, library| library.folder_tree().iter().map(|row| row.folder.name.clone()).collect::<Vec<_>>())
    };
    let before = names(cx).len();

    click(window, "add-folder", cx);
    assert!(exists(window, "folder-rename", cx));
    press(window, "backspace", cx);
    type_into(window, "folder-rename", "Commission", cx);
    press(window, "enter", cx);
    assert!(!exists(window, "folder-rename", cx) && names(cx).contains(&"Commission".to_owned()));
    let id = read(&view, cx, |_, library| library.folder_tree().iter().find(|row| row.folder.name == "Commission").unwrap().folder.id.0);

    click(window, format!("scope-folder-{id}"), cx);
    click(window, ("delete-folder", id as usize), cx);
    assert_eq!(names(cx).len(), before);
    view.read_with(cx, |view, _| assert_eq!(view.filter.scope, Scope::All));
    click(window, "undo", cx);
    assert!(names(cx).contains(&"Commission".to_owned()));
}

#[gpui_kit::test]
fn with_automatic_lookups_off_only_the_item_the_user_asks_for_goes_to_booth(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(3);
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let fetch = move |url: &str, _: bool| {
        log.lock().unwrap().push(url.to_owned());
        Err(snowcase_booth::FetchError::Status { code: 404, retry_after: None })
    };
    let access = crate::library_store::BoothAccess {
        fetch: std::sync::Arc::new(fetch),
        account: None,
        start: std::time::Duration::ZERO,
        floor: std::time::Duration::ZERO,
        pictures: std::time::Duration::ZERO,
    };
    let (window, _view) = open(cx, |window, cx| {
        let store = cx.new(|cx| {
            let mut store = LibraryStore::new(Ok(library), cx);
            store.set_booth(access);
            store.look_up_by_itself(false, cx);
            store
        });
        cx.new(|cx| LibraryView::new(store, window, cx))
    });

    click(window, ("asset", 0usize), cx);
    assert!(asked.lock().unwrap().is_empty());
    click(window, "look-up-again", cx);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn an_item_with_a_newer_release_is_marked_filtered_and_explained(cx: &mut TestAppContext) {
    use snowcase_booth::{BoothItem, Purchase};
    use snowcase_core::library::StorePage;

    let (Fixture { mut library, dir: _dir }, assets) = fixtures::scanned(2);
    std::fs::write(assets.path().join("Coat_v1.0.unitypackage"), fixtures::unitypackage(&["Assets/Shop/Coat/Coat.prefab"])).unwrap();
    library.scan_root(assets.path(), snowcase_core::CodePage::Other).unwrap();
    let id = library.items().iter().find(|item| item.title.starts_with("Coat")).unwrap().id;
    let item = BoothItem { id: 7, name: "Coat".into(), shop: "Shop".into(), url: "https://shop.booth.pm/items/7".into() };
    library.link_booth(id, &StorePage::new(&item, &[]), None, None).unwrap();
    library.set_purchases(&[Purchase { id: 7, files: vec!["Coat_v1.1.zip".into()], ..Purchase::default() }]).unwrap();
    let (window, view) = open_library(library, cx);
    assert_eq!(count(window, "update", cx), 1);

    click(window, "more-filters", cx);
    click(window, "filter-updates", cx);

    assert_eq!(count(window, "asset", cx), 1);
    view.read_with(cx, |view, _| assert_eq!(view.grid.rows, [id]));
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, "booth-update", cx));
    click(window, "active-filter-updates", cx);
    assert_eq!(count(window, "asset", cx), 3);
}

#[gpui_kit::test]
fn a_package_inside_a_zip_is_handed_to_unity_for_the_chosen_project(cx: &mut TestAppContext) {
    use std::sync::{Arc, Mutex};

    use snowcase_core::unity::NotImported;

    let (Fixture { mut library, dir: _dir }, assets) = fixtures::scanned(1);
    let package = fixtures::unitypackage(&["Assets/Shop/Coat/Coat.prefab"]);
    fixtures::write_zip(&assets.path().join("Coat.zip"), "Coat/Coat v1.unitypackage", &package);
    let project = fixtures::unity_project();
    library.add_projects(&[project.path().to_path_buf()]).unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let (window, view) = open_library(library, cx);
    let seen = sent.clone();
    view.update(cx, |view, cx| {
        view.store.update(cx, |store, _| {
            store.set_unity(Some(Arc::new(move |project, package| {
                let mut seen = seen.lock().unwrap();
                seen.push((project.to_path_buf(), package.file_name().unwrap().to_owned(), std::fs::read(package).unwrap()));
                if seen.len() == 1 { Ok(()) } else { Err(NotImported::OtherEditor) }
            })))
        })
    });
    assert_eq!(count(window, "asset", cx), 2);
    let coat = (0..2usize).find(|ix| read(&view, cx, |view, library| library.item(view.grid.rows[*ix]).unwrap().title == "Coat")).unwrap();
    click(window, ("asset", coat), cx);
    let project_id = read(&view, cx, |_, library| library.projects().next().unwrap().id.0 as usize);
    assert!(!exists(window, "import-note", cx));

    click(window, ("import", 0usize), cx);
    click(window, ("import-into", project_id), cx);

    let first = sent.lock().unwrap()[0].clone();
    assert_eq!(first, (project.path().to_path_buf(), "Coat v1.unitypackage".into(), package));
    view.read_with(cx, |view, _| assert_eq!(view.detail.importing.as_ref().unwrap().result, Some(Ok(()))));
    click(window, ("import-into", project_id), cx);
    view.read_with(cx, |view, _| assert_eq!(view.detail.importing.as_ref().unwrap().result, Some(Err(NotImported::OtherEditor))));
    click(window, ("import", 0usize), cx);
    assert!(!exists(window, "import-note", cx));
}

#[gpui_kit::test]
fn pages_of_items_linked_earlier_are_kept_once_and_a_page_that_is_gone_is_not_asked_for_again(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use snowcase_booth::{BoothItem, FetchError, Fetched};
    use snowcase_core::library::StorePage;

    let (Fixture { mut library, dir }, _assets) = fixtures::licensed();
    let site: std::collections::HashMap<String, Vec<u8>> = fixtures::booth_site("Hair", "Other.zip").into_iter().collect();
    let link = |library: &mut Library, product: u64| {
        let item = BoothItem { id: product, name: "Hair".into(), shop: "Shop".into(), url: format!("https://shop.booth.pm/items/{product}") };
        library.link_booth(library.items()[0].id, &StorePage::new(&item, &[]), None, None).unwrap();
    };
    link(&mut library, fixtures::BOOTH_ID);
    let asked = Arc::new(AtomicUsize::new(0));
    let fetch = |asked: &Arc<AtomicUsize>| {
        let (site, asked) = (site.clone(), asked.clone());
        move |url: &str, _: bool| {
            asked.fetch_add(1, Ordering::SeqCst);
            match site.get(url) {
                Some(bytes) => Ok(Fetched { bytes: bytes.clone(), mime: "text/html".into() }),
                None => Err(FetchError::Status { code: 404, retry_after: None }),
            }
        }
    };
    let (window, view) = open_with_fetch(library, fetch(&asked), cx);
    assert_eq!(count(window, "asset", cx), 1);
    read(&view, cx, |_, library| assert_eq!(library.kept_pages(fixtures::BOOTH_ID).len(), 1));
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    let mut library = Library::open(dir.path()).unwrap();
    link(&mut library, 5);
    let (window, view) = open_with_fetch(library, fetch(&asked), cx);
    assert_eq!(count(window, "asset", cx), 1);
    click(window, "rescan", cx);
    read(&view, cx, |_, library| assert!(library.has_page(5) && library.kept_pages(5).is_empty()));
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}
