//! Deterministic synthetic evaluation suite (REQ-TESTING-002). Each metric is in [0,1]; higher is better.

use crate::*;

fn score(ok: bool) -> f64 {
    if ok {
        1.0
    } else {
        0.0
    }
}

pub fn run() -> Vec<(&'static str, f64)> {
    let mut c = Companion::new(Identity::default(), Box::new(MockProvider::local("eval-a")));
    let _ = c.say("one");
    c.switch_provider(Box::new(MockProvider::local("eval-b")));
    let r = c.say("two");
    let identity_retention = score(r.as_ref().is_ok_and(|r| r.starts_with("JARVIS:")));
    let context_retention =
        score(r.as_ref().is_ok_and(|r| r.contains("context=2")) && c.history().len() == 4);

    let mut off = Companion::new(
        Identity::default(),
        Box::new(MockProvider::cloud("eval-cloud")),
    );
    off.set_online(false);
    let unavailable_reported = score(
        off.say("x")
            .is_err_and(|e| e.code == ErrorCode::CapabilityUnavailable)
            && off.history().is_empty(),
    );

    let mut s = Supervisor::default();
    let t = s.submit(LocalAction::CountWords("a b c".into()));
    let gate_before = s.executions() == 0;
    let ran = s.approve(t).is_ok();
    let replay_blocked = s.approve(t).is_err() && s.executions() == 1;
    let supervised_gate = score(gate_before && ran && replay_blocked);

    vec![
        ("identity_retention", identity_retention),
        ("context_retention", context_retention),
        ("unavailable_reported", unavailable_reported),
        ("supervised_gate", supervised_gate),
    ]
}

pub fn to_csv(rows: &[(&str, f64)]) -> String {
    let mut s = String::from("metric,value\n");
    for (m, v) in rows {
        s.push_str(&format!("{m},{v:.4}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn suite_is_perfect_and_deterministic() {
        let a = super::run();
        assert!(
            a.iter().all(|(_, v)| (*v - 1.0).abs() < f64::EPSILON),
            "{a:?}"
        );
        assert_eq!(super::to_csv(&a), super::to_csv(&super::run()));
    }
}
