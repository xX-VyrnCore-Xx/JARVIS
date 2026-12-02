//! Budget reservation, reconciliation and enforcement (REQ-AI-GATEWAY-003). Everything runs against a
//! real SQLite database; no provider is contacted.

mod support;

use jarvis_contracts::ErrorCode;
use jarvis_gateway::budget::{BudgetError, SqlBudget};
use jarvis_gateway::gateway::Options;
use jarvis_gateway::router::{BudgetCtx, BudgetVerdict, BudgetView, Reservation};
use jarvis_gateway::transport::{HttpRequest, HttpResponse, Step, Transport, TransportError};
use jarvis_gateway::types::{Estimate, GenRequest, Money, Price, Usage};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use support::*;

const OPENAI: &str = include_str!("fixtures/openai.json");
const ANTHROPIC_ERR_SSE: &str = include_str!("fixtures/anthropic_midstream_error.sse");

fn clock() -> Arc<ManualClock> {
    // 2026-12-02 11:03:34 UTC
    Arc::new(ManualClock(AtomicU64::new(1_796_209_414_000)))
}

fn ledger(tag: &str) -> (Arc<SqlBudget>, Arc<jarvis_store::Store>, Arc<ManualClock>) {
    let (store, _) = temp_store(tag);
    let c = clock();
    let mut b = SqlBudget::new(store.clone(), c.clone());
    b.margin_percent = 0; // exact arithmetic unless a test is about the margin
    (Arc::new(b), store, c)
}

fn est(micros: u64) -> Estimate {
    Estimate {
        input_tokens: 100,
        max_output_tokens: 100,
        max_cost: Some(Money {
            micros,
            currency: "EUR".into(),
        }),
    }
}

fn ctx(agent: &str, task: &str, model: &str) -> BudgetCtx {
    BudgetCtx {
        agent: agent.into(),
        task_id: task.into(),
        model: model.into(),
    }
}

fn price() -> Price {
    // 1 micro per input token, 2 per output token
    Price {
        input_micros_per_mtok: 1_000_000,
        output_micros_per_mtok: 2_000_000,
        currency: "EUR".into(),
        as_of_unix_ms: 7,
    }
}

fn count(store: &jarvis_store::Store, sql: &str) -> i64 {
    store.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap()
}

#[test]
fn test_ai_gateway_003_concurrent_reservations_never_exceed_the_cap() {
    let (b, store, _) = ledger("cap");
    b.set_budget("total", "", "month", "EUR", 10_000, None)
        .unwrap();
    let ok = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..32)
        .map(|n| {
            let (b, ok) = (b.clone(), ok.clone());
            std::thread::spawn(move || {
                if b.try_reserve("p", &est(1_000), &ctx("a", &format!("t{n}"), "m"))
                    .is_ok()
                {
                    ok.fetch_add(1, Ordering::SeqCst);
                }
            })
        })
        .collect();
    handles.into_iter().for_each(|h| h.join().unwrap());
    assert_eq!(
        ok.load(Ordering::SeqCst),
        10,
        "exactly cap / cost reservations succeed"
    );
    assert_eq!(b.totals().unwrap(), (0, 10_000));
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM reservations WHERE state='RESERVED'"
        ),
        10
    );

    // Randomized mix of reserve / reconcile / release from 8 threads while a monitor checks the invariant
    // spent + reserved <= limit on every observation.
    let (b, _store, _) = ledger("cap-mix");
    b.set_budget("total", "", "month", "EUR", 20_000, None)
        .unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let monitor = {
        let (b, stop) = (b.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut worst = 0;
            while !stop.load(Ordering::SeqCst) {
                let (spent, reserved) = b.totals().unwrap();
                assert!(
                    spent + reserved <= 20_000,
                    "cap exceeded: spent {spent} + reserved {reserved}"
                );
                worst = worst.max(spent + reserved);
            }
            worst
        })
    };
    let workers: Vec<_> = (0..8u64)
        .map(|w| {
            let b = b.clone();
            std::thread::spawn(move || {
                let mut x = 0x9E37_79B9_7F4A_7C15u64 ^ (w + 1);
                let mut rnd = move || {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x
                };
                for _ in 0..150 {
                    let cost = 100 + rnd() % 900;
                    let c = ctx("a", &format!("w{w}"), "m");
                    if let Ok(r) = b.try_reserve("p", &est(cost), &c) {
                        match rnd() % 3 {
                            0 => b.release(&r),
                            1 => b.reconcile(
                                &r,
                                Some(Usage {
                                    input_tokens: cost / 4,
                                    output_tokens: cost / 4,
                                }),
                                Some(&price()),
                            ),
                            _ => b.reconcile(&r, None, None),
                        }
                    }
                }
            })
        })
        .collect();
    workers.into_iter().for_each(|h| h.join().unwrap());
    stop.store(true, Ordering::SeqCst);
    let worst = monitor.join().unwrap();
    let (spent, reserved) = b.totals().unwrap();
    assert_eq!(reserved, 0, "everything settled");
    assert!(
        spent <= 20_000 && worst <= 20_000,
        "spent {spent}, worst observed {worst}"
    );
}

