//! Local model lifecycle (REQ-AI-GATEWAY-004): load on demand, pick the quantization from a measured
//! table and the memory actually available, unload idle models, and never start a second load while
//! the OS reports memory pressure. Embeddings carry a version stamp. The runtime is a trait: tests
//! use [`FakeRuntime`]; MLX or llama.cpp adapters plug in behind it once the owner approves a model
//! and its download (decision D1).

use crate::adapter::{
    Adapter, AdapterError, Cancel, Capability, ChunkStream, ErrKind, HealthState,
};
use crate::gateway::Clock;
use crate::types::{Chunk, Estimate, GenRequest, Usage};
use jarvis_host::{Pressure, Probe};
use serde::Deserialize;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Quant {
    pub name: String,
    /// Resident memory when loaded.
    pub mem_mib: u64,
    /// Quality on the benchmark suite, 0..=1 (1 = the unquantized reference).
    pub quality: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ModelSpec {
    pub id: String,
    pub dim: usize,
    pub quants: Vec<Quant>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LocalPolicy {
    /// An unused model is unloaded after this long.
    pub idle_ttl_ms: u64,
    /// Models resident at once.
    pub max_loaded: usize,
    /// Memory the loaded models may occupy together.
    pub memory_budget_mib: u64,
    /// Never start a load when less than this share of memory is available.
    pub min_available_percent: u8,
    pub swap_limit_mib: u64,
    /// Quantizations below this quality are never chosen.
    pub min_quality: f64,
    /// Physical memory, used to turn "available percent" into MiB.
    pub total_mem_mib: u64,
}

impl Default for LocalPolicy {
    fn default() -> Self {
        Self {
            idle_ttl_ms: 300_000,
            max_loaded: 1,
            memory_budget_mib: 6_144,
            min_available_percent: 15,
            swap_limit_mib: 1_024,
            min_quality: 0.90,
            total_mem_mib: jarvis_host::total_memory_bytes().map_or(16_384, |b| b / 1_048_576),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    UnknownModel,
    /// The OS reports memory pressure, swap use or too little free memory: no new load.
    Pressure(String),
    /// Every slot or all of the budget is in use by models that are being used.
    NoRoom(String),
    /// No quantization fits in the memory that is free with an acceptable quality.
    NoQuantization,
    Runtime(String),
}

impl LoadError {
    fn adapter(&self) -> AdapterError {
        let kind = match self {
            Self::Runtime(_) => ErrKind::Server,
            Self::UnknownModel => ErrKind::Unsupported,
            _ => ErrKind::Resource,
        };
        AdapterError::new(kind, &format!("local model not loaded: {self:?}"))
    }
}

pub trait LocalRuntime: Send + Sync {
    fn name(&self) -> &str;
    fn load(&self, model: &ModelSpec, quant: &Quant) -> Result<u64, String>;
    fn unload(&self, handle: u64);
    fn generate(
        &self,
        handle: u64,
        req: &GenRequest,
        cancel: &Cancel,
    ) -> Result<ChunkStream, AdapterError>;
    fn embed(&self, handle: u64, text: &str) -> Result<Vec<f32>, String>;
}

/// Best quality that fits in `free_mib` and meets `min_quality`; among equals the smaller one.
pub fn choose_quant(
    spec: &ModelSpec,
    free_mib: u64,
    min_quality: f64,
) -> Result<&Quant, LoadError> {
    spec.quants
        .iter()
        .filter(|q| q.mem_mib <= free_mib && q.quality >= min_quality)
        .max_by(|a, b| {
            a.quality
                .total_cmp(&b.quality)
                .then(b.mem_mib.cmp(&a.mem_mib))
        })
        .ok_or(LoadError::NoQuantization)
}

struct Loaded {
    id: String,
    quant: Quant,
    handle: u64,
    last_used_ms: u64,
    leases: usize,
}

pub struct ModelManager {
    runtime: Arc<dyn LocalRuntime>,
    probe: Arc<dyn Probe>,
    clock: Arc<dyn Clock>,
    policy: LocalPolicy,
    specs: Vec<ModelSpec>,
    loaded: Mutex<Vec<Loaded>>,
}

/// Keeps a model resident while a request uses it.
pub struct Lease {
    mgr: Arc<ModelManager>,
    pub model: String,
    pub quant: Quant,
    pub handle: u64,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let now = self.mgr.clock.now_ms();
        let mut l = self.mgr.loaded.lock().unwrap();
        if let Some(m) = l.iter_mut().find(|m| m.handle == self.handle) {
            m.leases = m.leases.saturating_sub(1);
            m.last_used_ms = now;
        }
    }
}

impl ModelManager {
    pub fn new(
        runtime: Arc<dyn LocalRuntime>,
        probe: Arc<dyn Probe>,
        clock: Arc<dyn Clock>,
        policy: LocalPolicy,
        specs: Vec<ModelSpec>,
    ) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            probe,
            clock,
            policy,
            specs,
            loaded: Mutex::new(vec![]),
        })
    }

    pub fn runtime(&self) -> &Arc<dyn LocalRuntime> {
        &self.runtime
    }

    pub fn loaded_models(&self) -> Vec<(String, String)> {
        let l = self.loaded.lock().unwrap();
        l.iter()
            .map(|m| (m.id.clone(), m.quant.name.clone()))
            .collect()
    }

    fn pressure_reason(&self) -> Option<String> {
        let s = self.probe.read();
        if s.pressure >= Pressure::Warn {
            return Some(format!("memory pressure {:?}", s.pressure));
        }
        if s.swap_used_mib > self.policy.swap_limit_mib {
            return Some(format!("swap {} MiB over the limit", s.swap_used_mib));
        }
        if s.mem_available_percent
            .is_some_and(|p| p < self.policy.min_available_percent)
        {
            return Some("too little available memory".into());
        }
        None
    }

    fn unload_at(&self, l: &mut Vec<Loaded>, i: usize) {
        let m = l.remove(i);
        self.runtime.unload(m.handle);
    }

    /// Use a model, loading it when it is not resident. A resident model keeps serving even under
    /// pressure; a new load is refused under pressure and never evicts a model that is in use.
    pub fn acquire(self: &Arc<Self>, model: &str) -> Result<Lease, LoadError> {
        let spec = self
            .specs
            .iter()
            .find(|s| s.id == model)
            .ok_or(LoadError::UnknownModel)?;
        let now = self.clock.now_ms();
        let mut l = self.loaded.lock().unwrap();
        if let Some(m) = l.iter_mut().find(|m| m.id == model) {
            m.leases += 1;
            m.last_used_ms = now;
            return Ok(Lease {
                mgr: self.clone(),
                model: m.id.clone(),
                quant: m.quant.clone(),
                handle: m.handle,
            });
        }
        if let Some(why) = self.pressure_reason() {
            return Err(LoadError::Pressure(why));
        }
        // Make room by unloading idle models, oldest first; models in use are never touched.
        while l.len() >= self.policy.max_loaded.max(1) {
            let idle = l
                .iter()
                .enumerate()
                .filter(|(_, m)| m.leases == 0)
                .min_by_key(|(_, m)| m.last_used_ms)
                .map(|(i, _)| i);
            match idle {
                Some(i) => self.unload_at(&mut l, i),
                None => return Err(LoadError::NoRoom("all slots are in use".into())),
            }
        }
        let used: u64 = l.iter().map(|m| m.quant.mem_mib).sum();
        let mut free = self.policy.memory_budget_mib.saturating_sub(used);
        if let Some(p) = self.probe.read().mem_available_percent {
            free = free.min(self.policy.total_mem_mib * u64::from(p) / 100);
        }
        let quant = choose_quant(spec, free, self.policy.min_quality)?.clone();
        let handle = self
            .runtime
            .load(spec, &quant)
            .map_err(LoadError::Runtime)?;
        l.push(Loaded {
            id: spec.id.clone(),
            quant: quant.clone(),
            handle,
            last_used_ms: now,
            leases: 1,
        });
        Ok(Lease {
            mgr: self.clone(),
            model: spec.id.clone(),
            quant,
            handle,
        })
    }

    /// Unload what is idle: after the idle time, or immediately while the OS is under pressure.
    /// Models in use are never unloaded. Returns the ids that were unloaded.
    pub fn sweep(&self) -> Vec<String> {
        let now = self.clock.now_ms();
        let pressured = self.probe.read().pressure >= Pressure::Warn;
        let mut l = self.loaded.lock().unwrap();
        let mut out = vec![];
        let mut i = 0;
        while i < l.len() {
            let m = &l[i];
            let idle = now.saturating_sub(m.last_used_ms) >= self.policy.idle_ttl_ms;
            if m.leases == 0 && (idle || pressured) {
                out.push(m.id.clone());
                self.unload_at(&mut l, i);
            } else {
                i += 1;
            }
        }
        out
    }
}

