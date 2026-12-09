//! Looking at the owner's windows for an agent (ADR-039, slice 8a). The policy is in `jarvis-tools::ui`;
//! this is what needs the core: the helper that does the real UI Automation, the owner's switch for
//! sending screen text to the cloud model (off by default, turned on only with an approval) and the audit
//! (the program and the outcome, never a window title or any text from the screen).

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::approval::Pending;
use jarvis_tools::ui::{self, Ui};
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) const PREFIX: &str = "core.ui.";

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
        let r = match tool {
            "ui.windows" => ui::windows(helper.as_ref(), me, &[]),
            "ui.look" => ui::look(
                helper.as_ref(),
                args["window"].as_str().unwrap_or_default(),
                me,
                &[],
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
}
