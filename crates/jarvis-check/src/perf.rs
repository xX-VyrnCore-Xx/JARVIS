//! REQ-PERFORMANCE-002: compare a benchmark report with the profile's budgets. A report over budget
//! (or missing a measurement) fails, so the profile must be adjusted deliberately before release.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn report(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let t = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(t.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect())
}

pub fn check(report_path: &Path, profile_path: &Path) -> Vec<String> {
    let rep = match report(report_path) {
        Ok(r) => r,
        Err(e) => return vec![e],
    };
    let prof: toml::Value = match fs::read_to_string(profile_path)
        .map_err(|e| e.to_string())
        .and_then(|t| toml::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(p) => p,
        Err(e) => return vec![format!("{}: {e}", profile_path.display())],
    };
    let budget = |k: &str| {
        prof.get("budgets")
            .and_then(|b| b.get(k))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
    };
    let mut errs = Vec::new();
    // (report key, budget key)
    for (rk, bk) in [
        ("core_rss_mib", "core_rss_mib_max"),
        ("worker_rss_mib", "worker_rss_mib_max"),
        ("ping_p95_ms", "ping_p95_ms_max"),
        ("submit_to_done_p95_ms", "submit_to_done_p95_ms_max"),
        ("paced_p95_ms", "paced_p95_ms_max"),
        ("swap_used_mib", "swap_used_mib_max"),
    ] {
        let Some(limit) = budget(bk) else {
            errs.push(format!("profile has no budget {bk}"));
            continue;
        };
        // NaN or infinity must never pass a budget comparison silently.
        match rep.get(rk).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()) {
            None => errs.push(format!("report lacks measurement {rk}")),
            Some(v) if v > limit => errs.push(format!("{rk} = {v} exceeds budget {limit} ({bk}); adjust the profile deliberately or fix the regression")),
            _ => {}
        }
    }
    if rep
        .get("worker_restarts")
        .and_then(|v| v.parse::<u32>().ok())
        .is_none_or(|n| n > 0)
    {
        errs.push("worker restarted (or restarts unknown) during the benchmark".into());
    }
    if rep
        .get("load_tasks_completed")
        .and_then(|v| v.parse::<u32>().ok())
        .is_none_or(|n| n == 0)
    {
        errs.push("benchmark completed no tasks".into());
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    const PROFILE: &str = "[budgets]\ncore_rss_mib_max = 64\nworker_rss_mib_max = 32\nping_p95_ms_max = 10.0\nsubmit_to_done_p95_ms_max = 1200.0\npaced_p95_ms_max = 100.0\nswap_used_mib_max = 2048\n";
    const GOOD: &str = "core_rss_mib=10.0\nworker_rss_mib=2.1\nping_p95_ms=0.07\nsubmit_to_done_p95_ms=810.0\npaced_p95_ms=27.0\nswap_used_mib=0\nworker_restarts=0\nload_tasks_completed=238\n";

    fn run(rep: &str) -> Vec<String> {
        let d = tmp();
        write(&d, "p.toml", PROFILE);
        write(&d, "r.txt", rep);
        check(&d.join("r.txt"), &d.join("p.toml"))
    }

    #[test]
    fn test_performance_002_report_within_budgets_passes() {
        assert_eq!(run(GOOD), Vec::<String>::new());
    }

    #[test]
    fn test_performance_002_over_budget_missing_or_restarting_reports_fail() {
        let e = run(&GOOD.replace("core_rss_mib=10.0", "core_rss_mib=70.0"));
        assert!(
            e.iter()
                .any(|m| m.contains("core_rss_mib") && m.contains("exceeds budget")),
            "{e:?}"
        );
        assert!(run(&GOOD.replace("paced_p95_ms=27.0\n", ""))
            .iter()
            .any(|m| m.contains("lacks measurement paced_p95_ms")));
        assert!(!run(&GOOD.replace("worker_restarts=0", "worker_restarts=1")).is_empty());
        assert!(
            !run(&GOOD.replace("load_tasks_completed=238", "load_tasks_completed=0")).is_empty()
        );
        assert!(!run(&GOOD.replace("ping_p95_ms=0.07", "ping_p95_ms=nan")).is_empty());
        assert!(!check(Path::new("/nonexistent"), Path::new("/nonexistent")).is_empty());
    }

    #[test]
    fn the_shipped_profile_has_every_budget_the_gate_needs() {
        let d = tmp();
        write(&d, "r.txt", GOOD);
        assert_eq!(
            check(
                &d.join("r.txt"),
                &repo_root().join("config/profiles/macos-16gb.toml")
            ),
            Vec::<String>::new()
        );
    }
}
