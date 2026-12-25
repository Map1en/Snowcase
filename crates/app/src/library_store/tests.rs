use gpui_kit::{AppContext, Entity, TestAppContext};
use snowcase_core::StoreError;
use snowcase_core::snapshot::item_node;
use snowcase_testing::fixtures::{self, Fixture};

use super::{BackgroundPhase, LibraryStore, Stage};

fn store(cx: &mut TestAppContext) -> (Entity<LibraryStore>, impl Sized + use<>) {
    let Fixture { library, dir } = fixtures::library(5, 3);
    (cx.new(|cx| LibraryStore::new(Ok(library), cx)), dir)
}

fn first_item(store: &Entity<LibraryStore>, cx: &mut TestAppContext) -> snowcase_core::ItemId {
    store.read_with(cx, |store, _| store.snapshot().unwrap().items()[0].id)
}

fn tags(store: &Entity<LibraryStore>, id: snowcase_core::ItemId, cx: &mut TestAppContext) -> Vec<String> {
    store.read_with(cx, |store, _| {
        store.snapshot().unwrap().item_tags(id).iter().map(|tag| tag.name.clone()).collect()
    })
}

#[gpui_kit::test]
fn writes_run_in_the_background_and_apply_in_order(cx: &mut TestAppContext) {
    let (store, _dir) = store(cx);
    let id = first_item(&store, cx);

    store.update(cx, |store, cx| {
        store.change(cx, move |library| library.tag(&item_node(id), "first")).detach();
        store.change(cx, move |library| library.tag(&item_node(id), "second")).detach();
        store.change(cx, move |library| {
            let tag = library.item_tags(id).iter().find(|tag| tag.name == "first").unwrap().id;
            library.untag(&item_node(id), tag)
        })
        .detach();
        assert!(store.is_busy());
    });
    assert!(!tags(&store, id, cx).contains(&"second".to_owned()));

    cx.run_until_parked();

    assert_eq!(
        tags(&store, id, cx).into_iter().filter(|tag| tag == "first" || tag == "second").collect::<Vec<_>>(),
        ["second"]
    );
    store.read_with(cx, |store, _| assert!(!store.is_busy()));
}

#[gpui_kit::test]
fn a_failed_write_keeps_the_error_and_the_next_write_clears_it(cx: &mut TestAppContext) {
    let (store, _dir) = store(cx);
    let id = first_item(&store, cx);

    let failed = store.update(cx, |store, cx| {
        store.change(cx, |_| Err::<(), _>(StoreError::NewerLibrary(vec!["x".into()])))
    });
    cx.run_until_parked();
    assert_eq!(cx.foreground_executor().block_on(failed), None);
    store.read_with(cx, |store, _| assert!(store.error().is_some()));

    store.update(cx, |store, cx| store.change(cx, move |library| library.tag(&item_node(id), "ok")).detach());
    cx.run_until_parked();
    store.read_with(cx, |store, _| assert!(store.error().is_none()));
}

fn scanned(count: usize, cx: &mut TestAppContext) -> (Entity<LibraryStore>, impl Sized + use<>) {
    let (Fixture { library, dir }, assets) = fixtures::scanned(count);
    (cx.new(|cx| LibraryStore::new(Ok(library), cx)), (dir, assets))
}

fn pending(store: &Entity<LibraryStore>, cx: &mut TestAppContext) -> usize {
    let left = store.update(cx, |store, cx| store.change(cx, |library| Ok(library.pending_files().len() + library.pending_contents().len())));
    cx.run_until_parked();
    cx.foreground_executor().block_on(left).unwrap()
}

fn progress(store: &Entity<LibraryStore>, cx: &mut TestAppContext) -> super::background::Progress {
    store.read_with(cx, |store, _| store.progress().clone())
}