#[test]
fn every_scope_is_enforced_independently_and_names_the_scope_that_ran_out() {
    let (b, _, _) = ledger("scopes");
    b.set_budget("total", "", "month", "EUR", 1_000_000, None)
        .unwrap();
    b.set_budget("provider", "prov", "month", "EUR", 5_000, None)
        .unwrap();
    b.set_budget("model", "m1", "month", "EUR", 3_000, None)
        .unwrap();
    b.set_budget("agent", "x", "month", "EUR", 2_000, None)
        .unwrap();
    b.set_budget("task", "t1", "lifetime", "EUR", 1_000, None)
        .unwrap();
    let r = |agent: &str, task: &str, model: &str| {
        b.try_reserve("prov", &est(1_000), &ctx(agent, task, model))
    };
    assert!(r("x", "t1", "m1").is_ok());
    assert_eq!(
        r("x", "t1", "m1").unwrap_err(),
        BudgetError::Exhausted("task:t1:lifetime".into())
    );
    assert!(
        r("x", "t2", "m1").is_ok(),
        "a different task has its own budget"
    );
    assert_eq!(
        r("x", "t3", "m1").unwrap_err(),
        BudgetError::Exhausted("agent:x:month".into())
    );
    assert!(r("y", "t4", "m1").is_ok());
    assert_eq!(
        r("y", "t5", "m1").unwrap_err(),
        BudgetError::Exhausted("model:m1:month".into()),
        "3000 spent on m1"
    );
    assert!(r("y", "t6", "m2").is_ok() && r("y", "t7", "m2").is_ok());
    assert_eq!(
        r("z", "t8", "m3").unwrap_err(),
        BudgetError::Exhausted("provider:prov:month".into()),
        "5000 on this provider"
    );
    assert!(
        b.try_reserve("other", &est(1_000), &ctx("z", "t8", "m3"))
            .is_ok(),
        "another provider is unaffected"
    );
}

#[test]
fn day_and_month_windows_reset_on_the_utc_calendar() {
    let (b, _, c) = ledger("windows");
    b.set_budget("total", "", "month", "EUR", 1_000_000, None)
        .unwrap();
    b.set_budget("provider", "p", "day", "EUR", 1_000, None)
        .unwrap();
    let r = b
        .try_reserve("p", &est(1_000), &ctx("a", "t", "m"))
        .unwrap();
    b.reconcile(
        &r,
        Some(Usage {
            input_tokens: 500,
            output_tokens: 250,
        }),
        Some(&price()),
    );
    assert_eq!(
        b.try_reserve("p", &est(1), &ctx("a", "t", "m"))
            .unwrap_err(),
        BudgetError::Exhausted("provider:p:day".into())
    );
    c.0.fetch_add(86_400_000, Ordering::SeqCst); // next UTC day
    assert!(
        b.try_reserve("p", &est(1_000), &ctx("a", "t", "m")).is_ok(),
        "the daily budget reset"
    );
    // The monthly total keeps counting across days and resets in the next month.
    b.set_budget("total", "", "month", "EUR", 1_000, None)
        .unwrap();
    assert!(
        b.try_reserve("q", &est(1), &ctx("a", "t", "m")).is_err(),
        "1000 spent this month plus an open reservation"
    );
    c.0.fetch_add(31 * 86_400_000, Ordering::SeqCst);
    assert!(
        b.try_reserve("q", &est(900), &ctx("a", "t", "m")).is_ok(),
        "new month, new total"
    );
}

