use std::fs::{self, File};
use std::io::{BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use snowcase_formats::same_as_zip_members;
use snowcase_store::ItemId;

use super::places::{below, comparable};
use crate::ingest::scan::readable;
use crate::snapshot::{CopySource, Snapshot};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cleaned {
    pub removed: usize,
    pub kept: Vec<String>,
}

pub fn clean_copies(
    library: &Snapshot,
    id: ItemId,
    can_recycle: impl Fn(&Path) -> bool,
    recycle: impl Fn(&[PathBuf]) -> Result<(), String>,
    stop: &AtomicBool,
) -> Cleaned {
    let CheckedCopies { same, mut kept } = check_copies(&library.copies_from_zips(id), stop);
    if stop.load(Ordering::Relaxed) {
        return Cleaned::default();
    }
    let (same, long): (Vec<_>, Vec<_>) = same.into_iter().partition(|path| can_recycle(path));
    if let Err(error) = recycle(&same) {
        kept.push(error);
    }
    let roots: Vec<_> = library.root_paths().into_iter().map(|(_, root)| root).filter(|root| readable(root)).collect();
    let is_gone = |path: &PathBuf| {
        let missing = path.symlink_metadata().is_err_and(|error| error.kind() == ErrorKind::NotFound);
        missing && roots.iter().any(|root| path.starts_with(root))
    };
    let (gone, left): (Vec<_>, Vec<_>) = same.into_iter().partition(is_gone);
    kept.extend(left.iter().chain(&long).map(|path| path.display().to_string()));
    remove_empty_folders(&roots, &gone);
    Cleaned { removed: gone.len(), kept }
}

struct CheckedCopies {
    same: Vec<PathBuf>,
    kept: Vec<String>,
}

fn check_copies(sources: &[CopySource], stop: &AtomicBool) -> CheckedCopies {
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

fn remove_empty_folders(roots: &[PathBuf], files: &[PathBuf]) {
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