#[gpui_kit::test]
fn background_work_runs_every_file_and_reports_progress(cx: &mut TestAppContext) {
    let (store, _dirs) = scanned(3, cx);
    assert_eq!(pending(&store, cx), 3);

    store.update(cx, |store, cx| store.start_background(cx));
    assert_eq!(progress(&store, cx).phase, BackgroundPhase::Running);
    cx.run_until_parked();

    let done = progress(&store, cx);
    assert_eq!((done.stage, done.done, done.total, done.phase), (Stage::Packages, 3, 3, BackgroundPhase::Idle));
    assert_eq!(done.bytes_done, done.bytes_total);
    assert!(done.failures.is_empty());
    assert_eq!(pending(&store, cx), 0);
}

#[gpui_kit::test]
fn paused_work_waits_until_resumed(cx: &mut TestAppContext) {
    let (store, _dirs) = scanned(3, cx);

    store.update(cx, |store, cx| {
        store.start_background(cx);
        store.pause_background(cx);
    });
    cx.run_until_parked();
    let paused = progress(&store, cx);
    assert_eq!((paused.stage, paused.done, paused.total, paused.phase), (Stage::Files, 0, 3, BackgroundPhase::Paused));

    store.update(cx, |store, cx| store.resume_background(cx));
    cx.run_until_parked();
    assert_eq!(progress(&store, cx).done, 3);
    assert_eq!(pending(&store, cx), 0);
}

#[gpui_kit::test]
fn cancelled_work_stops_and_starting_again_finishes_what_is_left(cx: &mut TestAppContext) {
    let (store, _dirs) = scanned(3, cx);

    store.update(cx, |store, cx| {
        store.start_background(cx);
        store.pause_background(cx);
    });
    cx.run_until_parked();
    store.update(cx, |store, cx| store.cancel_background(cx));
    cx.run_until_parked();
    assert_eq!(progress(&store, cx).phase, BackgroundPhase::Idle);
    assert_eq!(pending(&store, cx), 3);

    store.update(cx, |store, cx| store.start_background(cx));
    cx.run_until_parked();
    assert_eq!(pending(&store, cx), 0);
}

#[gpui_kit::test]
fn files_that_cannot_be_read_are_reported_and_the_rest_still_run(cx: &mut TestAppContext) {
    let (Fixture { library, dir }, assets) = fixtures::scanned(3);
    std::fs::remove_file(assets.path().join("Outfit01.unitypackage")).unwrap();
    let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));

    store.update(cx, |store, cx| store.start_background(cx));
    cx.run_until_parked();

    let done = progress(&store, cx);
    assert_eq!((done.stage, done.done), (Stage::Packages, 2));
    assert_eq!(done.failures.len(), 1);
    assert!(done.failures[0].0.ends_with("Outfit01.unitypackage"));
    assert_eq!(pending(&store, cx), 1);
    drop(dir);
}

#[gpui_kit::test]
fn work_found_while_a_run_is_going_is_picked_up_when_it_ends(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));
    store.update(cx, |store, cx| {
        store.start_background(cx);
        store.pause_background(cx);
    });
    cx.run_until_parked();

    std::fs::write(assets.path().join("Later.unitypackage"), fixtures::unitypackage(&["Assets/Shop/Later/Later.prefab"])).unwrap();
    let root = assets.path().to_path_buf();
    store.update(cx, |store, cx| {
        store
            .change(cx, move |library| library.scan_root(&root, snowcase_core::CodePage::Other))
            .detach();
        store.start_background(cx);
        store.resume_background(cx);
    });
    cx.run_until_parked();

    assert_eq!(pending(&store, cx), 0);
    assert_eq!(progress(&store, cx).phase, BackgroundPhase::Idle);
}

#[gpui_kit::test]
fn background_progress_does_not_announce_a_new_library_for_every_file(cx: &mut TestAppContext) {
    let (store, _dirs) = scanned(6, cx);
    let changes = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = changes.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&store, move |_, _: &super::LibraryChanged, _| counted.set(counted.get() + 1))
    });

    store.update(cx, |store, cx| store.start_background(cx));
    cx.run_until_parked();

    assert_eq!(progress(&store, cx).done, 6);
    assert_eq!(changes.get(), 2, "one batch of results per stage, one change each");
}

