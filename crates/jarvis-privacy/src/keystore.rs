//! Native credential storage (REQ-SECURITY-004, REQ-PRIVACY-002): keys and credentials live in the
//! macOS Keychain (or an in-memory store for tests), never in the database, config or Git.

use jarvis_contracts::{ErrorCode, JarvisError};
#[cfg(target_os = "macos")]
use security_framework::os::macos::keychain::{CreateOptions, SecKeychain};
#[cfg(target_os = "macos")]
use security_framework::os::macos::passwords::find_generic_password;
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub trait KeyStore: Send + Sync {
    fn put(&self, id: &str, secret: &[u8]) -> Result<(), JarvisError>;
    fn get(&self, id: &str) -> Result<Vec<u8>, JarvisError>;
    fn delete(&self, id: &str) -> Result<(), JarvisError>;
}

fn unavailable(what: &str) -> JarvisError {
    JarvisError::new(ErrorCode::CapabilityUnavailable, what)
}

#[derive(Default)]
pub struct MemoryKeyStore(Mutex<HashMap<String, Vec<u8>>>);

impl KeyStore for MemoryKeyStore {
    fn put(&self, id: &str, secret: &[u8]) -> Result<(), JarvisError> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.into(), secret.to_vec());
        Ok(())
    }
    fn get(&self, id: &str) -> Result<Vec<u8>, JarvisError> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .cloned()
            .ok_or_else(|| unavailable("key not available"))
    }
    fn delete(&self, id: &str) -> Result<(), JarvisError> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id);
        Ok(())
    }
}

/// macOS Keychain through the native Security framework (no secrets on command lines).
#[cfg(target_os = "macos")]
pub struct KeychainStore {
    keychain: SecKeychain,
    service: String,
    /// Set only for dedicated keychain files created by `create_at`.
    owned_file: Option<PathBuf>,
}

#[cfg(target_os = "macos")]
impl KeychainStore {
    /// The user's default (login) keychain.
    pub fn default_keychain(service: &str) -> Result<Self, JarvisError> {
        Ok(Self {
            keychain: SecKeychain::default()
                .map_err(|_| unavailable("default keychain unavailable"))?,
            service: service.into(),
            owned_file: None,
        })
    }

    /// A dedicated keychain file (used by tests so the login keychain is never touched).
    pub fn create_at(path: &Path, password: &str, service: &str) -> Result<Self, JarvisError> {
        let keychain = CreateOptions::new()
            .password(password)
            .prompt_user(false)
            .create(path)
            .map_err(|_| unavailable("cannot create keychain"))?;
        Ok(Self {
            keychain,
            service: service.into(),
            owned_file: Some(path.to_path_buf()),
        })
    }

