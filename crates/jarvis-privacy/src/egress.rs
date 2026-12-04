//! Egress policy (REQ-PRIVACY-001): minimize context, redact sensitive fields, deny restricted
//! content to cloud providers, and record transfer metadata without any payload.

use crate::classify::{Class, Classifier};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Local,
    Cloud(String),
}

impl Destination {
    pub fn label(&self) -> String {
        match self {
            Self::Local => "local".into(),
            Self::Cloud(p) => format!("cloud:{p}"),
        }
    }
}

/// Metadata about one transfer. Deliberately has no field that can hold payload text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRecord {
    pub destination: String,
    pub class: Class,
    pub redactions: usize,
    pub bytes: usize,
}

#[derive(Debug, Clone)]
pub struct Prepared {
    pub system: String,
    pub history: Vec<String>,
    pub current: String,
    pub record: TransferRecord,
}

pub const WITHHELD: &str = "[withheld: restricted content]";

pub struct Egress {
    classifier: Classifier,
    /// Whether earlier turns may go to a cloud provider (redacted). Local destinations always keep them.
    cloud_history: bool,
}

fn denied(msg: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, msg)
}

impl Egress {
    pub fn new(classifier: Classifier) -> Self {
        Self {
            classifier,
            cloud_history: true,
        }
    }

    /// Owner decision D2 (2026-12-04): to a cloud provider send only the system prompt and the
    /// current message, never earlier turns (which is where memory and knowledge enter a request).
    pub fn prompt_only_cloud(mut self) -> Self {
        self.cloud_history = false;
        self
    }

    pub fn classifier(&self) -> &Classifier {
        &self.classifier
    }

    /// Prepare a model request for `dest`. Local destinations keep the data local and unchanged.
    /// Cloud destinations never receive restricted data: a restricted current message is refused,
    /// restricted history is withheld, confidential fields are redacted, and the assembled request is
    /// re-checked before it is returned.
    pub fn prepare(
        &self,
        dest: &Destination,
        system: &str,
        history: &[String],
        current: &str,
    ) -> Result<Prepared, JarvisError> {
        let all_class = std::iter::once(system)
            .chain(history.iter().map(String::as_str))
            .chain(std::iter::once(current))
            .map(|t| self.classifier.classify(t))
            .max()
            .unwrap_or(Class::Internal);
        let bytes_of = |p: &Prepared| {
            p.system.len() + p.history.iter().map(String::len).sum::<usize>() + p.current.len()
        };
        let mut prepared = Prepared {
            system: system.to_string(),
            history: history.to_vec(),
            current: current.to_string(),
            record: TransferRecord {
                destination: dest.label(),
                class: all_class,
                redactions: 0,
                bytes: 0,
            },
        };
        if let Destination::Cloud(_) = dest {
            if self.classifier.classify(current) == Class::Restricted {
                return Err(denied("restricted data cannot be sent to a cloud provider"));
            }
            let n = std::cell::Cell::new(0usize);
            let red = |t: &str| {
                let (o, k) = self.classifier.redact(t);
                n.set(n.get() + k);
                o
            };
            prepared.system = red(system);
            prepared.current = red(current);
            prepared.history = history
                .iter()
                .map(|h| {
                    if self.classifier.classify(h) == Class::Restricted {
                        n.set(n.get() + 1);
                        WITHHELD.to_string()
                    } else {
                        red(h)
                    }
                })
                .collect();
            if !self.cloud_history {
                prepared.history.clear();
            }
            prepared.record.redactions = n.get();
            // Defense in depth: nothing sensitive may remain in what we are about to send.
            let rest = std::iter::once(prepared.system.as_str())
                .chain(prepared.history.iter().map(String::as_str))
                .chain(std::iter::once(prepared.current.as_str()));
            if rest
                .into_iter()
                .any(|t| self.classifier.classify(t) >= Class::Confidential)
            {
                return Err(denied(
                    "request still contains sensitive data after redaction",
                ));
            }
        }
        prepared.record.bytes = bytes_of(&prepared);
        Ok(prepared)
    }
}

