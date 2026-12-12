//! JARVIS core runtime (M1 slice S4): lifecycle, supervised worker, bounded admission control,
//! single authorization gate and the IPC command surface. Persistence and events come from
//! `jarvis-store`; transport from `jarvis-ipc`.

mod actor;
pub mod agent_loop;
pub mod agent_memory;
pub mod agent_pure;
pub mod agent_run;
pub mod agent_skills;
pub mod agents;
pub mod ai;
pub mod analytics;
pub mod api;
pub mod approvals;
pub mod attention;
pub mod audio;
pub mod capture;
pub mod control;
pub mod converse;
pub mod core_actions;
pub mod credentials;
pub mod devices;
pub mod dot;
mod effects;
pub mod enforce;
pub mod files;
pub mod github;
pub mod google;
pub mod knowledge;
pub mod learning;
pub mod lifecycle;
pub mod link;
pub mod models;
pub mod notice_policy;
pub mod notify;
pub mod outcomes;
pub mod policy;
pub mod polish;
pub mod proactive;
pub mod proc;
pub mod realtime;
pub mod recovery;
pub mod screen;
pub mod speech;
pub mod storage;
pub mod tools;
pub mod ui;
pub mod uia;
pub mod update;
pub mod voice;
pub mod wake;
pub mod web;
pub mod workflows;
pub mod workspace;

pub use actor::{Health, Priority, Task};
pub use lifecycle::State;

use actor::{Actor, Shared};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::log::RedactingLog;
use jarvis_privacy::{Class, Classifier};
use jarvis_store::{events::publish_in, Store};
use policy::Gate;
use recovery::{LocalNotifier, Notifier};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct CoreConfig {
    pub data_dir: PathBuf,
    pub worker_path: PathBuf,
    pub max_active: usize,
    pub max_queue: usize,
    pub backoff_base_ms: u64,
    pub backoff_cap_ms: u64,
    /// Consecutive short-lived worker failures tolerated before quarantine.
    pub max_consecutive_failures: u32,
    pub stable_after_ms: u64,
    pub hb_interval_ms: u64,
    pub hb_timeout_ms: u64,
    pub ready_timeout_ms: u64,
    /// Exact secrets (e.g. canaries) that must never be accepted, logged or sent to a cloud provider.
    pub registered_secrets: Vec<String>,
    /// Arguments passed to the worker executable (e.g. `-I -S worker.py` for the Python worker).
    pub worker_args: Vec<String>,
    /// Run the worker process under the OS sandbox with this profile.
    pub worker_sandbox: Option<WorkerSandbox>,
    /// Configuration demands a sandboxed worker: starting without a sandbox profile is refused.
    pub sandbox_required: bool,
    /// Supervisor-enforced limits (polled each heartbeat); `None` = unlimited.
    pub max_rss_mib: Option<u64>,
    pub max_cpu_seconds: Option<u64>,
    /// Deadline for tasks submitted without one (e.g. over IPC).
    pub default_deadline_ms: i64,
    /// Configuration permits autonomous work at all (`security.proactive_enabled`); the owner's
    /// runtime switch must also be on.
    pub proactive_allowed: bool,
    /// Source of host signals (real macOS readings by default; tests inject a fake).
    pub probe: Arc<dyn jarvis_host::Probe>,
    pub throttle: jarvis_host::Throttle,
    pub sample_interval_ms: u64,
    /// Wall clock for the notification policy (quiet hours); tests inject one.
    pub clock: notice_policy::SharedClock,
}

impl CoreConfig {
    pub fn new(data_dir: &Path, worker_path: &Path) -> Self {
        Self {
            data_dir: data_dir.into(),
            worker_path: worker_path.into(),
            max_active: 2,
            max_queue: 64,
            backoff_base_ms: 200,
            backoff_cap_ms: 5_000,
            max_consecutive_failures: 5,
            stable_after_ms: 10_000,
            hb_interval_ms: 500,
            hb_timeout_ms: 2_000,
            ready_timeout_ms: 5_000,
            registered_secrets: Vec::new(),
            worker_args: Vec::new(),
            worker_sandbox: None,
            sandbox_required: false,
            max_rss_mib: None,
            max_cpu_seconds: None,
            default_deadline_ms: 60_000,
            proactive_allowed: false,
            probe: Arc::new(jarvis_host::SystemProbe),
            throttle: jarvis_host::Throttle::default(),
            sample_interval_ms: 1_000,
            clock: notice_policy::system_clock(),
        }
    }

    /// Apply the validated main configuration: queue limits and the worker section (sandbox
    /// requirement, resource limits, default deadline).
    pub fn with_config(mut self, c: &jarvis_config::Config) -> Self {
        self.max_active = c.core.max_active_tasks as usize;
        self.max_queue = c.core.max_queue_depth as usize;
        self.sandbox_required = c.worker.sandbox;
        self.max_rss_mib = Some(c.worker.max_rss_mib);
        self.max_cpu_seconds = Some(c.worker.max_cpu_seconds);
        self.default_deadline_ms = i64::try_from(c.worker.default_deadline_ms).unwrap_or(i64::MAX);
        self.proactive_allowed = c.security.proactive_enabled;
        self
    }

    /// Apply a validated hardware profile: concurrency, throttling thresholds and sampling rate.
    pub fn with_profile(mut self, p: &jarvis_config::Profile) -> Self {
        self.max_active = p.resources.max_active_tasks as usize;
        self.sample_interval_ms = p.throttle.sample_interval_ms;
        self.throttle = jarvis_host::Throttle {
            swap_limit_mib: p.throttle.swap_limit_mib,
            low_battery_percent: p.throttle.low_battery_percent,
            hysteresis_samples: p.throttle.hysteresis_samples,
            pause_on_pressure: p.background.pause_on_high_memory_pressure,
            pause_on_thermal: p.background.pause_on_serious_thermal_state,
        };
        self
    }

    /// Take concurrency and queue limits from the validated shipped configuration.
    pub fn with_limits(mut self, cfg: &jarvis_config::Config) -> Self {
        self.max_active = cfg.core.max_active_tasks as usize;
        self.max_queue = cfg.core.max_queue_depth as usize;
        self.proactive_allowed = cfg.security.proactive_enabled;
        self
    }
}

/// Where and how the worker process is confined.
#[derive(Debug, Clone)]
pub struct WorkerSandbox {
    pub sandbox: Arc<jarvis_security::sandbox::Sandbox>,
    /// Read-only paths the worker needs (interpreter, its libraries, its code).
    pub read_only: Vec<PathBuf>,
    /// Further executables the worker may start (e.g. a framework interpreter's re-exec binary).
    pub extra_exec: Vec<PathBuf>,
    /// The worker's working directory and the only place it may write.
    pub scratch: PathBuf,
}

