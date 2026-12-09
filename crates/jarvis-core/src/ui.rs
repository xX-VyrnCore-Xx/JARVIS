//! Looking at the owner's windows for an agent (ADR-039, slice 8a). The policy is in `jarvis-tools::ui`;
//! this is what needs the core: the helper that does the real UI Automation, the owner's switch for
//! sending screen text to the cloud model (off by default, turned on only with an approval) and the audit
//! (the program and the outcome, never a window title or any text from the screen).

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::approval::Pending;
use jarvis_tools::ui::{self, Action, Ui};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const PREFIX: &str = "core.ui.";
const ACT: &str = "core.ui.act";
/// Least time between two actions on windows.
const MIN_GAP: Duration = Duration::from_millis(300);
/// How long the frame stays after the action, so the owner can see what was touched.
const FRAME_HOLD: Duration = Duration::from_millis(600);
/// The owner must have been idle this long before an action runs.
const IDLE_NEEDED: Duration = Duration::from_secs(2);

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

impl Core {
    /// Attach the helper that reads windows. Without one, the tools say they are not set up.
    pub fn attach_ui(&self, ui: Arc<dyn Ui>) {
        *self
            .ui
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ui);
    }

    fn ui_helper(&self) -> Result<Arc<dyn Ui>, JarvisError> {
        self.ui
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    "looking at windows is not set up",
                )
            })
    }

    /// The programs the owner added to the list of those an agent never looks at or acts on.
    pub(crate) fn ui_denied(&self) -> Result<Vec<String>, JarvisError> {
        self.store.read(|c| {
            let mut st = c.prepare("SELECT program FROM ui_denied ORDER BY program")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()
        })
    }

    /// Add a program to the owner's list (narrows what an agent may do: no approval) or take it off (widens
    /// it: an approval). The built-in list cannot be taken off.
    pub fn ui_deny(&self, program: &str, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        self.tools()?;
        let p = program.trim().to_lowercase();
        let ok = !p.is_empty()
            && p.chars().count() <= 60
            && !p.starts_with('.')
            && !p.contains("..")
            && p.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '));
        if !ok {
            return Err(invalid("a program name only, like notepad"));
        }
        if on {
            if self.ui_denied()?.len() >= 100 {
                return Err(invalid("the list of programs is full"));
            }
            let now = jarvis_contracts::now_unix_ms();
            self.store.write(|tx| {
                tx.execute(
                    "INSERT OR IGNORE INTO ui_denied(program, added_at) VALUES (?1, ?2)",
                    jarvis_store::rusqlite::params![p, now],
                )
            })?;
            self.audit_tool("ui.deny", &p, "allowed", "ON");
            return Ok(json!({"ui_denied": self.ui_denied()?}));
        }
        if ui::DENIED_PROGRAMS.contains(&p.as_str()) {
            return Err(invalid(
                "that program is always refused and cannot be taken off",
            ));
        }
        let summary = format!(
            "Allow an agent to look at and act on \"{p}\" again (with your approval for each action). You can add it back at any time."
        );
        let id = self.ask_core(
            &format!("{PREFIX}allow"),
            &json!({"program": p}).to_string(),
            &summary,
        )?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    /// May text read from the screen be shown to the cloud model? Off unless the owner approved it.
    pub fn screen_cloud_ok(&self) -> bool {
        self.store
            .read(|c| {
                c.query_row("SELECT on_ FROM ui_settings WHERE id = 1", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .map(|v| v == 1)
            .unwrap_or(false)
    }

    /// Switch "screen text may be sent to the cloud model". Turning it on shows the owner what it means and
    /// waits for the approval; turning it off needs none.
    pub fn ui_cloud(&self, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        self.tools()?;
        if !on {
            self.store
                .write(|tx| tx.execute("UPDATE ui_settings SET on_ = 0 WHERE id = 1", []))?;
            self.audit_tool("ui.cloud", "", "allowed", "OFF");
            return Ok(json!({"screen_cloud": false}));
        }
        let summary = "Allow the text JARVIS reads from your windows (names of windows and buttons, what is typed in ordinary text boxes; never passwords) to be sent to the cloud model while an agent works for you. You can switch this off at any time.";
        let id = self.ask_core(&format!("{PREFIX}cloud"), "{}", summary)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    pub(crate) fn run_ui(&self, p: &Pending) -> Result<(), JarvisError> {
        if p.tool == ACT {
            return self.run_ui_act(p);
        }
        if p.tool == format!("{PREFIX}allow") {
            let t: Value = serde_json::from_str(&p.target)
                .map_err(|_| invalid("the action is not readable"))?;
            let prog = t["program"].as_str().ok_or_else(|| invalid("no program"))?;
            self.store
                .write(|tx| tx.execute("DELETE FROM ui_denied WHERE program = ?1", [prog]))?;
            self.audit_tool("ui.deny", prog, "allowed", "OFF");
            return Ok(());
        }
        if p.tool != format!("{PREFIX}cloud") {
            return Err(invalid("unknown action"));
        }
        self.store
            .write(|tx| tx.execute("UPDATE ui_settings SET on_ = 1 WHERE id = 1", []))?;
        self.audit_tool("ui.cloud", "", "allowed", "ON");
        Ok(())
    }

    /// `ui.windows` and `ui.look` for the agent loop. The audit names the tool and the outcome only.
    pub(crate) fn ui_call(&self, tool: &str, args: &Value) -> Result<String, JarvisError> {
        self.admit()?;
        let helper = self.ui_helper()?;
        let me = std::process::id();
        let extra = self.ui_denied()?;
        let r = match tool {
            "ui.windows" => ui::windows(helper.as_ref(), me, &extra),
            "ui.look" => ui::look(
                helper.as_ref(),
                args["window"].as_str().unwrap_or_default(),
                me,
                &extra,
            ),
            _ => Err("unknown tool".to_string()),
        };
        match r {
            Ok(t) => {
                self.audit_tool(tool, "", "allowed", "OK");
                Ok(t)
            }
            Err(why) => {
                self.audit_tool(tool, "", "refused", "PERMISSION_DENIED");
                Err(JarvisError::new(ErrorCode::PermissionDenied, &why))
            }
        }
    }

    /// How long an action waits for the owner to stop using the keyboard and mouse before it fails
    /// (30 s by default).
    pub fn set_ui_owner_wait(&self, d: Duration) {
        *self
            .ui_owner_wait
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = d;
    }

    /// The owner comes first: while they touched the keyboard or mouse in the last two seconds the action
    /// waits; if they keep working past the limit, the action fails and is not done.
    fn wait_for_owner(&self, helper: &dyn Ui) -> Result<(), String> {
        let limit = *self
            .ui_owner_wait
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let t0 = Instant::now();
        loop {
            match helper.owner_idle_ms() {
                None => return Ok(()),
                Some(ms) if ms >= IDLE_NEEDED.as_millis() as u64 => return Ok(()),
                Some(_) => {}
            }
            if t0.elapsed() >= limit {
                return Err(
                    "you were using the keyboard or mouse, so the action was not done".into(),
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// `ui.invoke`, `ui.type` and `ui.key` for the agent loop: check the action against the policy, then
    /// ask the owner with a plain description of it. Nothing happens to any window before the grant.
    pub(crate) fn ui_act_request(&self, tool: &str, args: &Value) -> Result<Value, JarvisError> {
        self.admit()?;
        self.tools()?;
        let helper = self.ui_helper()?;
        let text = |k: &str| args[k].as_str().unwrap_or_default().to_string();
        let (kind, action) = match tool {
            "ui.invoke" => (
                "invoke",
                Action::Invoke {
                    element: text("element"),
                },
            ),
            "ui.type" => (
                "type",
                Action::Type {
                    element: text("element"),
                    text: text("text"),
                },
            ),
            "ui.key" => ("key", Action::Key { keys: text("keys") }),
            _ => return Err(invalid("unknown tool")),
        };
        let extra = self.ui_denied()?;
        let plan = ui::plan_action(
            helper.as_ref(),
            &text("window"),
            &action,
            std::process::id(),
            &extra,
        )
        .map_err(|why| {
            self.audit_tool(tool, "", "refused", "PERMISSION_DENIED");
            JarvisError::new(ErrorCode::PermissionDenied, &why)
        })?;
        let (element, typed, keys) = match &action {
            Action::Invoke { element } => (element.clone(), String::new(), String::new()),
            Action::Type { element, text } => (element.clone(), text.clone(), String::new()),
            Action::Key { keys } => (String::new(), String::new(), keys.clone()),
        };
        let target = json!({
            "window": plan.window.id, "pid": plan.window.pid, "kind": kind,
            "element": element, "text": typed, "keys": keys, "summary": plan.summary,
        })
        .to_string();
        let id = self.ask_core(ACT, &target, &plan.summary)?;
        Ok(json!({"approval": id, "summary": plan.summary}))
    }

    /// Do an approved action. The plan is made again from the screen as it is now and must read exactly as
    /// the one the owner saw (program, process, window title, control, text), or nothing is done.
    fn run_ui_act(&self, p: &Pending) -> Result<(), JarvisError> {
        let t: Value =
            serde_json::from_str(&p.target).map_err(|_| invalid("the action is not readable"))?;
        let helper = self.ui_helper()?;
        let s = |k: &str| t[k].as_str().unwrap_or_default().to_string();
        let action = match t["kind"].as_str() {
            Some("invoke") => Action::Invoke {
                element: s("element"),
            },
            Some("type") => Action::Type {
                element: s("element"),
                text: s("text"),
            },
            Some("key") => Action::Key { keys: s("keys") },
            _ => return Err(invalid("unknown action")),
        };
        let kind = s("kind");
        let tool = format!("ui.{kind}");
        let extra = self.ui_denied()?;
        // Show where JARVIS is working from the moment the owner has approved, until this function ends.
        let frame = helper.frame(&s("window"));
        // The owner comes first: wait (up to the limit) until they have stopped using the keyboard and mouse,
        // and only then look at the screen again, because the wait can be long.
        let now = self.wait_for_owner(helper.as_ref()).and_then(|()| {
            ui::plan_action(
                helper.as_ref(),
                &s("window"),
                &action,
                std::process::id(),
                &extra,
            )
        });
        let outcome: Result<String, String> = match now {
            Ok(plan)
                if plan.summary == s("summary")
                    && u64::from(plan.window.pid) == t["pid"].as_u64().unwrap_or(u64::MAX) =>
            {
                let program = plan.window.program.clone();
                // At least 300 ms since the last action on any window.
                let mut last = self
                    .ui_last
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(at) = *last {
                    let wait = MIN_GAP.saturating_sub(at.elapsed());
                    if !wait.is_zero() {
                        std::thread::sleep(wait);
                    }
                }
                let done = helper.act(&plan.window.id, &plan.action, plan.element.as_ref());
                *last = Some(Instant::now());
                if frame.is_some() {
                    // A short hold so the owner can see what was touched before the frame goes.
                    std::thread::sleep(FRAME_HOLD);
                }
                done.map(|()| program)
                    .map_err(|_| "the action could not be done".to_string())
            }
            Ok(_) => Err("the window changed since you approved it".to_string()),
            Err(why) => Err(why),
        };
        match outcome {
            Ok(program) => {
                // The program name and the outcome only: no window title, control or typed text.
                self.audit_tool(&tool, &program, "allowed", "OK");
                self.store_result(
                    &p.id,
                    &json!({"state": "done", "text": "the owner approved and it was done"}),
                );
                Ok(())
            }
            Err(why) => {
                self.audit_tool(&tool, "", "refused", "PERMISSION_DENIED");
                self.store_result(&p.id, &json!({"state": "failed", "error": why}));
                Err(JarvisError::new(ErrorCode::PermissionDenied, &why))
            }
        }
    }
}