#[gpui_kit::test]
fn pausing_holds_even_when_the_work_is_due_to_start_over(cx: &mut TestAppContext) {
    let (store, _dirs) = scanned(2, cx);
    let organized = store.update(cx, |store, cx| {
        store.change(cx, |library| {
            let files: Vec<_> = library.pending_files().into_iter().map(snowcase_core::library::run).collect();
            library.apply_work(&files)
        })
    });
    cx.run_until_parked();
    cx.foreground_executor().block_on(organized).unwrap();

    store.update(cx, |store, cx| {
        store.start_background(cx);
        store.start_background(cx);
        store.pause_background(cx);
    });
    cx.run_until_parked();
    let paused = progress(&store, cx);
    assert_eq!((paused.stage, paused.done, paused.phase), (Stage::Packages, 0, BackgroundPhase::Paused));

    store.update(cx, |store, cx| store.resume_background(cx));
    cx.run_until_parked();
    assert_eq!(pending(&store, cx), 0);
}

#[gpui_kit::test]
fn new_files_are_organized_before_the_remaining_packages_are_read(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, assets) = fixtures::scanned(2);
    let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));
    let organized = store.update(cx, |store, cx| {
        store.change(cx, |library| {
            let files: Vec<_> = library.pending_files().into_iter().map(snowcase_core::library::run).collect();
            library.apply_work(&files)
        })
    });
    cx.run_until_parked();
    cx.foreground_executor().block_on(organized).unwrap();
    store.update(cx, |store, cx| {
        store.start_background(cx);
        store.pause_background(cx);
    });
    cx.run_until_parked();
    let paused = progress(&store, cx);
    assert_eq!((paused.stage, paused.done, paused.total), (Stage::Packages, 0, 2));

    let stages = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(Stage, usize)>::new()));
    let seen = stages.clone();
    let _observer = cx.update(|cx| {
        cx.observe(&store, move |store, cx| {
            let progress = store.read(cx).progress();
            let mut seen = seen.borrow_mut();
            match seen.last_mut() {
                Some(last) if last.0 == progress.stage => last.1 = progress.done,
                _ if progress.phase != BackgroundPhase::Idle => seen.push((progress.stage, progress.done)),
                _ => {}
            }
        })
    });
    std::fs::write(assets.path().join("Later.unitypackage"), fixtures::unitypackage(&["Assets/Shop/Later/Later.prefab"])).unwrap();
    let root = assets.path().to_path_buf();
    store.update(cx, |store, cx| {
        store
            .change(cx, move |library| library.scan_root(&root, snowcase_core::CodePage::Other))
            .detach();
        store.start_background(cx);
        store.resume_background(cx);
    });
    cx.run_until_parked();

    assert_eq!(
        stages.borrow().iter().map(|(stage, _)| *stage).collect::<Vec<_>>(),
        [Stage::Packages, Stage::Files, Stage::Packages]
    );
    assert_eq!(stages.borrow()[0].1, 0, "no package is read before the new file is organized");
    assert_eq!(pending(&store, cx), 0);
    assert_eq!(progress(&store, cx).phase, BackgroundPhase::Idle);
}

#[gpui_kit::test]
fn a_source_folder_removed_during_a_scan_stays_removed(cx: &mut TestAppContext) {
    let (Fixture { library, dir: _dir }, _assets) = fixtures::scanned(2);
    let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));

    store.update(cx, |store, cx| {
        let root = store.snapshot().unwrap().roots()[0].0.id;
        store.scan(None, cx);
        store.change(cx, move |library| library.remove_root(root)).detach();
    });
    cx.run_until_parked();

    store.read_with(cx, |store, _| {
        assert!(!store.is_scanning());
        let library = store.snapshot().unwrap();
        assert_eq!((library.roots().len(), library.items().len()), (0, 0));
    });
}