pub struct Core {
    shared: Arc<Shared>,
    store: Arc<Store>,
    data_dir: PathBuf,
    session_id: String,
    default_deadline_ms: i64,
    proactive_allowed: bool,
    tx: mpsc::Sender<Task>,
    tx_bg: mpsc::Sender<Task>,
    cancel: CancellationToken,
    resume: Arc<tokio::sync::Notify>,
    classifier: Arc<Classifier>,
    gate: Gate,
    notifier: Arc<dyn Notifier>,
    log: Arc<RedactingLog>,
    handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    rt: Mutex<Option<tokio::runtime::Runtime>>,
    captures: capture::LiveMap,
    voice_key: Mutex<Option<Arc<dyn voice::VoiceKey>>>,
    consents: Mutex<std::collections::HashMap<String, (String, i64)>>,
    captions: Mutex<converse::Captions>,
    speaking: std::sync::atomic::AtomicBool,
    thinking: std::sync::atomic::AtomicUsize,
    agent_run: Mutex<Option<agent_run::Session>>,
    responder: Mutex<Arc<dyn converse::Responder>>,
    speaker: Mutex<Option<Arc<dyn converse::Say>>>,
    cloud: Mutex<Option<Arc<ai::CloudAi>>>,
    models: Mutex<Option<Arc<models::Models>>>,
    knowledge_roots: Mutex<Option<Vec<std::path::PathBuf>>>,
    tools: Mutex<Option<Arc<tools::Tools>>>,
    tool_cfg: Mutex<Vec<std::path::PathBuf>>,
    credentials: Mutex<Option<Arc<dyn jarvis_privacy::keystore::KeyStore>>>,
    github: Mutex<Option<Arc<github::Github>>>,
    web: Mutex<Option<Arc<web::WebNet>>>,
    /// The last weather line read for the live facts: when, for which rounded place, and the text (empty = a miss).
    realtime_cache: Mutex<Option<(i64, String, String)>>,
    ui: Mutex<Option<Arc<dyn jarvis_tools::ui::Ui>>>,
    /// When the last action on a window ran: actions are at least 300 ms apart (ADR-039).
    ui_last: Mutex<Option<std::time::Instant>>,
    /// How long an action waits for the owner to stop using the keyboard and mouse (30 s).
    ui_owner_wait: Mutex<std::time::Duration>,
    google: Mutex<Option<Arc<google::Google>>>,
}

pub struct IpcService {
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    http: Option<std::net::SocketAddr>,
}

impl IpcService {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the loopback HTTP API listens, if it was started.
    pub fn http_addr(&self) -> Option<std::net::SocketAddr> {
        self.http
    }

    /// Stop accepting: set the flag and poke the accept loop once.
    pub fn stop(&self, actor: &str) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = jarvis_ipc::Client::connect(&self.dir, actor);
    }
}

impl Core {
    pub fn start(cfg: CoreConfig, gate: Gate) -> Result<Arc<Self>, JarvisError> {
        Self::start_with(cfg, gate, Arc::new(LocalNotifier))
    }