#[test]
fn concurrency_caps_count_only_live_reservations() {
    let (b, _, c) = ledger("conc");
    b.set_budget("total", "", "month", "EUR", 1_000_000, None)
        .unwrap();
    b.set_budget("provider", "p", "lifetime", "EUR", 1_000_000, Some(2))
        .unwrap();
    let r1 = b.try_reserve("p", &est(10), &ctx("a", "t1", "m")).unwrap();
    let _r2 = b.try_reserve("p", &est(10), &ctx("a", "t2", "m")).unwrap();
    assert_eq!(
        b.try_reserve("p", &est(10), &ctx("a", "t3", "m"))
            .unwrap_err(),
        BudgetError::Busy("provider:p".into())
    );
    b.release(&r1);
    let r3 = b
        .try_reserve("p", &est(10), &ctx("a", "t3", "m"))
        .expect("a released slot is reusable");
    b.reconcile(&r3, None, None);
    let _r4 = b
        .try_reserve("p", &est(10), &ctx("a", "t4", "m"))
        .expect("t3 settled, so one slot is free again");
    assert!(
        b.try_reserve("p", &est(10), &ctx("a", "t5", "m")).is_err(),
        "t2 and t4 are in flight"
    );
    c.0.fetch_add(11 * 60 * 1000, Ordering::SeqCst); // past the reservation time-to-live
    assert!(
        b.try_reserve("p", &est(10), &ctx("a", "t6", "m")).is_ok(),
        "abandoned reservations do not hold slots forever"
    );
    assert_eq!(b.sweep().unwrap(), 2, "t2 and t4 are marked expired");
}

#[test]
fn unknown_prices_are_blocked_unless_the_owner_set_an_explicit_cap() {
    let (b, store, _) = ledger("unknown");
    b.set_budget("total", "", "month", "EUR", 10_000, None)
        .unwrap();
    let unknown = Estimate {
        input_tokens: 10,
        max_output_tokens: 10,
        max_cost: None,
    };
    assert_eq!(
        b.try_reserve("p", &unknown, &ctx("a", "t", "m"))
            .unwrap_err(),
        BudgetError::UnknownPrice
    );
    assert_eq!(
        b.verdict("p", &unknown, &ctx("a", "t", "m")),
        BudgetVerdict::UnknownPrice
    );
    b.set_price_cap("p", "m", "EUR", 4_000).unwrap();
    let r = b.try_reserve("p", &unknown, &ctx("a", "t", "m")).unwrap();
    assert_eq!(r.micros, 4_000, "the cap is what gets reserved");
    assert!(b.try_reserve("p", &unknown, &ctx("a", "t2", "m")).is_ok());
    assert_eq!(
        b.try_reserve("p", &unknown, &ctx("a", "t3", "m"))
            .unwrap_err(),
        BudgetError::Exhausted("total::month".into()),
        "caps count against the budget"
    );
    assert_eq!(
        b.try_reserve("p", &unknown, &ctx("a", "t4", "other-model"))
            .unwrap_err(),
        BudgetError::UnknownPrice,
        "a cap is per provider and model"
    );
    assert!(b.set_price_cap("p", "m", "EUR", 0).is_err());
    // A price or cap in another currency than the budget is refused, never converted.
    b.set_price_cap("p", "m2", "USD", 100).unwrap();
    assert_eq!(
        b.try_reserve("p", &unknown, &ctx("a", "t5", "m2"))
            .unwrap_err(),
        BudgetError::CurrencyMismatch
    );
    let usd = Estimate {
        input_tokens: 1,
        max_output_tokens: 1,
        max_cost: Some(Money {
            micros: 1,
            currency: "USD".into(),
        }),
    };
    assert_eq!(
        b.try_reserve("p", &usd, &ctx("a", "t6", "m")).unwrap_err(),
        BudgetError::CurrencyMismatch
    );
    assert_eq!(count(&store, "SELECT COUNT(*) FROM reservations"), 2);
}