    /// Remove a dedicated keychain created with `create_at`.
    pub fn destroy(self) {
        if let Some(p) = &self.owned_file {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(target_os = "macos")]
impl KeyStore for KeychainStore {
    fn put(&self, id: &str, secret: &[u8]) -> Result<(), JarvisError> {
        let _ = self.delete(id);
        self.keychain
            .set_generic_password(&self.service, id, secret)
            .map_err(|_| unavailable("keychain write failed"))
    }

    fn get(&self, id: &str) -> Result<Vec<u8>, JarvisError> {
        let (pw, _) = find_generic_password(
            Some(std::slice::from_ref(&self.keychain)),
            &self.service,
            id,
        )
        .map_err(|_| unavailable("key not available"))?;
        Ok(pw.to_vec())
    }

    fn delete(&self, id: &str) -> Result<(), JarvisError> {
        if let Ok((_, item)) = find_generic_password(
            Some(std::slice::from_ref(&self.keychain)),
            &self.service,
            id,
        ) {
            item.delete();
        }
        Ok(())
    }
}

/// The owner's default secure store on this platform: the login Keychain on macOS. Elsewhere there is
/// none yet, so every call on the returned store refuses (nothing is kept in a file instead).
#[cfg(target_os = "macos")]
pub fn default_store(service: &str) -> Result<std::sync::Arc<dyn KeyStore>, JarvisError> {
    Ok(std::sync::Arc::new(KeychainStore::default_keychain(
        service,
    )?))
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn default_store(_service: &str) -> Result<std::sync::Arc<dyn KeyStore>, JarvisError> {
    Ok(std::sync::Arc::new(UnavailableKeyStore))
}

/// The Windows Credential Manager, one generic credential per key named `<service>/<id>`.
#[cfg(windows)]
pub struct CredentialStore {
    service: String,
}

#[cfg(windows)]
impl CredentialStore {
    pub fn new(service: &str) -> Self {
        Self {
            service: service.into(),
        }
    }
    fn target(&self, id: &str) -> String {
        format!("{}/{id}", self.service)
    }
}

#[cfg(windows)]
impl KeyStore for CredentialStore {
    fn put(&self, id: &str, secret: &[u8]) -> Result<(), JarvisError> {
        jarvis_winpipe::cred::write(&self.target(id), secret)
            .map_err(|_| unavailable("credential write failed"))
    }
    fn get(&self, id: &str) -> Result<Vec<u8>, JarvisError> {
        jarvis_winpipe::cred::read(&self.target(id)).map_err(|_| unavailable("key not available"))
    }
    fn delete(&self, id: &str) -> Result<(), JarvisError> {
        jarvis_winpipe::cred::delete(&self.target(id))
            .map_err(|_| unavailable("credential delete failed"))
    }
}

#[cfg(windows)]
pub fn default_store(service: &str) -> Result<std::sync::Arc<dyn KeyStore>, JarvisError> {
    Ok(std::sync::Arc::new(CredentialStore::new(service)))
}

/// The store on a platform with no native secure storage yet. It refuses every
/// call, so a key is never kept anywhere less safe by accident; nothing falls back to a file.
#[cfg(not(any(target_os = "macos", windows)))]
#[derive(Default)]
pub struct UnavailableKeyStore;

#[cfg(not(any(target_os = "macos", windows)))]
impl KeyStore for UnavailableKeyStore {
    fn put(&self, _: &str, _: &[u8]) -> Result<(), JarvisError> {
        Err(unavailable("no secure key store on this platform yet"))
    }
    fn get(&self, _: &str) -> Result<Vec<u8>, JarvisError> {
        Err(unavailable("no secure key store on this platform yet"))
    }
    fn delete(&self, _: &str) -> Result<(), JarvisError> {
        Err(unavailable("no secure key store on this platform yet"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip_and_delete() {
        let k = MemoryKeyStore::default();
        assert_eq!(
            k.get("a").unwrap_err().code,
            ErrorCode::CapabilityUnavailable
        );
        k.put("a", b"s3cret").unwrap();
        assert_eq!(k.get("a").unwrap(), b"s3cret");
        k.delete("a").unwrap();
        assert!(k.get("a").is_err());
    }

    /// Uses a throwaway keychain file in a temp directory; the login keychain is never opened.
    #[cfg(target_os = "macos")]
    #[test]
    fn dedicated_keychain_stores_and_deletes_binary_secrets() {
        let path =
            std::env::temp_dir().join(format!("jarvis-test-{}.keychain-db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let k = KeychainStore::create_at(&path, "test-only-password", "dev.jarvis.test")
            .expect("temp keychain");
        let secret: Vec<u8> = (0..=255u8).collect();
        k.put("backup-key", &secret).unwrap();
        assert_eq!(k.get("backup-key").unwrap(), secret);
        k.put("backup-key", b"replaced").unwrap();
        assert_eq!(k.get("backup-key").unwrap(), b"replaced");
        k.delete("backup-key").unwrap();
        assert!(k.get("backup-key").is_err());
        k.destroy();
        assert!(!path.exists(), "throwaway keychain must be removed");
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn without_a_native_store_every_call_is_refused_and_nothing_is_kept() {
        let k = UnavailableKeyStore;
        assert_eq!(
            k.put("a", b"s").unwrap_err().code,
            ErrorCode::CapabilityUnavailable
        );
        assert!(k.get("a").is_err());
        assert!(k.delete("a").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_store_keeps_a_key_in_the_credential_manager() {
        let k = CredentialStore::new(&format!("jarvis-test-{}", std::process::id()));
        assert!(k.get("a").is_err());
        k.put("a", b"s3cret").unwrap();
        assert_eq!(k.get("a").unwrap(), b"s3cret");
        k.delete("a").unwrap();
        assert!(k.get("a").is_err());
    }
}
