//! Reading the web for an agent (ADR-038). The page rules live in `jarvis-tools::web`; this is the
//! part that needs the core: the owner's host list, the approval that shows the exact address, the
//! audit (host and outcome, never the whole address or the page) and the result file.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::approval::Pending;
use jarvis_tools::web::{self, Resolver, Transport};
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) const PREFIX: &str = "core.web.";
const MAX_HOSTS: usize = 100;
const SUMMARY_MAX: usize = 300;

/// The network the core reads pages through: the real one in the daemon, a fake in tests.
pub struct WebNet {
    pub resolver: Arc<dyn Resolver>,
    pub transport: Arc<dyn Transport>,
}

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

impl Core {
    pub fn attach_web(&self, net: Arc<WebNet>) {
        *self
            .web
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(net);
    }

    pub(crate) fn web_net(&self) -> Result<Arc<WebNet>, JarvisError> {
        self.web
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    "reading the web is not set up",
                )
            })
    }

    pub(crate) fn web_hosts(&self) -> Result<Vec<String>, JarvisError> {
        self.store.read(|c| {
            let mut st = c.prepare("SELECT host FROM web_hosts ORDER BY host")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()
        })
    }

    pub(crate) fn web_listed(&self, host: &str) -> bool {
        self.web_hosts()
            .map(|h| h.iter().any(|x| x == host))
            .unwrap_or(false)
    }

    /// Put a host on the owner's list (direct reads in a run that has seen nothing local) or take it
    /// off. Adding widens what runs without asking, so it needs the owner's approval; removing does not.
    pub fn web_host(&self, host: &str, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        self.tools()?;
        let h = host.trim().to_ascii_lowercase();
        let u = web::parse_url(&format!("https://{h}/")).map_err(invalid)?;
        if u.host != h || h.contains(['/', '?', '#', ':', '@']) {
            return Err(invalid("a host name only, like example.com"));
        }
        if !on {
            self.store
                .write(|tx| tx.execute("DELETE FROM web_hosts WHERE host = ?1", [&h]))?;
            self.audit_tool("web.allow", &h, "allowed", "OFF");
            return Ok(json!({"web": false}));
        }
        if self.web_hosts()?.len() >= MAX_HOSTS {
            return Err(invalid("the list of hosts is full"));
        }
        let summary = format!(
            "Allow JARVIS to read web pages from \"{h}\" without asking each time, only while an agent works for you and has not read your files or run a program in that run. You can remove it at any time."
        );
        let id = self.ask_core(
            &format!("{PREFIX}allow"),
            &json!({"host": h}).to_string(),
            &summary,
        )?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    fn allow_host(&self, t: &Value) -> Result<(), JarvisError> {
        let h = t["host"]
            .as_str()
            .ok_or_else(|| invalid("no host"))?
            .to_string();
        let ok = web::parse_url(&format!("https://{h}/")).is_ok_and(|u| u.host == h);
        if !ok {
            return Err(invalid("a host name only, like example.com"));
        }
        let now = jarvis_contracts::now_unix_ms();
        self.store.write(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO web_hosts(host, added_at) VALUES (?1, ?2)",
                jarvis_store::rusqlite::params![h, now],
            )
        })?;
        self.audit_tool("web.allow", &h, "allowed", "ON");
        Ok(())
    }

    /// Ask to read one page. Always an approval that shows the exact address; nothing is fetched first.
    pub fn web_request(&self, url: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        self.tools()?;
        self.web_net()?;
        let u = web::parse_url(url).map_err(|why| {
            self.audit_tool("web.fetch", "", "refused", "INVALID_ARGUMENT");
            invalid(why)
        })?;
        let shown = u.as_string();
        let summary = format!("Read the web page {shown}");
        if summary.chars().count() > SUMMARY_MAX {
            return Err(invalid(
                "the address is too long to be shown to you in full, so it cannot be approved",
            ));
        }
        let id = self.ask_core(
            &format!("{PREFIX}fetch"),
            &json!({"url": shown}).to_string(),
            &summary,
        )?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    /// Read a page now, without asking: only for a host on the owner's list in a run that has seen
    /// nothing local (the agent loop decides that).
    pub(crate) fn web_read_now(&self, url: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        let net = self.web_net()?;
        let u = web::parse_url(url).map_err(invalid)?;
        match web::fetch(
            &u.as_string(),
            net.resolver.as_ref(),
            net.transport.as_ref(),
        ) {
            Ok(p) => {
                self.audit_tool("web.fetch", &u.host, "allowed", "OK");
                Ok(json!({"state": "done", "url": p.url, "text": p.text}))
            }
            Err(why) => {
                self.audit_tool("web.fetch", &u.host, "failed", "FAILED");
                Err(invalid(&why))
            }
        }
    }

    /// Run an approved action of this module. Called by the approval flow after the grant is consumed.
    pub(crate) fn run_web(&self, p: &Pending, t: &Value) -> Result<(), JarvisError> {
        if p.tool == format!("{PREFIX}allow") {
            return self.allow_host(t);
        }
        let url = t["url"].as_str().ok_or_else(|| invalid("no address"))?;
        let outcome = self.web_read_now(url);
        let result = match &outcome {
            Ok(v) => v.clone(),
            Err(e) => json!({"state": "failed", "error": e.message}),
        };
        self.store_result(&p.id, &result);
        outcome.map(|_| ())
    }
}