    /// Start with an explicit owner notifier. Startup reconciles interrupted tasks before any
    /// dispatch: ambiguous ones are parked for the owner, the rest are replayed.
    pub fn start_with(
        cfg: CoreConfig,
        gate: Gate,
        notifier: Arc<dyn Notifier>,
    ) -> Result<Arc<Self>, JarvisError> {
        if cfg.max_active == 0 || cfg.max_queue == 0 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "max_active and max_queue must be positive",
            ));
        }
        if cfg.sandbox_required && cfg.worker_sandbox.is_none() {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "configuration requires a sandboxed worker but no sandbox profile was supplied",
            ));
        }
        jarvis_ipc::private_fs::create_dir_all(&cfg.data_dir)
            .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "cannot create data dir"))?;
        let mut classifier = Classifier::default();
        for s in &cfg.registered_secrets {
            classifier.register_canary(s);
        }
        let classifier = Arc::new(classifier);
        let log = Arc::new(
            RedactingLog::open(&cfg.data_dir.join("core.log"), classifier.clone()).map_err(
                |_| JarvisError::new(ErrorCode::InvalidArgument, "cannot open core log"),
            )?,
        );
        log.log("info", "core starting");
        let store = Arc::new(Store::open(&cfg.data_dir.join("jarvis.db"))?);
        // Everything that reaches the owner goes through the notice policy (quiet hours, grouping).
        let notifier: Arc<dyn Notifier> = Arc::new(notice_policy::NoticePolicy::new(
            notifier,
            store.clone(),
            cfg.clock.0.clone(),
        ));
        let session_id = store.create_session("core")?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|_| JarvisError::new(ErrorCode::ResourceExhausted, "cannot start runtime"))?;
        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel(cfg.max_queue);
        let (tx_bg, rx_bg) = mpsc::channel(cfg.max_queue);
        let cancel = CancellationToken::new();
        let ready_wait = Duration::from_millis(cfg.ready_timeout_ms + 1_000);
        let default_deadline_ms = cfg.default_deadline_ms;
        let proactive_allowed = cfg.proactive_allowed;
        if !proactive_allowed {
            // Configuration forbids autonomous work: whatever an earlier run left switched on is off.
            store.write(|tx| {
                tx.execute(
                    "UPDATE proactive_policy SET enabled=0 WHERE id=1 AND enabled=1",
                    [],
                )
            })?;
        }
        let (recovered, _report) = recovery::reconcile(&store)?;
        let resume = Arc::new(tokio::sync::Notify::new());
        let (probe, throttle) = (cfg.probe.clone(), cfg.throttle.clone());
        let data_dir = cfg.data_dir.clone();
        let actor = Actor {
            cfg: Arc::new(cfg),
            shared: shared.clone(),
            store: store.clone(),
            gate: gate.clone(),
            notifier: notifier.clone(),
            resume: resume.clone(),
            recovered,
            log: log.clone(),
            probe,
            throttle,
            screen: (*classifier).clone(),
        };
        let handle = rt.spawn(actor.run(rx, rx_bg, cancel.clone()));
        let core = Arc::new(Self {
            shared,
            store,
            data_dir,
            session_id,
            default_deadline_ms,
            proactive_allowed,
            tx,
            tx_bg,
            cancel,
            resume,
            classifier,
            gate,
            notifier,
            log,
            handle: Mutex::new(Some(handle)),
            rt: Mutex::new(Some(rt)),
            captures: Mutex::new(std::collections::HashMap::new()),
            voice_key: Mutex::new(None),
            consents: Mutex::new(std::collections::HashMap::new()),
            captions: Mutex::new(converse::Captions::default()),
            speaking: std::sync::atomic::AtomicBool::new(false),
            thinking: std::sync::atomic::AtomicUsize::new(0),
            agent_run: Mutex::new(None),
            responder: Mutex::new(Arc::new(converse::NoModel)),
            speaker: Mutex::new(None),
            cloud: Mutex::new(None),
            models: Mutex::new(None),
            knowledge_roots: Mutex::new(None),
            tools: Mutex::new(None),
            tool_cfg: Mutex::new(Vec::new()),
            credentials: Mutex::new(None),
            github: Mutex::new(None),
            web: Mutex::new(None),
            realtime_cache: Mutex::new(None),
            ui: Mutex::new(None),
            ui_last: Mutex::new(None),
            ui_owner_wait: Mutex::new(std::time::Duration::from_secs(30)),
            google: Mutex::new(None),
        });
        core.close_stale_captures()?;
        core.apply_retention(jarvis_contracts::now_unix_ms())?;
        let t0 = Instant::now();
        while core.state() == State::Starting {
            if t0.elapsed() > ready_wait {
                let _ = core.shared.lifecycle.set(State::Degraded);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(core)
    }

    pub fn state(&self) -> State {
        self.shared.lifecycle.get()
    }

    pub fn health(&self) -> Health {
        self.shared.health()
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Admission-controlled submit. `RESOURCE_EXHAUSTED` when the bounded queue is full;
    /// `CAPABILITY_UNAVAILABLE` when the core cannot run work (starting, stopping, quarantined).
    /// Repeating the same `idempotency_key` returns the original task id without re-running it.
    pub fn submit(
        &self,
        payload: &str,
        idempotency_key: &str,
        deadline_ms: i64,
    ) -> Result<String, JarvisError> {
        self.submit_with(payload, idempotency_key, deadline_ms, Priority::Interactive)
    }

    /// Background work yields to interactive work and is the first thing paused under pressure.
    pub fn submit_background(
        &self,
        payload: &str,
        idempotency_key: &str,
        deadline_ms: i64,
    ) -> Result<String, JarvisError> {
        self.submit_with(payload, idempotency_key, deadline_ms, Priority::Background)
    }

    pub fn submit_with(
        &self,
        payload: &str,
        idempotency_key: &str,
        deadline_ms: i64,
        priority: Priority,
    ) -> Result<String, JarvisError> {
        self.submit_origin(payload, idempotency_key, deadline_ms, priority, "owner")
    }

    /// Work the system starts on its own (schedules, events). Refused while the proactive policy is
    /// off; always background priority, so it yields to the owner's work.
    pub fn submit_autonomous(
        &self,
        payload: &str,
        idempotency_key: &str,
        deadline_ms: i64,
    ) -> Result<String, JarvisError> {
        self.submit_origin(
            payload,
            idempotency_key,
            deadline_ms,
            Priority::Background,
            "autonomous",
        )
    }

    /// Owner action: stop a task. A task that has not started never will; a running one is told to
    /// stop (`CANCEL`) at the next heartbeat; approvals still waiting for it are withdrawn. A task that
    /// already finished or is unknown cannot be cancelled.
    pub fn cancel_task(&self, id: &str) -> Result<String, JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        let state = self.store.write(|tx| {
            let n = tx.execute(
                "UPDATE tasks SET state='CANCELLED', revision=revision+1 WHERE id=?1 AND state='QUEUED'",
                [id],
            )?;
            if n == 1 {
                publish_in(tx, id, "task.cancelled", b"")?;
                recovery::checkpoint(tx, id, "cancelled by the owner")?;
                return Ok(Some("CANCELLED"));
            }
            let m = tx.execute(
                &format!("UPDATE tasks SET state='CANCEL_REQUESTED', revision=revision+1 WHERE id=?1 AND state IN ({})", recovery::LIVE_STATES),
                [id],
            )?;
            if m == 1 {
                publish_in(tx, id, "task.cancel_requested", b"")?;
                return Ok(Some("CANCEL_REQUESTED"));
            }
            Ok(None)
        })?;
        let Some(state) = state else {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "the task is unknown or has already finished",
            ));
        };
        let _ = jarvis_security::approval::Approvals(&self.store).deny_for_task(id, now);
        self.log.log("info", &format!("task {id} cancel: {state}"));
        Ok(state.into())
    }

    /// Owner action: pause a running task. The worker is asked to hold it; a worker that does not
    /// support pausing leaves the task running after five seconds (`task.pause_unsupported`). Time spent
    /// paused still counts against the task's deadline.
    pub fn pause_task(&self, id: &str) -> Result<(), JarvisError> {
        let n = self.store.write(|tx| {
            let n = tx.execute("UPDATE tasks SET state='PAUSE_REQUESTED', revision=revision+1 WHERE id=?1 AND state='RUNNING'", [id])?;
            if n == 1 {
                publish_in(tx, id, "task.pause_requested", b"")?;
            }
            Ok(n)
        })?;
        if n == 0 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "only a running task can be paused",
            ));
        }
        Ok(())
    }

    /// Owner action: let a paused (or pausing) task continue.
    pub fn resume_task(&self, id: &str) -> Result<(), JarvisError> {
        let n = self.store.write(|tx| {
            // Asked to pause but the worker was not told yet: just undo the request.
            let a = tx.execute("UPDATE tasks SET state='RUNNING', revision=revision+1 WHERE id=?1 AND state='PAUSE_REQUESTED'", [id])?;
            let b = tx.execute("UPDATE tasks SET state='RESUME_REQUESTED', revision=revision+1 WHERE id=?1 AND state IN ('PAUSING','PAUSED')", [id])?;
            if a + b == 1 {
                publish_in(tx, id, "task.resume_requested", b"")?;
            }
            Ok(a + b)
        })?;
        if n == 0 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "the task is not paused",
            ));
        }
        Ok(())
    }

    /// Whether text contains secret material, including the secrets registered with this core.
    /// The classifier that decides what counts as sensitive text.
    pub fn classifier(&self) -> &Classifier {
        &self.classifier
    }

    pub fn is_restricted(&self, text: &str) -> bool {
        self.classifier.classify(text) == Class::Restricted
    }

    /// Whether autonomous work may start now (configuration allows it and the owner switched it on).
    pub fn proactive_enabled(&self) -> bool {
        self.store
            .read(|c| {
                c.query_row("SELECT enabled FROM proactive_policy WHERE id=1", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .is_ok_and(|e| e == 1)
            && self.proactive_allowed
    }

    /// Owner action. Turning it off also cancels autonomous work that has not started. Turning it on
    /// is refused when configuration forbids proactivity (`security.proactive_enabled = false`).
    pub fn set_proactive(&self, enabled: bool) -> Result<(), JarvisError> {
        if enabled && !self.proactive_allowed {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "proactivity is disabled by configuration",
            ));
        }
        self.store.write(|tx| {
            tx.execute(
                "UPDATE proactive_policy SET enabled=?1, changed_at=?2 WHERE id=1",
                (i64::from(enabled), jarvis_contracts::now_unix_ms()),
            )?;
            if !enabled {
                tx.execute(
                    "UPDATE tasks SET state='CANCELLED', revision=revision+1 WHERE origin='autonomous' AND state='QUEUED'",
                    [],
                )?;
            }
            Ok(())
        })?;
        self.log
            .log("info", &format!("proactive policy set to {enabled}"));
        Ok(())
    }

    fn submit_origin(
        &self,
        payload: &str,
        idempotency_key: &str,
        deadline_ms: i64,
        priority: Priority,
        origin: &str,
    ) -> Result<String, JarvisError> {
        self.admit()?;
        if payload.len() > 4096 || payload.chars().any(char::is_control) {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "payload must be <= 4096 bytes without control characters",
            ));
        }
        if self.classifier.classify(payload) == Class::Restricted {
            // Secrets must not enter tasks, events, the database or logs: keep them in the keychain.
            self.log
                .log("warn", "submit rejected: payload contains restricted data");
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "payload appears to contain secret material; store secrets in the keychain, not in tasks",
            ));
        }
        if idempotency_key.is_empty() {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "idempotency_key is required",
            ));
        }
        match self.state() {
            State::Ready | State::Degraded if !self.health().quarantined => {}
            _ => {
                return Err(JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    "core is not accepting work",
                ))
            }
        }
        // Reserve queue capacity first so overload is rejected before any state is written.
        let queue = match priority {
            Priority::Interactive => &self.tx,
            Priority::Background => &self.tx_bg,
        };
        let permit = queue.try_reserve().map_err(|_| {
            JarvisError::new(
                ErrorCode::ResourceExhausted,
                "task queue is full; retry later",
            )
        })?;
        let session = &self.session_id;
        let allowed = self.proactive_allowed;
        let (id, fresh) = self.store.write(|tx| {
            if origin == "autonomous" {
                let on: i64 = tx.query_row("SELECT enabled FROM proactive_policy WHERE id=1", [], |r| r.get(0))?;
                if on != 1 || !allowed {
                    return Ok((String::new(), false));
                }
            }
            let existing: Option<String> = tx
                .query_row("SELECT id FROM tasks WHERE session_id=?1 AND idempotency_key=?2", (session, idempotency_key), |r| r.get(0))
                .ok();
            if let Some(id) = existing {
                return Ok((id, false));
            }
            let id = jarvis_contracts::new_uuid();
            tx.execute(
                "INSERT INTO tasks(id, session_id, state, revision, deadline, idempotency_key, priority, origin) VALUES (?1, ?2, 'QUEUED', 1, ?3, ?4, ?5, ?6)",
                (&id, session, jarvis_contracts::now_unix_ms() + deadline_ms, idempotency_key, priority.as_str(), origin),
            )?;
            publish_in(tx, &id, "task.queued", payload.as_bytes())?;
            recovery::checkpoint(tx, &id, "queued")?;
            Ok((id, true))
        })?;
        if id.is_empty() {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "autonomous work is not permitted: the proactive policy is off",
            ));
        }
        if fresh {
            self.log.log("info", &format!("task queued id={id}"));
            permit.send(Task {
                id: id.clone(),
                payload: payload.into(),
                priority,
                deadline_ms: jarvis_contracts::now_unix_ms().saturating_add(deadline_ms),
            });
        }
        Ok(id)
    }

    pub fn task_state(&self, id: &str) -> Result<String, JarvisError> {
        self.store
            .read(|c| c.query_row("SELECT state FROM tasks WHERE id=?1", [id], |r| r.get(0)))
            .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "unknown task"))
    }

    /// Number of `task.done` events recorded for a task (the observable side effect).
    pub fn done_events(&self, id: &str) -> i64 {
        self.store
            .read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM events WHERE aggregate_id=?1 AND kind='task.done'",
                    [id],
                    |r| r.get(0),
                )
            })
            .unwrap_or(-1)
    }

    pub fn done_result(&self, id: &str) -> Option<String> {
        self.store
            .read(|c| {
                c.query_row(
                    "SELECT payload FROM events WHERE aggregate_id=?1 AND kind='task.done'",
                    [id],
                    |r| r.get::<_, Vec<u8>>(0),
                )
            })
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// Owner action: leave safe mode, restart the worker and resume suspended tasks.
    pub fn resume(&self) {
        self.resume.notify_one();
    }

    pub fn open_reconciliations(&self) -> Result<Vec<recovery::Reconciliation>, JarvisError> {
        recovery::open_reconciliations(&self.store)
    }

    /// Owner decision for an ambiguous task; tasks that should run again are re-queued.
    pub fn resolve_reconciliation(
        &self,
        id: &str,
        how: recovery::Resolution,
    ) -> Result<(), JarvisError> {
        let permit = self.tx.try_reserve().map_err(|_| {
            JarvisError::new(
                ErrorCode::ResourceExhausted,
                "task queue is full; retry later",
            )
        })?;
        if let Some(task) = recovery::resolve(&self.store, id, how)? {
            permit.send(task);
        }
        Ok(())
    }

    pub fn checkpoints(&self, task_id: &str) -> Vec<String> {
        self.store
            .read(|c| {
                c.prepare("SELECT label FROM checkpoints WHERE task_id=?1 ORDER BY id")?
                    .query_map([task_id], |r| r.get(0))?
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn incidents(&self) -> Vec<(String, String, String)> {
        self.store
            .read(|c| {
                c.prepare("SELECT id, kind, detail FROM incidents ORDER BY created_at, id")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Serve the command surface on the authenticated local socket (blocking thread).
    pub fn serve_ipc(self: &Arc<Self>, dir: &Path, actor: &str) -> std::io::Result<IpcService> {
        self.serve_ipc_with(dir, actor, None)
    }

    /// Serve the command surface on the authenticated socket and, only when `http_port` is given,
    /// also on a loopback-only HTTP listener (`Some(0)` picks a free port). The HTTP API is off
    /// unless the owner asks for it here.
    pub fn serve_ipc_with(
        self: &Arc<Self>,
        dir: &Path,
        actor: &str,
        http_port: Option<u16>,
    ) -> std::io::Result<IpcService> {
        let server = jarvis_ipc::Server::bind(dir, actor)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (core, core_streams) = (self.clone(), self.clone());
        let handler: Arc<jarvis_ipc::Handler> = Arc::new(move |r: &jarvis_ipc::Request| {
            let effectful = !(r.method.starts_with("get") || r.method == "ping");
            if r.method == "credential.set" {
                // The idempotency record keeps a hash of the request: hash the slot, never the key.
                let mut safe = r.clone();
                safe.payload = serde_json::from_slice::<serde_json::Value>(&r.payload)
                    .ok()
                    .and_then(|v| {
                        v.get("id")
                            .and_then(|i| i.as_str())
                            .map(|i| serde_json::json!({"id": i}).to_string().into_bytes())
                    })
                    .unwrap_or_default();
                api::once(&core, &safe, || dispatch(&core, r))
            } else if effectful {
                // Repeats of the same request (a UI retrying after a lost answer or a restart)
                // return the first answer instead of running again.
                api::once(&core, r, || dispatch(&core, r))
            } else {
                dispatch(&core, r)
            }
        });
        let streams: Arc<jarvis_ipc::StreamHandler> =
            Arc::new(move |r, emit, stop| api::stream_events(&core_streams, r, emit, stop));
        let http = match http_port {
            Some(port) => {
                // Scripts need the token as text: a second 0600 file next to the binary one.
                let _ = std::fs::remove_file(dir.join("http-token"));
                jarvis_ipc::private_fs::write_new(
                    &dir.join("http-token"),
                    jarvis_ipc::http::hex(server.token()).as_bytes(),
                )?;
                Some(jarvis_ipc::http::serve(
                    jarvis_ipc::http::HttpConfig {
                        port,
                        token_hex: jarvis_ipc::http::hex(server.token()),
                        actor: actor.into(),
                    },
                    handler.clone(),
                    Some(streams.clone()),
                    stop.clone(),
                )?)
            }
            None => None,
        };
        let st = stop.clone();
        std::thread::spawn(move || server.serve_streams(handler, Some(streams), st));
        Ok(IpcService {
            dir: dir.into(),
            stop,
            http,
        })
    }

    /// STOPPING -> stop the supervisor and worker -> STOPPED. Idempotent.
    pub fn shutdown(&self) {
        self.clear_voice_key();
        self.clear_speaker();
        let _ = self.shared.lifecycle.set(State::Stopping);
        self.cancel.cancel();
        let rt = self
            .rt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let (Some(rt), Some(h)) = (rt, handle) {
            let _ = rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), h).await });
            rt.shutdown_timeout(Duration::from_secs(2));
        }
        let _ = self.shared.lifecycle.set(State::Stopped);
        self.log.log("info", "core stopped");
    }
}

fn approvals_json(core: &Core) -> Result<serde_json::Value, JarvisError> {
    let list: Vec<serde_json::Value> = core
        .pending_approvals()?
        .into_iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id, "tool": p.tool, "target": p.target, "params": p.params,
                "risk": p.risk, "summary": p.summary, "actor": p.actor, "task_id": p.task_id,
                "action_hash": p.action_hash, "created_at": p.created_at, "expires_at": p.expires_at,
            })
        })
        .collect();
    Ok(serde_json::Value::Array(list))
}

