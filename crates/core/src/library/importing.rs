use std::path::PathBuf;

use snowcase_store::RootId;

use super::places::{below, comparable, within};
use crate::ingest::files::{FileInfo, collect_files, inspect_file};

pub struct ImportPlan {
    roots: Vec<String>,
    outside: Vec<PathBuf>,
    in_roots: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadImport {
    pub files: Vec<FileInfo>,
    pub failures: usize,
    pub in_roots: bool,
}

pub fn plan_import(roots: Vec<(RootId, PathBuf)>, paths: Vec<PathBuf>) -> ImportPlan {
    let roots: Vec<String> = roots.into_iter().map(|(_, root)| comparable(&root.to_string_lossy())).collect();
    let (inside, outside): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
        let path = comparable(&path.to_string_lossy());
        roots.iter().any(|root| within(&path, root))
    });
    ImportPlan { roots, outside, in_roots: !inside.is_empty() }
}

impl ImportPlan {
    pub fn needs_scan(&self) -> bool {
        self.in_roots
    }

    pub fn has_files(&self) -> bool {
        !self.outside.is_empty()
    }

    pub fn read(self) -> ReadImport {
        let (inside, outside): (Vec<_>, Vec<_>) = collect_files(&self.outside)
            .into_iter()
            .partition(|path| self.roots.iter().any(|root| below(&comparable(&path.to_string_lossy()), root).is_some()));
        let files: Vec<FileInfo> = outside.iter().filter_map(|path| inspect_file(path).ok()).collect();
        ReadImport { failures: outside.len() - files.len(), files, in_roots: !inside.is_empty() }
    }
}

#[cfg(test)]
mod tests;
