//! Proactivity runtime with a real core, worker and database (REQ-COGNITIVE-004): the owner's policy
//! switch is enforced by the core itself, budgets stop autonomous work before interactive work, and
//! every start leaves a concise decision record.

use jarvis_contracts::ErrorCode;
use jarvis_core::policy::Gate;
use jarvis_core::proactive::{Launch, Limits, Outcome, Proactive, Skip};
use jarvis_core::{Core, CoreConfig};
use jarvis_store::rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

// 2026-12-02 11:03:34 UTC
const NOW: i64 = 1_796_209_414_000;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jpro-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg(data: &Path, allowed: bool, active: usize) -> CoreConfig {
    let mut c = CoreConfig::new(data, &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c.max_active = active;
    c.max_queue = 64;
    c.proactive_allowed = allowed;
    c
}

fn limits() -> Limits {
    Limits {
        max_starts_per_day: 100,
        max_cost_micros_per_day: 1_000_000,
        monthly_limit_micros: 10_000_000,
        share_percent: 50,
    }
}

fn start(data: &Path, allowed: bool, active: usize) -> Arc<Core> {
    Core::start(cfg(data, allowed, active), Gate::default()).unwrap()
}

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn autonomous(core: &Core) -> Vec<(String, String)> {
    core.store()
        .read(|c| {
            c.prepare("SELECT id, state FROM tasks WHERE origin='autonomous' ORDER BY rowid")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .unwrap()
}

fn add_usage(core: &Core, agent: &str, micros: i64, at_ms: i64) {
    core.store()
        .write(|tx| {
            let rid = jarvis_contracts::new_uuid();
            tx.execute(
                "INSERT INTO reservations(id, task_id, agent, provider, model, currency, micros, state, created_at, expires_at, actual_micros) VALUES (?1, 't', ?2, 'p', 'm', 'EUR', ?3, 'RECONCILED', ?4, ?4, ?3)",
                (&rid, agent, micros, at_ms),
            )?;
            tx.execute(
                "INSERT INTO usage(id, reservation_id, provider, model, agent, task_id, currency, input_tokens, output_tokens, micros, estimated, overrun, price_as_of, created_at) VALUES (?1, ?2, 'p', 'm', ?3, 't', 'EUR', 1, 1, ?4, 0, 0, 0, ?5)",
                (jarvis_contracts::new_uuid(), &rid, agent, micros, at_ms),
            )
        })
        .unwrap();
}

#[test]
fn test_cognitive_004_with_the_policy_off_no_autonomous_task_ever_starts() {
    let core = start(&tmp("off").join("d"), true, 2);
    let p = Proactive::new(core.clone(), limits());
    assert!(!core.proactive_enabled(), "the default is off");
    p.add_schedule("digest", 1_000, NOW - 5_000, "50").unwrap();
    p.add_event("mail", "50").unwrap();
    for i in 0..5 {
        for l in p.tick(NOW + i * 2_000).unwrap() {
            assert!(
                matches!(
                    l,
                    Launch::Skipped {
                        reason: Skip::PolicyOff,
                        ..
                    }
                ),
                "{l:?}"
            );
        }
        assert!(matches!(
            p.fire_event("mail", NOW).unwrap(),
            Launch::Skipped {
                reason: Skip::PolicyOff,
                ..
            }
        ));
    }
    // The core refuses it too, whatever the scheduler does.
    let e = core.submit_autonomous("50", "direct", 10_000).unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        autonomous(&core).is_empty(),
        "no autonomous task exists at all"
    );
    // The owner's own work is unaffected.
    let id = core.submit("20", "mine", 10_000).unwrap();
    assert!(wait(10, || core.task_state(&id).unwrap() == "DONE"));
    // Switched on, work starts; switched off again, the next one does not.
    core.set_proactive(true).unwrap();
    assert!(core.proactive_enabled());
    assert!(matches!(
        p.fire_event("mail", NOW).unwrap(),
        Launch::Started { .. }
    ));
    core.set_proactive(false).unwrap();
    assert!(matches!(
        p.fire_event("mail", NOW).unwrap(),
        Launch::Skipped {
            reason: Skip::PolicyOff,
            ..
        }
    ));
    assert_eq!(autonomous(&core).len(), 1);
    core.shutdown();
}

#[test]
fn turning_the_policy_off_under_load_stops_every_task_that_has_not_started() {
    let core = start(&tmp("load").join("d"), true, 2);
    core.set_proactive(true).unwrap();
    let ids: Vec<String> = (0..24)
        .map(|i| {
            core.submit_autonomous("250", &format!("k{i}"), 120_000)
                .unwrap()
        })
        .collect();
    assert!(wait(10, || autonomous(&core)
        .iter()
        .any(|(_, s)| s == "RUNNING")));
    core.set_proactive(false).unwrap();
    // Exactly what had started (or finished) when the switch was thrown may continue.
    let snapshot: Vec<String> = autonomous(&core)
        .into_iter()
        .filter(|(_, s)| s == "RUNNING" || s == "DONE")
        .map(|(i, _)| i)
        .collect();
    assert!(!snapshot.is_empty() && snapshot.len() < ids.len());
    std::thread::sleep(Duration::from_millis(1_500));
    for (id, state) in autonomous(&core) {
        if snapshot.contains(&id) {
            assert!(state == "RUNNING" || state == "DONE", "{id}: {state}");
        } else {
            assert_eq!(state, "CANCELLED", "{id} must never have started");
        }
    }
    // Interactive work still flows through the same queues.
    let mine = core.submit("20", "owner-task", 30_000).unwrap();
    assert!(wait(10, || core.task_state(&mine).unwrap() == "DONE"));
    core.shutdown();
}

#[test]
fn the_policy_survives_a_restart_and_queued_autonomous_work_is_not_resumed_when_it_is_off() {
    let data = tmp("restart").join("d");
    {
        let core = start(&data, true, 1);
        core.set_proactive(true).unwrap();
        for i in 0..3 {
            core.submit_autonomous("1500", &format!("r{i}"), 120_000)
                .unwrap();
        }
        core.shutdown();
    }
    // While the program is stopped the owner's switch is turned off in the database.
    {
        let c = Connection::open(data.join("jarvis.db")).unwrap();
        c.execute("UPDATE proactive_policy SET enabled=0", [])
            .unwrap();
    }
    let core = start(&data, true, 1);
    assert!(!core.proactive_enabled());
    std::thread::sleep(Duration::from_millis(1_500));
    for (id, state) in autonomous(&core) {
        assert!(
            state == "CANCELLED" || state == "DONE",
            "{id}: {state}: nothing left over from before may start while the policy is off"
        );
    }
    let cancelled = autonomous(&core)
        .iter()
        .filter(|(_, s)| s == "CANCELLED")
        .count();
    assert!(
        cancelled >= 1,
        "queued autonomous work was cancelled, not resumed"
    );
    core.shutdown();

    // Configuration that forbids proactivity wins over a switch left on in the database.
    // Work queued while the switch was on must not run either: the database still says "on" but
    // configuration says no.
    {
        let core = start(&data, true, 1);
        core.set_proactive(true).unwrap();
        for i in 0..3 {
            core.submit_autonomous("1500", &format!("q{i}"), 120_000)
                .unwrap();
        }
        core.shutdown();
        let c = Connection::open(data.join("jarvis.db")).unwrap();
        c.execute("UPDATE proactive_policy SET enabled=1", [])
            .unwrap();
        c.execute(
            "UPDATE tasks SET state='QUEUED' WHERE origin='autonomous' AND state='RUNNING'",
            [],
        )
        .unwrap();
    }
    let core = start(&data, false, 1);
    std::thread::sleep(Duration::from_millis(1_200));
    let states: Vec<String> = autonomous(&core).into_iter().map(|(_, s)| s).collect();
    assert!(
        !states.iter().any(|s| s == "RUNNING" || s == "DONE"),
        "{states:?}: nothing autonomous may run when configuration forbids it"
    );
    assert!(!core.proactive_enabled());
    assert_eq!(
        core.set_proactive(true).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        core.submit_autonomous("20", "x", 1_000).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    core.shutdown();
}

#[test]
fn budgets_stop_autonomous_work_while_interactive_work_continues() {
    let core = start(&tmp("budget").join("d"), true, 2);
    core.set_proactive(true).unwrap();
    let mut l = limits();
    l.monthly_limit_micros = 1_000_000;
    l.share_percent = 50; // proactive may use 500_000 of the month
    l.max_cost_micros_per_day = 200_000;
    l.max_starts_per_day = 3;
    let p = Proactive::new(core.clone(), l);
    p.add_event("e", "20").unwrap();
    assert!(p.admit(NOW).is_ok());

    // Interactive spend is not charged to proactive work.
    add_usage(&core, "interactive", 900_000, NOW - 1_000);
    assert!(p.admit(NOW).is_ok());
    // Spend from last month does not count.
    add_usage(&core, "proactive", 800_000, NOW - 40 * 86_400_000);
    assert!(p.admit(NOW).is_ok());
    // Today's proactive cost reaches the daily cap.
    add_usage(&core, "proactive", 200_000, NOW - 1_000);
    assert_eq!(p.admit(NOW), Err(Skip::DailyBudget));
    // Tomorrow the daily cap is fresh again, but the month's share is what is left.
    assert!(p.admit(NOW + 86_400_000).is_ok());
    add_usage(&core, "proactive", 300_000, NOW - 86_400_000);
    assert_eq!(
        p.admit(NOW + 86_400_000),
        Err(Skip::MonthlyShare),
        "500k of 1M used"
    );
    assert!(matches!(
        p.fire_event("e", NOW + 86_400_000).unwrap(),
        Launch::Skipped {
            reason: Skip::MonthlyShare,
            ..
        }
    ));
    // ... and the owner still gets served.
    let id = core.submit("20", "still-works", 30_000).unwrap();
    assert!(wait(10, || core.task_state(&id).unwrap() == "DONE"));
    core.shutdown();

    // Daily start limit.
    let core = start(&tmp("budget2").join("d"), true, 2);
    core.set_proactive(true).unwrap();
    let p = Proactive::new(
        core.clone(),
        Limits {
            max_starts_per_day: 2,
            ..limits()
        },
    );
    p.add_event("e", "20").unwrap();
    let kinds: Vec<bool> = (0..4)
        .map(|_| matches!(p.fire_event("e", NOW).unwrap(), Launch::Started { .. }))
        .collect();
    assert_eq!(kinds, [true, true, false, false]);
    // No budget configured at all: nothing proactive runs.
    let p = Proactive::new(
        core.clone(),
        Limits {
            monthly_limit_micros: 0,
            ..limits()
        },
    );
    assert_eq!(p.admit(NOW + 86_400_000), Err(Skip::MonthlyShare));
    core.shutdown();
}

#[test]
fn every_start_leaves_a_concise_record_and_nothing_hidden_is_stored() {
    let core = start(&tmp("records").join("d"), true, 2);
    core.set_proactive(true).unwrap();
    let p = Proactive::new(core.clone(), limits());
    p.add_event("inbox", "30").unwrap();
    let Launch::Started { task_id, .. } = p.fire_event("inbox", NOW).unwrap() else {
        panic!()
    };
    let d = &p.decisions(10).unwrap()[0];
    assert_eq!(
        (d.trigger.as_str(), d.outcome.as_str(), d.task_id.as_deref()),
        ("inbox", "started", Some(task_id.as_str()))
    );
    assert!(d.rationale.contains("inbox") && d.rationale.len() < 200);
    assert_eq!(d.uncertainty, "not assessed");
    p.complete(
        &task_id,
        &Outcome {
            sources: vec!["object-1".into(), "object-2".into()],
            tools: vec!["tool.cat".into()],
            uncertainty: "medium: one source is old".into(),
            cost_micros: 1_250,
        },
    )
    .unwrap();
    let d = &p.decisions(10).unwrap()[0];
    assert_eq!(
        (d.sources.len(), d.tools.clone(), d.cost_micros),
        (2, vec!["tool.cat".to_string()], 1_250)
    );
    assert_eq!(d.uncertainty, "medium: one source is old");
    // The record has no place for reasoning, and what may be put in it is limited and screened.
    let cols: Vec<String> = core
        .store()
        .read(|c| {
            c.prepare("SELECT name FROM pragma_table_info('decisions')")?
                .query_map([], |r| r.get(0))?
                .collect()
        })
        .unwrap();
    assert_eq!(
        cols,
        [
            "id",
            "trigger_id",
            "task_id",
            "outcome",
            "rationale",
            "sources",
            "tools",
            "uncertainty",
            "cost_micros",
            "currency",
            "created_at"
        ]
    );
    let secret = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    for bad in [
        Outcome {
            uncertainty: format!("key {secret}"),
            ..Outcome::default()
        },
        Outcome {
            uncertainty: "x".repeat(301),
            ..Outcome::default()
        },
        Outcome {
            sources: (0..17).map(|i| i.to_string()).collect(),
            ..Outcome::default()
        },
        Outcome {
            tools: vec!["a\nb".into()],
            ..Outcome::default()
        },
    ] {
        assert!(p.complete(&task_id, &bad).is_err());
    }
    assert!(p.complete("no-such-task", &Outcome::default()).is_err());
    assert_eq!(
        p.decisions(10).unwrap()[0].uncertainty,
        "medium: one source is old",
        "a refused update changes nothing"
    );

    // A skip is recorded once per reason, not once per tick.
    core.set_proactive(false).unwrap();
    p.add_schedule("tick", 1_000, NOW - 1, "20").unwrap();
    for i in 0..6 {
        p.tick(NOW + i * 1_000).unwrap();
    }
    let skips = p
        .decisions(50)
        .unwrap()
        .into_iter()
        .filter(|d| d.outcome == "skipped:policy_off")
        .count();
    assert_eq!(skips, 1);
    core.shutdown();
}

#[test]
fn schedules_are_persistent_run_once_after_a_gap_and_claim_before_starting() {
    let data = tmp("sched").join("d");
    {
        let core = start(&data, true, 2);
        core.set_proactive(true).unwrap();
        let p = Proactive::new(core.clone(), limits());
        p.add_schedule("hourly", 3_600_000, NOW + 3_600_000, "20")
            .unwrap();
        assert!(p.tick(NOW).unwrap().is_empty(), "not due yet");
        core.shutdown();
    }
    // Ten hours later: the schedule is still there and runs once, not ten times.
    let core = start(&data, true, 2);
    let p = Proactive::new(core.clone(), limits());
    let at = NOW + 10 * 3_600_000;
    let launches = p.tick(at).unwrap();
    assert_eq!(launches.len(), 1, "{launches:?}");
    assert!(matches!(launches[0], Launch::Started { .. }));
    assert!(
        p.tick(at).unwrap().is_empty(),
        "the next run was claimed with the first"
    );
    assert!(p.tick(at + 3_599_000).unwrap().is_empty());
    assert_eq!(p.tick(at + 3_600_000).unwrap().len(), 1);
    // Disabling a trigger stops it; unknown names are refused.
    p.set_trigger_enabled("hourly", false).unwrap();
    assert!(p.tick(at + 100 * 3_600_000).unwrap().is_empty());
    assert!(p.set_trigger_enabled("nope", true).is_err());
    assert_eq!(autonomous(&core).len(), 2);
    core.shutdown();
}

#[test]
fn triggers_are_validated() {
    let core = start(&tmp("valid").join("d"), true, 1);
    let p = Proactive::new(core.clone(), limits());
    let secret = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    assert!(p.add_schedule("ok-name_1.x", 1_000, 0, "20").is_ok());
    for (what, r) in [
        ("short interval", p.add_schedule("a", 999, 0, "20")),
        ("empty name", p.add_schedule("", 5_000, 0, "20")),
        ("bad characters", p.add_schedule("a b", 5_000, 0, "20")),
        ("long name", p.add_schedule(&"n".repeat(65), 5_000, 0, "20")),
        ("control characters", p.add_schedule("c", 5_000, 0, "2\n0")),
        (
            "secret in payload",
            p.add_schedule("s", 5_000, 0, &format!("go {secret}")),
        ),
        (
            "duplicate name",
            p.add_schedule("ok-name_1.x", 5_000, 0, "20"),
        ),
    ] {
        assert!(r.is_err(), "{what}");
    }
    p.add_event("ev", "20").unwrap();
    assert!(
        p.fire_event("ok-name_1.x", NOW).is_err(),
        "a schedule is not an event"
    );
    assert!(p.fire_event("missing", NOW).is_err());
    p.set_trigger_enabled("ev", false).unwrap();
    assert!(
        p.fire_event("ev", NOW).is_err(),
        "a disabled trigger does not fire"
    );
    core.shutdown();
}

#[test]
fn schema_rollback_is_refused_while_autonomous_work_is_pending() {
    let data = tmp("rollback").join("d");
    let core = start(&data, true, 1);
    core.set_proactive(true).unwrap();
    core.submit_autonomous("2000", "a", 120_000).unwrap();
    core.submit_autonomous("2000", "b", 120_000).unwrap();
    let mut c = Connection::open(data.join("jarvis.db")).unwrap();
    assert!(jarvis_store::migrate::migrate_to(&mut c, 9).is_err());
    let v: u32 = c
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(v, 10);
    drop(c);
    core.shutdown();
    // With nothing autonomous in the database the rollback is allowed.
    let fresh = tmp("rollback2").join("jarvis.db");
    drop(jarvis_store::Store::open(&fresh).unwrap());
    let mut c = Connection::open(&fresh).unwrap();
    jarvis_store::migrate::migrate_to(&mut c, 9).unwrap();
}

#[test]
fn the_owner_switches_proactivity_over_ipc_and_configuration_can_forbid_it() {
    for (allowed, tag) in [(true, "ipc-on"), (false, "ipc-off")] {
        let dir = tmp(tag);
        let core = start(&dir.join("d"), allowed, 1);
        let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
        let mut cl = jarvis_ipc::Client::connect(&dir.join("ipc"), "owner").unwrap();
        let mut call = |method: &str, text: &str| {
            let key = if method.starts_with("set.") {
                jarvis_contracts::new_uuid()
            } else {
                String::new()
            };
            let mut r = jarvis_ipc::request("x", "owner", method, &key, 5_000);
            r.payload = text.as_bytes().to_vec();
            let resp = cl.call(&r).unwrap();
            (
                resp.status,
                String::from_utf8_lossy(&resp.payload).into_owned(),
            )
        };
        assert_eq!(
            call("get.proactive", ""),
            ("OK".into(), "false".into()),
            "the default is off"
        );
        assert_eq!(call("set.proactive", "maybe").0, "INVALID_ARGUMENT");
        if allowed {
            assert_eq!(call("set.proactive", "on"), ("OK".into(), "true".into()));
            assert_eq!(call("get.proactive", ""), ("OK".into(), "true".into()));
            assert_eq!(call("set.proactive", "off"), ("OK".into(), "false".into()));
        } else {
            assert_eq!(call("set.proactive", "on").0, "PERMISSION_DENIED");
            assert_eq!(call("get.proactive", ""), ("OK".into(), "false".into()));
        }
        svc.stop("owner");
        core.shutdown();
    }
}

#[test]
fn secrets_registered_with_the_core_are_kept_out_of_triggers_and_decision_records() {
    let mut c = cfg(&tmp("canary").join("d"), true, 1);
    c.registered_secrets = vec!["canary-7f3a9c1e5b2d".into()];
    let core = Core::start(c, Gate::default()).unwrap();
    core.set_proactive(true).unwrap();
    let p = Proactive::new(core.clone(), limits());
    assert!(p.add_event("leak", "go canary-7f3a9c1e5b2d").is_err());
    p.add_event("ok", "20").unwrap();
    let Launch::Started { task_id, .. } = p.fire_event("ok", NOW).unwrap() else {
        panic!()
    };
    for o in [
        Outcome {
            uncertainty: "see canary-7f3a9c1e5b2d".into(),
            ..Outcome::default()
        },
        Outcome {
            sources: vec!["canary-7f3a9c1e5b2d".into()],
            ..Outcome::default()
        },
    ] {
        assert!(p.complete(&task_id, &o).is_err());
    }
    core.shutdown();
}
