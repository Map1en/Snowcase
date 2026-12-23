use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use snowcase_store::{StoreError, is_library, list_backups};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::edit::write_once;
use super::pages::{is_page, is_page_name};
use super::{Library, MEDIA, PAGES};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const KEPT: usize = 10;
const DATABASE: &str = "library.db";
const STAGING: &str = "restore";
const EXPORT: &str = "export.db";
const BACKUPS: &str = "backups";
const PICTURE_LIMIT: u64 = 64 * 1024 * 1024;
const TRIES: usize = 10;
const RETRY_AFTER: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    database: PathBuf,
    media: PathBuf,
    pages: PathBuf,
}

impl Library {
    pub fn back_up_if_due(&mut self, now_ms: i64) -> Result<bool, StoreError> {
        if self.items().is_empty() {
            return Ok(false);
        }
        let made: Vec<_> = list_backups(&self.dir).into_iter().filter(|backup| backup.made_at <= now_ms).collect();
        if made.first().is_some_and(|last| now_ms - last.made_at < DAY_MS) {
            return Ok(false);
        }
        self.store.backup()?;
        for old in made.into_iter().skip(KEPT - 1) {
            fs::remove_file(old.path).ok();
        }
        Ok(true)
    }

    pub fn start_export(&mut self) -> Result<Export, StoreError> {
        let database = self.dir.join(EXPORT);
        if database.exists() {
            fs::remove_file(&database)?;
        }
        self.store.copy_to(&database)?;
        Ok(Export { database, media: self.dir.join(MEDIA), pages: self.dir.join(PAGES) })
    }

    pub fn restore(&mut self, source: &Path) -> Result<(), StoreError> {
        let dir = self.dir.clone();
        let new = prepare(&dir, source)?;
        let restored = self.swap_in(&dir, &new);
        fs::remove_dir_all(dir.join(STAGING)).ok();
        fs::remove_file(&new).ok();
        self.check_thumbs();
        restored
    }

    fn swap_in(&mut self, dir: &Path, new: &Path) -> Result<(), StoreError> {
        let before = self.store.backup()?;
        let current = dir.join(DATABASE);
        drop(std::mem::replace(self, Self::open(&dir.join(STAGING))?));
        let swapped = patiently(|| {
            if with_suffix(&current, "-wal").exists() {
                return Err(io::Error::other("library.db is still in use"));
            }
            fs::rename(new, &current)
        });
        let replaced = swapped.is_ok();
        match swapped.map_err(StoreError::from).and_then(|()| Self::open(dir)) {
            Ok(library) => {
                *self = library;
                Ok(())
            }
            Err(error) => {
                if replaced {
                    fs::copy(&before, new)?;
                    patiently(|| fs::rename(new, &current)).expect("the library could not be put back after a failed restore");
                }
                *self = Self::open(dir).expect("the library could not be opened again after a failed restore");
                Err(error)
            }
        }
    }

    pub fn open_from_backup(dir: &Path, source: &Path) -> Result<Self, StoreError> {
        let new = prepare(dir, source)?;
        let current = dir.join(DATABASE);
        let aside = dir.join(BACKUPS);
        fs::create_dir_all(&aside)?;
        let stamp = fs::metadata(&new)?.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        for suffix in ["-wal", "-shm", ""] {
            let file = with_suffix(&current, suffix);
            if file.exists() {
                patiently(|| fs::rename(&file, with_suffix(&aside.join(format!("unreadable.{stamp}.db")), suffix)))?;
            }
        }
        patiently(|| fs::rename(&new, &current))?;
        Self::open(dir)
    }
}