/// Persist payload-free transfer metadata.
pub fn record_transfer(store: &Store, r: &TransferRecord) -> Result<(), JarvisError> {
    store.write(|tx| {
        tx.execute(
            "INSERT INTO transfers(id, destination, class, redactions, bytes, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (jarvis_contracts::new_uuid(), &r.destination, r.class.as_str(), r.redactions as i64, r.bytes as i64, jarvis_contracts::now_unix_ms()),
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn egress() -> (Egress, String, String) {
        let mut c = Classifier::default();
        let canary = format!("canary-{}", "7f3a9c1e5b2d");
        c.register_canary(&canary);
        (
            Egress::new(c),
            canary,
            format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP"),
        )
    }

    fn cloud() -> Destination {
        Destination::Cloud("mock".into())
    }

    #[test]
    fn test_privacy_001_cloud_request_never_contains_the_canary() {
        let (e, canary, aws) = egress();
        let sys = "You are JARVIS";
        // Canary in the current message: refused outright.
        for secret in [&canary, &aws] {
            let err = e
                .prepare(
                    &cloud(),
                    sys,
                    &[],
                    &format!("please use {secret} to log in"),
                )
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::PermissionDenied);
            assert!(
                !err.message.contains(secret.as_str()),
                "error text must not echo the secret"
            );
        }
        // Canary in older history: withheld, request still goes out without it.
        let hist = vec![
            format!("my key is {canary}"),
            "just chatting".to_string(),
            format!("aws {aws}"),
        ];
        let p = e.prepare(&cloud(), sys, &hist, "what is 2+2?").unwrap();
        let wire = format!("{}|{}|{}", p.system, p.history.join("|"), p.current);
        assert!(!wire.contains(&canary) && !wire.contains(&aws), "{wire}");
        assert_eq!(
            p.history,
            vec![
                WITHHELD.to_string(),
                "just chatting".to_string(),
                WITHHELD.to_string()
            ]
        );
        // Canary hidden in the system prompt is redacted as well.
        let p = e
            .prepare(&cloud(), &format!("You are JARVIS {canary}"), &[], "hi")
            .unwrap();
        assert!(!p.system.contains(&canary) && p.system.contains("[REDACTED:registered secret]"));
    }

    #[test]
    fn local_destinations_keep_data_local_and_unchanged() {
        let (e, canary, _) = egress();
        let p = e
            .prepare(&Destination::Local, "sys", &[], &format!("note {canary}"))
            .unwrap();
        assert!(p.current.contains(&canary));
        assert_eq!(
            (
                p.record.class,
                p.record.redactions,
                p.record.destination.as_str()
            ),
            (Class::Restricted, 0, "local")
        );
    }

    #[test]
    fn confidential_fields_are_redacted_for_cloud_and_recorded_without_payload() {
        let (e, _, _) = egress();
        let p = e
            .prepare(
                &cloud(),
                "sys",
                &["mail me at ann@example.org".to_string()],
                "and bob@example.org",
            )
            .unwrap();
        assert!(!p.history[0].contains("ann@") && !p.current.contains("bob@"));
        assert_eq!(
            (
                p.record.class,
                p.record.redactions,
                p.record.destination.as_str()
            ),
            (Class::Confidential, 2, "cloud:mock")
        );
        assert!(p.record.bytes > 0);
    }

    #[test]
    fn transfer_metadata_is_stored_without_any_payload() {
        let d = std::env::temp_dir().join(format!("jpriv-{}-xfer", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let s = Store::open(&d.join("jarvis.db")).unwrap();
        let (e, canary, _) = egress();
        let p = e
            .prepare(
                &cloud(),
                "sys",
                &[format!("secret {canary}")],
                "hello bob@example.org",
            )
            .unwrap();
        record_transfer(&s, &p.record).unwrap();
        let (dest, class, red): (String, String, i64) = s
            .read(|c| {
                c.query_row(
                    "SELECT destination, class, redactions FROM transfers",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
            })
            .unwrap();
        assert_eq!(
            (dest.as_str(), class.as_str(), red),
            ("cloud:mock", "restricted", 2)
        );
        let raw = std::fs::read(d.join("jarvis.db")).unwrap();
        assert!(
            !raw.windows(canary.len()).any(|w| w == canary.as_bytes()),
            "no payload may reach the database"
        );
    }
}
