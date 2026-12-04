//! Free-credit quotas (owner decision D2): requests and tokens per window, money never touched.

mod support;

use jarvis_gateway::credits::{FreeCredits, FREE};
use jarvis_gateway::router::{BudgetCtx, BudgetVerdict, BudgetView, Reservation};
use jarvis_gateway::types::{Estimate, Money, Price, Usage};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use support::*;

const DAY: u64 = 86_400_000;

/// The money budget: counts how often it is asked, and refuses everything (default 0, fail closed).
#[derive(Default)]
struct Money0(AtomicUsize);
impl BudgetView for Money0 {
    fn verdict(&self, _: &str, _: &Estimate, _: &BudgetCtx) -> BudgetVerdict {
        self.0.fetch_add(1, Ordering::SeqCst);
        BudgetVerdict::Exhausted
    }
    fn reserve(
        &self,
        _: &str,
        _: &Estimate,
        _: &BudgetCtx,
    ) -> Result<Option<Reservation>, BudgetVerdict> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(BudgetVerdict::Exhausted)
    }
    fn reconcile(&self, _: &Reservation, _: Option<Usage>, _: Option<&Price>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn release(&self, _: &Reservation) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn est(tokens: u64) -> Estimate {
    Estimate {
        input_tokens: tokens / 2,
        max_output_tokens: tokens - tokens / 2,
        max_cost: Some(Money {
            micros: 5,
            currency: "EUR".into(),
        }),
    }
}

fn ctx() -> BudgetCtx {
    BudgetCtx {
        agent: "a".into(),
        task_id: "t".into(),
        model: "m".into(),
    }
}

fn setup(tag: &str) -> (FreeCredits, Arc<Money0>, Arc<ManualClock>) {
    let (store, _) = temp_store(tag);
    let clock = Arc::new(ManualClock(std::sync::atomic::AtomicU64::new(
        1_796_209_414_000,
    )));
    let money = Arc::new(Money0::default());
    (
        FreeCredits::new(store, clock.clone(), money.clone()),
        money,
        clock,
    )
}

#[test]
fn free_credits_cap_requests_and_tokens_and_never_touch_the_money_budget() {
    let (fc, money, clock) = setup("credits");
    assert!(fc.set_quota("", "day", 1, 1).is_err());
    assert!(fc.set_quota("nvidia-nim", "year", 1, 1).is_err());

    // A provider without a quota goes to the money budget, which refuses it: fail closed.
    assert_eq!(
        fc.verdict("nvidia-nim", &est(100), &ctx()),
        BudgetVerdict::Exhausted
    );
    assert_eq!(
        fc.reserve("nvidia-nim", &est(100), &ctx()).unwrap_err(),
        BudgetVerdict::Exhausted
    );
    let asked = money.0.load(Ordering::SeqCst);
    assert_eq!(asked, 2);

    // With a quota (3 requests, 1000 tokens a day) the provider is governed by credits alone.
    fc.set_quota("nvidia-nim", "day", 3, 1000).unwrap();
    assert_eq!(
        fc.verdict("nvidia-nim", &est(100), &ctx()),
        BudgetVerdict::Ok
    );
    let a = fc
        .reserve("nvidia-nim", &est(400), &ctx())
        .unwrap()
        .unwrap();
    assert_eq!((a.micros, a.currency.as_str()), (0, FREE));
    let b = fc
        .reserve("nvidia-nim", &est(400), &ctx())
        .unwrap()
        .unwrap();

    // Tokens: 800 are claimed, 400 more would pass 1000.
    assert_eq!(
        fc.reserve("nvidia-nim", &est(400), &ctx()).unwrap_err(),
        BudgetVerdict::Exhausted
    );
    assert_eq!(
        fc.verdict("nvidia-nim", &est(400), &ctx()),
        BudgetVerdict::Exhausted
    );

    // Giving one back frees its share; settling with real (smaller) usage frees the difference.
    fc.release(&b);
    fc.reconcile(
        &a,
        Some(Usage {
            input_tokens: 50,
            output_tokens: 30,
        }),
        None,
    );
    let v = fc.view().unwrap();
    assert_eq!(
        (
            v[0].requests,
            v[0].tokens,
            v[0].max_requests,
            v[0].max_tokens
        ),
        (1, 80, 3, 1000)
    );

    // Requests: three in the day and the fourth is refused even though tokens remain.
    for _ in 0..2 {
        let r = fc.reserve("nvidia-nim", &est(10), &ctx()).unwrap().unwrap();
        fc.reconcile(&r, None, None); // no usage reported: the estimate is counted, never nothing
    }
    assert_eq!(fc.view().unwrap()[0].tokens, 80 + 20);
    assert_eq!(
        fc.reserve("nvidia-nim", &est(10), &ctx()).unwrap_err(),
        BudgetVerdict::Exhausted
    );

    // The next day starts clean.
    clock.0.fetch_add(DAY, Ordering::SeqCst);
    assert_eq!(fc.view().unwrap()[0].requests, 0);
    assert!(fc
        .reserve("nvidia-nim", &est(10), &ctx())
        .unwrap()
        .is_some());

    // A quota of zero blocks everything, and a reservation nobody settles stops counting when its time is up.
    fc.set_quota("other", "day", 0, 0).unwrap();
    assert_eq!(
        fc.reserve("other", &est(1), &ctx()).unwrap_err(),
        BudgetVerdict::Exhausted
    );
    fc.set_quota("slow", "day", 1, 100).unwrap();
    assert!(fc.reserve("slow", &est(10), &ctx()).unwrap().is_some());
    assert!(fc.reserve("slow", &est(10), &ctx()).is_err());
    clock.0.fetch_add(11 * 60 * 1000, Ordering::SeqCst);
    assert!(fc.reserve("slow", &est(10), &ctx()).unwrap().is_some());

    // Through all of this the money budget was only asked about the unconfigured provider.
    assert_eq!(money.0.load(Ordering::SeqCst), asked);
}
