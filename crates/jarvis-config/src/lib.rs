//! Strict, deny-by-default configuration loading and validation.
//! Unknown keys are rejected; unsafe defaults fail validation (INVALID_ARGUMENT).

use jarvis_contracts::{ErrorCode, JarvisError};
use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema_version: u32,
    pub core: Core,
    pub security: Security,
    pub ai: Ai,
    pub budget: Budget,
    pub privacy: Privacy,
    pub storage: Storage,
    pub worker: Worker,
    #[serde(default)]
    pub knowledge: Knowledge,
    #[serde(default)]
    pub tools: Tools,
}

/// Folders the knowledge engine may read (empty: the engine is off). Absolute paths only.
#[derive(Debug, Default, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Knowledge {
    #[serde(default)]
    pub roots: Vec<String>,
}

/// Folders tools may touch (empty: tools are off). Absolute paths only.
#[derive(Debug, Default, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Tools {
    #[serde(default)]
    pub roots: Vec<String>,
}

/// Cognitive worker process settings (schema v2).
#[derive(Debug, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Worker {
    /// The worker process must run inside the OS sandbox; the core refuses to start it otherwise.
    pub sandbox: bool,
    pub max_rss_mib: u64,
    pub max_cpu_seconds: u64,
    /// Deadline applied to a task that does not carry its own.
    pub default_deadline_ms: u64,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Core {
    pub max_active_tasks: u32,
    pub max_queue_depth: u32,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Security {
    pub default_deny: bool,
    pub remote_enabled: bool,
    pub proactive_enabled: bool,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Ai {
    pub cloud_enabled: bool,
    /// Owner decision D2: cloud on free credits only. Requires a money limit of exactly 0.
    #[serde(default)]
    pub free_credits_only: bool,
    pub max_local_generation_models: u32,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub monthly_limit: f64,
    pub currency: String,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Privacy {
    pub retain_raw_audio: bool,
    pub screen_capture_enabled: bool,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    pub backend: String,
    pub wal: bool,
}

/// Hardware profile (e.g. config/profiles/macos-16gb.toml). Provisional targets, not measured limits.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub resources: Resources,
    pub avatar: Avatar,
    pub background: Background,
    pub throttle: ThrottleCfg,
    pub budgets: Budgets,
}

/// How the host governor turns signals into a throttling level.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ThrottleCfg {
    pub sample_interval_ms: u64,
    pub hysteresis_samples: u32,
    pub swap_limit_mib: u64,
    pub low_battery_percent: u8,
}

/// Release budgets checked by `jarvis-check perf` against a benchmark report.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    pub core_rss_mib_max: u64,
    pub worker_rss_mib_max: u64,
    pub ping_p95_ms_max: f64,
    /// Under saturation (queue kept full): queueing delay dominates.
    pub submit_to_done_p95_ms_max: f64,
    /// Under a paced load below capacity: what a person waiting would experience.
    pub paced_p95_ms_max: f64,
    pub swap_used_mib_max: u64,
    /// Under CPU and memory stress (`jarvis-bench --stress`): the IPC latency a person would see.
    #[serde(default)]
    pub stress_ping_p95_ms_max: Option<f64>,
    /// Swap the stress run may add.
    #[serde(default)]
    pub stress_swap_delta_mib_max: Option<u64>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Resources {
    pub os_headroom_mib: u32,
    pub max_local_generation_models: u32,
    pub max_active_tasks: u32,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Avatar {
    pub target_fps: u32,
    pub fallback_fps: u32,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Background {
    pub pause_on_high_memory_pressure: bool,
    pub pause_on_serious_thermal_state: bool,
}

/// Parse and validate a hardware profile.
pub fn load_profile(text: &str) -> Result<Profile, JarvisError> {
    let p: Profile = toml::from_str(text)
        .map_err(|e| JarvisError::new(ErrorCode::InvalidArgument, format!("profile parse: {e}")))?;
    if p.resources.max_local_generation_models == 0
        || p.resources.max_active_tasks == 0
        || p.avatar.fallback_fps == 0
        || p.avatar.fallback_fps > p.avatar.target_fps
    {
        return Err(bad(
            "profile limits invalid (zero or fallback_fps > target_fps)",
        ));
    }
    let (t, b) = (&p.throttle, &p.budgets);
    if t.sample_interval_ms < 10 || t.hysteresis_samples == 0 || t.low_battery_percent > 100 {
        return Err(bad("throttle settings invalid"));
    }
    if b.core_rss_mib_max == 0
        || b.worker_rss_mib_max == 0
        || b.ping_p95_ms_max <= 0.0
        || b.submit_to_done_p95_ms_max <= 0.0
        || b.paced_p95_ms_max <= 0.0
    {
        return Err(bad("budgets must be positive"));
    }
    Ok(p)
}

/// The schema version this build reads and writes.
pub const CURRENT_VERSION: u32 = 2;

/// What a migration changed.
#[derive(Debug, PartialEq, Eq)]
pub struct MigrationReport {
    pub from: u32,
    pub to: u32,
    /// Keys that exist in the source but not in the target version (lost on a downgrade).
    pub dropped: Vec<String>,
}

fn version_of(t: &toml::Table) -> Result<u32, JarvisError> {
    t.get("schema_version")
        .and_then(toml::Value::as_integer)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| bad("config has no valid schema_version"))
}

/// Migrate configuration text between schema versions, one step at a time. v1 to v2 adds the
/// `[worker]` section with its defaults; v2 to v1 removes it (reported in `dropped`). Comments are
/// not preserved: keep the backup that [`migrate_file`] writes.
pub fn migrate(text: &str, to: u32) -> Result<(String, MigrationReport), JarvisError> {
    let mut t: toml::Table = toml::from_str(text)
        .map_err(|e| JarvisError::new(ErrorCode::InvalidArgument, format!("config parse: {e}")))?;
    let from = version_of(&t)?;
    if from > CURRENT_VERSION || to > CURRENT_VERSION || to == 0 {
        return Err(bad(
            "schema version is newer than this build supports (or invalid); refusing to migrate",
        ));
    }
    let mut v = from;
    let mut dropped = Vec::new();
    while v != to {
        if v < to {
            match v {
                1 => {
                    let mut w = toml::Table::new();
                    w.insert("sandbox".into(), toml::Value::Boolean(true));
                    w.insert("max_rss_mib".into(), toml::Value::Integer(512));
                    w.insert("max_cpu_seconds".into(), toml::Value::Integer(3600));
                    w.insert("default_deadline_ms".into(), toml::Value::Integer(60_000));
                    t.insert("worker".into(), toml::Value::Table(w));
                }
                _ => return Err(bad("no migration path")),
            }
            v += 1;
        } else {
            match v {
                2 => {
                    if let Some(toml::Value::Table(w)) = t.remove("worker") {
                        dropped.extend(w.keys().map(|k| format!("worker.{k}")));
                    }
                }
                _ => return Err(bad("no migration path")),
            }
            v -= 1;
        }
        t.insert("schema_version".into(), toml::Value::Integer(i64::from(v)));
    }
    let out = toml::to_string(&t)
        .map_err(|e| JarvisError::new(ErrorCode::InvalidArgument, format!("config write: {e}")))?;
    Ok((out, MigrationReport { from, to, dropped }))
}

/// Migrate a file in place with a backup. The original is kept as `<file>.v<from>.bak` (never
/// overwritten) and the new content is written to a temporary file and renamed, so a crash cannot
/// leave a half-written config.
pub fn migrate_file(path: &std::path::Path, to: u32) -> Result<MigrationReport, JarvisError> {
    let io = |m: &str| bad(m);
    let text = std::fs::read_to_string(path).map_err(|_| io("cannot read config"))?;
    let (out, report) = migrate(&text, to)?;
    if report.from == report.to {
        return Ok(report);
    }
    let mut backup = path.as_os_str().to_os_string();
    backup.push(format!(".v{}.bak", report.from));
    let backup = std::path::PathBuf::from(backup);
    if backup.exists() {
        return Err(io(
            "a backup of this version already exists; refusing to overwrite it",
        ));
    }
    std::fs::write(&backup, &text).map_err(|_| io("cannot write backup"))?;
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, &out).map_err(|_| io("cannot write new config"))?;
    std::fs::rename(&tmp, path).map_err(|_| io("cannot replace config"))?;
    Ok(report)
}

/// Parse and validate a configuration. A file from an older schema is migrated in memory, so existing
/// installations keep working; a file from a newer schema is refused rather than half-understood.
pub fn load(text: &str) -> Result<Config, JarvisError> {
    let raw: toml::Table = toml::from_str(text)
        .map_err(|e| JarvisError::new(ErrorCode::InvalidArgument, format!("config parse: {e}")))?;
    let version = version_of(&raw)?;
    let text = if version < CURRENT_VERSION {
        migrate(text, CURRENT_VERSION)?.0
    } else {
        text.to_string()
    };
    let cfg: Config = toml::from_str(&text)
        .map_err(|e| JarvisError::new(ErrorCode::InvalidArgument, format!("config parse: {e}")))?;
    validate(&cfg)?;
    Ok(cfg)
}

fn bad(msg: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, msg)
}

