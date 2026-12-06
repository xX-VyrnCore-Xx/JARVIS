//! JARVIS speaks up (ADR-029): a decision that waits is raised again, not too often; the briefing is
//! given once, only with the owner's proactive switch on, in the owner's language, and says counts only.

use jarvis_core::approvals::Ask;
use jarvis_core::attention::{
    briefing_text, briefing_text_at, Lang, Watch, LONG_RUNNING_MS, REMIND_AFTER_MS, REMIND_EVERY_MS,
};
use jarvis_core::converse::Say;
use jarvis_core::policy::Gate;
use jarvis_core::recovery::{Incident, Notice, Notifier};
use jarvis_core::{Core, CoreConfig};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

static NOW: AtomicI64 = AtomicI64::new(1_000_000);

#[derive(Default)]
struct Rec(Mutex<Vec<String>>);
impl Notifier for Rec {
    fn channel(&self) -> &str {
        "test"
    }
    fn notify(&self, _: &Incident) -> Result<(), String> {
        Ok(())
    }
    fn notice(&self, n: &Notice) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .push(format!("{}|{}", n.kind, n.text));
        Ok(())
    }
}

#[derive(Default)]
struct Voice(Mutex<Vec<String>>);
impl Say for Voice {
    fn say(&self, t: &str) -> Result<(), jarvis_contracts::JarvisError> {
        self.0.lock().unwrap().push(t.into());
        Ok(())
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jat-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(tag: &str, rec: Arc<Rec>) -> Arc<Core> {
    let mut c = CoreConfig::new(&tmp(tag), Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c.proactive_allowed = true;
    // The notice policy groups a burst of one kind by this clock; the test moves it with the ticks.
    c.clock =
        jarvis_core::notice_policy::SharedClock(Arc::new(|| (NOW.load(Ordering::SeqCst), 720)));
    Core::start_with(c, Gate::default(), rec).unwrap()
}

#[test]
fn the_briefing_says_counts_in_the_owners_language() {
    assert_eq!(
        briefing_text(Lang::It, 2, 0, 1),
        "Ciao. Ci sono 2 decisioni in attesa, nessun lavoro in corso e un problema da guardare."
    );
    assert_eq!(
        briefing_text(Lang::En, 0, 3, 0),
        "Hello. There are no decisions waiting, 3 running and no problems."
    );
}

#[test]
fn a_waiting_decision_is_raised_again_after_five_minutes_and_then_every_fifteen() {
    let rec = Arc::new(Rec::default());
    let core = start("remind", rec.clone());
    core.request_approval(&Ask {
        actor: "worker",
        tool: "tool.delete",
        target: "/tmp/jat-nothing",
        risk: "R3",
        summary: "delete a file",
        task_id: None,
    })
    .unwrap();
    let before = rec.0.lock().unwrap().len(); // the first notice, from the request itself
    let mut w = Watch::default();
    let t0 = 1_000_000;
    core.attention_tick(&mut w, t0, Lang::En);
    core.attention_tick(&mut w, t0 + REMIND_AFTER_MS - 1, Lang::En);
    assert_eq!(rec.0.lock().unwrap().len(), before, "too early");
    NOW.store(t0 + REMIND_AFTER_MS, Ordering::SeqCst);
    core.attention_tick(&mut w, t0 + REMIND_AFTER_MS, Lang::En);
    assert_eq!(rec.0.lock().unwrap().len(), before + 1);
    assert!(rec
        .0
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .contains("Still waiting for your decision: tool.delete"));
    NOW.store(t0 + REMIND_AFTER_MS + 60_000, Ordering::SeqCst);
    core.attention_tick(&mut w, t0 + REMIND_AFTER_MS + 60_000, Lang::En);
    assert_eq!(rec.0.lock().unwrap().len(), before + 1, "not again at once");
    NOW.store(t0 + REMIND_AFTER_MS + REMIND_EVERY_MS, Ordering::SeqCst);
    core.attention_tick(&mut w, t0 + REMIND_AFTER_MS + REMIND_EVERY_MS, Lang::En);
    assert_eq!(rec.0.lock().unwrap().len(), before + 2);
    core.shutdown();
}

#[test]
fn the_briefing_is_given_once_and_only_with_the_proactive_switch_on() {
    let core = start("brief", Arc::new(Rec::default()));
    let voice = Arc::new(Voice::default());
    core.set_speaker(voice.clone());
    let mut w = Watch::default();
    for i in 0..3 {
        core.attention_tick(&mut w, 1_000 + i, Lang::En);
    }
    assert!(voice.0.lock().unwrap().is_empty(), "switch off: silent");
    core.set_proactive(true).unwrap();
    core.attention_tick(&mut w, 2_000, Lang::En);
    core.attention_tick(&mut w, 3_000, Lang::En);
    let said = voice.0.lock().unwrap().clone();
    assert_eq!(
        said,
        vec!["Hello. There are no decisions waiting, nothing running and no problems.".to_string()]
    );
    let caps = core.captions(0);
    assert!(caps["captions"]
        .to_string()
        .contains("no decisions waiting"));
    core.shutdown();
}

#[test]
fn the_greeting_follows_the_time_of_day_in_each_language() {
    let at = |lang, h: u16| briefing_text_at(lang, Some(h * 60 + 5), 0, 0, 0);
    assert!(at(Lang::It, 8).starts_with("Buongiorno. "));
    assert!(at(Lang::It, 15).starts_with("Buon pomeriggio. "));
    assert!(at(Lang::It, 21).starts_with("Buonasera. "));
    assert!(
        at(Lang::It, 3).starts_with("Buonasera. "),
        "small hours: still the evening greeting"
    );
    assert!(at(Lang::En, 8).starts_with("Good morning. "));
    assert!(at(Lang::En, 13).starts_with("Good afternoon. "));
    assert!(at(Lang::En, 22).starts_with("Good evening. "));
    assert!(briefing_text_at(Lang::En, None, 0, 0, 0).starts_with("Hello. "));
}

#[test]
fn a_task_that_runs_for_ten_minutes_is_mentioned_once() {
    let rec = Arc::new(Rec::default());
    let core = start("long", rec.clone());
    core.submit("20000", "slow", 60_000).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700)); // the worker picks it up
    let mut w = Watch::default();
    let t0 = 5_000_000;
    let count = |rec: &Rec| {
        rec.0
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.contains("running for over 10 minutes"))
            .count()
    };
    core.attention_tick(&mut w, t0, Lang::En);
    core.attention_tick(&mut w, t0 + LONG_RUNNING_MS - 1, Lang::En);
    assert_eq!(count(&rec), 0, "too early");
    NOW.store(t0 + LONG_RUNNING_MS, Ordering::SeqCst);
    core.attention_tick(&mut w, t0 + LONG_RUNNING_MS, Lang::En);
    assert_eq!(count(&rec), 1);
    NOW.store(t0 + 2 * LONG_RUNNING_MS, Ordering::SeqCst);
    core.attention_tick(&mut w, t0 + 2 * LONG_RUNNING_MS, Lang::En);
    assert_eq!(count(&rec), 1, "only once per task");
    core.shutdown();
}