#[gpui_kit::test]
fn edits_made_during_a_restore_do_not_reach_the_restored_library(cx: &mut TestAppContext) {
    let Fixture { mut library, dir } = fixtures::library(5, 3);
    library.back_up_if_due(i64::MAX).unwrap();
    let source = snowcase_core::list_backups(dir.path())[0].path.clone();
    let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));
    let id = first_item(&store, cx);
    let before = tags(&store, id, cx);

    let (restored, epoch) = store.update(cx, |store, cx| {
        let epoch = store.epoch();
        let restored = store.restore(source, cx);
        store.change(cx, move |library| library.tag(&item_node(id), "meanwhile")).detach();
        (restored, epoch)
    });
    cx.run_until_parked();
    cx.foreground_executor().block_on(restored).unwrap();
    store.update(cx, |store, cx| {
        store.change_unless_restored(epoch, move |library| library.tag(&item_node(id), "read before"), cx).detach();
    });
    cx.run_until_parked();

    assert_eq!(tags(&store, id, cx), before);
}

#[gpui_kit::test]
fn source_folders_added_during_a_scan_all_follow_unless_they_overlap(cx: &mut TestAppContext) {
    let (first, second) = (fixtures::packages(1), fixtures::packages(2));
    let inner = first.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    std::fs::write(inner.join("Lamp.unitypackage"), b"lamp").unwrap();
    let Fixture { library, dir: _dir } = fixtures::empty();
    let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));

    store.update(cx, |store, cx| {
        for folder in [first.path().to_path_buf(), inner, second.path().to_path_buf()] {
            store.scan(Some(folder), cx);
        }
    });
    cx.run_until_parked();

    store.read_with(cx, |store, _| {
        assert!(!store.is_scanning());
        assert_eq!(store.snapshot().unwrap().roots().len(), 2);
    });
}

#[gpui_kit::test]
fn a_change_on_disk_scans_only_its_folder_once_it_has_been_quiet(cx: &mut TestAppContext) {
    use std::time::Duration;

    use super::watch::{LONGEST, QUIET};

    let (first, second) = (fixtures::packages(1), fixtures::packages(1));
    let Fixture { mut library, dir: _dir } = fixtures::empty();
    for folder in [&first, &second] {
        library.scan_root(folder.path(), snowcase_core::CodePage::Other).unwrap();
    }
    let store = cx.new(|cx| LibraryStore::new(Ok(library), cx));
    let items = |cx: &mut TestAppContext| store.read_with(cx, |store, _| store.snapshot().unwrap().items().len());
    let wait = |cx: &mut TestAppContext, time: Duration| {
        for _ in 0..time.as_secs() {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
    };
    for folder in [&first, &second] {
        std::fs::write(folder.path().join("New.unitypackage"), b"new").unwrap();
    }
    let changed = first.path().join("New.unitypackage");

    store.update(cx, |store, cx| store.hear(&first.path().join("New.crdownload"), cx));
    wait(cx, QUIET * 2);
    assert_eq!(items(cx), 2, "a download that is not finished is left alone");
    for _ in 0..5 {
        store.update(cx, |store, cx| store.hear(&changed, cx));
        wait(cx, QUIET - Duration::from_secs(1));
    }
    assert_eq!(items(cx), 2, "still being written");
    wait(cx, QUIET);
    assert_eq!(items(cx), 3, "only the folder that changed was read");
    store.read_with(cx, |store, _| assert!(store.last_scan().is_none(), "coming back to the window still scans everything"));

    for _ in 0..LONGEST.as_secs() + 2 {
        store.update(cx, |store, cx| store.hear(&second.path().join("log.txt"), cx));
        wait(cx, Duration::from_secs(1));
    }
    assert_eq!(items(cx), 4, "a folder that never rests is read after a while");
}
