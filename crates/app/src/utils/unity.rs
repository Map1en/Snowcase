use std::path::Path;
use std::sync::Arc;

use snowcase_core::ingest::project::NotImported;

pub type Import = Arc<dyn Fn(&Path, &Path) -> Result<(), NotImported> + Send + Sync>;

#[cfg(windows)]
pub fn unity() -> Option<Import> {
    Some(Arc::new(import))
}

#[cfg(not(windows))]
pub fn unity() -> Option<Import> {
    None
}

#[cfg(windows)]
fn import(project: &Path, package: &Path) -> Result<(), NotImported> {
    use snowcase_core::ingest::project::{editor_version, Editors, import_arguments, is_open};
    let failed = |error: std::io::Error| NotImported::Failed(error.to_string());
    let version = editor_version(project).map_err(failed)?.unwrap_or_default();
    let editor = editor_folders().into_iter().map(|folder| folder.join(&version).join("Editor").join("Unity.exe")).find(|editor| editor.exists());
    let editor = editor.ok_or(NotImported::NoEditor(version))?;
    let arguments = import_arguments(project, package, is_open(project), Editors { running: running_editors(), ready: has_editor_window() })?;
    std::process::Command::new(editor).args(arguments).spawn().map_err(failed)?;
    Ok(())
}

#[cfg(windows)]
fn editor_folders() -> Vec<std::path::PathBuf> {
    let folder = |variable: &str, rest: &[&str]| {
        let base = std::env::var_os(variable).map(std::path::PathBuf::from)?;
        Some(rest.iter().fold(base, |path, part| path.join(part)))
    };
    let chosen = folder("APPDATA", &["UnityHub", "secondaryInstallPath.json"])
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|json| serde_json::from_str::<String>(&json).ok())
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from);
    chosen.into_iter().chain(folder("ProgramFiles", &["Unity", "Hub", "Editor"])).collect()
}

#[cfg(windows)]
fn running_editors() -> usize {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let mut found: Vec<(u32, u32)> = Vec::new();
    // SAFETY: the snapshot is checked and closed, and `entry` is valid and carries its own size.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return 0;
        }
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let name = String::from_utf16_lossy(&entry.szExeFile);
            if name.trim_end_matches('\0').eq_ignore_ascii_case("Unity.exe") {
                found.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    found.iter().filter(|(_, parent)| !found.iter().any(|(editor, _)| editor == parent)).count()
}

#[cfg(windows)]
fn has_editor_window() -> bool {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, IsWindowVisible};
    use windows_sys::core::BOOL;

    unsafe extern "system" fn note(window: HWND, found: LPARAM) -> BOOL {
        let mut class = [0u16; 64];
        // SAFETY: `window` comes from the system, `class` is valid for its length, and `found` is the flag that outlives
        // the enumeration below.
        unsafe {
            let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) as usize;
            if IsWindowVisible(window) != 0 && String::from_utf16_lossy(&class[..length]) == "UnityContainerWndClass" {
                *(found as *mut bool) = true;
            }
        }
        1
    }

    let mut found = false;
    // SAFETY: `note` only uses `found` while this call runs.
    unsafe { EnumWindows(Some(note), &raw mut found as LPARAM) };
    found
}