fn json_of(t: &str) -> Result<serde_json::Value, JarvisError> {
    serde_json::from_str(t)
        .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "payload must be JSON"))
}

fn str_of<'a>(v: &'a serde_json::Value, k: &str) -> Result<&'a str, JarvisError> {
    v.get(k)
        .and_then(|x| x.as_str())
        .ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, format!("`{k}` is required")))
}

/// The command surface behind the authenticated socket.
fn dispatch(core: &Arc<Core>, r: &jarvis_ipc::Request) -> Result<Vec<u8>, JarvisError> {
    let text = || {
        String::from_utf8(r.payload.clone())
            .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "payload must be UTF-8"))
    };
    match r.method.as_str() {
        "ping" => Ok(b"pong".to_vec()),
        "get.health" => {
            let h = core.health();
            Ok(format!(
                "state={} pid={:?} restarts={} inflight={} quarantined={}",
                core.state().as_str(),
                h.worker_pid,
                h.restarts,
                h.inflight,
                h.quarantined
            )
            .into_bytes())
        }
        "task.submit" => Ok(core
            .submit(&text()?, &r.idempotency_key, core.default_deadline_ms)?
            .into_bytes()),
        "task.submit.background" => Ok(core
            .submit_background(&text()?, &r.idempotency_key, core.default_deadline_ms)?
            .into_bytes()),
        "get.task" => Ok(core.task_state(&text()?)?.into_bytes()),
        "get.snapshot" => Ok(api::snapshot(core)?.into_bytes()),
        "get.host" => Ok(api::host(core).to_string().into_bytes()),
        "get.approvals" => {
            let list = approvals_json(core)?;
            Ok(list.to_string().into_bytes())
        }
        // Owner action: `grant <id>` or `deny <id>`.
        "approval.decide" => {
            let t = text()?;
            let (verb, id) = t.split_once(' ').unwrap_or(("", ""));
            let grant = match verb {
                "grant" => true,
                "deny" => false,
                _ => {
                    return Err(JarvisError::new(
                        ErrorCode::InvalidArgument,
                        "expected `grant <id>` or `deny <id>`",
                    ))
                }
            };
            let out = core.decide_approval(id.trim(), grant)?;
            Ok(format!("{out:?}").into_bytes())
        }
        "task.cancel" => Ok(core.cancel_task(text()?.trim())?.into_bytes()),
        "get.projects" => Ok(core.list_projects()?.to_string().into_bytes()),
        "get.project" => Ok(core.project_view(text()?.trim())?.to_string().into_bytes()),
        "get.artifact" => Ok(core
            .artifact_content(text()?.trim())?
            .to_string()
            .into_bytes()),
        "workspace.project.create" => {
            let v = json_of(&text()?)?;
            Ok(core.create_project(str_of(&v, "name")?)?.into_bytes())
        }
        "workspace.message.add" => {
            let v = json_of(&text()?)?;
            let conv = v.get("conversation").and_then(|c| c.as_str());
            Ok(core
                .add_message(
                    str_of(&v, "project")?,
                    conv,
                    str_of(&v, "role")?,
                    str_of(&v, "format")?,
                    str_of(&v, "body")?,
                )?
                .to_string()
                .into_bytes())
        }
        "workspace.artifact.add" => {
            let v = json_of(&text()?)?;
            let bytes = if let Some(b) = v.get("content_b64").and_then(|b| b.as_str()) {
                workspace::b64_decode(b).ok_or_else(|| {
                    JarvisError::new(ErrorCode::InvalidArgument, "content_b64 is not base64")
                })?
            } else {
                str_of(&v, "content")?.as_bytes().to_vec()
            };
            Ok(core
                .add_artifact(
                    str_of(&v, "project")?,
                    str_of(&v, "name")?,
                    str_of(&v, "media_type")?,
                    &bytes,
                )?
                .into_bytes())
        }
        "workspace.task.link" => {
            let v = json_of(&text()?)?;
            core.link_task(
                str_of(&v, "project")?,
                str_of(&v, "task")?,
                str_of(&v, "title")?,
            )?;
            Ok(b"linked".to_vec())
        }
        "task.pause" => {
            core.pause_task(text()?.trim())?;
            Ok(b"PAUSE_REQUESTED".to_vec())
        }
        "task.resume" => {
            core.resume_task(text()?.trim())?;
            Ok(b"RESUMING".to_vec())
        }
        "get.permissions" => Ok(core.capture_state()?.to_string().into_bytes()),
        // Owner actions. Granting is never reachable from the UI shell's command list.
        "permission.set" => {
            let v = json_of(&text()?)?;
            core.set_permission(
                str_of(&v, "kind")?,
                v.get("scope").and_then(|x| x.as_str()).unwrap_or("*"),
                str_of(&v, "action")?,
                v.get("ttl_s")
                    .and_then(|x| x.as_i64())
                    .map(|s| s.saturating_mul(1000)),
            )?;
            Ok(core.capture_state()?.to_string().into_bytes())
        }
        "capture.stop" => {
            core.stop_capture(text()?.trim())?;
            Ok(b"STOPPING".to_vec())
        }
        "get.retention" => Ok(core.retention()?.to_string().into_bytes()),
        "set.retention" => {
            let v = json_of(&text()?)?;
            core.set_retention(str_of(&v, "class")?, v.get("days").and_then(|x| x.as_i64()))?;
            Ok(core.retention()?.to_string().into_bytes())
        }
        "data.export" => {
            let dir = core
                .store()
                .path()
                .parent()
                .map(|d| d.join("exports"))
                .ok_or_else(|| {
                    JarvisError::new(ErrorCode::CapabilityUnavailable, "no data directory")
                })?;
            Ok(core.export_to(&dir)?.display().to_string().into_bytes())
        }
        "data.delete" => Ok(core.delete_my_data(&text()?)?.to_string().into_bytes()),
        "get.audio" => Ok(serde_json::json!({"keep_raw": core.audio_keep_raw(), "recordings": core.audio_recordings()?}).to_string().into_bytes()),
        // Owner action: raw audio is discarded unless this is on (and encryption at rest is active).
        "set.audio" => {
            let v = json_of(&text()?)?;
            let on = v.get("keep_raw").and_then(|x| x.as_bool()).ok_or_else(|| {
                JarvisError::new(ErrorCode::InvalidArgument, "keep_raw must be true or false")
            })?;
            core.set_audio_keep_raw(on)?;
            Ok(serde_json::json!({"keep_raw": core.audio_keep_raw()}).to_string().into_bytes())
        }
        "get.voice" => {
            let v = core.voice_settings();
            let (helper, listening) = wake::wake_state();
            Ok(serde_json::json!({"wake": v.wake_enabled, "sensitivity": v.sensitivity, "helper": helper, "listening": listening}).to_string().into_bytes())
        }
        // Owner action: the wake word is off by default; sensitivity is 1 to 10.
        "set.voice" => {
            let v = json_of(&text()?)?;
            core.set_voice_settings(
                v.get("wake").and_then(|x| x.as_bool()),
                v.get("sensitivity").and_then(|x| x.as_u64()).map(|x| x.min(255) as u8),
            )?;
            let v = core.voice_settings();
            Ok(serde_json::json!({"wake": v.wake_enabled, "sensitivity": v.sensitivity}).to_string().into_bytes())
        }
        "get.voices" => {
            let v: Vec<_> = speech::system_voices().into_iter().map(|(n, l)| serde_json::json!({"name": n, "lang": l})).collect();
            Ok(serde_json::json!({"voices": v}).to_string().into_bytes())
        }
        // The only speech change the UI shell may make: the voice and its speed. Pitch, expressivity and the
        // cloud fallback (which decides where text may be sent) stay owner actions that the shell cannot call.
        "voice.choose" => {
            let v = json_of(&text()?)?;
            core.set_speech_settings(
                v.get("voice").and_then(|x| x.as_str()),
                v.get("rate").and_then(|x| x.as_u64()).map(|x| x.min(100_000) as u32),
                None,
                None,
                None,
            )?;
            let v = core.speech_settings();
            Ok(serde_json::json!({"voice": v.params.voice, "rate": v.params.rate_wpm}).to_string().into_bytes())
        }
        // Owner action: speak a fixed sentence with the current voice.
        "speech.preview" => {
            core.preview_voice()?;
            Ok(b"{}".to_vec())
        }
        "get.speech" => {
            let v = core.speech_settings();
            Ok(serde_json::json!({"voice": v.params.voice, "rate": v.params.rate_wpm, "pitch": v.params.pitch, "expressivity": v.params.expressivity, "cloud_fallback": v.cloud_fallback}).to_string().into_bytes())
        }
        // Owner action: voice, rate (80-400), pitch and expressivity (0-100), cloud fallback (off by default).
        "set.speech" => {
            let v = json_of(&text()?)?;
            core.set_speech_settings(
                v.get("voice").and_then(|x| x.as_str()),
                v.get("rate").and_then(|x| x.as_u64()).map(|x| x.min(100_000) as u32),
                v.get("pitch").and_then(|x| x.as_u64()).map(|x| x.min(255) as u8),
                v.get("expressivity").and_then(|x| x.as_u64()).map(|x| x.min(255) as u8),
                v.get("cloud_fallback").and_then(|x| x.as_bool()),
            )?;
            let v = core.speech_settings();
            Ok(serde_json::json!({"voice": v.params.voice, "rate": v.params.rate_wpm, "pitch": v.params.pitch, "expressivity": v.params.expressivity, "cloud_fallback": v.cloud_fallback}).to_string().into_bytes())
        }
        "get.notifications" => {
            let q = notice_policy::settings(core.store());
            Ok(serde_json::json!({"quiet": {"enabled": q.enabled, "start": notice_policy::format_time(q.start), "end": notice_policy::format_time(q.end)}}).to_string().into_bytes())
        }
        // Owner action: quiet hours, e.g. {"quiet": {"enabled": true, "start": "22:00", "end": "07:00"}}.
        "set.notifications" => {
            let v = json_of(&text()?)?;
            let q = v.get("quiet").ok_or_else(|| {
                JarvisError::new(ErrorCode::InvalidArgument, "expected a quiet object")
            })?;
            notice_policy::set_quiet(
                core.store(),
                q.get("enabled").and_then(|x| x.as_bool()),
                q.get("start").and_then(|x| x.as_str()),
                q.get("end").and_then(|x| x.as_str()),
            )?;
            let q = notice_policy::settings(core.store());
            Ok(serde_json::json!({"quiet": {"enabled": q.enabled, "start": notice_policy::format_time(q.start), "end": notice_policy::format_time(q.end)}}).to_string().into_bytes())
        }
        // The push-to-talk key (the desktop shell's global shortcut): down and up.
        "voice.press" => {
            core.voice_press()?;
            Ok(b"LISTENING".to_vec())
        }
        "voice.release" => {
            core.voice_release()?;
            Ok(b"RELEASED".to_vec())
        }
        "get.screen" => {
            let p = core.screen_policy();
            Ok(serde_json::json!({"images": p.images, "denied_apps": p.denied}).to_string().into_bytes())
        }
        // Owner actions: {"images": bool, "deny_add": "com.example.*", "deny_remove": "..."}.
        "set.screen" => {
            let v = json_of(&text()?)?;
            core.set_screen_settings(
                v.get("images").and_then(|x| x.as_bool()),
                v.get("deny_add").and_then(|x| x.as_str()),
                v.get("deny_remove").and_then(|x| x.as_str()),
            )?;
            let p = core.screen_policy();
            Ok(serde_json::json!({"images": p.images, "denied_apps": p.denied}).to_string().into_bytes())
        }
        // Owner action: consent for one screen capture session of one target; returns the ticket.
        "screen.consent" => Ok(core.screen_consent(text()?.trim())?.into_bytes()),
        "get.captions" => {
            let after = text()?.trim().parse::<u64>().unwrap_or(0);
            Ok(core.captions(after).to_string().into_bytes())
        }
        // Offline text correction; nothing is stored: {"text"} -> {"text", "changes": [{"from","to"}]}.
        "text.polish" => {
            let v = json_of(&text()?)?;
            let (fixed, changes) = polish::polish(str_of(&v, "text")?);
            let changes: Vec<_> = changes.iter().map(|c| serde_json::json!({"from": c.from, "to": c.to})).collect();
            Ok(serde_json::json!({"text": fixed, "changes": changes}).to_string().into_bytes())
        }
        // One turn of conversation: {"project", "conversation"?, "text", "speak"?}.
        "conversation.say" => {
            let v = json_of(&text()?)?;
            let out = core.converse(
                str_of(&v, "project")?,
                v.get("conversation").and_then(|c| c.as_str()),
                str_of(&v, "text")?,
                v.get("speak").and_then(|b| b.as_bool()).unwrap_or(false),
            )?;
            Ok(out.to_string().into_bytes())
        }
        "get.proactive" => Ok(core.proactive_enabled().to_string().into_bytes()),
        // Owner action: "on" or "off". Refused when configuration forbids proactivity.
        "set.proactive" => {
            let on = match text()?.as_str() {
                "on" => true,
                "off" => false,
                _ => {
                    return Err(JarvisError::new(
                        ErrorCode::InvalidArgument,
                        "expected on or off",
                    ))
                }
            };
            core.set_proactive(on)?;
            Ok(core.proactive_enabled().to_string().into_bytes())
        }
        "get.memory" => {
            let v = if r.payload.is_empty() { serde_json::json!({}) } else { json_of(&text()?)? };
            let limit = v.get("limit").and_then(|x| x.as_u64()).map_or(50, |n| n as usize);
            Ok(core.memory_view(v.get("query").and_then(|x| x.as_str()), limit)?.to_string().into_bytes())
        }
        "memory.forget" => {
            core.memory_forget(&text()?)?;
            Ok(b"FORGOTTEN".to_vec())
        }
        "get.policy" => Ok(core.policy_view()?.to_string().into_bytes()),
        "set.policy" => {
            let v = json_of(&text()?)?;
            core.policy_set(str_of(&v, "layer")?, str_of(&v, "subject")?, str_of(&v, "level")?)?;
            Ok(core.policy_view()?.to_string().into_bytes())
        }
        "get.ai" => Ok(core.ai_status()?.to_string().into_bytes()),
        "get.models" => Ok(core.models_view().to_string().into_bytes()),
        "models.request" => {
            let v = json_of(&text()?)?;
            Ok(core.models_request(str_of(&v, "id")?)?.to_string().into_bytes())
        }
        "get.storage" => Ok(core.storage_view().to_string().into_bytes()),
        "storage.clear" => {
            let v = json_of(&text()?)?;
            Ok(core.storage_clear(str_of(&v, "id")?)?.to_string().into_bytes())
        }
        "models.remove" => {
            let v = json_of(&text()?)?;
            core.models_remove(str_of(&v, "id")?)?;
            Ok(core.models_view().to_string().into_bytes())
        }
        "ai.test" => Ok(core.ai_test()?.to_string().into_bytes()),
        "set.ai.quota" => {
            let v = json_of(&text()?)?;
            let n = |k: &str| {
                v.get(k)
                    .and_then(serde_json::Value::as_u64)
                    .ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "numbers are required"))
            };
            let status = core.ai_set_quota(str_of(&v, "window")?, n("max_requests")?, n("max_tokens")?)?;
            Ok(status.to_string().into_bytes())
        }
        "get.knowledge" => Ok(core.knowledge_status()?.to_string().into_bytes()),
        // Owner action: index the authorized folders (never runs by itself).
        "knowledge.sync" => Ok(core.knowledge_sync()?.to_string().into_bytes()),
        "get.knowledge.search" => {
            let v = json_of(&text()?)?;
            let limit = v.get("limit").and_then(serde_json::Value::as_u64).map_or(10, |n| usize::try_from(n).unwrap_or(usize::MAX));
            Ok(core.knowledge_search(str_of(&v, "query")?, limit)?.to_string().into_bytes())
        }
        "get.tools" => Ok(core.tools_status()?.to_string().into_bytes()),
        "get.learning" => Ok(core.learning_view()?.to_string().into_bytes()),
        "get.credentials" => Ok(core.credentials_view()?.to_string().into_bytes()),
        // Effectful by contract. The reply never holds the key; the key is stored in the Keychain only.
        "credential.set" => {
            let v = json_of(&text()?)?;
            Ok(core.credential_set(str_of(&v, "id")?, str_of(&v, "value")?)?.to_string().into_bytes())
        }
        "credential.clear" => {
            let v = json_of(&text()?)?;
            Ok(core.credential_clear(str_of(&v, "id")?)?.to_string().into_bytes())
        }
        // Effectful by contract (idempotency key required): they reach GitHub, read only, when the owner asks.
        "github.check" => Ok(core.github_check()?.to_string().into_bytes()),
        // Is there a newer release? Read only, fixed path; `update.open` shows the release page in the browser.
        "update.check" => Ok(core.update_check()?.to_string().into_bytes()),
        "update.open" => Ok(core.update_open()?.to_string().into_bytes()),
        // A link from an answer, after the owner confirmed it in the window: {"url"}. http/https only.
        "link.open" => {
            let v = json_of(&text()?)?;
            Ok(core.link_open(str_of(&v, "url")?)?.to_string().into_bytes())
        }
        "github.repos" => Ok(core.github_repos()?.to_string().into_bytes()),
        // Google (read only). Effectful by contract: signing in opens the browser and the reads call Google.
        "get.google" => Ok(core.google_view()?.to_string().into_bytes()),
        "google.begin" => {
            let v = json_of(&text()?)?;
            Ok(core.google_begin(str_of(&v, "service")?)?.to_string().into_bytes())
        }
        "google.disconnect" => {
            let v = json_of(&text()?)?;
            Ok(core.google_disconnect(str_of(&v, "service")?)?.to_string().into_bytes())
        }
        "google.gmail" => Ok(core.google_gmail()?.to_string().into_bytes()),
        "google.calendar" => Ok(core.google_calendar()?.to_string().into_bytes()),
        // Deletes what was collected; it reduces data, so it needs no approval.
        "learning.delete" => Ok(core.learning_delete()?.to_string().into_bytes()),
        // Effectful by contract. Records the owner's permission for a fixed scope; for `outcomes` it also
        // starts (or stops) keeping how tasks and tool calls end, from that moment on.
        "learning.consent" => {
            let v = json_of(&text()?)?;
            let granted = v.get("granted").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "`granted` must be true or false"))?;
            Ok(core.learning_set_consent(str_of(&v, "scope")?, granted)?.to_string().into_bytes())
        }
        "get.devices" => Ok(core.devices_view()?.to_string().into_bytes()),
        // Effectful by contract. These only put an action in front of the owner (an approval); nothing is
        // created or approved until the owner decides.
        "device.request" => {
            let v = json_of(&text()?)?;
            let caps: Vec<String> = v.get("capabilities").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let days = v.get("days").and_then(serde_json::Value::as_i64).unwrap_or(0);
            Ok(core.device_request(str_of(&v, "name")?, str_of(&v, "public_key")?, &caps, days)?.to_string().into_bytes())
        }
        // The wake word opens the microphone: on needs the owner's approval, off is immediate.
        "voice.wake.request" => {
            let v = json_of(&text()?)?;
            let on = v.get("wake").and_then(|x| x.as_bool()).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "wake must be true or false"))?;
            Ok(core.wake_request(on)?.to_string().into_bytes())
        }
        "agent.request" => {
            let v = json_of(&text()?)?;
            let hours = v.get("hours").and_then(serde_json::Value::as_i64).unwrap_or(0);
            Ok(core.agent_request(str_of(&v, "profile")?, hours)?.to_string().into_bytes())
        }
        // Reduce access, so they need no approval.
        "device.revoke" => {
            let v = json_of(&text()?)?;
            Ok(core.device_revoke(str_of(&v, "id")?)?.to_string().into_bytes())
        }
        "agent.retire" => {
            let v = json_of(&text()?)?;
            Ok(core.agent_retire(str_of(&v, "id")?)?.to_string().into_bytes())
        }
        "get.agents" => Ok(core.agents_view()?.to_string().into_bytes()),
        // Effectful by contract (idempotency key required); only implemented, read-only tools run.
        // Effectful by contract. Asking only puts the folder in front of the owner; removing reduces access.
        "folder.request" => {
            let v = json_of(&text()?)?;
            Ok(core.folder_request(str_of(&v, "path")?)?.to_string().into_bytes())
        }
        "folder.remove" => {
            let v = json_of(&text()?)?;
            Ok(core.folder_remove(str_of(&v, "path")?)?.to_string().into_bytes())
        }
        "agentrun.start" => {
            let v = json_of(&text()?)?;
            Ok(core.agent_start(str_of(&v, "role")?, str_of(&v, "goal")?)?.to_string().into_bytes())
        }
        "skill.run" => {
            let v = json_of(&text()?)?;
            let params = v.get("params").cloned().unwrap_or_default();
            Ok(core.skill_run(str_of(&v, "id")?, &params)?.to_string().into_bytes())
        }
        "get.skills" => Ok(core.skills_view().to_string().into_bytes()),
        "agentrun.stop" => Ok(core.agent_stop().to_string().into_bytes()),
        "get.agentrun" => Ok(core.agent_status().to_string().into_bytes()),
        "folder.cloud" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(core.folder_cloud(str_of(&v, "path")?, on)?.to_string().into_bytes())
        }
        "ui.cloud" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(core.ui_cloud(on)?.to_string().into_bytes())
        }
        "memory.cloud" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(core.memory_cloud(on)?.to_string().into_bytes())
        }
        "mail.cloud" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(core.mail_cloud(on)?.to_string().into_bytes())
        }
        "get.realtime" => Ok(core.realtime_view().to_string().into_bytes()),
        // Owner action: live facts are off until the owner gives a place and switches them on.
        "realtime.set" => {
            let v = json_of(&text()?)?;
            let place = match (v.get("lat").and_then(serde_json::Value::as_f64), v.get("lon").and_then(serde_json::Value::as_f64)) {
                (Some(a), Some(o)) => Some((a, o)),
                _ => None,
            };
            let tz = v.get("tz_min").and_then(serde_json::Value::as_i64).and_then(|t| i32::try_from(t).ok());
            Ok(core
                .realtime_set(
                    v.get("on").and_then(serde_json::Value::as_bool),
                    place,
                    v.get("label").and_then(serde_json::Value::as_str),
                    tz,
                    v.get("clear").and_then(serde_json::Value::as_bool).unwrap_or(false),
                )?
                .to_string()
                .into_bytes())
        }
        "get.analytics" => Ok(core.ai_analytics()?.to_string().into_bytes()),
        "analytics.budget" => {
            let v = json_of(&text()?)?;
            let usd = v.get("usd").and_then(serde_json::Value::as_f64).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "usd is a number"))?;
            Ok(serde_json::json!({"budget_micros": core.ai_set_budget_usd(usd)?}).to_string().into_bytes())
        }
        "get.dot" => Ok(serde_json::json!({"inbox": core.dot_inbox()?}).to_string().into_bytes()),
        "get.dot_name" => Ok(serde_json::json!({"name": core.dot_name()?}).to_string().into_bytes()),
        "dot.rename" => {
            let v = json_of(&text()?)?;
            let n = v.get("name").and_then(serde_json::Value::as_str).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "no name given"))?;
            Ok(serde_json::json!({"name": core.dot_rename(n)?}).to_string().into_bytes())
        }
        "get.dot_autonomy" => Ok(serde_json::json!({"on": core.dot_autonomy()?}).to_string().into_bytes()),
        "dot.autonomy" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(serde_json::json!({"on": core.dot_set_autonomy(on)?}).to_string().into_bytes())
        }
        "dot.act" => {
            let v = json_of(&text()?)?;
            let id = v.get("id").and_then(serde_json::Value::as_str).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "no note named"))?;
            Ok(core.dot_act(id)?.to_string().into_bytes())
        }
        "dot.dismiss" => {
            let v = json_of(&text()?)?;
            let id = v.get("id").and_then(serde_json::Value::as_str).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "no note named"))?;
            Ok(core.dot_dismiss(id)?.to_string().into_bytes())
        }
        "reminder.done" => {
            let v = json_of(&text()?)?;
            let id = v.get("id").and_then(serde_json::Value::as_str).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "no reminder named"))?;
            Ok(core.reminder_done(id)?.to_string().into_bytes())
        }
        "calendar.cloud" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(core.calendar_cloud(on)?.to_string().into_bytes())
        }
        "ui.deny" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(core.ui_deny(str_of(&v, "program")?, on)?.to_string().into_bytes())
        }
        "web.host" => {
            let v = json_of(&text()?)?;
            let on = v.get("on").and_then(serde_json::Value::as_bool).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "on is true or false"))?;
            Ok(core.web_host(str_of(&v, "host")?, on)?.to_string().into_bytes())
        }
        "file.request" => {
            let v = json_of(&text()?)?;
            Ok(core.file_request(&v)?.to_string().into_bytes())
        }
        "proc.request" => {
            let v = json_of(&text()?)?;
            Ok(core.proc_request(&v)?.to_string().into_bytes())
        }
        "get.proc.result" => {
            let v = json_of(&text()?)?;
            Ok(core.proc_result(str_of(&v, "approval")?)?.to_string().into_bytes())
        }
        "tool.run" => {
            let v = json_of(&text()?)?;
            let args = v.get("args").cloned().unwrap_or_else(|| serde_json::json!({}));
            Ok(core.tool_run(str_of(&v, "tool")?, &args)?.to_string().into_bytes())
        }
        // Owner decision for a task whose effect may or may not have happened (REQ-WORKFLOW-002).
        // Effectful by contract: `retry` runs it again, `happened` records the effect as done, `fail` gives up.
        "reconciliation.resolve" => {
            let v = json_of(&text()?)?;
            let id = str_of(&v, "id")?;
            let how = match str_of(&v, "how")? {
                "retry" => recovery::Resolution::Retry,
                "happened" => recovery::Resolution::EffectHappened,
                "fail" => recovery::Resolution::Fail,
                _ => return Err(JarvisError::new(ErrorCode::InvalidArgument, "`how` must be retry, happened or fail")),
            };
            if !core.open_reconciliations()?.iter().any(|r| r.id == id) {
                return Err(JarvisError::new(ErrorCode::InvalidArgument, "no open reconciliation with that id"));
            }
            core.resolve_reconciliation(id, how)?;
            Ok(serde_json::json!({"id": id, "resolved": true}).to_string().into_bytes())
        }
        "get.workflows" => Ok(core.workflows_view()?.to_string().into_bytes()),
        // Effectful by contract (idempotency key required); every step is a read-only tool call.
        "workflow.start" => {
            let v = json_of(&text()?)?;
            let steps = v.get("steps").and_then(|s| s.as_array()).ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "`steps` is required"))?;
            let id = core.workflow_start(steps, v.get("deadline_ms").and_then(serde_json::Value::as_i64))?;
            Ok(serde_json::json!({"id": id}).to_string().into_bytes())
        }
        "get.tools.audit" => {
            let v = if r.payload.is_empty() { serde_json::json!({}) } else { json_of(&text()?)? };
            let limit = v.get("limit").and_then(serde_json::Value::as_u64).map_or(50, |n| usize::try_from(n).unwrap_or(200));
            Ok(core.tool_audit_view(limit)?.to_string().into_bytes())
        }
        "emergency.trip" => Ok(format!("STOPPED {}", core.emergency_trip(&text().unwrap_or_default())?).into_bytes()),
        "emergency.resume" => {
            core.emergency_resume()?;
            Ok(b"RESUMED".to_vec())
        }
        _ => Err(JarvisError::new(
            ErrorCode::InvalidArgument,
            "unknown method",
        )),
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
