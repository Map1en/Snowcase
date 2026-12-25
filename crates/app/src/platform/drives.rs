use std::path::Path;

#[cfg(windows)]
pub fn is_internal(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BusType1394, BusTypeSd, BusTypeUsb, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
    };

    const FIXED: u32 = 3;
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    let Some(Component::Prefix(prefix)) = real.components().next() else {
        return false;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => char::from(letter),
        _ => return false,
    };
    let wide = |text: String| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (root, volume) = (wide(format!("{letter}:\\")), wide(format!("\\\\.\\{letter}:")));
    // SAFETY: both strings are NUL-terminated and outlive the calls.
    let handle = unsafe {
        if GetDriveTypeW(root.as_ptr()) != FIXED {
            return false;
        }
        CreateFileW(volume.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
    };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut descriptor = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut returned = 0;
    // SAFETY: the handle is open, both buffers are live and their exact sizes are passed.
    let answered = unsafe {
        let answered = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            (&raw mut descriptor).cast(),
            size_of_val(&descriptor) as u32,
            &mut returned,
            std::ptr::null_mut(),
        );
        CloseHandle(handle);
        answered
    };
    answered != 0 && ![BusTypeUsb, BusTypeSd, BusType1394].contains(&descriptor.BusType)
}

#[cfg(not(windows))]
pub fn is_internal(_: &Path) -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_network_share_is_never_watched() {
        assert!(!is_internal(Path::new(r"\\server\share\BOOTH")));
        assert!(!is_internal(Path::new("BOOTH")));
    }
}
