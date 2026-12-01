//! User-controlled connectors (REQ-PRIVACY-002): explicit scopes, credentials only in the key
//! store, and revocation that takes effect on the very next fetch.

use crate::keystore::KeyStore;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;

/// The external system behind a connector (mocked in tests).
pub trait Backend {
    fn fetch(&self, credential: &[u8], resource: &str) -> Result<String, String>;
}

pub struct Connectors<'a> {
    pub store: &'a Store,
    pub keys: &'a dyn KeyStore,
}

fn denied(msg: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, msg)
}

fn cred_id(name: &str) -> String {
    format!("connector:{name}")
}

impl Connectors<'_> {
    pub fn register(
        &self,
        name: &str,
        scopes: &[&str],
        credential: &[u8],
    ) -> Result<(), JarvisError> {
        if name.is_empty()
            || name.contains(|c: char| c.is_control() || c == ',')
            || scopes.is_empty()
            || scopes.iter().any(|s| s.is_empty() || s.contains(','))
        {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "invalid connector name or scopes",
            ));
        }
        self.keys.put(&cred_id(name), credential)?;
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO connectors(name, scopes, state, credential_id, created_at) VALUES (?1, ?2, 'ACTIVE', ?3, ?4)
                 ON CONFLICT(name) DO UPDATE SET scopes=?2, state='ACTIVE', revoked_at=NULL, credential_id=?3",
                (name, scopes.join(","), cred_id(name), jarvis_contracts::now_unix_ms()),
            )
        })?;
        Ok(())
    }

    /// Fetch through a connector. State and scope are checked on every call, so a handle obtained
    /// before a revocation stops working immediately.
    pub fn fetch(
        &self,
        name: &str,
        scope: &str,
        resource: &str,
        backend: &dyn Backend,
    ) -> Result<String, JarvisError> {
        let row: Option<(String, String)> = self
            .store
            .read(|c| {
                c.query_row(
                    "SELECT scopes, state FROM connectors WHERE name=?1",
                    [name],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
            })
            .ok();
        let Some((scopes, state)) = row else {
            return Err(denied("unknown connector"));
        };
        if state != "ACTIVE" {
            return Err(denied("connector access was revoked"));
        }
        if !scopes.split(',').any(|s| s == scope) {
            return Err(denied("connector has no such scope"));
        }
        let credential = self
            .keys
            .get(&cred_id(name))
            .map_err(|_| denied("connector credential is not available"))?;
        backend.fetch(&credential, resource).map_err(|_| {
            JarvisError::new(ErrorCode::CapabilityUnavailable, "connector fetch failed")
        })
    }

    /// Revoke: mark the connector, then destroy its credential.
    pub fn revoke(&self, name: &str) -> Result<bool, JarvisError> {
        let n = self.store.write(|tx| tx.execute("UPDATE connectors SET state='REVOKED', revoked_at=?2 WHERE name=?1 AND state='ACTIVE'", (name, jarvis_contracts::now_unix_ms())))?;
        self.keys.delete(&cred_id(name))?;
        Ok(n == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::MemoryKeyStore;
    use std::cell::RefCell;

    struct Mock(RefCell<Vec<String>>);
    impl Backend for Mock {
        fn fetch(&self, credential: &[u8], resource: &str) -> Result<String, String> {
            if credential != b"tok-123" {
                return Err("bad credential".into());
            }
            self.0.borrow_mut().push(resource.to_string());
            Ok(format!("data:{resource}"))
        }
    }

    fn store(tag: &str) -> Store {
        let d = std::env::temp_dir().join(format!("jconn-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Store::open(&d.join("jarvis.db")).unwrap()
    }

    #[test]
    fn test_privacy_002_revoked_connector_cannot_fetch() {
        let (s, keys, backend) = (
            store("revoke"),
            MemoryKeyStore::default(),
            Mock(RefCell::new(vec![])),
        );
        let c = Connectors {
            store: &s,
            keys: &keys,
        };
        c.register("calendar", &["read"], b"tok-123").unwrap();
        assert_eq!(
            c.fetch("calendar", "read", "events", &backend).unwrap(),
            "data:events"
        );
        assert!(c
            .fetch("calendar", "write", "events", &backend)
            .unwrap_err()
            .message
            .contains("scope"));
        assert!(c.fetch("mail", "read", "inbox", &backend).is_err());
        assert!(c.revoke("calendar").unwrap());
        for _ in 0..3 {
            assert_eq!(
                c.fetch("calendar", "read", "events", &backend)
                    .unwrap_err()
                    .code,
                ErrorCode::PermissionDenied
            );
        }
        assert_eq!(
            backend.0.borrow().len(),
            1,
            "no fetch reached the backend after revocation"
        );
        assert!(
            keys.get("connector:calendar").is_err(),
            "the credential is destroyed on revoke"
        );
        assert!(!c.revoke("calendar").unwrap(), "second revoke is a no-op");
        // Re-registering is an explicit new grant with a fresh credential.
        c.register("calendar", &["read"], b"tok-123").unwrap();
        assert!(c.fetch("calendar", "read", "events", &backend).is_ok());
    }

    #[test]
    fn revoked_state_blocks_fetch_even_if_the_credential_survives() {
        // Defense in depth: a failed credential deletion must not leave a usable connector.
        let (s, keys, backend) = (
            store("stale"),
            MemoryKeyStore::default(),
            Mock(RefCell::new(vec![])),
        );
        let c = Connectors {
            store: &s,
            keys: &keys,
        };
        c.register("calendar", &["read"], b"tok-123").unwrap();
        s.write(|tx| {
            tx.execute(
                "UPDATE connectors SET state='REVOKED' WHERE name='calendar'",
                [],
            )
        })
        .unwrap();
        assert!(
            keys.get("connector:calendar").is_ok(),
            "credential still present"
        );
        assert!(c
            .fetch("calendar", "read", "events", &backend)
            .unwrap_err()
            .message
            .contains("revoked"));
        assert!(backend.0.borrow().is_empty());
    }

    #[test]
    fn a_missing_credential_blocks_fetch_even_if_the_row_is_active() {
        let (s, keys, backend) = (
            store("nocred"),
            MemoryKeyStore::default(),
            Mock(RefCell::new(vec![])),
        );
        let c = Connectors {
            store: &s,
            keys: &keys,
        };
        c.register("files", &["read"], b"tok-123").unwrap();
        keys.delete("connector:files").unwrap();
        assert!(c.fetch("files", "read", "x", &backend).is_err());
        assert!(
            c.register("", &["read"], b"x").is_err()
                && c.register("n,m", &["read"], b"x").is_err()
                && c.register("n", &[], b"x").is_err()
        );
    }

    #[test]
    fn credentials_never_touch_the_database() {
        let (s, keys) = (store("nodb"), MemoryKeyStore::default());
        let c = Connectors {
            store: &s,
            keys: &keys,
        };
        c.register("calendar", &["read"], b"tok-123").unwrap();
        let raw = std::fs::read(s.path()).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"tok-123"));
    }
}
