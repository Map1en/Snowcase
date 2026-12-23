use std::io::Write;
use std::path::Path;
use std::hash::{DefaultHasher, Hash, Hasher};

use fake::Fake;
use fake::faker::lorem::en::Word;
use fake::faker::name::ja_jp::FirstName;
use flate2::Compression;
use flate2::write::GzEncoder;
use rand::SeedableRng;
use rand::rngs::StdRng;
use snowcase_core::FileKind;
use snowcase_core::ingest::files::FileInfo;
use snowcase_core::ingest::vn3::parse_vn3;
use snowcase_core::library::{Done, Library, Outcome, Task, run};
use snowcase_core::snapshot::item_node;
use snowcase_core::{FacetKey, FacetValue, FolderId};
use snowcase_core::ingest::names::CodePage;

const NOUNS: [&str; 8] = [
    "Avatar", "Outfit", "Earrings", "Hair", "Shader", "Tool", "Textures", "Set",
];
const SUFFIXES: [&str; 6] = ["", "_v1.2", "_Kikyo", "_Manuka", "_PSD", "_Quest"];
const FOLDERS: [&str; 3] = ["Avatars", "Outfits", "Shaders"];
const TAGS: [&str; 4] = ["favorite", "kikyo", "manuka", "quest"];
const TARGETS: [&str; 2] = ["Kikyo", "Manuka"];

pub struct Fixture {
    pub library: Library,
    pub dir: tempfile::TempDir,
}

pub fn empty() -> Fixture {
    let dir = tempfile::tempdir().expect("create fixture directory");
    let library = Library::open(dir.path()).expect("open fixture library");
    Fixture { library, dir }
}

const PREVIEW: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4,
    0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0, 0,
    0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

pub const ASSET_FILES: [&str; 2] = ["Outfit.unitypackage", "cover.png"];

pub fn asset_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("create asset directory");
    std::fs::write(dir.path().join(ASSET_FILES[0]), [0x1f, 0x8b, 0x08]).expect("write package");
    std::fs::write(dir.path().join(ASSET_FILES[1]), [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).expect("write image");
    dir
}

pub fn unitypackage(paths: &[&str]) -> Vec<u8> {
    package_with(paths, None)
}

pub fn write_zip(path: &Path, member: &str, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("archive folder")).expect("create archive folder");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).expect("create archive"));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file(member, options).expect("add archive member");
    zip.write_all(bytes).expect("write archive member");
    zip.finish().expect("finish archive");
}

pub fn unity_project() -> tempfile::TempDir {
    let project = tempfile::tempdir().expect("create project folder");
    for folder in ["Assets", "ProjectSettings"] {
        std::fs::create_dir(project.path().join(folder)).expect("create project folder");
    }
    std::fs::write(project.path().join("ProjectSettings/ProjectVersion.txt"), "m_EditorVersion: 2022.3.22f1").expect("write version");
    project
}

pub fn unitypackage_with_previews(paths: &[&str]) -> Vec<u8> {
    package_with(paths, Some(PREVIEW))
}

pub fn asset_guid(path: &str) -> String {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    format!("{:032x}", hasher.finish())
}

fn package_with(paths: &[&str], preview: Option<&[u8]>) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for path in paths {
        let guid = asset_guid(path);
        let members = [("pathname", path.as_bytes()), ("asset", b"data".as_slice())];
        for (name, data) in members.into_iter().chain(preview.map(|bytes| ("preview.png", bytes))) {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, format!("{guid}/{name}"), data)
                .expect("add a package member");
        }
    }
    builder
        .into_inner()
        .and_then(|encoder| encoder.finish())
        .expect("finish the package")
}

pub fn packages(count: usize) -> tempfile::TempDir {
    let assets = tempfile::tempdir().expect("create asset directory");
    for n in 0..count {
        let prefab = format!("Assets/Shop/Outfit{n:02}/Outfit{n:02}.prefab");
        std::fs::write(assets.path().join(format!("Outfit{n:02}.unitypackage")), unitypackage(&[&prefab]))
            .expect("write package");
    }
    assets
}

