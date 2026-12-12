//! AI analytics: what was used (tokens in and out per model and agent), and what the same tokens would have
//! cost at Claude's list prices. Synthetic ledger rows only; no model is called.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

fn start(tag: &str) -> Arc<Core> {
    let d = std::env::temp_dir().join(format!("jan-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let d = std::fs::canonicalize(&d).unwrap();
    let mut c = CoreConfig::new(&d, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

fn row(core: &Core, provider: &str, agent: &str, at: i64, inp: i64, out: i64, state: &str) {
    core.store()
        .write(|tx| {
            tx.execute(
                "INSERT INTO gw_free_ledger(provider, model, agent, task_id, at, est_tokens, input_tokens, output_tokens, state, expires_at)
                 VALUES (?1, 'm', ?2, 't', ?3, ?4, ?4, ?5, ?6, ?3)",
                (provider, agent, at, inp, out, state),
            )
            .map(|_| ())
        })
        .unwrap();
}

fn find<'a>(list: &'a Value, key: &str, val: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|x| x[key] == val)
        .unwrap_or_else(|| panic!("no {key}={val} in {list}"))
}

#[test]
fn an_empty_ledger_gives_zeros_and_the_price_table() {
    let core = start("empty");
    let a = core.ai_analytics().unwrap();
    assert_eq!(a["today"]["requests"], 0);
    assert_eq!(a["month"]["input_tokens"], 0);
    assert_eq!(a["currency"], "USD");
    assert!(a["prices_as_of"].as_str().unwrap().starts_with("2026-"));
    assert_eq!(
        find(&a["prices"], "id", "claude-sonnet-5-5")["input_micros_per_mtok"],
        2_000_000
    );
    assert_eq!(a["projection"]["month_micros_mixed"], 0);
}

#[test]
fn tokens_are_summed_per_model_and_only_settled_rows_count() {
    let core = start("sum");
    let now = jarvis_contracts::now_unix_ms();
    row(
        &core,
        "nvidia-nim-fast",
        "conversation",
        now,
        1_000_000,
        500_000,
        "RECONCILED",
    );
    row(
        &core,
        "nvidia-nim-strong",
        "proactive",
        now,
        2_000_000,
        1_000_000,
        "RECONCILED",
    );
    row(
        &core,
        "nvidia-nim",
        "conversation",
        now,
        999,
        999,
        "RELEASED",
    );
    row(&core, "nvidia-nim", "conversation", now, 999, 0, "RESERVED");
    let a = core.ai_analytics().unwrap();
    let t = &a["today"];
    assert_eq!(t["requests"], 2);
    assert_eq!(t["input_tokens"], 3_000_000);
    assert_eq!(t["output_tokens"], 1_500_000);
    assert_eq!(
        find(&t["by_agent"], "agent", "proactive")["input_tokens"],
        2_000_000
    );
    assert_eq!(
        find(&t["by_model"], "provider", "nvidia-nim-fast")["tier"],
        "fast"
    );
}

#[test]
fn the_same_tokens_are_priced_at_each_claude_model() {
    let core = start("price");
    let now = jarvis_contracts::now_unix_ms();
    row(
        &core,
        "nvidia-nim",
        "conversation",
        now,
        1_000_000,
        1_000_000,
        "RECONCILED",
    );
    let a = core.ai_analytics().unwrap();
    let c = &a["today"]["claude"];
    // 1M in + 1M out: Sonnet 5.5 is $2 + $10, Opus 5.5 $4 + $20, Haiku 5.5 $0.10 + $0.50, Fable 5.2 $8 + $40.
    assert_eq!(
        find(c, "id", "claude-sonnet-5-5")["cost_micros"],
        12_000_000
    );
    assert_eq!(find(c, "id", "claude-opus-5-5")["cost_micros"], 24_000_000);
    assert_eq!(find(c, "id", "claude-haiku-5-5")["cost_micros"], 600_000);
    assert_eq!(find(c, "id", "claude-fable-5-2")["cost_micros"], 48_000_000);
}

#[test]
fn the_mixed_cost_follows_the_tier_the_orchestrator_chose() {
    let core = start("mixed");
    let now = jarvis_contracts::now_unix_ms();
    row(
        &core,
        "nvidia-nim-fast",
        "conversation",
        now,
        1_000_000,
        0,
        "RECONCILED",
    ); // Haiku 5.5: $0.10
    row(
        &core,
        "nvidia-nim",
        "conversation",
        now,
        1_000_000,
        0,
        "RECONCILED",
    ); // Sonnet 5.5: $2
    row(
        &core,
        "nvidia-nim-strong",
        "conversation",
        now,
        1_000_000,
        0,
        "RECONCILED",
    ); // Opus 5.5: $4
    let a = core.ai_analytics().unwrap();
    assert_eq!(a["today"]["mixed_cost_micros"], 6_100_000);
}

#[test]
fn small_amounts_round_up_never_to_zero() {
    let core = start("round");
    let now = jarvis_contracts::now_unix_ms();
    row(&core, "nvidia-nim", "conversation", now, 1, 1, "RECONCILED");
    let a = core.ai_analytics().unwrap();
    assert!(
        find(&a["today"]["claude"], "id", "claude-haiku-5-5")["cost_micros"]
            .as_u64()
            .unwrap()
            >= 1
    );
}

#[test]
fn the_projection_scales_the_recent_average_to_thirty_days() {
    let core = start("proj");
    let now = jarvis_contracts::now_unix_ms();
    let day = 86_400_000;
    // 2 days of data (the oldest row is 1.5 days ago): 2M in, 0 out in total -> 1M/day -> 30M a month.
    row(
        &core,
        "nvidia-nim",
        "conversation",
        now - day * 3 / 2,
        1_000_000,
        0,
        "RECONCILED",
    );
    row(
        &core,
        "nvidia-nim",
        "conversation",
        now,
        1_000_000,
        0,
        "RECONCILED",
    );
    let a = core.ai_analytics().unwrap();
    assert_eq!(a["projection"]["basis_days"], 2);
    assert_eq!(a["projection"]["month_input_tokens"], 30_000_000);
    // 30M tokens in at Sonnet 5.5 ($2 / 1M) = $60.
    assert_eq!(
        find(&a["projection"]["claude"], "id", "claude-sonnet-5-5")["cost_micros"],
        60_000_000
    );
}

#[test]
fn a_monthly_budget_is_kept_and_compared_with_the_projection() {
    let core = start("budget");
    let now = jarvis_contracts::now_unix_ms();
    row(
        &core,
        "nvidia-nim",
        "conversation",
        now,
        1_000_000,
        0,
        "RECONCILED",
    );
    assert_eq!(core.ai_analytics().unwrap()["budget_micros"], 0);
    core.ai_set_budget_usd(50.0).unwrap();
    let a = core.ai_analytics().unwrap();
    assert_eq!(a["budget_micros"], 50_000_000);
    // 1M tokens in a day -> 30M a month at Sonnet 5.5 = $60 against $50: 120 %.
    assert_eq!(
        find(&a["projection"]["claude"], "id", "claude-sonnet-5-5")["budget_pct"],
        120
    );
    assert!(core.ai_set_budget_usd(-1.0).is_err());
    assert!(core.ai_set_budget_usd(f64::NAN).is_err());
    assert!(core.ai_set_budget_usd(2_000_000.0).is_err());
    core.ai_set_budget_usd(0.0).unwrap();
    assert_eq!(core.ai_analytics().unwrap()["budget_micros"], 0);
}