/// Safety invariants of the M0 baseline. Loosening any requires owner approval.
pub fn validate(c: &Config) -> Result<(), JarvisError> {
    if c.schema_version != CURRENT_VERSION {
        return Err(bad(
            "unsupported schema_version (newer than this build, or not migrated)",
        ));
    }
    let w = &c.worker;
    if w.max_rss_mib == 0 || w.max_cpu_seconds == 0 || w.default_deadline_ms == 0 {
        return Err(bad("worker limits and default deadline must be positive"));
    }
    if !c.security.default_deny {
        return Err(bad("security.default_deny must be true"));
    }
    if c.security.remote_enabled {
        return Err(bad("security.remote_enabled must be false by default"));
    }
    if c.security.proactive_enabled {
        return Err(bad("security.proactive_enabled must be false by default"));
    }
    if c.ai.free_credits_only && c.budget.monthly_limit != 0.0 {
        return Err(bad("free_credits_only requires budget.monthly_limit = 0"));
    }
    if !c.budget.monthly_limit.is_finite() || c.budget.monthly_limit < 0.0 {
        return Err(bad("budget.monthly_limit must be finite and >= 0"));
    }
    if c.privacy.retain_raw_audio || c.privacy.screen_capture_enabled {
        return Err(bad(
            "privacy defaults must disable raw audio and screen capture",
        ));
    }
    if c.core.max_active_tasks == 0 || c.core.max_queue_depth == 0 {
        return Err(bad("core limits must be positive"));
    }
    if c.storage.backend != "sqlite" || !c.storage.wal {
        return Err(bad("storage must be sqlite with WAL (ADR-002)"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = include_str!("../../../config/default.toml");

    #[test]
    fn shipped_default_is_valid() {
        let c = load(DEFAULT).expect("default.toml must validate");
        assert!(c.security.default_deny);
        assert!(!c.ai.cloud_enabled);
    }

    #[test]
    fn shipped_profile_is_valid_and_bad_one_rejected() {
        let t = include_str!("../../../config/profiles/macos-16gb.toml");
        assert!(load_profile(t).is_ok());
        let bad = t.replace("fallback_fps = 15", "fallback_fps = 60");
        assert!(load_profile(&bad).is_err());
        for (from, to) in [
            ("hysteresis_samples = 3", "hysteresis_samples = 0"),
            ("sample_interval_ms = 1000", "sample_interval_ms = 1"),
            ("core_rss_mib_max = 64", "core_rss_mib_max = 0"),
            ("ping_p95_ms_max = 10.0", "ping_p95_ms_max = -1.0"),
        ] {
            assert!(load_profile(&t.replace(from, to)).is_err(), "{to}");
        }
        let p = load_profile(t).unwrap();
        assert_eq!(
            (p.throttle.swap_limit_mib, p.budgets.worker_rss_mib_max),
            (2048, 32)
        );
    }

    const V1: &str = r#"# v1 fixture: the shipped default before the worker section existed
schema_version = 1
[core]
max_active_tasks = 2
max_queue_depth = 64
[security]
default_deny = true
remote_enabled = false
proactive_enabled = false
[ai]
cloud_enabled = false
max_local_generation_models = 1
[budget]
monthly_limit = 0.0
currency = "EUR"
[privacy]
retain_raw_audio = false
screen_capture_enabled = false
[storage]
backend = "sqlite"
wal = true
"#;

    #[test]
    fn test_system_core_003_old_config_migrates_up_preserving_every_value_and_loads() {
        let (v2, rep) = migrate(V1, 2).unwrap();
        assert_eq!((rep.from, rep.to, rep.dropped.len()), (1, 2, 0));
        let before: toml::Table = toml::from_str(V1).unwrap();
        let after: toml::Table = toml::from_str(&v2).unwrap();
        for (k, v) in &before {
            if k != "schema_version" {
                assert_eq!(after.get(k), Some(v), "section {k} must be untouched");
            }
        }
        assert_eq!(after["schema_version"].as_integer(), Some(2));
        assert_eq!(
            after["worker"]["sandbox"].as_bool(),
            Some(true),
            "new section defaults to the safe value"
        );
        // load() accepts the old file directly (migrating in memory) and the migrated file identically.
        assert_eq!(load(V1).unwrap(), load(&v2).unwrap());
        assert!(load(V1).unwrap().worker.sandbox);
    }

    #[test]
    fn test_system_core_003_rollback_to_the_previous_schema_is_loadable_and_reports_what_it_drops()
    {
        let (v2, _) = migrate(V1, 2).unwrap();
        let (back, rep) = migrate(&v2, 1).unwrap();
        assert_eq!(
            rep.dropped,
            [
                "worker.default_deadline_ms",
                "worker.max_cpu_seconds",
                "worker.max_rss_mib",
                "worker.sandbox"
            ]
        );
        let a: toml::Table = toml::from_str(&back).unwrap();
        let b: toml::Table = toml::from_str(V1).unwrap();
        assert_eq!(a, b, "up then down is the identity on a v1 file");
        assert_eq!(
            migrate(&back, 1).unwrap().1.from,
            1,
            "same version is a no-op"
        );
        assert!(migrate(&back, 1).unwrap().1.dropped.is_empty());
    }

    #[test]
    fn newer_or_invalid_schema_versions_are_refused_and_a_v1_file_with_bad_values_still_fails_validation(
    ) {
        let future = DEFAULT.replace("schema_version = 2", "schema_version = 3");
        assert!(load(&future).is_err() && migrate(&future, 2).is_err());
        assert!(migrate(V1, 3).is_err() && migrate(V1, 0).is_err());
        assert!(load(&DEFAULT.replace("schema_version = 2\n", "")).is_err());
        assert!(load(&DEFAULT.replace("schema_version = 2", "schema_version = \"two\"")).is_err());
        // Migration never launders unsafe values into a valid config.
        assert!(load(&V1.replace("default_deny = true", "default_deny = false")).is_err());
        assert!(load(&DEFAULT.replace("max_rss_mib = 512", "max_rss_mib = 0")).is_err());
        assert!(load(&DEFAULT.replace("sandbox = true", "sandbox = true\nsurprise = 1")).is_err());
    }

    #[test]
    fn test_system_core_003_file_migration_keeps_a_backup_and_never_overwrites_one() {
        let dir = std::env::temp_dir().join(format!("jcfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("default.toml");
        std::fs::write(&path, V1).unwrap();
        let rep = migrate_file(&path, 2).unwrap();
        assert_eq!((rep.from, rep.to), (1, 2));
        assert_eq!(
            std::fs::read_to_string(dir.join("default.toml.v1.bak")).unwrap(),
            V1,
            "the original is preserved byte for byte"
        );
        assert!(load(&std::fs::read_to_string(&path).unwrap()).is_ok());
        assert!(
            !dir.join("default.toml.tmp").exists(),
            "no temporary file is left behind"
        );
        // Roll back: the v2 file is backed up as .v2.bak; the v1 file is what remains.
        migrate_file(&path, 1).unwrap();
        assert!(dir.join("default.toml.v2.bak").exists());
        let t: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(t["schema_version"].as_integer(), Some(1));
        // Upgrading again would overwrite the first (v1) backup: refused until it is dealt with.
        assert!(
            migrate_file(&path, 2).is_err(),
            "the v1 backup already exists"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("default.toml.v1.bak")).unwrap(),
            V1
        );
        std::fs::remove_file(dir.join("default.toml.v1.bak")).unwrap();
        assert!(migrate_file(&path, 2).is_ok());
        assert!(migrate_file(&dir.join("missing.toml"), 2).is_err());
    }

    #[test]
    fn rejects_unknown_key() {
        let t = format!("{DEFAULT}\nsurprise = 1\n");
        assert_eq!(load(&t).unwrap_err().code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn rejects_weakened_security() {
        for (from, to) in [
            ("default_deny = true", "default_deny = false"),
            ("remote_enabled = false", "remote_enabled = true"),
            ("proactive_enabled = false", "proactive_enabled = true"),
            (
                "screen_capture_enabled = false",
                "screen_capture_enabled = true",
            ),
        ] {
            let t = DEFAULT.replace(from, to);
            assert_eq!(
                load(&t).unwrap_err().code,
                ErrorCode::InvalidArgument,
                "{to}"
            );
        }
    }

    #[test]
    fn cloud_may_be_enabled_without_a_money_limit_because_the_money_budget_stays_closed() {
        // ADR-024: the NIM path needs only `cloud_enabled`; any priced provider is still blocked by the
        // zero money budget (default.toml keeps it at 0).
        let t = DEFAULT.replace("cloud_enabled = false", "cloud_enabled = true");
        let c = load(&t).unwrap();
        assert!(c.ai.cloud_enabled && c.budget.monthly_limit == 0.0);
    }

    #[test]
    fn knowledge_and_tool_folders_are_off_by_default_and_unknown_keys_are_refused() {
        let c = load(DEFAULT).unwrap();
        assert!(c.knowledge.roots.is_empty() && c.tools.roots.is_empty());
        // `roots = []` appears once per section, knowledge first, tools second.
        let with_knowledge = DEFAULT.replacen("roots = []", "roots = [\"/Users/owner/Notes\"]", 1);
        let c = load(&with_knowledge).unwrap();
        assert_eq!(c.knowledge.roots, ["/Users/owner/Notes"]);
        assert!(c.tools.roots.is_empty());
        let with_tools =
            with_knowledge.replacen("roots = []", "roots = [\"/Users/owner/Work\"]", 1);
        assert_eq!(
            load(&with_tools).unwrap().tools.roots,
            ["/Users/owner/Work"]
        );
        let bad = DEFAULT.replacen("roots = []", "roots = []\nrecursive_everything = true", 1);
        assert!(load(&bad).is_err());
        // A file written before the sections existed still loads, with both engines off.
        let old = DEFAULT
            .replace("[knowledge]\n", "")
            .replace("[tools]\n", "")
            .replace("roots = []\n", "");
        let c = load(&old).unwrap();
        assert!(c.knowledge.roots.is_empty() && c.tools.roots.is_empty());
    }

    #[test]
    fn free_credits_only_enables_cloud_without_a_money_limit_and_only_at_zero() {
        // The flag is off by default and the old rule is unchanged without it.
        assert!(!load(DEFAULT).unwrap().ai.free_credits_only);
        let on = DEFAULT
            .replace("cloud_enabled = false", "cloud_enabled = true")
            .replace("free_credits_only = false", "free_credits_only = true");
        assert_ne!(on, DEFAULT);
        assert!(
            load(&on).unwrap().ai.cloud_enabled,
            "zero money limit is the point of the mode"
        );
        // A money limit above zero contradicts "free credits only" and is refused.
        let mixed = on.replace("monthly_limit = 0.0", "monthly_limit = 5.0");
        assert_ne!(mixed, on, "the fixture must contain the default limit");
        assert!(load(&mixed).is_err());
        // Without the flag cloud may be enabled too (ADR-024); a positive money limit is still allowed.
        let paid = DEFAULT
            .replace("cloud_enabled = false", "cloud_enabled = true")
            .replace("monthly_limit = 0.0", "monthly_limit = 5.0");
        assert!(load(&paid).is_ok());
    }
}
