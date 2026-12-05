//! Windows Credential Manager: generic credentials kept for the current user (ADR-021). Three calls
//! only (write, read, delete); the secret never touches a file. All `unsafe` is here, each block with
//! its reason, as ADR-020 requires.

use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

/// Credential Manager refuses a secret larger than this (CRED_MAX_CREDENTIAL_BLOB_SIZE).
pub const MAX_SECRET: usize = 2560;

#[derive(Debug, PartialEq, Eq)]
pub enum CredError {
    NotFound,
    TooLarge,
    /// Any other Win32 error code.
    Os(u32),
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn last_error() -> CredError {
    // SAFETY: GetLastError has no preconditions; it reads this thread's last-error value.
    let e = unsafe { GetLastError() };
    if e == ERROR_NOT_FOUND {
        CredError::NotFound
    } else {
        CredError::Os(e)
    }
}

/// Stores `secret` under `target`, replacing any earlier value.
pub fn write(target: &str, secret: &[u8]) -> Result<(), CredError> {
    if secret.len() > MAX_SECRET {
        return Err(CredError::TooLarge);
    }
    let mut name = wide(target);
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: name.as_mut_ptr(),
        CredentialBlobSize: secret.len() as u32,
        CredentialBlob: secret.as_ptr().cast_mut(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: `cred` and the two buffers it points to (`name`, NUL-terminated, and `secret`, with the
    // length given) outlive the call; CredWriteW copies them and does not write through the pointers.
    let ok = unsafe { CredWriteW(&cred, 0) };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(())
}

/// Reads the secret stored under `target`.
pub fn read(target: &str) -> Result<Vec<u8>, CredError> {
    let name = wide(target);
    let mut out: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and lives through the call; `out` is a valid place for the
    // pointer to a credential that the system allocates.
    let ok = unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut out) };
    if ok == 0 {
        return Err(last_error());
    }
    // SAFETY: on success `out` points to a credential the system allocated; its blob pointer and size
    // describe one readable buffer. It is copied before the credential is freed exactly once.
    let secret = unsafe {
        let c = &*out;
        let v = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
        };
        CredFree(out.cast());
        v
    };
    Ok(secret)
}

/// Deletes the credential under `target`; a missing one is not an error.
pub fn delete(target: &str) -> Result<(), CredError> {
    let name = wide(target);
    // SAFETY: `name` is NUL-terminated and lives through the call.
    let ok = unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) };
    if ok == 0 {
        return match last_error() {
            CredError::NotFound => Ok(()),
            e => Err(e),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_round_trips_is_replaced_and_deleted() {
        let t = format!("jarvis-test/{}", std::process::id());
        assert_eq!(read(&t), Err(CredError::NotFound));
        write(&t, b"first").unwrap();
        assert_eq!(read(&t).unwrap(), b"first");
        write(&t, b"second").unwrap();
        assert_eq!(read(&t).unwrap(), b"second");
        delete(&t).unwrap();
        assert_eq!(read(&t), Err(CredError::NotFound));
        delete(&t).unwrap();
        assert_eq!(write(&t, &[0u8; MAX_SECRET + 1]), Err(CredError::TooLarge));
    }
}
