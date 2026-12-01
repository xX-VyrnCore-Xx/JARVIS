//! Plugin SDK v1 manifest validation and the capability registry (REQ-ARCHITECTURE-003).
//! Extensions stay inactive until the manifest validates, the entry digest matches and the owner's
//! approval for exactly this manifest is consumed. A rejected change leaves the runtime untouched.

use crate::action::CanonicalAction;
use crate::approval::Approvals;
use crate::policy::{Risk, ToolSpec};
use crate::provenance;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const SDK_MAJOR: u32 = 1;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub name: String,
    pub risk: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub entry: String,
    pub entry_sha256: String,
    /// Ed25519 public key (hex) of the publisher.
    pub publisher: String,
    /// Publisher's signature (hex) over [`signing_message`].
    pub signature: String,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
}

/// What a publisher signs: identity, version, entry digest and the exact capability list, so none
/// of them can be altered after signing.
pub fn signing_message(
    id: &str,
    version: &str,
    entry_sha256: &str,
    caps: &[(&str, &str)],
) -> Vec<u8> {
    let mut m = format!("jarvis.plugin.v1\n{id}\n{version}\n{entry_sha256}\n");
    for (n, r) in caps {
        m += &format!("{n}={r}\n");
    }
    m.into_bytes()
}

fn bad(msg: impl Into<String>) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, msg)
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.split('.').map(|p| p.parse::<u64>().ok());
    let t = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(t)
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, JarvisError> {
        let m: Self = toml::from_str(text).map_err(|e| bad(format!("manifest parse: {e}")))?;
        m.validate()?;
        Ok(m)
    }

    pub fn validate(&self) -> Result<(), JarvisError> {
        if self.schema_version != SDK_MAJOR {
            return Err(bad(format!(
                "incompatible plugin SDK version {} (supported: {SDK_MAJOR})",
                self.schema_version
            )));
        }
        let id_ok = (3..=64).contains(&self.id.len())
            && self.id.contains('.')
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
            && !self.id.starts_with('.')
            && !self.id.ends_with('.')
            && !self.id.contains("..");
        if !id_ok {
            return Err(bad("invalid plugin id"));
        }
        if self.name.is_empty() || self.name.len() > 80 || self.name.chars().any(char::is_control) {
            return Err(bad("invalid plugin name"));
        }
        if parse_version(&self.version).is_none() {
            return Err(bad("version must be MAJOR.MINOR.PATCH"));
        }
        let entry = Path::new(&self.entry);
        if self.entry.is_empty()
            || self.entry.contains('\0')
            || entry.is_absolute()
            || entry
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(bad(
                "entry must be a relative path inside the plugin directory",
            ));
        }
        if self.entry_sha256.len() != 64
            || !self
                .entry_sha256
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(bad("entry_sha256 must be 64 lowercase hex characters"));
        }
        if self.publisher.len() != 64 || self.signature.len() != 128 {
            return Err(bad("manifest must carry the publisher key and signature"));
        }
        if self.capabilities.is_empty() || self.capabilities.len() > 16 {
            return Err(bad("a plugin declares 1 to 16 capabilities"));
        }
        for c in &self.capabilities {
            // Capabilities live in the plugin's own namespace so one plugin cannot shadow another or a core tool.
            if !c.name.starts_with(&format!("{}.", self.id))
                || c.name.len() > 128
                || c.name
                    .chars()
                    .any(|ch| ch.is_control() || ch.is_whitespace())
            {
                return Err(bad(
                    "capability names must be inside the plugin id namespace",
                ));
            }
            match Risk::parse(&c.risk) {
                None => return Err(bad("unknown risk class")),
                Some(Risk::R4) => {
                    return Err(bad("plugins cannot declare critical (R4) capabilities"))
                }
                Some(_) => {}
            }
        }
        let caps: Vec<(&str, &str)> = self
            .capabilities
            .iter()
            .map(|c| (c.name.as_str(), c.risk.as_str()))
            .collect();
        if !provenance::verify(
            &self.publisher,
            &signing_message(&self.id, &self.version, &self.entry_sha256, &caps),
            &self.signature,
        ) {
            return Err(bad("plugin signature is invalid"));
        }
        Ok(())
    }
}

