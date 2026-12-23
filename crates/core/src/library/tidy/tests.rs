use super::*;
use crate::ingest::names::CodePage;

fn package(shop: &str, product: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for n in 0..3 {
        let path = format!("Assets/{shop}/{product}/{n}.png");
        for (name, bytes) in [("pathname", path.as_bytes()), ("asset", b"data")] {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, format!("{:032x}/{name}", crc32fast::hash(path.as_bytes())), bytes).unwrap();
        }
    }
    builder.into_inner().unwrap().finish().unwrap()
}

struct Disk {
    data: tempfile::TempDir,
    assets: tempfile::TempDir,
    library: Library,
}

impl Disk {
    fn new(files: &[(&str, Vec<u8>)]) -> Self {
        let (data, assets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (path, bytes) in files {
            let path = assets.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let library = Library::open(data.path()).unwrap();
        let mut disk = Self { data, assets, library };
        disk.scan();
        for pending in [Library::pending_files, Library::pending_contents] {
            let done: Vec<_> = pending(&disk.library).into_iter().map(crate::library::run).collect();
            disk.library.apply_work(&done).unwrap();
        }
        disk
    }

    fn scan(&mut self) -> crate::library::ScanReport {
        self.library.scan_root(self.assets.path(), CodePage::Other).unwrap()
    }

    fn root(&self) -> RootId {
        self.library.root_paths()[0].0
    }

    fn files(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut pending = vec![self.assets.path().to_path_buf()];
        while let Some(dir) = pending.pop() {
            let entries: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
            if entries.is_empty() {
                found.push(format!("{}/", dir.strip_prefix(self.assets.path()).unwrap().to_string_lossy().replace('\\', "/")));
            }
            for entry in entries {
                match entry.path().is_dir() {
                    true => pending.push(entry.path()),
                    false => found.push(entry.path().strip_prefix(self.assets.path()).unwrap().to_string_lossy().replace('\\', "/")),
                }
            }
        }
        found.sort();
        found
    }

    fn recorded(&self) -> Vec<String> {
        let mut paths: Vec<_> = self.library.present_in(self.root()).into_keys().map(str::to_owned).collect();
        paths.sort();
        paths
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let path = self.assets.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn run(&mut self, now_ms: i64) -> Vec<Moved> {
        let root = self.root();
        let plan = self.library.plan_tidy(root);
        self.library.log_moves(root, &plan.moves, now_ms).unwrap();
        plan.moves.iter().map(|item| self.library.tidy(root, item).unwrap()).collect()
    }
}

#[test]
fn files_move_below_shop_and_product_and_back_again() {
    let mut disk = Disk::new(&[
        ("Coat_v1.2.unitypackage", package("Mochi", "Coat")),
        ("Hat/new/2024/Hat.unitypackage", package("Mochi", "Hat")),
        ("Hat/new/2024/tex/hat.psd", b"psd".to_vec()),
        ("Plain.psd", b"no shop is known".to_vec()),
    ]);
    let before = disk.files();
    let titles: Vec<_> = disk.library.items().iter().map(|item| (item.id, item.title.clone())).collect();

    let plan = disk.library.plan_tidy(disk.root());
    assert_eq!(plan.moves.iter().map(|item| (item.from.as_str(), item.to.as_str())).collect::<Vec<_>>(), [
        ("", "Mochi/Coat v1.2"),
        ("Hat/new/2024", "Mochi/Hat"),
    ]);
    assert_eq!((plan.no_shop, plan.shared, plan.too_long), (1, 0, 0));
    assert_eq!(disk.files(), before, "a preview moves nothing");

    assert!(disk.run(5).iter().all(|moved| *moved == Moved::Done));
    let after = ["Mochi/Coat v1.2/Coat_v1.2.unitypackage", "Mochi/Hat/Hat.unitypackage", "Mochi/Hat/tex/hat.psd", "Plain.psd"];
    assert_eq!(disk.files(), after, "folders that became empty are gone");
    assert_eq!(disk.recorded(), after);
    assert!(disk.library.plan_tidy(disk.root()).moves.is_empty(), "what is in place stays there");
    let report = disk.scan();
    assert_eq!((report.new_files, report.moved, report.missing), (0, 0, 0));
    assert_eq!(disk.library.items().iter().map(|item| (item.id, item.title.clone())).collect::<Vec<_>>(), titles);

    let mut library = Library::open(disk.data.path()).unwrap();
    let log = library.last_moves().expect("moves can be taken back after a restart");
    assert_eq!((log.at_ms, log.items), (5, 2));
    assert!(library.untidy(&log).unwrap().is_empty());
    disk.library = library;
    assert_eq!(disk.files(), before);
    assert_eq!(disk.recorded(), before);
    assert!(disk.library.last_moves().is_none());
}

#[test]
fn nothing_is_overwritten_and_an_item_moves_completely_or_not_at_all() {
    let mut disk = Disk::new(&[("Hat/a.unitypackage", package("Mochi", "Hat")), ("Hat/b.psd", b"mine".to_vec())]);
    let (before, recorded) = (disk.files(), disk.recorded());
    let foreign = disk.assets.path().join("Mochi/Hat/b.psd");
    fs::create_dir_all(foreign.parent().unwrap()).unwrap();
    fs::write(&foreign, b"someone else's").unwrap();

    let Moved::Failed { error, left } = disk.run(5).remove(0) else { panic!("the name is taken") };

    assert!(error.starts_with("Hat/b.psd: ") && left.is_empty(), "{error}");
    assert_eq!(fs::read(&foreign).unwrap(), b"someone else's");
    assert_eq!(disk.recorded(), recorded);
    let log = disk.library.last_moves().unwrap();
    assert!(!disk.library.untidy(&log).unwrap().is_empty());
    assert_eq!(fs::read(&foreign).unwrap(), b"someone else's", "taking back does not touch what was never moved");
    fs::remove_dir_all(disk.assets.path().join("Mochi")).unwrap();
    assert_eq!(disk.files(), before);

    fs::remove_file(disk.assets.path().join("Hat/b.psd")).unwrap();
    assert_ne!(disk.run(6).remove(0), Moved::Done);
    assert_eq!(disk.files(), ["Hat/a.unitypackage"]);
}

#[test]
fn two_products_of_the_same_name_get_folders_of_their_own() {
    let mut disk = Disk::new(&[("Hat.unitypackage", package("Mochi", "Hat")), ("other/Cap.unitypackage", package("Mochi", "Cap"))]);
    let ids: Vec<ItemId> = disk.library.items().iter().map(|item| item.id).collect();
    for id in &ids {
        disk.library.update_item(*id, &snowcase_store::ItemChanges { note: None, title: Some("Hat".into()) }).unwrap();
    }
    let to: Vec<String> = disk.library.plan_tidy(disk.root()).moves.into_iter().map(|item| item.to).collect();
    assert_eq!(to, ["Mochi/Hat", "Mochi/Hat (2)"]);
}

#[test]
fn folder_names_are_valid_on_windows() {
    let cases = [("もち屋", "もち屋"), ("A/B: C?", "A_B_ C_"), ("end. ", "end"), ("con", "_con"), ("NUL.txt", "_NUL.txt"), ("com1", "_com1"), ("compass", "compass"), ("...", "_")];
    for (text, name) in cases {
        assert_eq!(folder_name(text), name, "{text}");
    }
}

#[test]
fn moves_can_be_taken_back_later_when_the_folder_is_away_moved_or_added_again() {
    let mut disk = Disk::new(&[("Hat.unitypackage", package("Mochi", "Hat"))]);
    disk.run(5);
    let (here, away) = (disk.assets.path().to_path_buf(), disk.assets.path().with_extension("away"));
    let log = disk.library.last_moves().unwrap();

    fs::rename(&here, &away).unwrap();
    assert_eq!(disk.library.untidy(&log).unwrap().len(), 1);
    assert_eq!(disk.library.last_moves(), Some(log.clone()), "nothing is forgotten while the drive is away");
    fs::create_dir(&here).unwrap();
    assert_eq!(disk.library.untidy(&log).unwrap().len(), 1);
    assert_eq!(disk.library.last_moves(), Some(log), "nor while the files are somewhere else");
    fs::remove_dir(&here).unwrap();

    disk.library.move_root(disk.root(), &away).unwrap();
    let log = disk.library.last_moves().expect("the moves follow the source folder");
    disk.library.remove_root(disk.root()).unwrap();
    assert!(disk.library.last_moves().is_none());
    disk.library.scan_root(&away, CodePage::Other).unwrap();
    assert_eq!(disk.library.last_moves().as_ref(), Some(&log));
    assert!(disk.library.untidy(&log).unwrap().is_empty());
    assert!(away.join("Hat.unitypackage").exists() && !away.join("Mochi").exists());
    fs::rename(&away, &here).unwrap();
}

#[test]
fn a_file_that_went_missing_at_the_destination_is_not_in_the_way() {
    let mut disk = Disk::new(&[("Hat.unitypackage", package("Mochi", "Hat"))]);
    disk.run(5);
    disk.write("Hat.unitypackage", b"downloaded again");
    disk.scan();
    fs::remove_file(disk.assets.path().join("Hat.unitypackage")).unwrap();
    disk.scan();

    let log = disk.library.last_moves().unwrap();
    assert!(disk.library.untidy(&log).unwrap().is_empty());
    assert_eq!(disk.files(), ["Hat.unitypackage"]);
    assert_eq!(disk.recorded(), ["Hat.unitypackage"]);
}

#[test]
fn a_sorted_shop_folder_keeps_its_products_apart() {
    let mut disk = Disk::new(&[("Hat.unitypackage", package("Mochi", "Hat")), ("Coat.unitypackage", package("Mochi", "Coat"))]);
    disk.run(5);
    disk.write("Mochi/Boots/Boots.unitypackage", b"new product");
    disk.write("Mochi/Coat/Coat extras.unitypackage", b"more for the coat");
    let report = disk.scan();

    assert_eq!((report.new_items, report.new_files), (1, 2));
    let of = |title: &str| {
        let item = disk.library.items().iter().find(|item| item.title == title).unwrap();
        disk.library.item_files(item.id).len()
    };
    assert_eq!((of("Hat"), of("Coat"), of("Boots")), (1, 2, 1));
    assert!(disk.library.plan_tidy(disk.root()).moves.is_empty());

    disk.write("Mochi/Hat/Hat_a.zip", b"zip");
    disk.write("Mochi/Hat/Hat_b.zip", b"zap");
    assert_eq!(disk.scan().new_items, 0, "several archives in a product's folder belong to it");
    assert!(disk.library.plan_tidy(disk.root()).moves.is_empty());

    disk.write("Coat_fix.unitypackage", b"a loose one");
    disk.scan();
    let coat = disk.library.items().iter().find(|item| item.title == "Coat").unwrap().id;
    let loose = disk.library.items().iter().find(|item| item.title != "Coat" && disk.library.item_files(item.id)[0].file_name == "Coat_fix.unitypackage");
    if let Some(loose) = loose.map(|item| item.id) {
        disk.library.merge_items(coat, loose).unwrap();
    }
    let moves = disk.library.plan_tidy(disk.root()).moves;
    let files: Vec<_> = moves.iter().flat_map(|item| &item.files).map(|file| (file.from.as_str(), file.to.as_str())).collect();
    assert_eq!(files, [("Coat_fix.unitypackage", "Mochi/Coat/Coat_fix.unitypackage")], "files in place are not moved deeper");
}

#[test]
fn files_never_move_into_a_unity_project_or_through_a_link() {
    let mut disk = Disk::new(&[("Hat.unitypackage", package("Mochi", "Hat"))]);
    disk.write("Mochi/ProjectSettings/ProjectVersion.txt", b"m_EditorVersion: 2022.3.22f1");
    fs::create_dir_all(disk.assets.path().join("Mochi/Assets")).unwrap();
    assert_ne!(disk.run(5).remove(0), Moved::Done);
    assert!(disk.assets.path().join("Hat.unitypackage").exists());
    fs::remove_dir_all(disk.assets.path().join("Mochi")).unwrap();

    #[cfg(windows)]
    {
        let elsewhere = tempfile::tempdir().unwrap();
        fs::write(elsewhere.path().join("keep.txt"), b"keep").unwrap();
        let link = disk.assets.path().join("Mochi");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(elsewhere.path()).output().unwrap();
        assert!(made.status.success());
        assert_ne!(disk.run(6).remove(0), Moved::Done);
        assert!(disk.assets.path().join("Hat.unitypackage").exists());
        assert!(link.join("keep.txt").exists(), "the link itself stays");
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 1);
        fs::remove_dir(link).unwrap();
    }
}

#[test]
fn products_of_the_same_name_from_two_shops_keep_their_new_files() {
    let mut disk = Disk::new(&[
        ("a/one/Ribbon_set.unitypackage", package("Mochi", "Ribbon")),
        ("a/one/1.psd", b"1".to_vec()),
        ("a/one/2.psd", b"2".to_vec()),
        ("b/two/Ribbon_set.unitypackage", package("Other", "Ribbon")),
    ]);
    let ids: Vec<ItemId> = disk.library.items().iter().map(|item| item.id).collect();
    for id in ids {
        disk.library.update_item(id, &snowcase_store::ItemChanges { note: None, title: Some("Ribbon set".into()) }).unwrap();
    }
    assert_eq!(disk.run(5), [Moved::Done, Moved::Done]);
    disk.write("Other/Ribbon set/extra.psd", b"extra");
    disk.scan();
    assert!(disk.library.plan_tidy(disk.root()).moves.is_empty());
    let counts: Vec<usize> = disk.library.items().iter().map(|item| disk.library.item_files(item.id).len()).collect();
    assert_eq!(counts, [3, 2]);
}

#[test]
fn a_product_folder_that_is_named_like_its_shop_stays_whole() {
    let mut disk = Disk::new(&[("Mochi/Hat.unitypackage", package("Mochi", "Hat")), ("Mochi/Textures/a.png", b"a".to_vec())]);
    disk.write("Mochi/Textures/b.png", b"b");
    disk.write("Mochi/PSD/x.psd", b"x");
    let report = disk.scan();
    assert_eq!((report.new_items, report.new_files), (0, 2));
}

#[test]
fn an_existing_folder_keeps_its_spelling() {
    let mut disk = Disk::new(&[("mochi/notes/readme.txt", b"mine".to_vec()), ("mochi/notes/Bag.unitypackage", package("Mochi", "Bag")), ("Hat.unitypackage", package("Mochi", "Hat"))]);
    assert_eq!(disk.run(5).last(), Some(&Moved::Done));
    assert_eq!(disk.scan().moved, 0, "the library writes the folder as the disk does");
    assert!(disk.recorded().contains(&"mochi/Hat/Hat.unitypackage".to_owned()));
}