#[test]
fn reconciliation_uses_provider_reported_usage_and_never_hides_an_overrun() {
    let (b, store, c) = ledger("reconcile");
    b.set_budget("total", "", "month", "EUR", 10_000, None)
        .unwrap();
    let ctx1 = ctx("a", "t", "m");
    // Actual cost below the reservation frees the difference.
    let r = b.try_reserve("p", &est(5_000), &ctx1).unwrap();
    b.reconcile(
        &r,
        Some(Usage {
            input_tokens: 500,
            output_tokens: 750,
        }),
        Some(&price()),
    );
    assert_eq!(b.totals().unwrap(), (2_000, 0));
    // Provider-reported usage above the estimate is recorded in full and flagged.
    let r = b.try_reserve("p", &est(1_000), &ctx1).unwrap();
    b.reconcile(
        &r,
        Some(Usage {
            input_tokens: 1_000,
            output_tokens: 1_000,
        }),
        Some(&price()),
    );
    assert_eq!(b.totals().unwrap(), (5_000, 0));
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM usage WHERE overrun=1"),
        1
    );
    // Without usage the reserved amount is charged (flagged as estimated), never zero.
    let r = b.try_reserve("p", &est(700), &ctx1).unwrap();
    b.reconcile(&r, None, Some(&price()));
    assert_eq!(b.totals().unwrap().0, 5_700);
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM usage WHERE estimated=1"),
        1
    );
    // Settling twice, or settling a released reservation, changes nothing.
    b.reconcile(
        &r,
        Some(Usage {
            input_tokens: 9,
            output_tokens: 9,
        }),
        Some(&price()),
    );
    let r2 = b.try_reserve("p", &est(300), &ctx1).unwrap();
    b.release(&r2);
    b.reconcile(
        &r2,
        Some(Usage {
            input_tokens: 9,
            output_tokens: 9,
        }),
        Some(&price()),
    );
    assert_eq!(b.totals().unwrap(), (5_700, 0));
    assert_eq!(count(&store, "SELECT COUNT(*) FROM usage"), 3);
    // A reservation that expired before the call finished still records what was spent.
    let r3 = b.try_reserve("p", &est(400), &ctx1).unwrap();
    c.0.fetch_add(11 * 60 * 1000, Ordering::SeqCst);
    b.sweep().unwrap();
    b.reconcile(
        &r3,
        Some(Usage {
            input_tokens: 100,
            output_tokens: 100,
        }),
        Some(&price()),
    );
    assert_eq!(b.totals().unwrap().0, 5_700 + 300);
    // The price timestamp travels with the usage record.
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM usage WHERE price_as_of = 7"),
        4
    );
}

#[test]
fn the_safety_margin_covers_an_underestimated_input() {
    let (store, _) = temp_store("margin");
    let c = clock();
    let b = SqlBudget::new(store, c); // default margin 25 %
    b.set_budget("total", "", "month", "EUR", 100_000, None)
        .unwrap();
    let r = b
        .try_reserve("p", &est(1_000), &ctx("a", "t", "m"))
        .unwrap();
    assert_eq!(r.micros, 1_250);
}

#[test]
fn reservations_survive_a_crash_and_expire_on_their_own() {
    let (store, path) = temp_store("crash");
    let c = clock();
    let b = SqlBudget::new(store.clone(), c.clone());
    b.set_budget("total", "", "month", "EUR", 10_000, None)
        .unwrap();
    let mut b = b;
    b.margin_percent = 0;
    b.try_reserve("p", &est(6_000), &ctx("a", "t", "m"))
        .unwrap();
    // "Crash": every handle is dropped and the database is reopened.
    drop(b);
    drop(store);
    let store2 = Arc::new(jarvis_store::Store::open(&path).unwrap());
    let mut b2 = SqlBudget::new(store2, c.clone());
    b2.margin_percent = 0;
    assert_eq!(
        b2.totals().unwrap(),
        (0, 6_000),
        "the outstanding reservation still counts"
    );
    assert!(b2
        .try_reserve("p", &est(5_000), &ctx("a", "t2", "m"))
        .is_err());
    c.0.fetch_add(11 * 60 * 1000, Ordering::SeqCst);
    assert!(
        b2.try_reserve("p", &est(5_000), &ctx("a", "t2", "m"))
            .is_ok(),
        "an orphaned reservation frees itself"
    );
}

