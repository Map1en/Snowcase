use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type Recycle = Arc<dyn Fn(&[PathBuf]) -> Result<(), String> + Send + Sync>;

const LONGEST_PATH: usize = 259;

pub fn can_recycle(path: &Path) -> bool {
    path.to_string_lossy().encode_utf16().count() <= LONGEST_PATH
}

#[cfg(windows)]
pub fn recycle_bin() -> Option<Recycle> {
    Some(Arc::new(move_to_recycle_bin))
}

#[cfg(not(windows))]
pub fn recycle_bin() -> Option<Recycle> {
    None
}

#[cfg(windows)]
fn move_to_recycle_bin(files: &[PathBuf]) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_NO_CONNECTED_ELEMENTS, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut list: Vec<u16> = Vec::new();
    for file in files {
        list.extend(file.as_os_str().encode_wide().map(|unit| if unit == u16::from(b'/') { u16::from(b'\\') } else { unit }));
        list.push(0);
    }
    if list.is_empty() {
        return Ok(());
    }
    list.push(0);
    // SAFETY: neither call has requirements, and `process` is a valid place for the result.
    let window = unsafe {
        let mut process = 0;
        let window = GetForegroundWindow();
        GetWindowThreadProcessId(window, &mut process);
        if process == std::process::id() { window } else { std::ptr::null_mut() }
    };
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: window,
        wFunc: FO_DELETE,
        pFrom: list.as_ptr(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NO_CONNECTED_ELEMENTS | FOF_SILENT | FOF_WANTNUKEWARNING) as u16,
        ..Default::default()
    };
    // SAFETY: `list` holds zero-terminated paths, ends in a second zero and outlives the call.
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 {
        return Err(format!("the recycle bin refused the files (error {code:#x})"));
    }
    if operation.fAnyOperationsAborted != 0 {
        return Err("moving to the recycle bin was cancelled".to_owned());
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_does_not_exist_is_an_error() {
        let missing = tempfile::tempdir().unwrap().path().join("nothing here.png");
        assert!(move_to_recycle_bin(&[missing]).is_err());
        assert!(move_to_recycle_bin(&[]).is_ok());
    }
}