pub fn on_disk() -> (Fixture, tempfile::TempDir) {
    let assets = tempfile::tempdir().expect("create asset directory");
    let write = |rel_path: &str, bytes: &[u8]| {
        let path = assets.path().join(rel_path);
        std::fs::create_dir_all(path.parent().expect("file folder")).expect("create file folder");
        std::fs::write(path, bytes).expect("write file");
    };
    let zip = |rel_path: &str, member: &str, bytes: &[u8]| write_zip(&assets.path().join(rel_path), member, bytes);
    zip("Outfits/Coat_v1.0.zip", "Coat/Coat.unitypackage", b"old coat");
    write("Outfits/Coat_v1.0/Coat/Coat.unitypackage", b"old coat");
    zip("Outfits/Coat_v1.1.zip", "Coat/Coat.unitypackage", b"new coat");
    zip("Outfits/Knit.zip", "Knit/Knit.unitypackage", b"knit");
    zip("Hair.zip", "Hair/Hair.unitypackage", b"hair");
    write("Broken.rar", b"rar");
    let mut fixture = empty();
    fixture
        .library
        .scan_root(assets.path(), CodePage::Other)
        .expect("scan fixture assets");
    (fixture, assets)
}

pub fn scanned(count: usize) -> (Fixture, tempfile::TempDir) {
    let assets = packages(count);
    let mut fixture = empty();
    fixture
        .library
        .scan_root(assets.path(), CodePage::Other)
        .expect("scan fixture assets");
    (fixture, assets)
}

const LICENSE: &str = "2. 利用条件
 A. 個人による利用
 非営利目的に限り許可します
3. 特記事項
 X. 特記事項
                        NFTとしての利用は禁止します
4. 権利者
この利用規約は、VN3ライセンスVer.1.10のテンプレートを利用して、                       サンプルによって作成されました。";

pub fn licensed() -> (Fixture, tempfile::TempDir) {
    let assets = tempfile::tempdir().expect("create asset directory");
    let folder = assets.path().join("Hair");
    std::fs::create_dir(&folder).expect("create item folder");
    std::fs::write(folder.join("Hair.unitypackage"), unitypackage(&["Assets/Shop/Hair/Hair.prefab"]))
        .expect("write package");
    std::fs::write(folder.join("利用規約.pdf"), b"license").expect("write license");
    let mut fixture = empty();
    let library = &mut fixture.library;
    library.scan_root(assets.path(), CodePage::Other).expect("scan fixture assets");
    let files: Vec<Outcome> = library.pending_files().into_iter().map(run).collect();
    library.apply_work(&files).expect("fingerprint fixture files");
    let license = parse_vn3(LICENSE).expect("parse fixture license");
    let read: Vec<Outcome> = library
        .pending_contents()
        .into_iter()
        .filter(|work| matches!(work.task, Task::License { .. }))
        .map(|work| Outcome { work, result: Ok(Done::License(Ok(Some(license.clone())))) })
        .collect();
    library.apply_work(&read).expect("record fixture license");
    (fixture, assets)
}

pub fn library(seed: u64, count: usize) -> Fixture {
    let dir = tempfile::tempdir().expect("create fixture directory");
    let mut library = Library::open(dir.path()).expect("open fixture library");
    let mut rng = StdRng::seed_from_u64(seed);
    library
        .import(files(&mut rng, count))
        .expect("import fixture files");

    let roots: Vec<FolderId> = FOLDERS
        .iter()
        .filter_map(|name| library.create_folder(None, name).expect("create folder"))
        .collect();
    library
        .create_folder(roots.first().copied(), "Kikyo")
        .expect("create nested folder");
    let folders: Vec<FolderId> = library.folder_tree().iter().map(|row| row.folder.id).collect();

    let ids: Vec<_> = library.items().iter().map(|item| item.id).collect();
    for id in ids {
        if pick(&mut rng, 2) == 0 {
            let folder = folders[pick(&mut rng, folders.len())];
            library.put_in_folder(id, folder).expect("file fixture item");
        }
        let title = library.item(id).map(|item| item.title.clone()).unwrap_or_default();
        if let Some(noun) = NOUNS.iter().find(|noun| title.contains(*noun)) {
            library
                .set_auto_facets(&item_node(id), FacetKey::Category, &[value(noun)])
                .expect("categorize fixture item");
        }
        let targets: Vec<FacetValue> = TARGETS.iter().filter(|target| title.contains(*target)).map(|target| value(target)).collect();
        library
            .set_auto_facets(&item_node(id), FacetKey::Target, &targets)
            .expect("mark fixture targets");
        for _ in 0..pick(&mut rng, 3) {
            library
                .tag(&item_node(id), TAGS[pick(&mut rng, TAGS.len())])
                .expect("tag fixture item");
        }
    }
    Fixture { library, dir }
}

