//! Adding a device and creating an agent only after the owner approves (M10). Real core and database,
//! synthetic devices and agents only.

use jarvis_core::approvals::{Ask, Decided};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jca-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(tag: &str) -> Arc<Core> {
    let mut c = CoreConfig::new(&tmp(tag), Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

fn live(core: &Core) -> usize {
    core.agents_view().unwrap()["live"]
        .as_array()
        .unwrap()
        .len()
}

fn device_state(core: &Core, id: &str) -> Option<String> {
    core.devices_view().unwrap()["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == id)
        .map(|d| d["state"].as_str().unwrap().to_string())
}

const KEY: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

#[test]
fn an_agent_exists_only_after_the_owner_approves_what_was_shown() {
    let core = start("agent");
    // Asking shows the exact action and creates nothing.
    let r = core.agent_request("generalist", 2).unwrap();
    let id = r["approval"].as_str().unwrap().to_string();
    assert_eq!(live(&core), 0);
    let pending = core.pending_approvals().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tool, "core.agent.create");
    let shown: Value = serde_json::from_str(&pending[0].target).unwrap();
    assert_eq!(shown["profile"], "generalist");
    assert_eq!(shown["hours"], 2);
    assert!(!shown["tools"].as_array().unwrap().is_empty());
    assert!(pending[0].summary.contains("runs nothing yet"));
    // Asking again for the same thing does not ask twice.
    core.agent_request("generalist", 2).unwrap();
    assert_eq!(core.pending_approvals().unwrap().len(), 1);

    // Denying creates nothing and the approval cannot be used afterwards.
    assert_eq!(core.decide_approval(&id, false).unwrap(), Decided::Denied);
    assert_eq!(live(&core), 0);
    assert!(core.decide_approval(&id, true).is_err());
    assert_eq!(live(&core), 0);

    // Approving creates exactly one temporary agent that ends on time, and works once.
    let id = core.agent_request("generalist", 2).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(matches!(
        core.decide_approval(&id, true).unwrap(),
        Decided::Executed { .. }
    ));
    assert_eq!(live(&core), 1);
    let a = core.agents_view().unwrap()["live"][0].clone();
    assert_eq!(a["profile"], "generalist");
    let left = a["expires_at"].as_i64().unwrap() - jarvis_contracts::now_unix_ms();
    assert!(left > 0 && left <= 2 * 3_600_000, "{left}");
    assert!(core.decide_approval(&id, true).is_err(), "single use");
    assert_eq!(live(&core), 1);

    // Retiring only reduces access and needs no approval.
    core.agent_retire(a["id"].as_str().unwrap()).unwrap();
    assert_eq!(live(&core), 0);
    assert!(core.agent_retire("agent-nothere").is_err());
    core.shutdown();
}

#[test]
fn limits_hold_for_agents() {
    let core = start("limits");
    for h in [0, 25, -1] {
        assert!(core.agent_request("generalist", h).is_err(), "{h} hours");
    }
    assert!(core.agent_request("not-a-profile", 1).is_err());
    assert!(core.agent_request("", 1).is_err());
    assert_eq!(
        core.pending_approvals().unwrap().len(),
        0,
        "a refused request asks nothing"
    );
    // At most 16 live agents: the 17th is approved but fails, and the owner is not told it worked.
    for i in 0..17 {
        let id = core.agent_request("generalist", 1 + (i % 2)).unwrap()["approval"]
            .as_str()
            .unwrap()
            .to_string();
        let before = live(&core);
        let out = core.decide_approval(&id, true).unwrap();
        if before < 16 {
            assert!(matches!(out, Decided::Executed { .. }), "agent {i}");
        } else {
            assert_eq!(out, Decided::Failed, "agent {i} is over the limit");
        }
    }
    assert_eq!(live(&core), 16);
    core.shutdown();
}

#[test]
fn a_device_is_paired_only_after_approval_with_fixed_permissions_and_a_bounded_time() {
    let core = start("device");
    for bad in [
        core.device_request("Phone", "xyz", &[], 7),
        core.device_request("", KEY, &[], 7),
        core.device_request("Pho\nne", KEY, &[], 7),
        core.device_request("Phone", KEY, &["admin".to_string()], 7),
        core.device_request("Phone", KEY, &[], 0),
        core.device_request("Phone", KEY, &[], 31),
    ] {
        assert!(bad.is_err());
    }
    assert_eq!(core.pending_approvals().unwrap().len(), 0);

    let r = core
        .device_request(
            "Phone",
            KEY,
            &["sync".to_string(), "notify".to_string(), "sync".to_string()],
            7,
        )
        .unwrap();
    let (approval, device) = (
        r["approval"].as_str().unwrap().to_string(),
        r["device"].as_str().unwrap().to_string(),
    );
    // Waiting: the device exists as pending and can do nothing.
    assert_eq!(device_state(&core, &device).as_deref(), Some("pending"));
    let p = &core.pending_approvals().unwrap()[0];
    assert_eq!(p.tool, "core.device.approve");
    let shown: Value = serde_json::from_str(&p.target).unwrap();
    assert_eq!(shown["capabilities"], serde_json::json!(["notify", "sync"]));
    assert!(
        !p.target.contains(KEY) && !p.summary.contains(KEY),
        "the public key is not put on the screen"
    );

    // Denied: still pending, nothing approved.
    assert_eq!(
        core.decide_approval(&approval, false).unwrap(),
        Decided::Denied
    );
    assert_eq!(device_state(&core, &device).as_deref(), Some("pending"));

    // Approved: approved for seven days, no more.
    let r = core
        .device_request("Phone", KEY, &["notify".to_string(), "sync".to_string()], 7)
        .unwrap();
    assert!(matches!(
        core.decide_approval(r["approval"].as_str().unwrap(), true)
            .unwrap(),
        Decided::Executed { .. }
    ));
    assert_eq!(device_state(&core, &device).as_deref(), Some("approved"));
    let end = core.devices_view().unwrap()["devices"][0]["expires_at"]
        .as_i64()
        .unwrap();
    let days = (end - jarvis_contracts::now_unix_ms()) as f64 / 86_400_000.0;
    assert!(days > 6.9 && days <= 7.0, "{days}");

    // Revoking reduces access at once and needs no approval; a revoked device cannot ask again.
    core.device_revoke(&device).unwrap();
    assert_eq!(device_state(&core, &device).as_deref(), Some("revoked"));
    assert!(core.device_request("Phone", KEY, &[], 7).is_err());
    assert!(core.device_revoke("dev-unknown").is_err());
    core.shutdown();
}

#[test]
fn what_is_approved_is_what_was_shown_and_only_the_core_can_ask() {
    let core = start("bound");
    let id = core.agent_request("generalist", 1).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    // The stored action is changed after it was shown: the approval no longer matches and nothing is created.
    core.store()
        .write(|tx| {
            tx.execute(
                "UPDATE approvals SET target=?2 WHERE id=?1",
                (
                    &id,
                    r#"{"profile":"system","hours":24,"tools":["shell.run"]}"#,
                ),
            )
        })
        .unwrap();
    assert!(core.decide_approval(&id, true).is_err());
    assert_eq!(live(&core), 0);

    // A caller of the general approval entry point cannot ask for a core action.
    let ask = Ask {
        actor: "owner",
        tool: "core.agent.create",
        target: r#"{"profile":"generalist","hours":1,"tools":["fs.list"]}"#,
        risk: "R2",
        summary: "x",
        task_id: None,
    };
    assert!(core.request_approval(&ask).is_err());
    core.shutdown();
}

#[test]
fn safe_mode_stops_requests_and_a_pending_approval_does_nothing() {
    let core = start("safe");
    let id = core.agent_request("generalist", 1).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    core.emergency_trip("test").unwrap();
    assert!(core.agent_request("generalist", 3).is_err());
    assert!(core.device_request("Phone", KEY, &[], 7).is_err());
    let out = core.decide_approval(&id, true);
    assert!(!matches!(out, Ok(Decided::Executed { .. })));
    assert_eq!(live(&core), 0);
    core.shutdown();
}

#[test]
fn the_wake_word_goes_on_only_after_approval_and_off_at_once() {
    let core = start("wake");
    assert!(!core.voice_settings().wake_enabled);
    // Asking shows the action and changes nothing.
    let r = core.wake_request(true).unwrap();
    let id = r["approval"].as_str().unwrap().to_string();
    assert_eq!(r["wake"], false);
    assert!(
        !core.voice_settings().wake_enabled,
        "asking does not open the microphone"
    );
    let pending = core.pending_approvals().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tool, "core.voice.wake");
    assert!(pending[0].summary.contains("microphone"));
    // Denying leaves it off.
    assert_eq!(core.decide_approval(&id, false).unwrap(), Decided::Denied);
    assert!(!core.voice_settings().wake_enabled);
    // Approving switches it on, once.
    let id = core.wake_request(true).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(matches!(
        core.decide_approval(&id, true).unwrap(),
        Decided::Executed { .. }
    ));
    assert!(core.voice_settings().wake_enabled);
    assert!(core.decide_approval(&id, true).is_err(), "single use");
    // Off needs no approval.
    assert_eq!(core.wake_request(false).unwrap()["wake"], false);
    assert!(!core.voice_settings().wake_enabled);
    assert!(core.pending_approvals().unwrap().is_empty());
    core.shutdown();
}