struct Leased {
    inner: ChunkStream,
    _lease: Lease,
}

impl Iterator for Leased {
    type Item = Result<Chunk, AdapterError>;
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next()
    }
}

/// A gateway adapter backed by a locally loaded model.
pub struct LocalAdapter {
    id: String,
    model: String,
    mgr: Arc<ModelManager>,
    cap: Capability,
}

impl LocalAdapter {
    pub fn new(id: &str, model: &str, mgr: Arc<ModelManager>, cap: Capability) -> Self {
        Self {
            id: id.into(),
            model: model.into(),
            mgr,
            cap,
        }
    }
}

impl Adapter for LocalAdapter {
    fn id(&self) -> &str {
        &self.id
    }

    fn discover(&self) -> Capability {
        self.cap.clone()
    }

    fn estimate(&self, req: &GenRequest) -> Estimate {
        Estimate {
            input_tokens: req.estimated_input_tokens(),
            max_output_tokens: u64::from(req.max_output_tokens),
            max_cost: None,
        }
    }

    fn generate(&self, req: &GenRequest, cancel: &Cancel) -> Result<ChunkStream, AdapterError> {
        if cancel.is_cancelled() {
            return Err(AdapterError::new(ErrKind::Cancelled, "cancelled"));
        }
        let lease = self.mgr.acquire(&self.model).map_err(|e| e.adapter())?;
        let inner = self.mgr.runtime.generate(lease.handle, req, cancel)?;
        Ok(Box::new(Leased {
            inner,
            _lease: lease,
        }))
    }

