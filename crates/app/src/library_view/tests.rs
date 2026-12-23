use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext};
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
fn a_new_library_is_empty_with_one_default_folder(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, _) = open_library(library, cx);

    assert!(exists(window, "empty-state", cx));
    assert_eq!(count(window, "asset", cx), 0);
    assert!(exists(window, "scope-folder-1", cx));
    assert!(!exists(window, "scope-folder-2", cx));
    assert!(exists(window, "add-root", cx));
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
    view.read_with(cx, |view, _| assert_eq!(view.last_failures, 1));
    drop_paths(window, vec![assets.path().to_path_buf()], cx);

    assert_eq!(count(window, "asset", cx), fixtures::ASSET_FILES.len());
    view.read_with(cx, |view, _| assert_eq!(view.last_failures, 0));
}

#[gpui_kit::test]
fn the_type_and_fits_selects_narrow_the_grid_and_clear_again(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 20);
    let all = library.count(&Scope::All);
    let (category, in_category) = library.values(FacetKey::Category)[0].clone();
    let (_, fitting) = library.values(FacetKey::Target)[0].clone();
    let (window, view) = open_library(library, cx);

    click(window, "more-filters", cx);
    choose(window, "filter-category", 0, cx);
    assert_eq!(count(window, "asset", cx), in_category);
    read(&view, cx, |view, _| assert_eq!(view.filter.category.as_deref(), Some(category.as_str())));

    clear(window, "filter-category", cx);
    assert_eq!(count(window, "asset", cx), all);
    choose(window, "filter-category", 0, cx);
    click(window, "active-filter-category", cx);
    assert_eq!(count(window, "asset", cx), all, "the chip next to the filter button clears it too");
    assert!(!exists(window, "active-filter-category", cx));
    choose(window, "filter-target", 0, cx);
    assert_eq!(count(window, "asset", cx), fitting);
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
        assert_eq!(names, ["Default", "New collection 1", "New collection 2"]);
    });
}

#[gpui_kit::test]
fn the_detail_drawer_adds_tags_by_enter_comma_or_suggestion(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 40);
    let (window, view) = open_library(library, cx);
    let id = read(&view, cx, |view, _| view.rows[0]);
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

    let other = read(&view, cx, |view, _| view.rows[1]);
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
            .rows
            .iter()
            .find(|id| library.facets(&item_node(**id), FacetKey::Category).len() == 1)
            .unwrap()
    });
    let ix = read(&view, cx, |view, _| view.rows.iter().position(|row| *row == id).unwrap());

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
    let id = read(&view, cx, |view, _| view.rows[0]);

    click(window, ("asset", 0usize), cx);
    type_into(window, "folder-input", "Gloves", cx);
    press(window, "enter", cx);

    read(&view, cx, |view, library| {
        assert!(library.folders_of(id).iter().any(|folder| folder.name == "Gloves"));
        assert!(view.rows.contains(&id));
    });
}

#[gpui_kit::test]
fn switching_language_relabels_the_inputs(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 10);
    let (window, view) = open_library(library, cx);
    let placeholder = |view: &LibraryView, cx: &gpui_kit::App| view.search.read(cx).presentation().placeholder().to_string();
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
    assert!(exists(window, ("hit", 0usize), cx));
    read(&view, cx, |view, library| assert_eq!(library.item(view.rows[0]).unwrap().title, "Sample_Bikini"));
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
    read(&view, cx, |view, library| assert!(library.booth_page(view.rows[0]).is_none()));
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
    };
    let picture = snowcase_core::library::Picture { bytes: b"not really a jpeg".to_vec(), mime: "image/jpeg".into() };
    library.link_booth(id, &booth, Some(&picture), None).unwrap();
    let (window, view) = open_library(library, cx);
    let ix = read(&view, cx, |view, _| view.rows.iter().position(|row| *row == id).unwrap());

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
    let (first, last) = read(&view, cx, |view, _| (view.rows[0], *view.rows.last().unwrap()));

    click(window, "view-list", cx);
    assert_eq!(count(window, "asset", cx), 20);
    click(window, "sort-direction", cx);
    read(&view, cx, |view, _| assert_eq!((view.rows[0], *view.rows.last().unwrap()), (last, first)));

    click(window, ("asset", 0usize), cx);
    read(&view, cx, |view, _| assert_eq!(view.selected, Some(last)));
    click(window, "view-grid", cx);
    assert!(exists(window, "detail", cx));
}

#[gpui_kit::test]
fn unlinked_items_are_marked_and_have_their_own_view(cx: &mut TestAppContext) {
    let Fixture { mut library, dir: _dir } = fixtures::library(3, 5);
    let id = library.items()[0].id;
    let booth = snowcase_core::library::StorePage {
        external_id: "7".into(),
        name: "Sample Outfit".into(),
        shop: "Sample Shop".into(),
        url: "https://shop.booth.pm/items/7".into(),
    };
    library.link_booth(id, &booth, None, None).unwrap();
    let (window, view) = open_library(library, cx);
    let linked = read(&view, cx, |view, _| view.rows.iter().position(|row| *row == id).unwrap());
    assert!(!exists(window, ("unlinked", linked), cx));
    assert_eq!((0usize..5).filter(|ix| exists(window, ("unlinked", *ix), cx)).count(), 4);

    click(window, "scope-unlinked", cx);

    assert_eq!(count(window, "asset", cx), 4);
    read(&view, cx, |view, _| assert!(!view.rows.contains(&id)));
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, "booth-input", cx), "an unlinked item offers the link right in the header");
}

