//! Dot's inbox (ADR-044, slice 1): notes are text only, limited, listed newest first and dismissed by the owner.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{Model, Turn};
use jarvis_core::dot::Pass;
use jarvis_core::policy::Gate;
use jarvis_core::proactive::{Limits, Proactive};
use jarvis_core::{Core, CoreConfig};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jdot-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

#[test]
fn notes_are_listed_newest_first_and_dismissed_by_the_owner() {
    let core = start(&tmp("list"));
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
    let a = core
        .dot_note("note", "First", "one\ntwo", &["calendar"])
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let b = core.dot_note("reminder", "Second", "", &[]).unwrap();
    let list = core.dot_inbox().unwrap();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["id"], b);
    assert_eq!(list[1]["id"], a);
    assert_eq!(list[1]["body"], "one\ntwo");
    assert_eq!(list[1]["sources"][0], "calendar");
    core.dot_dismiss(&b).unwrap();
    let after = core.dot_inbox().unwrap();
    assert_eq!(after.as_array().unwrap().len(), 1);
    assert_eq!(after[0]["id"], a);
}

#[test]
fn text_that_could_carry_markup_or_overflow_is_refused() {
    let core = start(&tmp("bad"));
    assert!(core.dot_note("action", "x", "", &[]).is_err());
    assert!(core.dot_note("note", "", "", &[]).is_err());
    assert!(core.dot_note("note", "a\nb", "", &[]).is_err());
    assert!(core.dot_note("note", &"x".repeat(121), "", &[]).is_err());
    assert!(core.dot_note("note", "ok", &"x".repeat(601), &[]).is_err());
    assert!(core.dot_note("note", "ok", "bell\u{7}", &[]).is_err());
    assert!(core
        .dot_note("note", "ok", "", &["a", "b", "c", "d", "e", "f"])
        .is_err());
    assert!(core.dot_note("note", "ok", "", &["bad\nsource"]).is_err());
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
}

#[test]
fn the_inbox_holds_at_most_200_waiting_notes() {
    let core = start(&tmp("full"));
    let mut first = String::new();
    for i in 0..200 {
        let id = core.dot_note("note", &format!("n{i}"), "", &[]).unwrap();
        if i == 0 {
            first = id;
        }
    }
    assert!(core.dot_note("note", "one too many", "", &[]).is_err());
    core.dot_dismiss(&first).unwrap();
    assert!(core.dot_note("note", "fits now", "", &[]).is_ok());
}

#[test]
fn a_due_reminder_is_announced_once_and_a_future_one_is_not() {
    let core = start(&tmp("remind"));
    let now = jarvis_contracts::now_unix_ms();
    core.test_insert_reminder("rem-past", now - 1_000, "Call Ann");
    core.test_insert_reminder("rem-later", now + 3_600_000, "Later");
    let list = core.dot_inbox().unwrap();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["kind"], "reminder");
    assert_eq!(list[0]["title"], "Call Ann");
    assert_eq!(list[0]["sources"][0], "reminders");
    // Reading again does not announce it a second time, even after the note is dismissed.
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 1);
    core.dot_dismiss(list[0]["id"].as_str().unwrap()).unwrap();
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
}

#[test]
fn a_done_reminder_is_not_announced_and_a_full_inbox_keeps_it_for_later() {
    let core = start(&tmp("remind2"));
    let now = jarvis_contracts::now_unix_ms();
    core.test_insert_reminder("rem-done", now - 1_000, "Already done");
    core.reminder_done("rem-done").unwrap();
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
    let mut first = String::new();
    for i in 0..200 {
        let id = core.dot_note("note", &format!("n{i}"), "", &[]).unwrap();
        if i == 0 {
            first = id;
        }
    }
    core.test_insert_reminder("rem-wait", now - 1_000, "Waits");
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 50); // the view shows 50
    core.dot_dismiss(&first).unwrap();
    let titles: Vec<String> = core
        .dot_inbox()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap().to_string())
        .collect();
    assert!(titles.contains(&"Waits".to_string()));
}

/// A model that answers with one final text straight away.
struct Says(Mutex<Option<String>>);
impl Model for Says {
    fn next(&self, _i: &str, _t: &[Turn]) -> Result<String, JarvisError> {
        let a = self
            .0
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| "NOTHING".into());
        Ok(json!({"final": a}).to_string())
    }
}
fn says(t: &str) -> Arc<dyn Model> {
    Arc::new(Says(Mutex::new(Some(t.into()))))
}

const NOW: i64 = 1_796_209_414_000;

fn limits() -> Limits {
    Limits {
        max_starts_per_day: 100,
        max_cost_micros_per_day: 1_000_000,
        monthly_limit_micros: 10_000_000,
        share_percent: 50,
    }
}