    fn health(&self) -> HealthState {
        let resident = self
            .mgr
            .loaded_models()
            .iter()
            .any(|(m, _)| *m == self.model);
        if !resident && self.mgr.pressure_reason().is_some() {
            HealthState::Degraded
        } else {
            HealthState::Healthy
        }
    }

    fn model(&self) -> String {
        self.model.clone()
    }
}

// ---- embeddings ----

#[derive(Clone, Debug, PartialEq)]
pub struct Embedding {
    pub vector: Vec<f32>,
    /// `runtime/model/quantization/dimension/format`: vectors with different stamps are not comparable.
    pub version: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct VersionMismatch {
    pub left: String,
    pub right: String,
}

impl Embedding {
    pub fn cosine(&self, other: &Self) -> Result<f32, VersionMismatch> {
        if self.version != other.version || self.vector.len() != other.vector.len() {
            return Err(VersionMismatch {
                left: self.version.clone(),
                right: other.version.clone(),
            });
        }
        let dot: f32 = self
            .vector
            .iter()
            .zip(&other.vector)
            .map(|(a, b)| a * b)
            .sum();
        let n = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let d = n(&self.vector) * n(&other.vector);
        Ok(if d == 0.0 { 0.0 } else { dot / d })
    }
}

pub struct Embedder {
    mgr: Arc<ModelManager>,
    model: String,
}

impl Embedder {
    pub fn new(mgr: Arc<ModelManager>, model: &str) -> Self {
        Self {
            mgr,
            model: model.into(),
        }
    }