#[gpui_kit::test]
fn list_columns_sort_and_resize_and_the_layout_is_remembered(cx: &mut TestAppContext) {
    let prefs_dir = tempfile::tempdir().unwrap();
    let path = prefs_dir.path().join("prefs.json");
    cx.update(|cx| prefs::init(Some(path.clone()), cx));
    let Fixture { library, dir: _dir } = fixtures::library(3, 20);
    let (window, view) = open_library(library, cx);
    let sizes = |view: &LibraryView, library: &snowcase_core::snapshot::Snapshot| -> Vec<i64> {
        view.rows.iter().map(|id| library.facts(*id).map_or(0, |facts| facts.size)).collect()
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
        assert_eq!((view.sort, view.reversed), (SortKey::Size, true));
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

    click(window, ("active-filter-license", 0usize), cx);
    assert!(!exists(window, ("active-filter-license", 0usize), cx));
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

    let access = BoothAccess { fetch: Arc::new(fetch), start: Duration::ZERO, floor: Duration::ZERO, pictures: Duration::ZERO };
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
        let id = view.rows[0];
        assert_eq!(library.booth_page(id).map(|(_, title)| title), Some("Hair (BOOTH)"));
        assert_eq!(std::fs::read(library.cover_path(id).unwrap()).unwrap(), b"large picture");
        assert_eq!(std::fs::read(library.cover_small_path(id).unwrap()).unwrap(), b"small picture");
    });
    assert!(!exists(window, "lookup-progress", cx));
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
        let id = view.rows[0];
        assert!(library.booth_page(id).is_none());
        assert!(library.cover_path(id).is_none());
    });
}

#[gpui_kit::test]
fn without_a_connection_the_lookup_stops_and_leaves_the_daily_requests_untouched(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use crate::library_store::Halt;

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
    view.read_with(cx, |view, cx| assert_eq!(view.store.read(cx).lookup_progress().halted, Some(Halt::Offline)));
    assert_eq!(requests.load(Ordering::SeqCst), 4);
    let day = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 86_400;
    let mut library = Library::open(dir.path()).unwrap();
    assert_eq!(library.lookups_spent_today(&day.to_string()).unwrap(), 0);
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
fn a_refusal_uses_up_the_day_so_a_restart_does_not_ask_again(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::library_store::Halt;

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
    view.read_with(cx, |view, cx| assert_eq!(view.store.read(cx).lookup_progress().halted, Some(Halt::Refused)));
    assert_eq!(requests.load(Ordering::SeqCst), 2);

    let (window, view) = open_with_fetch(Library::open(dir.path()).unwrap(), refuse(&requests), cx);

    assert!(exists(window, "lookup-progress", cx));
    view.read_with(cx, |view, cx| assert_eq!(view.store.read(cx).lookup_progress().halted, Some(Halt::Budget)));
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
    read(&view, cx, |view, library| assert!(library.booth_page(view.rows[0]).is_none()));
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
    view.read_with(cx, |view, _| assert_eq!(view.disk.as_ref().unwrap().0.0, 2));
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
    read(&view, cx, |view, library| assert!(library.booth_page(view.rows[0]).is_none()));
    assert!(exists(window, ("booth-candidate", 0usize), cx));

    click(window, ("booth-candidate", 0usize), cx);

    read(&view, cx, |view, library| {
        let id = view.rows[0];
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
            view.listings[view.disk.as_ref().unwrap()].as_ref().unwrap().iter().map(|entry| entry.name.clone()).collect::<Vec<_>>()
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
        let extracted = &view.disk_marks[0];
        assert!(extracted.marks.contains(&DiskMark::Extracted("Coat_v1.0.zip".to_owned())));
        assert!(extracted.outdated(), "a newer version sits next to it");
        assert!(!view.disk_marks[2].outdated(), "the newest version is not dimmed");
    });

    click(window, ("disk-entry", 0usize), cx);
    view.read_with(cx, |view, _| assert_eq!(view.selected, view.disk_marks[1].item, "the extracted folder opens its archive's item"));
    double_click(window, ("disk-entry", 0usize), cx);
    assert_eq!(names(&view, cx), ["Coat"]);

    click(window, ("crumb", 0usize), cx);
    assert_eq!(names(&view, cx).len(), 3);
    view.read_with(cx, |_, cx| {
        let saved: Vec<(i64, String)> = prefs::get(super::DIR_PREFS, cx).unwrap();
        assert_eq!(saved, [(1, String::new())], "the open folders are remembered");
    });

    click(window, "mode-library", cx);
    assert!(exists(window, "search", cx));
    assert_eq!(count(window, "asset", cx), 4);
}