fn pass_core(tag: &str, proactive: bool) -> Arc<Core> {
    let data = tmp(tag);
    let docs = tmp(&format!("{tag}-docs"));
    let mut c = CoreConfig::new(&data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c.proactive_allowed = proactive;
    let core = Core::start(c, Gate::default()).unwrap();
    core.attach_tools(&[docs]).unwrap();
    if proactive {
        core.set_proactive(true).unwrap();
    }
    core
}

fn switch_calendar_on(core: &Arc<Core>) {
    let c = core.clone();
    let owner = std::thread::spawn(move || {
        for _ in 0..400 {
            if let Some(p) = c.pending_approvals().unwrap().first() {
                c.decide_approval(&p.id, true).unwrap();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    });
    core.calendar_cloud(true).unwrap();
    owner.join().unwrap();
}

fn wait_for_notes(core: &Core, n: usize) -> usize {
    for _ in 0..200 {
        let len = core.dot_inbox().unwrap().as_array().unwrap().len();
        if len >= n {
            return len;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    core.dot_inbox().unwrap().as_array().unwrap().len()
}

#[test]
fn a_pass_does_not_start_while_the_policy_or_the_calendar_switch_is_off() {
    let off = pass_core("pass-off", false);
    let p = Proactive::new(off.clone(), limits());
    assert_eq!(
        off.dot_pass(&p, says("x"), NOW).unwrap(),
        Pass::Skipped("no_source")
    );
    switch_calendar_on(&off);
    assert_eq!(
        off.dot_pass(&p, says("x"), NOW).unwrap(),
        Pass::Skipped("policy_off")
    );
    let on = pass_core("pass-nocal", true);
    let p = Proactive::new(on.clone(), limits());
    assert_eq!(
        on.dot_pass(&p, says("x"), NOW).unwrap(),
        Pass::Skipped("no_source")
    );
    assert_eq!(on.dot_inbox().unwrap().as_array().unwrap().len(), 0);
}

#[test]
fn a_zero_budget_stops_a_pass_before_it_starts() {
    let core = pass_core("pass-budget", true);
    switch_calendar_on(&core);
    let zero = Limits {
        max_cost_micros_per_day: 0,
        ..limits()
    };
    let p = Proactive::new(core.clone(), zero);
    assert_eq!(
        core.dot_pass(&p, says("x"), NOW).unwrap(),
        Pass::Skipped("daily_budget")
    );
}

#[test]
fn a_pass_leaves_one_plain_text_note_and_nothing_when_there_is_nothing() {
    let core = pass_core("pass-note", true);
    switch_calendar_on(&core);
    let p = Proactive::new(core.clone(), limits());
    let said = "Dentist at 10:00 <b>and</b> a call at 10:15.\u{7}Leave early.";
    assert_eq!(core.dot_pass(&p, says(said), NOW).unwrap(), Pass::Started);
    assert_eq!(wait_for_notes(&core, 1), 1);
    let n = core.dot_inbox().unwrap();
    assert_eq!(n[0]["kind"], "suggestion");
    assert_eq!(n[0]["sources"][0], "calendar");
    assert_eq!(n[0]["title"], "What Dot noticed");
    let body = n[0]["body"].as_str().unwrap();
    assert!(body.contains("<b>and</b>"), "kept as plain text: {body}");
    assert!(!body.contains('\u{7}'));
    // A second pass that finds nothing adds no note.
    let mut ended = false;
    for _ in 0..200 {
        if core.agent_status()["run"]["running"] == json!(false) {
            ended = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(ended);
    assert_eq!(
        core.dot_pass(&p, says("NOTHING"), NOW).unwrap(),
        Pass::Started
    );
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn at_most_eight_passes_start_in_a_day() {
    let core = pass_core("pass-cap", true);
    switch_calendar_on(&core);
    let p = Proactive::new(core.clone(), limits());
    for i in 0..8 {
        // Each pass must have ended before the next starts (one agent at a time).
        for _ in 0..400 {
            if core.agent_status()["run"].is_null()
                || core.agent_status()["run"]["running"] == json!(false)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert_eq!(
            core.dot_pass(&p, says("NOTHING"), NOW).unwrap(),
            Pass::Started,
            "pass {i}"
        );
    }
    for _ in 0..400 {
        if core.agent_status()["run"]["running"] == json!(false) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(
        core.dot_pass(&p, says("NOTHING"), NOW).unwrap(),
        Pass::Skipped("daily_limit")
    );
    // The next day it may run again.
    assert_eq!(
        core.dot_pass(&p, says("NOTHING"), NOW + 86_400_000)
            .unwrap(),
        Pass::Started
    );
}

const NIM: &str = r#"
[[provider]]
id = "nvidia-nim"
kind = "cloud"
api = "openai"
base_url = "https://integrate.api.nvidia.com/v1"
model = "test/model"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.5
latency_ms = 100
"#;

#[test]
fn a_pass_with_the_cloud_model_reaches_the_model_and_without_one_it_is_skipped() {
    use jarvis_gateway::transport::{FixtureTransport, Step};
    use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
    let core = pass_core("pass-cloud", true);
    switch_calendar_on(&core);
    let p = Proactive::new(core.clone(), limits());
    assert_eq!(
        core.dot_pass_cloud(&p, NOW).unwrap(),
        Pass::Skipped("no_cloud_model")
    );
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: include_str!("../../jarvis-gateway/tests/fixtures/openai.json").into(),
        },
    );
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", b"test-key").unwrap();
    let ai = jarvis_config::Ai {
        cloud_enabled: true,
        free_credits_only: false,
        max_local_generation_models: 1,
    };
    core.attach_cloud_ai(&ai, NIM, net.clone(), keys).unwrap();
    assert_eq!(core.dot_pass_cloud(&p, NOW).unwrap(), Pass::Started);
    let mut calls = 0;
    for _ in 0..200 {
        calls = net.requests("integrate.api.nvidia.com").len();
        if calls > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(calls > 0, "the pass asked the cloud model");
}

fn switch_on(core: &Arc<Core>, f: impl Fn(&Core) + Send + Sync + 'static) {
    let c = core.clone();
    let owner = std::thread::spawn(move || {
        for _ in 0..400 {
            if let Some(p) = c.pending_approvals().unwrap().first() {
                c.decide_approval(&p.id, true).unwrap();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    });
    f(core);
    owner.join().unwrap();
}

/// A model that records the instruction and the tools of the role it was given.
struct Peek(Mutex<Vec<String>>);
impl Model for Peek {
    fn next(&self, instruction: &str, _t: &[Turn]) -> Result<String, JarvisError> {
        self.0.lock().unwrap().push(instruction.to_string());
        Ok(json!({"final": "NOTHING"}).to_string())
    }
}

#[test]
fn a_pass_looks_only_at_the_sources_the_owner_switched_on() {
    let core = pass_core("pass-sources", true);
    switch_on(&core, |c| {
        c.mail_cloud(true).unwrap();
    });
    let p = Proactive::new(core.clone(), limits());
    let peek = Arc::new(Peek(Mutex::new(vec![])));
    assert_eq!(core.dot_pass(&p, peek.clone(), NOW).unwrap(), Pass::Started);
    for _ in 0..200 {
        if !peek.0.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let seen = peek.0.lock().unwrap().join("\n");
    assert!(seen.contains("mail.search"), "{seen}");
    assert!(!seen.contains("calendar.list"), "{seen}");
    assert!(!seen.contains("memory.search"), "{seen}");
}

#[test]
fn a_proposed_action_waits_for_the_owner_and_can_be_asked_once() {
    let core = start(&tmp("act"));
    let when = (jarvis_contracts::now_unix_ms() + 3_600_000) / 1_000;
    let due = {
        // RFC 3339 from unix seconds, built by hand (the effects helper is private).
        {
            let days = when / 86_400;
            let secs = when % 86_400;
            // civil from days (Howard Hinnant)
            let z = days + 719_468;
            let era = z / 146_097;
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = if m <= 2 { y + 1 } else { y };
            format!(
                "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
                secs / 3_600,
                secs % 3_600 / 60,
                secs % 60
            )
        }
    };
    let args = json!({"text": "Call the dentist", "due": due});
    let id = core
        .dot_note_with(
            "suggestion",
            "Dentist",
            "You mentioned it twice.",
            &["mail"],
            Some(("reminder.set", &args)),
        )
        .unwrap();
    let list = core.dot_inbox().unwrap();
    assert!(list[0]["proposal"]
        .as_str()
        .unwrap()
        .contains("Call the dentist"));
    // Nothing is set yet: no reminder exists until the owner approves.
    let first = core.dot_act(&id).unwrap();
    assert!(first["approval"].is_object() || first["approval"].is_string());
    assert!(core.dot_act(&id).is_err(), "a proposal can be used once");
    assert!(core.dot_inbox().unwrap()[0]["proposal"].is_null());
}

#[test]
fn only_safe_actions_with_valid_arguments_can_be_proposed() {
    let core = start(&tmp("actbad"));
    let draft = json!({"to": "a@b.c", "subject": "x", "body": "y"});
    assert!(core
        .dot_note_with("suggestion", "t", "", &[], Some(("mail.draft", &draft)))
        .is_err());
    assert!(core
        .dot_note_with(
            "suggestion",
            "t",
            "",
            &[],
            Some(("files.delete", &json!({})))
        )
        .is_err());
    let bad = json!({"text": "x", "due": "tomorrow"});
    assert!(core
        .dot_note_with("suggestion", "t", "", &[], Some(("reminder.set", &bad)))
        .is_err());
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
    let plain = core.dot_note("note", "plain", "", &[]).unwrap();
    assert!(core.dot_act(&plain).is_err());
}

#[test]
fn the_owner_can_name_dot_within_limits() {
    let core = start(&tmp("name"));
    assert_eq!(core.dot_name().unwrap(), "Dot");
    assert_eq!(core.dot_rename("  Jarvis Jr  ").unwrap(), "Jarvis Jr");
    assert_eq!(core.dot_name().unwrap(), "Jarvis Jr");
    assert!(core.dot_rename("   ").is_err());
    assert!(core.dot_rename(&"x".repeat(25)).is_err());
    assert!(core.dot_rename("a\nb").is_err());
    assert_eq!(core.dot_name().unwrap(), "Jarvis Jr");
}

/// An RFC 3339 time one hour from now, built by hand (the effects helper is private).
fn in_an_hour() -> String {
    in_hours(1)
}

fn in_hours(h: i64) -> String {
    let when = (jarvis_contracts::now_unix_ms() + h * 3_600_000) / 1_000;
    let (days, secs) = (when / 86_400, when % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3_600,
        secs % 3_600 / 60,
        secs % 60
    )
}

fn reminder_action(text: &str) -> Option<(String, serde_json::Value)> {
    Some((
        "reminder.set".into(),
        json!({"text": text, "due": in_an_hour()}),
    ))
}

#[test]
fn acting_alone_is_off_by_default_and_the_owner_switches_it() {
    let core = start(&tmp("auto-switch"));
    assert!(!core.dot_autonomy().unwrap());
    core.dot_set_autonomy(true).unwrap();
    assert!(core.dot_autonomy().unwrap());
    core.dot_set_autonomy(false).unwrap();
    assert!(!core.dot_autonomy().unwrap());
}

#[test]
fn with_the_switch_off_a_safe_action_is_only_proposed() {
    let core = start(&tmp("auto-off"));
    core.dot_land("Call back Anna.", &["mail"], reminder_action("Call Anna"));
    let list = core.dot_inbox().unwrap();
    assert_eq!(list[0]["kind"], "suggestion");
    assert!(list[0]["proposal"].as_str().unwrap().contains("Call Anna"));
    let rem = core.reminders_view().unwrap().to_string();
    assert!(!rem.contains("Call Anna"), "nothing was set: {rem}");
}

#[test]
fn with_the_switch_on_a_safe_action_is_done_and_recorded() {
    let core = start(&tmp("auto-on"));
    core.dot_set_autonomy(true).unwrap();
    core.dot_land("Call back Anna.", &["mail"], reminder_action("Call Anna"));
    let list = core.dot_inbox().unwrap();
    assert_eq!(list[0]["kind"], "done");
    assert!(list[0]["body"].as_str().unwrap().contains("Done for you"));
    assert!(list[0]["proposal"].is_null(), "no button once it is done");
    let rem = core.reminders_view().unwrap().to_string();
    assert!(rem.contains("Call Anna"), "{rem}");
    let audited = core
        .store()
        .read(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM tool_audit WHERE tool = 'reminder.set' AND code = 'AUTO'",
                [],
                |r| r.get::<_, i64>(0),
            )
        })
        .unwrap();
    assert_eq!(audited, 1);
}

#[test]
fn calendar_and_other_actions_stay_proposals_even_with_the_switch_on() {
    let core = start(&tmp("auto-cal"));
    core.dot_set_autonomy(true).unwrap();
    let args = json!({"title": "Lunch", "start": in_an_hour(), "end": in_hours(2)});
    core.dot_land("Lunch?", &["mail"], Some(("calendar.create".into(), args)));
    let list = core.dot_inbox().unwrap();
    assert_eq!(list[0]["kind"], "suggestion");
    assert!(!list[0]["proposal"].is_null());
}

#[test]
fn a_bad_argument_never_runs_and_falls_back_to_a_plain_note() {
    let core = start(&tmp("auto-bad"));
    core.dot_set_autonomy(true).unwrap();
    let bad = Some(("reminder.set".into(), json!({"text": "x", "due": "never"})));
    core.dot_land("Something.", &["mail"], bad);
    let list = core.dot_inbox().unwrap();
    assert_eq!(list[0]["kind"], "suggestion");
    assert!(list[0]["proposal"].is_null());
}

#[test]
fn at_most_ten_things_are_done_alone_in_a_day() {
    let core = start(&tmp("auto-cap"));
    core.dot_set_autonomy(true).unwrap();
    for i in 0..11 {
        core.dot_land("More.", &["mail"], reminder_action(&format!("Task {i}")));
    }
    let list = core.dot_inbox().unwrap();
    let done = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "done")
        .count();
    assert_eq!(done, 10);
    assert_eq!(
        list[0]["kind"], "suggestion",
        "the eleventh waits for the owner"
    );
}