fn prepare(dir: &Path, source: &Path) -> Result<PathBuf, StoreError> {
    let (staging, new) = (dir.join(STAGING), dir.join("library.new.db"));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    if new.exists() {
        fs::remove_file(&new)?;
    }
    fs::create_dir_all(&staging)?;
    let packed = is_zip(source)?;
    let stage = || {
        let staged = staging.join(DATABASE);
        if packed {
            let mut archive = ZipArchive::new(BufReader::new(File::open(source)?)).map_err(|_| StoreError::NotABackup)?;
            let mut entry = archive.by_name(DATABASE).map_err(|_| StoreError::NotABackup)?;
            io::copy(&mut entry, &mut File::create(&staged)?)?;
        } else {
            fs::copy(source, &staged)?;
        }
        if !is_library(&staged) {
            return Err(StoreError::NotABackup);
        }
        let mut library = Library::open(&staging).map_err(|error| match error {
            StoreError::NewerLibrary(_) | StoreError::Io(_) => error,
            _ => StoreError::NotABackup,
        })?;
        library.store.copy_to(&new)?;
        drop(library);
        if packed {
            unpack_media(source, dir)?;
        }
        Ok(())
    };
    let done = stage();
    fs::remove_dir_all(&staging).ok();
    if done.is_err() {
        fs::remove_file(&new).ok();
    }
    done.map(|()| new)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn patiently(mut attempt: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..TRIES {
        if attempt().is_ok() {
            return Ok(());
        }
        std::thread::sleep(RETRY_AFTER);
    }
    attempt()
}

fn is_zip(path: &Path) -> io::Result<bool> {
    let mut head = [0; 4];
    let read = File::open(path)?.take(4).read(&mut head)?;
    Ok(head[..read] == *b"PK\x03\x04")
}

fn unpack_media(source: &Path, dir: &Path) -> Result<(), StoreError> {
    let mut archive = ZipArchive::new(BufReader::new(File::open(source)?)).map_err(|_| StoreError::NotABackup)?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(io::Error::other)?;
        let Ok(name) = entry.name().map(|name| name.into_owned()) else {
            continue;
        };
        let hash = media_hash(&name);
        if hash.is_none() && !is_page_name(&name) {
            continue;
        }
        let target = dir.join(&name);
        if target.exists() {
            continue;
        }
        let mut bytes = Vec::new();
        if entry.by_ref().take(PICTURE_LIMIT).read_to_end(&mut bytes).is_err() {
            continue;
        }
        if hash.map_or_else(|| is_page(&bytes), |hash| blake3::hash(&bytes).to_hex().as_str() == hash) {
            write_once(&target, &bytes)?;
        }
    }
    Ok(())
}

fn media_hash(name: &str) -> Option<&str> {
    let (folder, file) = name.strip_prefix("media/")?.split_once('/')?;
    let (hash, extension) = file.split_once('.')?;
    let hex = |text: &str| text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    let known = ["png", "webp", "gif", "jpg"].contains(&extension);
    (known && hash.len() == 64 && hex(hash) && hash.get(..2) == Some(folder)).then_some(hash)
}

pub fn finish_export(export: &Export, target: &Path) -> io::Result<()> {
    let partial = target.with_extension("part");
    let written = write_export(export, &partial).and_then(|()| fs::rename(&partial, target));
    if written.is_err() {
        fs::remove_file(&partial).ok();
    }
    fs::remove_file(&export.database).ok();
    written
}

fn write_export(export: &Export, target: &Path) -> io::Result<()> {
    let mut archive = ZipWriter::new(File::create(target)?);
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(true);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    archive.start_file(DATABASE, packed)?;
    io::copy(&mut File::open(&export.database)?, &mut archive)?;
    for (kind, dir, how) in [(MEDIA, &export.media, stored), (PAGES, &export.pages, packed)] {
        for folder in fs::read_dir(dir).into_iter().flatten().flatten() {
            for file in fs::read_dir(folder.path()).into_iter().flatten().flatten() {
                let name = format!("{kind}/{}/{}", folder.file_name().to_string_lossy(), file.file_name().to_string_lossy());
                if media_hash(&name).is_none() && !is_page_name(&name) {
                    continue;
                }
                let Ok(bytes) = fs::read(file.path()) else {
                    continue;
                };
                archive.start_file(name, how)?;
                archive.write_all(&bytes)?;
            }
        }
    }
    archive.finish()?.sync_all()
}

#[cfg(test)]
mod tests;
