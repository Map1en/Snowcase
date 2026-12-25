use std::path::PathBuf;

const FOLDER: &str = "Snowcase";

fn folder(variable: &str) -> PathBuf {
    std::env::var_os(variable).map_or_else(std::env::temp_dir, PathBuf::from).join(FOLDER)
}

pub fn library_dir() -> PathBuf {
    folder("APPDATA")
}

pub fn local_dir() -> PathBuf {
    folder("LOCALAPPDATA")
}
