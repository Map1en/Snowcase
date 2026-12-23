use gpui_kit::{AppContext, TestAppContext};
use snowcase_testing::fixtures::{self, Fixture};
use snowcase_testing::ui::{click, exists, open};

use super::{Page, Shell};
use crate::i18n;

#[gpui_kit::test]
fn nav_rail_switches_between_library_tools_and_settings(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, view) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));

    assert!(exists(window, "filters", cx));
    click(window, "nav-tools", cx);
    assert!(exists(window, "tools", cx));
    assert!(!exists(window, "filters", cx));
    click(window, "nav-settings", cx);
    assert!(exists(window, "settings", cx));
    click(window, "nav-library", cx);
    assert!(exists(window, "filters", cx));
    view.read_with(cx, |shell, _| assert_eq!(shell.page, Page::Library));
}

#[gpui_kit::test]
fn choosing_a_language_in_settings_switches_it_immediately(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::empty();
    let (window, _) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));

    assert_eq!(cx.update(|cx| i18n::locale(cx)), "en");
    click(window, "nav-settings", cx);
    click(window, "locale-ja", cx);
    assert_eq!(cx.update(|cx| i18n::locale(cx)), "ja");
    click(window, "locale-zh-TW", cx);
    assert_eq!(cx.update(|cx| i18n::locale(cx)), "zh-TW");
    assert!(exists(window, "settings", cx));
}

#[gpui_kit::test]
fn clearing_the_cache_asks_first_and_empties_it(cx: &mut TestAppContext) {
    let Fixture { library, dir } = fixtures::empty();
    let cached = dir.path().join("thumbs").join("ab");
    std::fs::create_dir_all(&cached).unwrap();
    std::fs::write(cached.join("abcd.png"), [0; 2048]).unwrap();
    let (window, view) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));
    click(window, "nav-settings", cx);
    view.read_with(cx, |shell, _| assert_eq!(shell.settings.cache_size, Some(2048)));

    click(window, "clear-cache", cx);
    cx.simulate_prompt_answer("Cancel");
    assert!(exists(window, "settings", cx) && cached.exists());
    click(window, "clear-cache", cx);
    cx.simulate_prompt_answer("Clear cache");
    assert!(exists(window, "settings", cx) && !cached.exists());
    view.read_with(cx, |shell, _| assert_eq!(shell.settings.cache_size, Some(0)));
}

#[gpui_kit::test]
fn a_library_is_exported_and_a_daily_backup_is_restored(cx: &mut TestAppContext) {
    let Fixture { library, dir: _dir } = fixtures::library(3, 5);
    let out = tempfile::tempdir().unwrap();
    let (window, view) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));
    let items = |cx: &mut TestAppContext| view.read_with(cx, |shell, cx| shell.store.read(cx).snapshot().unwrap().items().len());
    click(window, "nav-settings", cx);
    assert!(exists(window, ("restore-backup", 0usize), cx), "the first backup is made at the start");

    let target = out.path().join("copy.zip");
    click(window, "export-backup", cx);
    cx.simulate_new_path_selection(|_| Some(target.clone()));
    assert!(exists(window, "backup-done", cx) && target.exists());

    let id = view.read_with(cx, |shell, cx| shell.store.read(cx).snapshot().unwrap().items()[0].id);
    view.update(cx, |shell, cx| {
        let other = shell.store.read(cx).snapshot().unwrap().items()[1].id;
        shell.store.update(cx, |store, cx| store.change(cx, move |library| library.merge_items(id, other)).detach());
    });
    cx.run_until_parked();
    assert_eq!(items(cx), 4);
    click(window, ("restore-backup", 0usize), cx);
    cx.simulate_prompt_answer("Restore");
    assert!(exists(window, "backup-done", cx));
    assert_eq!(items(cx), 5);
    assert!(exists(window, ("restore-backup", 1usize), cx), "the library from before is kept as a backup");

    let text = out.path().join("notes.txt");
    std::fs::write(&text, "not a backup").unwrap();
    click(window, "pick-backup", cx);
    cx.simulate_path_prompt_response(|_| Some(vec![text]));
    cx.run_until_parked();
    cx.simulate_prompt_answer("Restore");
    assert!(exists(window, "backup-failed", cx));
    assert_eq!(items(cx), 5);
}

#[gpui_kit::test]
fn a_library_that_does_not_open_can_still_be_restored(cx: &mut TestAppContext) {
    let Fixture { library, dir } = fixtures::library(3, 5);
    drop(library);
    let folder = dir.path().join("backups");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::rename(dir.path().join("library.db"), folder.join("library.1700000000000.bak")).unwrap();
    std::fs::write(dir.path().join("library.db"), vec![b'x'; 8192]).unwrap();
    let home = dir.path().to_path_buf();
    let (window, view) = open(cx, |window, cx| {
        cx.new(|cx| {
            let shell = Shell::new(snowcase_core::library::Library::open(&home), None, window, cx);
            shell.set_home(home, cx);
            shell
        })
    });
    view.read_with(cx, |shell, cx| assert!(shell.store.read(cx).snapshot().is_none()));

    click(window, "nav-settings", cx);
    click(window, ("restore-backup", 0usize), cx);
    cx.simulate_prompt_answer("Restore");
    assert!(exists(window, "backup-done", cx));
    click(window, "nav-library", cx);
    assert!(exists(window, ("asset", 0usize), cx));
}

