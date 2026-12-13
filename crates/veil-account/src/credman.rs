//! Windows Credential Manager (generic credentials of the current user). The only `unsafe`
//! in this crate.

use std::io;

use windows::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
use windows::Win32::Security::Credentials::{
    CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};
use zeroize::Zeroizing;

/// Windows' limit for a generic credential blob.
const MAX_BLOB: usize = 5 * 512;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn not_found(e: &windows::core::Error) -> bool {
    e.code() == ERROR_NOT_FOUND.to_hresult()
}

pub fn read(target: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let t = wide(target);
    let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `t` is a NUL-terminated UTF-16 string alive for the call; `cred` is a valid out
    // pointer. On success it points to a CREDENTIALW allocated by the system, read below and
    // released exactly once with CredFree.
    unsafe {
        match CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None, &mut cred) {
            Ok(()) => {}
            Err(e) if not_found(&e) => return Ok(None),
            Err(e) => return Err(io::Error::other(e.to_string())),
        }
        let c = &*cred;
        let out = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
            Zeroizing::new(Vec::new())
        } else {
            Zeroizing::new(std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec())
        };
        CredFree(cred as *const _);
        Ok(Some(out))
    }
}

pub fn write(target: &str, user: &str, secret: &[u8]) -> io::Result<()> {
    if secret.len() > MAX_BLOB {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "secret too large"));
    }
    let mut t = wide(target);
    let mut u = wide(user);
    let mut blob = Zeroizing::new(secret.to_vec());
    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(t.as_mut_ptr()),
        Comment: PWSTR::null(),
        LastWritten: FILETIME::default(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR::null(),
        UserName: PWSTR(u.as_mut_ptr()),
    };
    // SAFETY: every pointer in `cred` points into `t`, `u` or `blob`, which outlive the call;
    // CredWriteW copies the data.
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| io::Error::other(e.to_string()))
}

pub fn delete(target: &str) -> io::Result<()> {
    let t = wide(target);
    // SAFETY: `t` is a NUL-terminated UTF-16 string alive for the call.
    match unsafe { CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(e) if not_found(&e) => Ok(()),
        Err(e) => Err(io::Error::other(e.to_string())),
    }
}