    pub fn embed(&self, text: &str) -> Result<Embedding, LoadError> {
        let lease = self.mgr.acquire(&self.model)?;
        let vector = self
            .mgr
            .runtime
            .embed(lease.handle, text)
            .map_err(LoadError::Runtime)?;
        let dim = vector.len();
        Ok(Embedding {
            vector,
            version: format!(
                "{}/{}/{}/d{dim}/v1",
                self.mgr.runtime.name(),
                lease.model,
                lease.quant.name
            ),
        })
    }
}

// ---- configuration ----

#[derive(Deserialize)]
struct ModelsFile {
    policy: LocalPolicyFile,
    benchmark: Benchmark,
    models: Vec<ModelSpec>,
}

#[derive(Deserialize)]
struct Benchmark {
    /// Where the quality and memory numbers come from.
    source: String,
}

#[derive(Deserialize)]
struct LocalPolicyFile {
    idle_ttl_ms: u64,
    max_loaded: usize,
    memory_budget_mib: u64,
    min_available_percent: u8,
    swap_limit_mib: u64,
    min_quality: f64,
}

pub struct LocalConfig {
    pub policy: LocalPolicy,
    pub models: Vec<ModelSpec>,
    pub benchmark_source: String,
}

pub fn load_config(text: &str) -> Result<LocalConfig, String> {
    let f: ModelsFile = toml::from_str(text).map_err(|e| format!("invalid local models: {e}"))?;
    let p = &f.policy;
    if p.max_loaded == 0 || p.memory_budget_mib == 0 || p.idle_ttl_ms == 0 {
        return Err("max_loaded, memory_budget_mib and idle_ttl_ms must be positive".into());
    }
    if p.min_available_percent > 100 || !(0.0..=1.0).contains(&p.min_quality) {
        return Err("min_available_percent must be <= 100 and min_quality within 0..1".into());
    }
    if f.benchmark.source.trim().is_empty() {
        return Err("the benchmark source must be stated".into());
    }
    let mut ids = std::collections::BTreeSet::new();
    for m in &f.models {
        if !ids.insert(&m.id) || m.id.is_empty() || m.dim == 0 || m.quants.is_empty() {
            return Err(format!("model {:?} is invalid or duplicated", m.id));
        }
        for q in &m.quants {
            if q.mem_mib == 0 || !(0.0..=1.0).contains(&q.quality) || q.name.is_empty() {
                return Err(format!("quantization {:?} of {} is invalid", q.name, m.id));
            }
        }
    }
    Ok(LocalConfig {
        policy: LocalPolicy {
            idle_ttl_ms: p.idle_ttl_ms,
            max_loaded: p.max_loaded,
            memory_budget_mib: p.memory_budget_mib,
            min_available_percent: p.min_available_percent,
            swap_limit_mib: p.swap_limit_mib,
            min_quality: p.min_quality,
            ..LocalPolicy::default()
        },
        models: f.models,
        benchmark_source: f.benchmark.source,
    })
}

// ---- deterministic runtime for tests and development ----

/// No model, no weights: deterministic text and embeddings, with counters that tests inspect.
#[derive(Default)]
pub struct FakeRuntime {
    next: AtomicU64,
    pub loads: AtomicU32,
    pub unloads: AtomicU32,
    live: Mutex<Vec<(u64, String, String, usize)>>,
    pub fail_load: Mutex<bool>,
}

impl FakeRuntime {
    pub fn live(&self) -> Vec<(String, String)> {
        self.live
            .lock()
            .unwrap()
            .iter()
            .map(|(_, m, q, _)| (m.clone(), q.clone()))
            .collect()
    }
}

fn fnv(seed: &str, i: usize) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in seed.bytes().chain(i.to_le_bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl LocalRuntime for FakeRuntime {
    fn name(&self) -> &str {
        "fake"
    }

    fn load(&self, model: &ModelSpec, quant: &Quant) -> Result<u64, String> {
        if *self.fail_load.lock().unwrap() {
            return Err("runtime refused to load".into());
        }
        self.loads.fetch_add(1, Ordering::SeqCst);
        let h = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        self.live
            .lock()
            .unwrap()
            .push((h, model.id.clone(), quant.name.clone(), model.dim));
        Ok(h)
    }

    fn unload(&self, handle: u64) {
        self.unloads.fetch_add(1, Ordering::SeqCst);
        self.live
            .lock()
            .unwrap()
            .retain(|(h, _, _, _)| *h != handle);
    }

    fn generate(
        &self,
        handle: u64,
        req: &GenRequest,
        _cancel: &Cancel,
    ) -> Result<ChunkStream, AdapterError> {
        let live = self.live.lock().unwrap();
        let (_, model, quant, _) = live
            .iter()
            .find(|(h, _, _, _)| *h == handle)
            .ok_or_else(|| AdapterError::new(ErrKind::Server, "model is not loaded"))?;
        let reply = format!(
            "fake[{model}@{quant}]: {}",
            req.current().chars().take(60).collect::<String>()
        );
        let usage = Usage {
            input_tokens: req.estimated_input_tokens(),
            output_tokens: reply.len() as u64 / 4 + 1,
        };
        let parts: Vec<String> = reply.split_inclusive(' ').map(str::to_string).collect();
        let n = parts.len();
        Ok(Box::new(parts.into_iter().enumerate().map(
            move |(i, w)| {
                Ok(Chunk {
                    text: w,
                    usage: (i + 1 == n).then_some(usage),
                    finish: (i + 1 == n).then(|| "stop".to_string()),
                })
            },
        )))
    }

    fn embed(&self, handle: u64, text: &str) -> Result<Vec<f32>, String> {
        let live = self.live.lock().unwrap();
        let (_, model, quant, dim) = live
            .iter()
            .find(|(h, _, _, _)| *h == handle)
            .ok_or("model is not loaded")?;
        let seed = format!("{model}|{quant}|{text}");
        let mut v: Vec<f32> = (0..*dim)
            .map(|i| (fnv(&seed, i) % 2001) as f32 / 1000.0 - 1.0)
            .collect();
        let n = v
            .iter()
            .map(|x| x * x)
            .sum::<f32>()
            .sqrt()
            .max(f32::EPSILON);
        v.iter_mut().for_each(|x| *x /= n);
        Ok(v)
    }
}
