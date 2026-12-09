//! The registry and its dispatcher. Order of every call: look the tool up, check its status,
//! validate the input, resolve paths inside authorized roots, authorize with the policy engine,
//! run with a deadline, verify the result against its schema, return it as untrusted data.

use crate::manifest::{Manifest, Status};
use crate::schema::validate;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::policy::{
    normalize, os_path, Decision, Engine, Provenance, Request, ToolSpec,
};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Hard cap on a serialized result; a larger one is refused rather than truncated.
pub const MAX_OUTPUT_BYTES: usize = 1 << 20;

/// The code that actually runs a tool. It receives the validated input and the canonical paths.
pub trait Executor: Send + Sync + 'static {
    fn run(&self, input: &Value, paths: &HashMap<String, PathBuf>) -> Result<Value, String>;
}

pub struct Call {
    pub actor: String,
    pub tool: String,
    pub args: Value,
    pub provenance: Provenance,
    pub context: BTreeSet<String>,
}

/// A tool's result. It is data from outside the core: `provenance` is always `Untrusted`, so
/// anything derived from it needs approval and it can never authorize an action.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub tool: String,
    pub data: Value,
    pub provenance: Provenance,
    pub trace_id: String,
}

struct Entry {
    manifest: Manifest,
    exec: Option<Arc<dyn Executor>>,
}

pub struct Registry {
    tools: HashMap<String, Entry>,
    roots: Vec<PathBuf>,
}

fn err(code: ErrorCode, m: impl Into<String>) -> JarvisError {
    JarvisError::new(code, m)
}

