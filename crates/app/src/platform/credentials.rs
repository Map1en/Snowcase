use std::ptr::{null, null_mut};

use windows_sys::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn save(name: &str, secret: &str) -> std::io::Result<()> {
    let (mut target, mut secret) = (wide(name), secret.as_bytes().to_vec());
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: secret.len() as u32,
        CredentialBlob: secret.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: the pointers in `credential` belong to buffers that outlive the call.
    match unsafe { CredWriteW(&credential, 0) } {
        0 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

pub fn load(name: &str) -> Option<String> {
    let target = wide(name);
    let mut found: *mut CREDENTIALW = null_mut();
    // SAFETY: `target` ends in a zero and `found` is a valid place for the result.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
        return None;
    }
    // SAFETY: the call succeeded, so `found` points to a credential whose blob is as long as it says, or is null.
    let secret = unsafe {
        let blob = match (*found).CredentialBlob.cast_const() {
            blob if blob == null() => Vec::new(),
            blob => std::slice::from_raw_parts(blob, (*found).CredentialBlobSize as usize).to_vec(),
        };
        CredFree(found.cast());
        blob
    };
    String::from_utf8(secret).ok()
}

pub fn forget(name: &str) {
    let target = wide(name);
    // SAFETY: `target` ends in a zero.
    unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_can_be_saved_replaced_read_and_forgotten() {
        let name = format!("Snowcase test {}", std::process::id());
        assert_eq!(load(&name), None);
        save(&name, "one").unwrap();
        save(&name, "two").unwrap();
        assert_eq!(load(&name).as_deref(), Some("two"));
        forget(&name);
        assert_eq!(load(&name), None);
    }
}
