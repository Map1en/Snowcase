use std::collections::HashMap;
use std::fs;
use std::path::Path;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_types::{Integer, Text};

use diesel::sqlite::SqliteConnection;
use snowcase_formats::PackageAsset;

use crate::{Result, StoreError};

const CACHE: &str = "cache.db";
const VERSION: i32 = 2;

diesel::table! {
    package (fingerprint, member) {
        fingerprint -> Text,
        member -> Text,
        error -> Nullable<Text>,
    }
}

diesel::table! {
    package_asset (fingerprint, member, guid) {
        fingerprint -> Text,
        member -> Text,
        guid -> Text,
        path -> Text,
        is_file -> Bool,
        preview -> Nullable<Text>,
    }
}

diesel::table! {
    license (fingerprint, member) {
        fingerprint -> Text,
        member -> Text,
        parser -> Integer,
        vn3 -> Nullable<Text>,
        error -> Nullable<Text>,
    }
}

diesel::table! {
    purchase (booth_id, file) {
        booth_id -> BigInt,
        file -> Text,
    }
}

diesel::table! {
    product (booth_id) {
        booth_id -> BigInt,
        name -> Text,
        shop -> Text,
        link -> Text,
    }
}

diesel::table! {
    purchase_order (order_id, booth_id) {
        order_id -> BigInt,
        booth_id -> BigInt,
    }
}

diesel::table! {
    shortcut (fingerprint, member) {
        fingerprint -> Text,
        member -> Text,
        booth_id -> Nullable<BigInt>,
    }
}

diesel::table! {
    picture (fingerprint, member) {
        fingerprint -> Text,
        member -> Text,
        thumb -> Nullable<Text>,
    }
}

diesel::table! {
    gallery (page, position) {
        page -> BigInt,
        position -> Integer,
        url -> Text,
        hash -> Nullable<Text>,
        mime -> Nullable<Text>,
        missing -> Bool,
    }
}

diesel::table! {
    project_scan (path) {
        path -> Text,
        stamp -> BigInt,
        unity -> Nullable<Text>,
        guids -> Binary,
    }
}

diesel::table! {
    lookup (item_id) {
        item_id -> BigInt,
        title -> Text,
        rules -> Integer,
        status -> Text,
        candidates -> Nullable<Text>,
    }
}