impl Registry {
    /// `roots` are the directories tools may touch; each must exist and is canonicalized now.
    pub fn new(roots: &[PathBuf]) -> Result<Self, JarvisError> {
        let roots = roots
            .iter()
            .map(|r| {
                std::fs::canonicalize(r)
                    .map_err(|_| err(ErrorCode::InvalidArgument, "root does not exist"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            tools: HashMap::new(),
            roots,
        })
    }

    /// Add a catalog entry. A tool marked implemented needs an executor; any other does not get one.
    pub fn register(
        &mut self,
        manifest: Manifest,
        exec: Option<Arc<dyn Executor>>,
    ) -> Result<(), JarvisError> {
        let implemented = manifest.status == Status::Implemented;
        if implemented != exec.is_some() {
            return Err(err(
                ErrorCode::InvalidArgument,
                "status and executor disagree",
            ));
        }
        if self.tools.contains_key(&manifest.id) {
            return Err(err(ErrorCode::InvalidArgument, "tool already registered"));
        }
        self.tools
            .insert(manifest.id.clone(), Entry { manifest, exec });
        Ok(())
    }

    pub fn manifests(&self) -> Vec<&Manifest> {
        let mut v: Vec<&Manifest> = self.tools.values().map(|e| &e.manifest).collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// The policy specs of every tool, so the engine knows each tool's risk class.
    pub fn specs(&self) -> Vec<ToolSpec> {
        self.manifests()
            .into_iter()
            .map(|m| ToolSpec {
                name: m.id.clone(),
                risk: m.risk,
            })
            .collect()
    }

    fn resolve(&self, m: &Manifest, args: &Value) -> Result<HashMap<String, PathBuf>, JarvisError> {
        let mut out = HashMap::new();
        let props = m.input_schema["properties"]
            .as_object()
            .expect("checked schema");
        for (k, p) in props {
            if p.get("format").and_then(Value::as_str) != Some("path") {
                continue;
            }
            let Some(raw) = args.get(k).and_then(Value::as_str) else {
                continue;
            };
            let bad = || err(ErrorCode::InvalidArgument, "path is not allowed");
            let n = normalize(raw).ok_or_else(bad)?;
            // Canonicalizing resolves every symlink, so a link out of a root is caught here.
            let real = std::fs::canonicalize(os_path(&n)).map_err(|_| bad())?;
            let Some(inside) = self.roots.iter().find_map(|r| real.strip_prefix(r).ok()) else {
                return Err(bad());
            };
            // Secrets stay locked even inside a folder the owner allowed (ADR-035).
            if crate::files::is_locked(inside) {
                return Err(bad());
            }
            out.insert(k.clone(), real);
        }
        Ok(out)
    }

    pub fn dispatch(
        &self,
        engine: &Engine,
        call: &Call,
        now_ms: i64,
    ) -> Result<Output, JarvisError> {
        let entry = self
            .tools
            .get(&call.tool)
            .ok_or_else(|| err(ErrorCode::InvalidArgument, "unknown tool"))?;
        let m = &entry.manifest;
        let Some(exec) = entry
            .exec
            .clone()
            .filter(|_| m.status == Status::Implemented)
        else {
            return Err(err(
                ErrorCode::CapabilityUnavailable,
                format!("tool is {}", m.status.as_str()),
            ));
        };
        validate(&m.input_schema, &call.args).map_err(|e| err(ErrorCode::InvalidArgument, e))?;
        let paths = self.resolve(m, &call.args)?;
        let mut first: Vec<&PathBuf> = paths.values().collect();
        first.sort();
        let resource = first
            .first()
            .map_or_else(|| "/".to_string(), |p| p.to_string_lossy().into_owned());
        let req = Request {
            actor: call.actor.clone(),
            tool: call.tool.clone(),
            resource,
            context: call.context.clone(),
            provenance: call.provenance,
        };
        match engine.decide(&req, now_ms) {
            Decision::Allow => {}
            Decision::NeedsApproval(w) | Decision::Deny(w) => {
                return Err(err(ErrorCode::PermissionDenied, w))
            }
        }
        let args = call.args.clone();
        let checked = paths.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(exec.run(&args, &paths));
        });
        let data = match rx.recv_timeout(Duration::from_millis(m.timeout_ms)) {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => return Err(err(ErrorCode::CapabilityUnavailable, "tool failed")),
            Err(_) => return Err(err(ErrorCode::DeadlineExceeded, "tool timed out")),
        };
        // The check and the use are two steps, so a link swapped in between could point the tool out of
        // its folders. Resolve again now: if the paths are not exactly the ones that were authorized,
        // the result is thrown away unread.
        if self.resolve(m, &call.args).ok().as_ref() != Some(&checked) {
            return Err(err(
                ErrorCode::PermissionDenied,
                "path changed during the call",
            ));
        }
        if serde_json::to_vec(&data).map_or(true, |b| b.len() > MAX_OUTPUT_BYTES) {
            return Err(err(ErrorCode::ResourceExhausted, "result too large"));
        }
        validate(&m.output_schema, &data).map_err(|_| {
            err(
                ErrorCode::CapabilityUnavailable,
                "result broke its contract",
            )
        })?;
        Ok(Output {
            tool: call.tool.clone(),
            data,
            provenance: Provenance::Untrusted,
            trace_id: jarvis_contracts::new_trace_id(),
        })
    }
}

/// The first real tool: names in one directory, sorted, at most 1000. Read-only.
pub struct FsList;

impl Executor for FsList {
    fn run(&self, _input: &Value, paths: &HashMap<String, PathBuf>) -> Result<Value, String> {
        let dir = paths.get("path").ok_or("no path")?;
        let mut all: Vec<(String, bool)> = std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|e| {
                // A link is never reported as a folder: the owner cannot be led through it.
                let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                (e.file_name().to_string_lossy().into_owned(), is_dir)
            })
            .collect();
        all.sort();
        all.truncate(1000);
        let names: Vec<String> = all.iter().map(|(n, _)| n.clone()).collect();
        let dirs: Vec<String> = all
            .iter()
            .filter(|(_, d)| *d)
            .map(|(n, _)| n.clone())
            .collect();
        let mut o = Map::new();
        o.insert("entries".into(), Value::from(names));
        o.insert("dirs".into(), Value::from(dirs));
        Ok(Value::Object(o))
    }
}

/// A registry holding the whole catalog with the real tools wired in.
pub fn builtin(roots: &[PathBuf]) -> Result<Registry, JarvisError> {
    let mut r = Registry::new(roots)?;
    for m in crate::catalog::builtin_catalog() {
        let exec: Option<Arc<dyn Executor>> = match m.id.as_str() {
            "fs.list" => Some(Arc::new(FsList)),
            "fs.read" => Some(Arc::new(crate::files::FsRead)),
            "fs.search" => Some(Arc::new(crate::files::FsSearch)),
            _ => None,
        };
        r.register(m, exec)?;
    }
    Ok(r)
}
