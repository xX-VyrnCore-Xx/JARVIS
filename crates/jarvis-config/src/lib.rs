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

/// Parse and validate the default configuration.
pub fn load(text: &str) -> Result<Config, JarvisError> {
    let cfg: Config = toml::from_str(text)
        .map_err(|e| JarvisError::new(ErrorCode::InvalidArgument, format!("config parse: {e}")))?;
    validate(&cfg)?;
    Ok(cfg)
}

fn bad(msg: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, msg)
}

/// Safety invariants of the M0 baseline. Loosening any requires owner approval.
pub fn validate(c: &Config) -> Result<(), JarvisError> {
    if c.schema_version != 1 {
        return Err(bad("unsupported schema_version"));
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
    if c.ai.cloud_enabled && c.budget.monthly_limit <= 0.0 {
        return Err(bad(
            "cloud_enabled requires a positive budget.monthly_limit",
        ));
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
    fn cloud_requires_budget() {
        let t = DEFAULT.replace("cloud_enabled = false", "cloud_enabled = true");
        assert!(load(&t).is_err());
    }
}