/// A validated, still inactive plugin.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub manifest: Manifest,
    pub manifest_sha256: String,
    pub root: PathBuf,
}

impl Candidate {
    /// The exact action an approval must be bound to to activate this candidate.
    pub fn activation_action(&self) -> CanonicalAction {
        CanonicalAction::new(
            "owner",
            "plugin.activate",
            &self.manifest.id,
            &[
                ("manifest_sha256", &self.manifest_sha256),
                ("version", &self.manifest.version),
            ],
        )
    }
}

/// Discover one plugin directory (`plugin.toml` plus its entry file) and validate it.
pub fn inspect(dir: &Path) -> Result<Candidate, JarvisError> {
    let text = std::fs::read_to_string(dir.join("plugin.toml"))
        .map_err(|_| bad("plugin.toml not found"))?;
    let manifest = Manifest::parse(&text)?;
    let root = std::fs::canonicalize(dir).map_err(|_| bad("plugin directory not found"))?;
    let entry = std::fs::canonicalize(root.join(&manifest.entry))
        .map_err(|_| bad("entry file not found"))?;
    if !entry.starts_with(&root) {
        return Err(bad("entry resolves outside the plugin directory"));
    }
    let bytes = std::fs::read(&entry).map_err(|_| bad("cannot read entry file"))?;
    if hex(&bytes) != manifest.entry_sha256 {
        return Err(bad("entry digest does not match the manifest"));
    }
    Ok(Candidate {
        manifest,
        manifest_sha256: hex(text.as_bytes()),
        root,
    })
}

/// Plugins activate only from publishers the owner has chosen to trust; with none, nothing activates.
#[derive(Default)]
pub struct PluginRegistry {
    trusted: BTreeSet<String>,
    active: BTreeMap<String, Candidate>,
    owners: BTreeMap<String, String>,
}

impl PluginRegistry {
    pub fn new(trusted_publishers: impl IntoIterator<Item = String>) -> Self {
        Self {
            trusted: trusted_publishers.into_iter().collect(),
            ..Self::default()
        }
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.active.contains_key(id)
    }

    pub fn version_of(&self, id: &str) -> Option<&str> {
        self.active.get(id).map(|c| c.manifest.version.as_str())
    }

    /// Capability name -> owning plugin id.
    pub fn capabilities(&self) -> &BTreeMap<String, String> {
        &self.owners
    }

    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        self.active
            .values()
            .flat_map(|c| {
                c.manifest.capabilities.iter().filter_map(|k| {
                    Some(ToolSpec {
                        name: k.name.clone(),
                        risk: Risk::parse(&k.risk)?,
                    })
                })
            })
            .collect()
    }

    /// Activate (or upgrade) a validated candidate with the owner's approval for exactly this manifest.
    /// Every check happens before the approval is consumed and before any state changes.
    pub fn activate(
        &mut self,
        c: &Candidate,
        approvals: &Approvals<'_>,
        approval_id: &str,
        nonce: &str,
        now_ms: i64,
    ) -> Result<(), JarvisError> {
        c.manifest.validate()?;
        if !self.trusted.contains(&c.manifest.publisher) {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "plugin publisher is not trusted",
            ));
        }
        for k in &c.manifest.capabilities {
            if self
                .owners
                .get(&k.name)
                .is_some_and(|o| o != &c.manifest.id)
            {
                return Err(bad("capability is already provided by another plugin"));
            }
        }
        if let Some(cur) = self.active.get(&c.manifest.id) {
            let (old, new) = (
                parse_version(&cur.manifest.version),
                parse_version(&c.manifest.version),
            );
            if new <= old {
                return Err(bad("plugin version must increase"));
            }
        }
        approvals.consume(approval_id, nonce, &c.activation_action(), now_ms)?;
        for name in self
            .active
            .get(&c.manifest.id)
            .iter()
            .flat_map(|old| old.manifest.capabilities.iter().map(|k| k.name.clone()))
        {
            self.owners.remove(&name);
        }
        for k in &c.manifest.capabilities {
            self.owners.insert(k.name.clone(), c.manifest.id.clone());
        }
        self.active.insert(c.manifest.id.clone(), c.clone());
        Ok(())
    }
}
