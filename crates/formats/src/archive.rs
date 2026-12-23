use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use encoding_rs::SHIFT_JIS;
use sevenz_rust2::{Archive, Password};
use zip::ZipArchive;

use crate::package::{PackageAsset, list_unitypackage};

const COMPARED: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub path: String,
    pub size: u64,
    pub crc32: Option<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("failed to read the zip directory: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("failed to read the 7z directory: {0}")]
    SevenZip(#[from] sevenz_rust2::Error),
    #[error("failed to read the RAR archive: {0}")]
    Rar(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn list_zip(reader: impl Read + Seek) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let archive = ZipArchive::new(reader)?;
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let entry = archive.by_index_data(index)?;
        if entry.is_dir() {
            continue;
        }
        entries.push(ArchiveEntry {
            path: decode_name(entry.name_raw()).replace('\\', "/"),
            size: entry.size(),
            crc32: Some(entry.crc32()),
        });
    }
    Ok(entries)
}

pub fn list_7z(mut reader: impl Read + Seek) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let archive = Archive::read(&mut reader, &Password::empty())?;
    Ok(archive
        .files
        .into_iter()
        .filter(|entry| !entry.is_directory)
        .map(|entry| ArchiveEntry {
            path: entry.name.replace('\\', "/"),
            size: entry.size,
            crc32: entry.has_crc.then_some(entry.crc as u32),
        })
        .collect())
}

pub fn list_zipped_unitypackage(
    reader: impl Read + Seek,
    member: &str,
    keep_preview: impl FnMut(&[u8]) -> Option<String>,
) -> std::io::Result<Vec<PackageAsset>> {
    with_member(reader, member, |entry| list_unitypackage(entry, keep_preview))
}

pub fn read_zip_member(reader: impl Read + Seek, member: &str, limit: u64) -> std::io::Result<Vec<u8>> {
    with_member(reader, member, |entry| {
        if entry.size() > limit {
            return Err(std::io::Error::other(format!("{member} is larger than {limit} bytes")));
        }
        let mut bytes = Vec::new();
        entry.take(limit).read_to_end(&mut bytes)?;
        Ok(bytes)
    })
}

pub fn copy_zip_member(reader: impl Read + Seek, member: &str, into: &mut impl Write) -> std::io::Result<u64> {
    with_member(reader, member, |mut entry| std::io::copy(&mut entry, into))
}

pub fn same_as_zip_members(reader: impl Read + Seek, wanted: &[(&str, &Path)], stop: &AtomicBool) -> std::io::Result<Vec<bool>> {
    let mut archive = ZipArchive::new(reader).map_err(std::io::Error::other)?;
    let mut same = vec![false; wanted.len()];
    for index in 0..archive.len() {
        let name = match archive.by_index_raw(index) {
            Ok(entry) => decode_name(entry.name_raw()).replace('\\', "/"),
            Err(_) => continue,
        };
        for (at, (member, path)) in wanted.iter().enumerate() {
            if *member == name {
                let entry = archive.by_index(index).map_err(std::io::Error::other);
                same[at] = entry.and_then(|entry| same_content(entry, File::open(path)?, stop)).unwrap_or(false);
            }
        }
    }
    Ok(same)
}

fn same_content(mut a: impl Read, mut b: impl Read, stop: &AtomicBool) -> std::io::Result<bool> {
    let (mut left, mut right) = (vec![0; COMPARED], vec![0; COMPARED]);
    loop {
        let (read, other) = (fill(&mut a, &mut left)?, fill(&mut b, &mut right)?);
        if left[..read] != right[..other] || stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        if read < COMPARED {
            return Ok(true);
        }
    }
}

fn fill(reader: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut read = 0;
    while read < buffer.len() {
        match reader.read(&mut buffer[read..])? {
            0 => break,
            count => read += count,
        }
    }
    Ok(read)
}

fn with_member<R: Read + Seek, T>(
    reader: R,
    member: &str,
    read: impl FnOnce(zip::read::ZipFile<'_, R>) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut archive = ZipArchive::new(reader).map_err(std::io::Error::other)?;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(std::io::Error::other)?;
        if decode_name(entry.name_raw()).replace('\\', "/") == member {
            return read(entry);
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{member} is not in the archive")))
}

pub(crate) fn decode_name(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(text) => text.to_owned(),
        Err(_) => SHIFT_JIS.decode_without_bom_handling(raw).0.into_owned(),
    }
}

pub fn is_junk(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|part| part == "__MACOSX" || part.starts_with("._"))
}

#[cfg(test)]
mod tests;
