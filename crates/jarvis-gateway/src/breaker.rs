//! Per-provider circuit breaker: closed, open (fail fast), half-open (one trial call).

#[derive(Clone, Copy, Debug)]
pub struct BreakerCfg {
    /// Consecutive failed requests that open the circuit.
    pub threshold: u32,
    pub cooldown_ms: u64,
}

impl Default for BreakerCfg {
    fn default() -> Self {
        Self {
            threshold: 3,
            cooldown_ms: 30_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum St {
    Closed,
    Open { since: u64 },
    HalfOpen { trial_in_flight: bool },
}

#[derive(Debug)]
pub struct Breaker {
    cfg: BreakerCfg,
    st: St,
    failures: u32,
}

impl Breaker {
    pub fn new(cfg: BreakerCfg) -> Self {
        Self {
            cfg,
            st: St::Closed,
            failures: 0,
        }
    }

    /// Would a call be allowed now? (no state change; used by routing)
    pub fn peek(&self, now: u64) -> bool {
        match self.st {
            St::Closed => true,
            St::Open { since } => now >= since.saturating_add(self.cfg.cooldown_ms),
            St::HalfOpen { trial_in_flight } => !trial_in_flight,
        }
    }

    /// Start a call: after the cooldown exactly one trial call is let through.
    pub fn allow(&mut self, now: u64) -> bool {
        match self.st {
            St::Closed => true,
            St::Open { since } if now >= since.saturating_add(self.cfg.cooldown_ms) => {
                self.st = St::HalfOpen {
                    trial_in_flight: true,
                };
                true
            }
            St::Open { .. } => false,
            St::HalfOpen { trial_in_flight } => {
                if trial_in_flight {
                    false
                } else {
                    self.st = St::HalfOpen {
                        trial_in_flight: true,
                    };
                    true
                }
            }
        }
    }

    pub fn record_success(&mut self) {
        self.st = St::Closed;
        self.failures = 0;
    }

    pub fn record_failure(&mut self, now: u64) {
        match self.st {
            St::HalfOpen { .. } => self.st = St::Open { since: now },
            St::Open { .. } => {}
            St::Closed => {
                self.failures += 1;
                if self.failures >= self.cfg.threshold {
                    self.st = St::Open { since: now };
                }
            }
        }
    }

    /// Open the circuit immediately (credential rejected: no point retrying until fixed).
    pub fn trip(&mut self, now: u64) {
        self.st = St::Open { since: now };
    }

    pub fn is_open(&self) -> bool {
        !matches!(self.st, St::Closed)
    }

    pub fn name(&self) -> &'static str {
        match self.st {
            St::Closed => "closed",
            St::Open { .. } => "open",
            St::HalfOpen { .. } => "half-open",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_after_threshold_fails_fast_then_recovers_through_a_single_trial() {
        let mut b = Breaker::new(BreakerCfg {
            threshold: 2,
            cooldown_ms: 100,
        });
        assert!(b.allow(0));
        b.record_failure(0);
        assert!(
            b.allow(1) && b.name() == "closed",
            "one failure does not open it"
        );
        b.record_failure(1);
        assert_eq!(b.name(), "open");
        assert!(!b.allow(50) && !b.peek(50), "fail fast during the cooldown");
        assert!(b.peek(101));
        assert!(b.allow(101), "after the cooldown one trial is allowed");
        assert_eq!(b.name(), "half-open");
        assert!(!b.allow(102) && !b.peek(102), "only one trial at a time");
        b.record_failure(103);
        assert_eq!(b.name(), "open");
        assert!(
            !b.allow(150),
            "a failed trial restarts the cooldown from its failure"
        );
        assert!(b.allow(203));
        b.record_success();
        assert!(b.allow(204) && b.name() == "closed" && !b.is_open());
    }

    #[test]
    fn success_resets_the_failure_count_and_trip_opens_immediately() {
        let mut b = Breaker::new(BreakerCfg {
            threshold: 2,
            cooldown_ms: 100,
        });
        b.record_failure(0);
        b.record_success();
        b.record_failure(1);
        assert_eq!(b.name(), "closed", "failures must be consecutive");
        b.trip(2);
        assert!(!b.allow(3));
    }
}