#[test]
fn no_budget_means_nothing_may_be_spent_and_the_default_config_is_zero() {
    let (b, _, _) = ledger("closed");
    assert_eq!(
        b.try_reserve("p", &est(1), &ctx("a", "t", "m"))
            .unwrap_err(),
        BudgetError::Exhausted("total: no budget configured".into())
    );
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/default.toml"),
    )
    .unwrap();
    let cfg = jarvis_config::load(&text).unwrap();
    assert_eq!(cfg.budget.monthly_limit, 0.0);
    b.apply_monthly_limit(cfg.budget.monthly_limit, &cfg.budget.currency)
        .unwrap();
    assert!(
        b.try_reserve("p", &est(1), &ctx("a", "t", "m")).is_err(),
        "the shipped default of 0 EUR blocks every cloud call"
    );
    b.apply_monthly_limit(1.5, "EUR").unwrap();
    assert!(b
        .try_reserve("p", &est(1_500_000), &ctx("a", "t", "m"))
        .is_ok());
    assert!(b.try_reserve("p", &est(1), &ctx("a", "t", "m")).is_err());
    for bad in [f64::NAN, -1.0, f64::INFINITY] {
        assert!(b.apply_monthly_limit(bad, "EUR").is_err());
    }
    assert!(
        b.set_budget("galaxy", "", "month", "EUR", 1, None).is_err()
            && b.set_budget("total", "", "century", "EUR", 1, None)
                .is_err()
    );
}

// ---- through the gateway ----

fn sql_gateway(
    tag: &str,
    limit: u64,
    transport: Arc<dyn Transport>,
) -> (
    jarvis_gateway::gateway::Gateway,
    Arc<jarvis_store::Store>,
    Arc<SqlBudget>,
) {
    let (store, _) = temp_store(tag);
    let c = clock();
    let mut b = SqlBudget::new(store.clone(), c.clone());
    b.margin_percent = 0;
    b.set_budget("total", "", "month", "EUR", limit, None)
        .unwrap();
    let b = Arc::new(b);
    let gw = gateway_with(
        &config_text(Some(&["openai", "anthropic"]), true),
        transport,
        b.clone(),
        c,
    );
    (gw, store, b)
}

fn fixture(step_for: &str, step: Step) -> Arc<jarvis_gateway::transport::FixtureTransport> {
    let t = Arc::new(jarvis_gateway::transport::FixtureTransport::default());
    t.always(step_for, step);
    t
}

fn over(id: &str) -> Options {
    Options {
        override_provider: Some(id.into()),
        agent: "tester".into(),
        task_id: "task-1".into(),
        ..Options::default()
    }
}

