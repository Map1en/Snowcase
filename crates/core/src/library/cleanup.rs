use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use snowcase_formats::same_as_zip_members;

use super::places::{below, comparable};
use crate::snapshot::CopySource;

pub struct CheckedCopies {
    pub same: Vec<PathBuf>,
    pub kept: Vec<String>,
}

pub fn check_copies(sources: &[CopySource], stop: &AtomicBool) -> CheckedCopies {
    let mut checked = CheckedCopies { same: Vec::new(), kept: Vec::new() };
    for source in sources {
        let wanted: Vec<(&str, &Path)> = source.files.iter().map(|(member, path)| (member.as_str(), path.as_path())).collect();
        match File::open(&source.archive).and_then(|zip| same_as_zip_members(BufReader::new(zip), &wanted, stop)) {
            Ok(same) => {
                for ((_, path), same) in source.files.iter().zip(same) {
                    match same {
                        true => checked.same.push(path.clone()),
                        false => checked.kept.push(path.display().to_string()),
                    }
                }
            }
            Err(error) => checked.kept.push(format!("{}: {error}", source.archive.display())),
        }
    }
    checked
}

pub fn remove_empty_folders(roots: &[PathBuf], files: &[PathBuf]) {
    let roots: Vec<String> = roots.iter().map(|root| comparable(&root.to_string_lossy())).collect();
    for file in files {
        for folder in file.ancestors().skip(1) {
            let path = comparable(&folder.to_string_lossy());
            let inside = roots.iter().any(|root| below(&path, root).is_some());
            let plain = folder.symlink_metadata().is_ok_and(|entry| entry.is_dir());
            if !inside || !plain || fs::remove_dir(folder).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
