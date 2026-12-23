use super::*;

fn asset(guid: &str, path: &str) -> PackageAsset {
    PackageAsset {
        guid: guid.into(),
        path: path.into(),
        is_file: true,
        preview: path.ends_with(".prefab").then(|| "ab12".into()),
    }
}

fn key(fingerprint: &str, member: &str) -> PackageKey {
    PackageKey {
        fingerprint: fingerprint.into(),
        member: member.into(),
    }
}

#[test]
fn saved_packages_and_failures_load_back_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let scanned = vec![
        ScannedPackage {
            key: key("aa", ""),
            result: Ok(vec![asset("01", "Assets/Shop/Hair/Hair.prefab"), asset("02", "Assets/Shop/Hair/Hair.png")]),
        },
        ScannedPackage {
            key: key("bb", "Outfit/Outfit.unitypackage"),
            result: Ok(vec![asset("03", "Assets/Shop/Outfit/Outfit.prefab")]),
        },
        ScannedPackage {
            key: key("cc", ""),
            result: Err("not a gzip file".into()),
        },
    ];
    Cache::open(dir.path()).unwrap().save_packages(&scanned).unwrap();

    let loaded = Cache::open(dir.path()).unwrap().load_packages().unwrap();

    assert_eq!(loaded, scanned);
}

#[test]
fn saving_a_package_again_replaces_its_assets() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = Cache::open(dir.path()).unwrap();
    let first = ScannedPackage {
        key: key("aa", ""),
        result: Ok(vec![asset("01", "Assets/Old.prefab")]),
    };
    let second = ScannedPackage {
        key: key("aa", ""),
        result: Ok(vec![asset("02", "Assets/New.prefab")]),
    };

    cache.save_packages(&[first]).unwrap();
    cache.save_packages(std::slice::from_ref(&second)).unwrap();

    assert_eq!(cache.load_packages().unwrap(), [second]);
}

#[test]
fn a_cache_from_another_version_is_thrown_away() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut cache = Cache::open(dir.path()).unwrap();
        cache
            .save_packages(&[ScannedPackage {
                key: key("aa", ""),
                result: Ok(vec![]),
            }])
            .unwrap();
        cache.conn.batch_execute("PRAGMA user_version = 999;").unwrap();
    }

    let mut cache = Cache::open(dir.path()).unwrap();

    assert!(cache.load_packages().unwrap().is_empty());
}

#[test]
fn saved_licenses_load_back_and_a_rescan_replaces_the_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut scanned = vec![
        ScannedLicense { key: key("aa", ""), parser: 1, result: Ok(Some("{\"vn3\":true}".into())) },
        ScannedLicense { key: key("bb", "Outfit/manual.pdf"), parser: 1, result: Ok(None) },
        ScannedLicense { key: key("cc", ""), parser: 1, result: Err("invalid file header".into()) },
    ];
    Cache::open(dir.path()).unwrap().save_licenses(&scanned).unwrap();
    assert_eq!(Cache::open(dir.path()).unwrap().load_licenses().unwrap(), scanned);

    scanned[2] = ScannedLicense { key: key("cc", ""), parser: 2, result: Ok(None) };
    Cache::open(dir.path()).unwrap().save_licenses(&scanned[2..]).unwrap();

    assert_eq!(Cache::open(dir.path()).unwrap().load_licenses().unwrap(), scanned);
}

#[test]
fn lookups_shortcuts_and_the_daily_budget_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = Cache::open(dir.path()).unwrap();
    let found = StoredLookup { item_id: 3, title: "Hair".into(), rules: 1, status: "candidates".into(), candidates: Some("[]".into()) };
    cache.save_lookup(&found).unwrap();
    let redone = StoredLookup { status: "confirmed".into(), candidates: None, ..found };
    cache.save_lookup(&redone).unwrap();
    cache.save_shortcuts(&[ScannedShortcut { key: key("aa", "Hair/BOOTH.url"), booth_id: Some(7) }]).unwrap();
    cache.spend_budget("2026-12-01", 2).unwrap();
    cache.spend_budget("2026-12-01", 3).unwrap();
    drop(cache);

    let mut cache = Cache::open(dir.path()).unwrap();
    assert_eq!(cache.load_lookups().unwrap(), [redone]);
    assert_eq!(cache.load_shortcuts().unwrap()[0].booth_id, Some(7));
    assert_eq!(cache.budget_used("2026-12-01").unwrap(), 5);
    assert_eq!(cache.budget_used("2026-12-02").unwrap(), 0);
}