#[test]
fn a_successful_call_reserves_then_reconciles_with_the_provider_reported_usage() {
    let t = fixture(
        "openai.test",
        Step::Respond {
            status: 200,
            body: OPENAI.into(),
        },
    );
    let (gw, store, b) = sql_gateway("gw-ok", 1_000_000, t);
    let out = gw
        .generate(&GenRequest::text("hello"), &over("openai"), &mut |_| {})
        .unwrap();
    // openai fixture: 12 input + 7 output tokens at 2.5 / 10 EUR per Mtok = 30 + 70 micros.
    assert_eq!(out.cost.map(|m| m.micros), Some(100));
    assert_eq!(
        b.totals().unwrap(),
        (100, 0),
        "spent is the real cost; the reservation is gone"
    );
    let (state, actual): (String, i64) = store
        .read(|c| {
            c.query_row("SELECT state, actual_micros FROM reservations", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
        })
        .unwrap();
    assert_eq!((state.as_str(), actual), ("RECONCILED", 100));
    let (agent, task, model, est_flag): (String, String, String, i64) = store
        .read(|c| {
            c.query_row(
                "SELECT agent, task_id, model, estimated FROM usage",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
        })
        .unwrap();
    assert_eq!(
        (agent.as_str(), task.as_str(), model.as_str(), est_flag),
        ("tester", "task-1", "m-openai", 0)
    );
}

#[test]
fn failed_calls_release_their_reservation_and_only_the_successful_provider_is_charged() {
    let t = Arc::new(jarvis_gateway::transport::FixtureTransport::default());
    t.always(
        "anthropic.test",
        Step::Respond {
            status: 503,
            body: String::new(),
        },
    );
    t.always(
        "openai.test",
        Step::Respond {
            status: 200,
            body: OPENAI.into(),
        },
    );
    let (gw, store, b) = sql_gateway("gw-fail", 1_000_000, t);
    let out = gw
        .generate(
            &GenRequest::text("hello"),
            &Options {
                agent: "a".into(),
                task_id: "t".into(),
                ..Options::default()
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(out.provider, "openai");
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM reservations WHERE state='RELEASED'"
        ),
        2,
        "both failed attempts on the first provider were released"
    );
    assert_eq!(count(&store, "SELECT COUNT(*) FROM usage"), 1);
    assert_eq!(b.totals().unwrap(), (100, 0));
}

#[test]
fn a_stream_that_dies_after_output_is_charged_conservatively() {
    let t = fixture(
        "anthropic.test",
        Step::Respond {
            status: 200,
            body: ANTHROPIC_ERR_SSE.into(),
        },
    );
    let (gw, store, b) = sql_gateway("gw-mid", 1_000_000, t);
    let mut req = GenRequest::text("stream");
    req.stream = true;
    let e = gw
        .generate(&req, &over("anthropic"), &mut |_| {})
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    let (spent, reserved) = b.totals().unwrap();
    assert!(
        spent > 0 && reserved == 0,
        "partial output was produced, so the reservation is charged: spent {spent}"
    );
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM usage WHERE estimated=1"),
        1
    );
}

#[test]
fn an_exhausted_budget_keeps_cloud_providers_out_of_routing_without_any_call() {
    let t = fixture(
        "openai.test",
        Step::Respond {
            status: 200,
            body: OPENAI.into(),
        },
    );
    let (gw, store, _) = sql_gateway("gw-empty", 10, t.clone());
    // The local provider serves the request; every cloud provider is rejected for budget reasons.
    let out = gw
        .generate(&GenRequest::text("hello"), &Options::default(), &mut |_| {})
        .unwrap();
    assert_eq!(out.provider, "local-a");
    for id in ["openai", "anthropic"] {
        assert_eq!(
            out.decision.rejection(id),
            Some(jarvis_gateway::router::Reject::BudgetExhausted),
            "{id}"
        );
    }
    let e = gw
        .generate(&GenRequest::text("hello"), &over("openai"), &mut |_| {})
        .unwrap_err();
    assert_eq!(
        e.code,
        ErrorCode::PermissionDenied,
        "an override cannot spend money that is not there"
    );
    assert_eq!(t.total_calls(), 0);
    assert_eq!(count(&store, "SELECT COUNT(*) FROM reservations"), 0);
}

/// A transport that holds every request open until released, to create real overlap.
struct Gate {
    state: Mutex<(usize, bool)>, // (entered, released)
    cv: Condvar,
    calls: AtomicUsize,
}

impl Transport for Gate {
    fn send(&self, _: &HttpRequest) -> Result<HttpResponse, TransportError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        s.0 += 1;
        self.cv.notify_all();
        while !s.1 {
            s = self.cv.wait(s).unwrap();
        }
        Ok(HttpResponse {
            status: 200,
            body: OPENAI.into(),
        })
    }
}

