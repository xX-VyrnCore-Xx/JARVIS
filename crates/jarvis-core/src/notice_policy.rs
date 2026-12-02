//! What reaches the owner's screen, and when (REQ-AMBIENT-ASSISTANT-001): every notice has a priority,
//! quiet hours hold back everything that is not critical, and a burst of the same kind becomes one
//! notice with a count. Held-back and grouped notices are not lost: they stay in the durable log (kind
//! and reason only, never the text), in the snapshot and in the menu bar; only the banner is skipped.
//!
//! Incidents are critical and are never held back or grouped.

use crate::recovery::{Incident, Notice, Notifier};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Notices of one kind within this long of the last banner are grouped.
pub const GROUP_WINDOW_MS: i64 = 60_000;

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
pub enum Priority {
    Low,
    Normal,
    Critical,
}

/// How urgent a kind of notice is. Unknown kinds are low, so a new kind can never be loud by accident.
pub fn priority(kind: &str) -> Priority {
    match kind {
        "incident" | "critical" => Priority::Critical,
        "approval" => Priority::Normal,
        _ => Priority::Low,
    }
}

/// The wall clock the policy reads: unix milliseconds and the minute of the local day (0 to 1439).
pub type Clock = dyn Fn() -> (i64, u16) + Send + Sync;

/// A clock the configuration can carry (it prints as an opaque value).
#[derive(Clone)]
pub struct SharedClock(pub Arc<Clock>);

impl std::fmt::Debug for SharedClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedClock")
    }
}

/// The real clock: local time from `/bin/date`, which knows the time zone and daylight saving.
pub fn system_clock() -> SharedClock {
    SharedClock(Arc::new(|| {
        let now = jarvis_contracts::now_unix_ms();
        let minute = std::process::Command::new("/bin/date")
            .arg("+%H %M")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|t| {
                let mut it = t.split_whitespace().map(|x| x.parse::<u16>().ok());
                Some(it.next()?? * 60 + it.next()??)
            })
            .unwrap_or(720); // unknown: midday, so nothing is held back by a broken clock
        (now, minute)
    }))
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Quiet {
    pub enabled: bool,
    /// Minutes since local midnight; the window runs from `start` (included) to `end` (excluded) and
    /// may cross midnight. Equal values mean no window.
    pub start: u16,
    pub end: u16,
}

impl Quiet {
    pub fn covers(&self, minute: u16) -> bool {
        if !self.enabled || self.start == self.end {
            return false;
        }
        if self.start < self.end {
            (self.start..self.end).contains(&minute)
        } else {
            minute >= self.start || minute < self.end
        }
    }
}

pub fn settings(store: &Store) -> Quiet {
    store
        .read(|c| {
            c.query_row(
                "SELECT quiet_enabled, quiet_start, quiet_end FROM notify_settings WHERE id=1",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
        })
        .map_or(
            Quiet {
                enabled: false,
                start: 1320,
                end: 420,
            },
            |(e, s, n)| Quiet {
                enabled: e == 1,
                start: s as u16,
                end: n as u16,
            },
        )
}

/// "22:30" to minutes of the day.
pub fn parse_time(t: &str) -> Result<u16, JarvisError> {
    let bad = || {
        JarvisError::new(
            ErrorCode::InvalidArgument,
            "a time is HH:MM, 00:00 to 23:59",
        )
    };
    let (h, m) = t.split_once(':').ok_or_else(bad)?;
    let (h, m): (u16, u16) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 23 || m > 59 || t.len() != 5 {
        return Err(bad());
    }
    Ok(h * 60 + m)
}

pub fn format_time(m: u16) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// Owner action.
pub fn set_quiet(
    store: &Store,
    enabled: Option<bool>,
    start: Option<&str>,
    end: Option<&str>,
) -> Result<(), JarvisError> {
    let cur = settings(store);
    let next = Quiet {
        enabled: enabled.unwrap_or(cur.enabled),
        start: start.map(parse_time).transpose()?.unwrap_or(cur.start),
        end: end.map(parse_time).transpose()?.unwrap_or(cur.end),
    };
    store.write(|tx| {
        tx.execute(
            "UPDATE notify_settings SET quiet_enabled=?1, quiet_start=?2, quiet_end=?3 WHERE id=1",
            (i64::from(next.enabled), next.start, next.end),
        )?;
        jarvis_store::events::publish_in(
            tx,
            "notify",
            "notify.settings",
            json!({"quiet": next.enabled}).to_string().as_bytes(),
        )?;
        Ok(())
    })
}

#[derive(Default)]
struct Group {
    last_banner_ms: i64,
    held: u32,
}

/// Wraps the real notifier with the policy.
pub struct NoticePolicy {
    inner: Arc<dyn Notifier>,
    store: Arc<Store>,
    clock: Arc<Clock>,
    groups: Mutex<HashMap<String, Group>>,
}

impl NoticePolicy {
    pub fn new(inner: Arc<dyn Notifier>, store: Arc<Store>, clock: Arc<Clock>) -> Self {
        NoticePolicy {
            inner,
            store,
            clock,
            groups: Mutex::new(HashMap::new()),
        }
    }

    fn record(&self, kind: &str, outcome: &str, n: u32) {
        let _ = self.store.write(|tx| {
            jarvis_store::events::publish_in(
                tx,
                "notify",
                &format!("notice.{outcome}"),
                json!({"kind": kind, "count": n}).to_string().as_bytes(),
            )?;
            Ok(())
        });
    }
}

impl Notifier for NoticePolicy {
    fn channel(&self) -> &str {
        self.inner.channel()
    }

    /// Incidents are critical: always delivered.
    fn notify(&self, incident: &Incident) -> Result<(), String> {
        self.inner.notify(incident)
    }

    fn notice(&self, n: &Notice) -> Result<(), String> {
        let (now, minute) = (self.clock)();
        if priority(&n.kind) < Priority::Critical && settings(&self.store).covers(minute) {
            self.record(&n.kind, "held_quiet_hours", 1);
            return Ok(());
        }
        let mut groups = self
            .groups
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let g = groups.entry(n.kind.clone()).or_default();
        if priority(&n.kind) < Priority::Critical
            && g.last_banner_ms != 0
            && now - g.last_banner_ms < GROUP_WINDOW_MS
        {
            g.held += 1;
            drop(groups);
            self.record(&n.kind, "grouped", 1);
            return Ok(());
        }
        let held = std::mem::take(&mut g.held);
        g.last_banner_ms = now;
        drop(groups);
        let shown = if held > 0 {
            Notice {
                kind: n.kind.clone(),
                text: format!("{} (+{held} similar)", n.text),
            }
        } else {
            n.clone()
        };
        self.inner.notice(&shown)
    }
}
