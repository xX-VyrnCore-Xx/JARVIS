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
/// The most entries a plugin directory may hold before discovery refuses to scan it.
pub const MAX_DISCOVERED: usize = 64;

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
    /// The entry file, inside the plugin directory (checked when the candidate was inspected).
    pub fn entry_path(&self) -> PathBuf {
        self.root.join(&self.manifest.entry)
    }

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

/// A directory that looked like a plugin and was refused, with a reason that names no path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub dir: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Discovery {
    pub candidates: Vec<Candidate>,
    pub rejected: Vec<Rejected>,
}

/// Scan the immediate subdirectories of `root`. Files, hidden entries and links are ignored (a link
/// is never followed out of the tree); each other directory is inspected on its own, so one bad
/// plugin never hides the good ones. Nothing is activated.
pub fn discover(root: &Path) -> Result<Discovery, JarvisError> {
    let rd = std::fs::read_dir(root).map_err(|_| bad("plugin directory not found"))?;
    let mut names: Vec<String> = Vec::new();
    for e in rd.flatten() {
        if names.len() > MAX_DISCOVERED {
            break;
        }
        names.push(e.file_name().to_string_lossy().into_owned());
    }
    if names.len() > MAX_DISCOVERED {
        return Err(JarvisError::new(
            ErrorCode::ResourceExhausted,
            "too many entries in the plugin directory",
        ));
    }
    names.sort();
    let mut out = Discovery::default();
    for name in names {
        let path = root.join(&name);
        let is_dir = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_dir());
        if !is_dir || name.starts_with('.') {
            continue;
        }
        match inspect(&path) {
            Ok(c) => out.candidates.push(c),
            Err(e) => out.rejected.push(Rejected {
                dir: name,
                reason: e.message,
            }),
        }
    }
    Ok(out)
}

/// What a restart brought back, and what it refused to.
#[derive(Debug, Default)]
pub struct Restored {
    pub restored: Vec<String>,
    /// Plugin id and the reason it was not brought back.
    pub dropped: Vec<(String, String)>,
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

    /// The active plugins, by id.
    pub fn active(&self) -> impl Iterator<Item = &Candidate> {
        self.active.values()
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
        approvals
            .0
            .write(|t| {
                t.execute(
                    "INSERT INTO plugins(id, version, manifest_sha256, dir, activated_at) VALUES(?1,?2,?3,?4,?5)
                     ON CONFLICT(id) DO UPDATE SET version=?2, manifest_sha256=?3, dir=?4, activated_at=?5",
                    (&c.manifest.id,
                        &c.manifest.version,
                        &c.manifest_sha256,
                        c.root.to_string_lossy(),
                        now_ms,),
                )
            })?;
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

    /// Bring back the plugins activated before a restart. A stored row is only a claim: the
    /// directory is inspected again, and the plugin returns only if the manifest digest and version
    /// are exactly the recorded ones and its publisher is still trusted. No approval is needed, since
    /// the one that activated this exact manifest was already consumed.
    pub fn restore(&mut self, store: &jarvis_store::Store) -> Result<Restored, JarvisError> {
        type Row = (String, String, String, String);
        let rows: Vec<Row> = store.read(|c| {
            c.prepare("SELECT id, version, manifest_sha256, dir FROM plugins ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })?;
        let mut out = Restored::default();
        for (id, version, sha, dir) in rows {
            let why = match inspect(Path::new(&dir)) {
                Err(e) => Some(e.message),
                Ok(c)
                    if c.manifest_sha256 != sha
                        || c.manifest.version != version
                        || c.manifest.id != id =>
                {
                    Some("the plugin changed since it was approved".to_string())
                }
                Ok(c) if !self.trusted.contains(&c.manifest.publisher) => {
                    Some("plugin publisher is not trusted".to_string())
                }
                Ok(c) if c.manifest.validate().is_err() => {
                    Some("manifest is no longer valid".to_string())
                }
                Ok(c)
                    if c.manifest
                        .capabilities
                        .iter()
                        .any(|k| self.owners.get(&k.name).is_some_and(|o| o != &id)) =>
                {
                    Some("capability is already provided by another plugin".to_string())
                }
                Ok(c) => {
                    for k in &c.manifest.capabilities {
                        self.owners.insert(k.name.clone(), id.clone());
                    }
                    self.active.insert(id.clone(), c);
                    None
                }
            };
            match why {
                None => out.restored.push(id),
                Some(w) => out.dropped.push((id, w)),
            }
        }
        Ok(out)
    }

    /// Remove a plugin and forget that it was activated.
    pub fn deactivate(
        &mut self,
        store: &jarvis_store::Store,
        id: &str,
    ) -> Result<bool, JarvisError> {
        let n = store.write(|t| t.execute("DELETE FROM plugins WHERE id=?1", [id]))?;
        let was = self.active.remove(id);
        self.owners.retain(|_, owner| owner != id);
        Ok(was.is_some() || n > 0)
    }
}