#[test]
fn concurrency_caps_hold_through_the_gateway_while_calls_are_in_flight() {
    let gate = Arc::new(Gate {
        state: Mutex::new((0, false)),
        cv: Condvar::new(),
        calls: AtomicUsize::new(0),
    });
    let (gw, store, b) = sql_gateway("gw-conc", 10_000_000, gate.clone());
    b.set_budget("provider", "openai", "lifetime", "EUR", 10_000_000, Some(2))
        .unwrap();
    let gw = Arc::new(gw);
    let spawn = |n: usize| {
        let gw = gw.clone();
        std::thread::spawn(move || {
            gw.generate(
                &GenRequest::text("hello"),
                &Options {
                    override_provider: Some("openai".into()),
                    agent: "a".into(),
                    task_id: format!("t{n}"),
                    ..Options::default()
                },
                &mut |_| {},
            )
            .map(|o| o.provider)
        })
    };
    let (h1, h2) = (spawn(1), spawn(2));
    {
        let mut s = gate.state.lock().unwrap();
        while s.0 < 2 {
            s = gate.cv.wait(s).unwrap();
        }
    }
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM reservations WHERE state='RESERVED'"
        ),
        2
    );
    // Two calls are in flight: a third is refused before it reaches the transport.
    let third = gw.generate(
        &GenRequest::text("hello"),
        &Options {
            override_provider: Some("openai".into()),
            agent: "a".into(),
            task_id: "t3".into(),
            ..Options::default()
        },
        &mut |_| {},
    );
    assert!(third.is_err(), "the cap of 2 concurrent calls holds");
    assert_eq!(
        gate.calls.load(Ordering::SeqCst),
        2,
        "the refused call never left"
    );
    {
        let mut s = gate.state.lock().unwrap();
        s.1 = true;
        gate.cv.notify_all();
    }
    assert_eq!(h1.join().unwrap().unwrap(), "openai");
    assert_eq!(h2.join().unwrap().unwrap(), "openai");
    assert_eq!(b.totals().unwrap().1, 0);
    assert!(
        gw.generate(
            &GenRequest::text("hello"),
            &Options {
                override_provider: Some("openai".into()),
                agent: "a".into(),
                task_id: "t4".into(),
                ..Options::default()
            },
            &mut |_| {}
        )
        .is_ok(),
        "capacity returns when calls finish"
    );
}

#[test]
fn many_gateway_calls_in_parallel_never_overspend() {
    let t = fixture(
        "openai.test",
        Step::Respond {
            status: 200,
            body: OPENAI.into(),
        },
    );
    // Learn what one call reserves, then allow roughly four of them at once.
    let (gw, _, b) = sql_gateway("gw-par", 1, t.clone());
    let one = {
        let (store, _) = temp_store("gw-par-probe");
        let p = SqlBudget::new(store, clock());
        p.set_budget("total", "", "month", "EUR", u64::MAX / 4, None)
            .unwrap();
        let est = gw
            .registry
            .get("openai")
            .unwrap()
            .adapter
            .estimate(&GenRequest::text("hello"));
        p.try_reserve("openai", &est, &ctx("a", "t", "m-openai"))
            .unwrap()
            .micros
    };
    let limit = one * 4 + one / 2;
    b.set_budget("total", "", "month", "EUR", limit, None)
        .unwrap();
    let gw = Arc::new(gw);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let monitor = {
        let (b, stop) = (b.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let (s, r) = b.totals().unwrap();
                assert!(s + r <= limit, "spent {s} + reserved {r} > {limit}");
            }
        })
    };
    let hs: Vec<_> = (0..24)
        .map(|n| {
            let gw = gw.clone();
            std::thread::spawn(move || {
                gw.generate(
                    &GenRequest::text("hello"),
                    &Options {
                        override_provider: Some("openai".into()),
                        agent: "a".into(),
                        task_id: format!("t{n}"),
                        ..Options::default()
                    },
                    &mut |_| {},
                )
                .is_ok()
            })
        })
        .collect();
    let ok = hs
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(|x| *x)
        .count();
    stop.store(true, Ordering::SeqCst);
    monitor.join().unwrap();
    let (spent, reserved) = b.totals().unwrap();
    assert!(
        ok >= 1 && spent == ok as u64 * 100 && reserved == 0 && spent <= limit,
        "{ok} calls succeeded, spent {spent}"
    );
    let _ = Reservation {
        id: String::new(),
        micros: 0,
        currency: String::new(),
        provider: String::new(),
        model: String::new(),
        agent: String::new(),
        task_id: String::new(),
    };
}