#[gpui_kit::test]
fn tools_list_what_extracted_copies_take_up_and_open_the_item(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::on_disk();
    let (window, view) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));

    click(window, "nav-tools", cx);
    assert!(exists(window, ("copy-item", 0usize), cx) && !exists(window, ("copy-item", 1usize), cx));
    click(window, ("copy-item", 0usize), cx);

    assert!(exists(window, "detail", cx));
    view.read_with(cx, |shell, _| assert_eq!(shell.page, Page::Library));
}

#[gpui_kit::test]
fn projects_are_added_from_a_folder_and_show_what_they_use(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(2);
    let unity = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = unity.path().join("Mafuyu").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ProjectSettings/ProjectVersion.txt", "m_EditorVersion: 2022.3.22f1");
    let guid = fixtures::asset_guid("Assets/Shop/Outfit00/Outfit00.prefab");
    write("Assets/a.prefab.meta", &format!("fileFormatVersion: 2\nguid: {guid}\n"));
    let (window, _) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));
    click(window, "nav-tools", cx);
    let empty = tempfile::tempdir().unwrap();
    for (folder, found) in [(empty.path(), false), (unity.path(), true)] {
        let folder = folder.to_path_buf();
        click(window, "add-projects", cx);
        cx.simulate_path_prompt_response(move |_| Some(vec![folder]));
        assert_eq!(exists(window, ("project", 1usize), cx), found);
    }

    click(window, ("project", 1usize), cx);
    assert!(exists(window, "active-filter-project", cx));
    assert!(exists(window, ("asset", 0usize), cx) && !exists(window, ("asset", 1usize), cx));
    click(window, ("asset", 0usize), cx);
    assert!(exists(window, ("used-in", 1usize), cx));
    click(window, "more-filters", cx);
    click(window, "filter-unused", cx);
    assert!(exists(window, ("asset", 0usize), cx) && !exists(window, ("asset", 1usize), cx));

    click(window, "nav-tools", cx);
    click(window, ("forget-project", 1usize), cx);
    assert!(!exists(window, ("project", 1usize), cx));
    click(window, "nav-library", cx);
    click(window, "undo", cx);
    click(window, "nav-tools", cx);
    assert!(exists(window, ("project", 1usize), cx));
}

#[gpui_kit::test]
fn files_are_sorted_into_folders_after_a_preview_and_moved_back(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(3);
    let inside = |folder: &str| {
        let entries = std::fs::read_dir(assets.path().join(folder)).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    };
    let before = inside("");
    let (window, view) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));

    click(window, "nav-tools", cx);
    assert!(!exists(window, "tidy-back", cx));
    click(window, ("tidy-root", 1usize), cx);
    assert!(exists(window, ("tidy-move", 2usize), cx));
    click(window, "tidy-all", cx);
    click(window, "tidy-all", cx);
    click(window, ("tidy-pick", 0usize), cx);
    assert_eq!(inside(""), before, "a preview moves nothing");

    click(window, "tidy-run", cx);
    assert_eq!(inside("Shop"), ["Outfit01", "Outfit02"]);
    assert_eq!(inside("").len(), 2, "the item that was left out is still at the top");
    assert!(exists(window, "tidy-state", cx) && !exists(window, "tidy-run", cx));
    view.read_with(cx, |shell, cx| {
        let store = shell.store.read(cx);
        assert!(store.can_tidy() && store.tidying().failed.is_empty(), "scans go on afterwards");
        assert_eq!(store.snapshot().unwrap().items().len(), 3);
    });

    click(window, "tidy-back", cx);
    assert_eq!(inside(""), before);
    assert!(!exists(window, "tidy-back", cx));
}

#[gpui_kit::test]
fn extracted_copies_go_to_the_recycle_bin_only_after_picking_and_confirming(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::on_disk();
    let copy = assets.path().join("Outfits/Coat_v1.0/Coat/Coat.unitypackage");
    let (window, view) = open(cx, |window, cx| cx.new(|cx| Shell::new(Ok(library), None, window, cx)));
    let removed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let list = removed.clone();
    view.update(cx, |shell, cx| {
        shell.store.update(cx, |store, _| {
            store.set_recycle(Some(std::sync::Arc::new(move |files: &[std::path::PathBuf]| {
                files.iter().for_each(|file| std::fs::remove_file(file).unwrap());
                list.lock().unwrap().extend(files.to_vec());
                Ok(())
            })))
        })
    });

    click(window, "nav-tools", cx);
    assert!(exists(window, "clean-copies", cx));
    click(window, "clean-copies", cx);
    assert!(!cx.has_pending_prompt(), "nothing is picked at first");
    click(window, "pick-copies", cx);
    click(window, "clean-copies", cx);
    cx.simulate_prompt_answer("Cancel");
    exists(window, "tools", cx);
    assert!(copy.exists());

    click(window, "clean-copies", cx);
    view.update(cx, |shell, cx| shell.store.update(cx, |store, cx| store.scan(None, cx)));
    cx.simulate_prompt_answer("Move to the recycle bin");
    assert!(exists(window, "copies-state", cx) && !exists(window, ("copy-item", 0usize), cx));
    assert_eq!(removed.lock().unwrap().len(), 1);
    assert!(!copy.exists() && !assets.path().join("Outfits/Coat_v1.0").exists());
    assert!(assets.path().join("Outfits/Coat_v1.0.zip").exists());
}