fn files(rng: &mut StdRng, count: usize) -> Vec<FileInfo> {
    (0..count)
        .map(|n| {
            let noun = NOUNS[pick(rng, NOUNS.len())];
            let title = match pick(rng, 20) {
                0 => FirstName().fake_with_rng::<String, _>(rng),
                1 => format!("{} {noun} Deluxe Edition With Extra Long Name", word(rng)),
                _ => format!("{} {noun}", word(rng)),
            };
            let (kind, extension) = match pick(rng, 10) {
                0..=5 => (FileKind::UnityPackage, "unitypackage"),
                6 | 7 => (FileKind::Archive, "zip"),
                8 => (FileKind::Image, "png"),
                _ => (FileKind::Model, "fbx"),
            };
            let suffix = SUFFIXES[pick(rng, SUFFIXES.len())];
            let name = format!("{}{suffix}.{extension}", title.replace(' ', ""));
            FileInfo {
                path: format!("D:/Fixtures/{n:05}/{name}"),
                name,
                size: (1..400u64).fake_with_rng::<u64, _>(rng) * 1024 * 1024,
                modified_ms: (1_600_000_000_000..1_800_000_000_000i64).fake_with_rng(rng),
                kind,
            }
        })
        .collect()
}

fn value(text: &str) -> FacetValue {
    FacetValue {
        value: text.to_owned(),
        target_item_id: None,
    }
}

fn word(rng: &mut StdRng) -> String {
    let word: String = Word().fake_with_rng(rng);
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or(word)
}

fn pick(rng: &mut StdRng, len: usize) -> usize {
    (0..len).fake_with_rng(rng)
}

#[cfg(test)]
mod tests;

pub const BOOTH_ID: u64 = 42;
const BOOTH_PICTURE: &str = "https://booth.pximg.net/u/i/42/cover_base_resized.jpg";
const SECOND_PICTURE: &str = "https://booth.pximg.net/u/i/42/second_base_resized.jpg";
const THIRD_PICTURE: &str = "https://booth.pximg.net/u/i/42/third_base_resized.jpg";

pub const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90,
    0x77, 0x53, 0xde, 0, 0, 0, 12, b'I', b'D', b'A', b'T', 8, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0, 0, 3, 1, 1, 0, 0x18, 0xdd, 0x8d,
    0xb0, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

pub fn booth_site(query: &str, download: &str) -> Vec<(String, Vec<u8>)> {
    let search = format!(
        r#"<ul><li class="item-card" data-product-brand="shop" data-product-id="{BOOTH_ID}" data-product-name="{query} (BOOTH)"></li></ul>"#
    );
    let listing = format!(
        r#"{{"id": {BOOTH_ID}, "name": "{query} (BOOTH)", "url": "https://shop.booth.pm/items/{BOOTH_ID}",
            "shop": {{"name": "Booth Shop", "subdomain": "shop"}},
            "images": [{{"original": "{BOOTH_PICTURE}"}}, {{"original": "{SECOND_PICTURE}"}}, {{"original": "{THIRD_PICTURE}"}}],
            "description": "Comes with {query}.", "tags": [{{"name": "VRChat"}}], "category": {{"name": "3D"}},
            "variations": [{{"name": "Full set", "price": 1200, "downloadables": [{{"name": "{download}"}}]}}]}}"#
    );
    vec![
        (snowcase_booth::search_url(query), search.into_bytes()),
        (snowcase_booth::listing_url(BOOTH_ID), listing.into_bytes()),
        (BOOTH_PICTURE.to_owned(), b"large picture".to_vec()),
        (snowcase_booth::small_image_url(BOOTH_PICTURE).unwrap(), b"small picture".to_vec()),
        (SECOND_PICTURE.to_owned(), PNG.to_vec()),
        (THIRD_PICTURE.to_owned(), [PNG, b"third"].concat()),
    ]
}