diesel::table! {
    lookup_stop (until) {
        until -> BigInt,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedShortcut {
    pub key: PackageKey,
    pub booth_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedPicture {
    pub key: PackageKey,
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPicture {
    pub url: String,
    pub hash: Option<String>,
    pub mime: Option<String>,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredProject {
    pub path: String,
    pub stamp: i64,
    pub unity: Option<String>,
    pub guids: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Queryable, Insertable)]
#[diesel(table_name = product)]
pub struct StoredProduct {
    pub booth_id: i64,
    pub name: String,
    pub shop: String,
    pub link: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredLookup {
    pub item_id: i64,
    pub title: String,
    pub rules: i32,
    pub status: String,
    pub candidates: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackageKey {
    pub fingerprint: String,
    pub member: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedPackage {
    pub key: PackageKey,
    pub result: Result<Vec<PackageAsset>, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedLicense {
    pub key: PackageKey,
    pub parser: i32,
    pub result: Result<Option<String>, String>,
}

#[derive(QueryableByName)]
pub(crate) struct UserVersion {
    #[diesel(sql_type = Integer)]
    pub(crate) user_version: i32,
}

pub struct Cache {
    conn: SqliteConnection,
}

impl Cache {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(CACHE);
        let url = path.to_str().ok_or_else(|| StoreError::NonUtf8Path(path.clone()))?.to_owned();
        let mut conn = SqliteConnection::establish(&url)?;
        let version = diesel::sql_query("PRAGMA user_version")
            .get_result::<UserVersion>(&mut conn)?
            .user_version;
        if version != 0 && version != VERSION {
            drop(conn);
            Self::remove(dir)?;
            conn = SqliteConnection::establish(&url)?;
        }
        conn.batch_execute(&format!(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS package (
                 fingerprint TEXT NOT NULL,
                 member TEXT NOT NULL,
                 error TEXT,
                 PRIMARY KEY (fingerprint, member)
             );
             CREATE TABLE IF NOT EXISTS package_asset (
                 fingerprint TEXT NOT NULL,
                 member TEXT NOT NULL,
                 guid TEXT NOT NULL,
                 path TEXT NOT NULL,
                 is_file BOOLEAN NOT NULL,
                 preview TEXT,
                 PRIMARY KEY (fingerprint, member, guid)
             );
             CREATE TABLE IF NOT EXISTS license (
                 fingerprint TEXT NOT NULL,
                 member TEXT NOT NULL,
                 parser INTEGER NOT NULL,
                 vn3 TEXT,
                 error TEXT,
                 PRIMARY KEY (fingerprint, member)
             );
             CREATE TABLE IF NOT EXISTS shortcut (
                 fingerprint TEXT NOT NULL,
                 member TEXT NOT NULL,
                 booth_id BIGINT,
                 PRIMARY KEY (fingerprint, member)
             );
             CREATE TABLE IF NOT EXISTS purchase (
                 booth_id BIGINT NOT NULL,
                 file TEXT NOT NULL,
                 PRIMARY KEY (booth_id, file)
             );
             CREATE TABLE IF NOT EXISTS product (
                 booth_id BIGINT PRIMARY KEY NOT NULL,
                 name TEXT NOT NULL,
                 shop TEXT NOT NULL,
                 link TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS purchase_order (
                 order_id BIGINT NOT NULL,
                 booth_id BIGINT NOT NULL,
                 PRIMARY KEY (order_id, booth_id)
             );
             CREATE TABLE IF NOT EXISTS picture (
                 fingerprint TEXT NOT NULL,
                 member TEXT NOT NULL,
                 thumb TEXT,
                 PRIMARY KEY (fingerprint, member)
             );
             CREATE TABLE IF NOT EXISTS gallery (
                 page BIGINT NOT NULL,
                 position INTEGER NOT NULL,
                 url TEXT NOT NULL,
                 hash TEXT,
                 mime TEXT,
                 missing BOOLEAN NOT NULL,
                 PRIMARY KEY (page, position)
             );
             CREATE TABLE IF NOT EXISTS project_scan (
                 path TEXT PRIMARY KEY NOT NULL,
                 stamp BIGINT NOT NULL,
                 unity TEXT,
                 guids BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS lookup (
                 item_id BIGINT PRIMARY KEY NOT NULL,
                 title TEXT NOT NULL,
                 rules INTEGER NOT NULL,
                 status TEXT NOT NULL,
                 candidates TEXT
             );
             DROP TABLE IF EXISTS budget;
             CREATE TABLE IF NOT EXISTS lookup_stop (
                 until BIGINT PRIMARY KEY NOT NULL
             );
             PRAGMA user_version = {VERSION};"
        ))?;
        Ok(Self { conn })
    }

    pub fn remove(dir: &Path) -> Result<()> {
        for suffix in ["", "-wal", "-shm"] {
            let file = dir.join(format!("{CACHE}{suffix}"));
            if file.exists() {
                fs::remove_file(file)?;
            }
        }
        Ok(())
    }

    pub fn save_packages(&mut self, scanned: &[ScannedPackage]) -> Result<()> {
        self.conn.transaction(|conn| {
            for scan in scanned {
                let key = &scan.key;
                diesel::replace_into(package::table)
                    .values((
                        package::fingerprint.eq(&key.fingerprint),
                        package::member.eq(&key.member),
                        package::error.eq(scan.result.as_ref().err()),
                    ))
                    .execute(conn)?;
                diesel::delete(
                    package_asset::table
                        .filter(package_asset::fingerprint.eq(&key.fingerprint))
                        .filter(package_asset::member.eq(&key.member)),
                )
                .execute(conn)?;
                for asset in scan.result.iter().flatten() {
                    diesel::insert_into(package_asset::table)
                        .values((
                            package_asset::fingerprint.eq(&key.fingerprint),
                            package_asset::member.eq(&key.member),
                            package_asset::guid.eq(&asset.guid),
                            package_asset::path.eq(&asset.path),
                            package_asset::is_file.eq(asset.is_file),
                            package_asset::preview.eq(&asset.preview),
                        ))
                        .execute(conn)?;
                }
            }
            Ok::<_, diesel::result::Error>(())
        })?;
        Ok(())
    }

    pub fn save_gallery(&mut self, page: i64, pictures: &[StoredPicture]) -> Result<()> {
        self.conn.transaction(|conn| {
            diesel::delete(gallery::table.filter(gallery::page.eq(page))).execute(conn)?;
            for (position, picture) in (0i32..).zip(pictures) {
                diesel::insert_into(gallery::table)
                    .values((
                        gallery::page.eq(page),
                        gallery::position.eq(position),
                        gallery::url.eq(&picture.url),
                        gallery::hash.eq(&picture.hash),
                        gallery::mime.eq(&picture.mime),
                        gallery::missing.eq(picture.missing),
                    ))
                    .execute(conn)?;
            }
            Ok::<_, diesel::result::Error>(())
        })?;
        Ok(())
    }

    pub fn load_gallery(&mut self) -> Result<Vec<(i64, StoredPicture)>> {
        let rows: Vec<(i64, i32, String, Option<String>, Option<String>, bool)> =
            gallery::table.order((gallery::page, gallery::position)).load(&mut self.conn)?;
        Ok(rows.into_iter().map(|(page, _, url, hash, mime, missing)| (page, StoredPicture { url, hash, mime, missing })).collect())
    }

    pub fn forget_gallery(&mut self) -> Result<()> {
        diesel::delete(gallery::table).execute(&mut self.conn)?;
        Ok(())
    }

    pub fn save_licenses(&mut self, scanned: &[ScannedLicense]) -> Result<()> {
        self.conn.transaction(|conn| {
            for scan in scanned {
                let (vn3, error) = match &scan.result {
                    Ok(vn3) => (vn3.as_deref(), None),
                    Err(error) => (None, Some(error.as_str())),
                };
                diesel::replace_into(license::table)
                    .values((
                        license::fingerprint.eq(&scan.key.fingerprint),
                        license::member.eq(&scan.key.member),
                        license::parser.eq(scan.parser),
                        license::vn3.eq(vn3),
                        license::error.eq(error),
                    ))
                    .execute(conn)?;
            }
            Ok::<_, diesel::result::Error>(())
        })?;
        Ok(())
    }

    pub fn load_licenses(&mut self) -> Result<Vec<ScannedLicense>> {
        type Row = (String, String, i32, Option<String>, Option<String>);
        let rows: Vec<Row> = license::table
            .order((license::fingerprint, license::member))
            .load(&mut self.conn)?;
        Ok(rows
            .into_iter()
            .map(|(fingerprint, member, parser, vn3, error)| ScannedLicense {
                key: PackageKey { fingerprint, member },
                parser,
                result: error.map_or(Ok(vn3), Err),
            })
            .collect())
    }

    pub fn save_shortcuts(&mut self, scanned: &[ScannedShortcut]) -> Result<()> {
        self.conn.transaction(|conn| {
            for scan in scanned {
                diesel::replace_into(shortcut::table)
                    .values((
                        shortcut::fingerprint.eq(&scan.key.fingerprint),
                        shortcut::member.eq(&scan.key.member),
                        shortcut::booth_id.eq(scan.booth_id),
                    ))
                    .execute(conn)?;
            }
            Ok::<_, diesel::result::Error>(())
        })?;
        Ok(())
    }

    pub fn load_shortcuts(&mut self) -> Result<Vec<ScannedShortcut>> {
        let rows: Vec<(String, String, Option<i64>)> = shortcut::table
            .order((shortcut::fingerprint, shortcut::member))
            .load(&mut self.conn)?;
        Ok(rows
            .into_iter()
            .map(|(fingerprint, member, booth_id)| ScannedShortcut { key: PackageKey { fingerprint, member }, booth_id })
            .collect())
    }

    pub fn replace_purchases(&mut self, products: &[StoredProduct], files: &[(i64, String)]) -> Result<()> {
        self.conn.transaction(|conn| {
            diesel::delete(product::table).execute(conn)?;
            for sold in products {
                diesel::replace_into(product::table).values(sold).execute(conn)?;
            }
            diesel::delete(purchase::table).execute(conn)?;
            for (booth_id, file) in files {
                diesel::replace_into(purchase::table)
                    .values((purchase::booth_id.eq(booth_id), purchase::file.eq(file)))
                    .execute(conn)?;
            }
            Ok::<_, diesel::result::Error>(())
        })?;
        Ok(())
    }

    pub fn load_products(&mut self) -> Result<Vec<StoredProduct>> {
        Ok(product::table.order(product::booth_id).load(&mut self.conn)?)
    }

    pub fn save_order(&mut self, order: i64, products: &[i64]) -> Result<()> {
        let rows: Vec<_> = products
            .iter()
            .map(|product| (purchase_order::order_id.eq(order), purchase_order::booth_id.eq(*product)))
            .collect();
        diesel::replace_into(purchase_order::table).values(rows).execute(&mut self.conn)?;
        Ok(())
    }

    pub fn load_orders(&mut self) -> Result<Vec<(i64, i64)>> {
        Ok(purchase_order::table.order((purchase_order::order_id, purchase_order::booth_id)).load(&mut self.conn)?)
    }

    pub fn forget_orders(&mut self) -> Result<()> {
        diesel::delete(purchase_order::table).execute(&mut self.conn)?;
        Ok(())
    }

    pub fn load_purchases(&mut self) -> Result<Vec<(i64, String)>> {
        Ok(purchase::table.order((purchase::booth_id, purchase::file)).load(&mut self.conn)?)
    }

    pub fn save_pictures(&mut self, scanned: &[ScannedPicture]) -> Result<()> {
        self.conn.transaction(|conn| {
            for scan in scanned {
                diesel::replace_into(picture::table)
                    .values((
                        picture::fingerprint.eq(&scan.key.fingerprint),
                        picture::member.eq(&scan.key.member),
                        picture::thumb.eq(&scan.thumb),
                    ))
                    .execute(conn)?;
            }
            Ok::<_, diesel::result::Error>(())
        })?;
        Ok(())
    }

    pub fn load_pictures(&mut self) -> Result<Vec<ScannedPicture>> {
        let rows: Vec<(String, String, Option<String>)> =
            picture::table.order((picture::fingerprint, picture::member)).load(&mut self.conn)?;
        Ok(rows
            .into_iter()
            .map(|(fingerprint, member, thumb)| ScannedPicture { key: PackageKey { fingerprint, member }, thumb })
            .collect())
    }

    pub fn save_project(&mut self, scan: &StoredProject) -> Result<()> {
        diesel::replace_into(project_scan::table)
            .values((
                project_scan::path.eq(&scan.path),
                project_scan::stamp.eq(scan.stamp),
                project_scan::unity.eq(&scan.unity),
                project_scan::guids.eq(&scan.guids),
            ))
            .execute(&mut self.conn)?;
        Ok(())
    }

    pub fn move_project(&mut self, from: &str, to: &str) -> Result<()> {
        self.forget_project(to)?;
        diesel::update(project_scan::table.find(from)).set(project_scan::path.eq(to)).execute(&mut self.conn)?;
        Ok(())
    }

    pub fn forget_project(&mut self, path: &str) -> Result<()> {
        diesel::delete(project_scan::table.find(path)).execute(&mut self.conn)?;
        Ok(())
    }

    pub fn load_projects(&mut self) -> Result<Vec<StoredProject>> {
        let rows: Vec<(String, i64, Option<String>, Vec<u8>)> = project_scan::table.order(project_scan::path).load(&mut self.conn)?;
        Ok(rows.into_iter().map(|(path, stamp, unity, guids)| StoredProject { path, stamp, unity, guids }).collect())
    }

    pub fn save_lookup(&mut self, stored: &StoredLookup) -> Result<()> {
        diesel::replace_into(lookup::table)
            .values((
                lookup::item_id.eq(stored.item_id),
                lookup::title.eq(&stored.title),
                lookup::rules.eq(stored.rules),
                lookup::status.eq(&stored.status),
                lookup::candidates.eq(&stored.candidates),
            ))
            .execute(&mut self.conn)?;
        Ok(())
    }

    pub fn forget_lookup(&mut self, item_id: i64) -> Result<()> {
        diesel::delete(lookup::table.find(item_id)).execute(&mut self.conn)?;
        Ok(())
    }

    pub fn load_lookups(&mut self) -> Result<Vec<StoredLookup>> {
        let rows: Vec<(i64, String, i32, String, Option<String>)> =
            lookup::table.order(lookup::item_id).load(&mut self.conn)?;
        Ok(rows
            .into_iter()
            .map(|(item_id, title, rules, status, candidates)| StoredLookup { item_id, title, rules, status, candidates })
            .collect())
    }

    pub fn lookups_stopped_until(&mut self) -> Result<Option<i64>> {
        Ok(lookup_stop::table.select(diesel::dsl::max(lookup_stop::until)).first(&mut self.conn)?)
    }

    pub fn stop_lookups(&mut self, until: i64) -> Result<()> {
        diesel::replace_into(lookup_stop::table).values(lookup_stop::until.eq(until)).execute(&mut self.conn)?;
        Ok(())
    }

    pub fn copy_contents(&mut self, from: &PackageKey, to: &PackageKey) -> Result<()> {
        const TABLES: [(&str, &str); 5] = [
            ("package", "error"),
            ("package_asset", "guid, path, is_file, preview"),
            ("license", "parser, vn3, error"),
            ("shortcut", "booth_id"),
            ("picture", "thumb"),
        ];
        self.conn.transaction(|conn| {
            for (table, columns) in TABLES {
                diesel::sql_query(format!(
                    "INSERT OR IGNORE INTO {table} (fingerprint, member, {columns})
                     SELECT ?3, ?4, {columns} FROM {table} WHERE fingerprint = ?1 AND member = ?2"
                ))
                .bind::<Text, _>(&from.fingerprint)
                .bind::<Text, _>(&from.member)
                .bind::<Text, _>(&to.fingerprint)
                .bind::<Text, _>(&to.member)
                .execute(conn)?;
            }
            Ok(())
        })
    }

    pub fn load_packages(&mut self) -> Result<Vec<ScannedPackage>> {
        let packages: Vec<(String, String, Option<String>)> = package::table
            .order((package::fingerprint, package::member))
            .load(&mut self.conn)?;
        let assets: Vec<(String, String, String, String, bool, Option<String>)> = package_asset::table
            .order((package_asset::fingerprint, package_asset::member, package_asset::guid))
            .load(&mut self.conn)?;
        let mut grouped: HashMap<(String, String), Vec<PackageAsset>> = HashMap::new();
        for (fingerprint, member, guid, path, is_file, preview) in assets {
            grouped.entry((fingerprint, member)).or_default().push(PackageAsset {
                guid,
                path,
                is_file,
                preview,
            });
        }
        Ok(packages
            .into_iter()
            .map(|(fingerprint, member, error)| {
                let found = grouped.remove(&(fingerprint.clone(), member.clone())).unwrap_or_default();
                ScannedPackage {
                    key: PackageKey { fingerprint, member },
                    result: error.map_or(Ok(found), Err),
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests;
