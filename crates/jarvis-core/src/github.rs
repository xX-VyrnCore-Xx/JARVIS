//! The first real connector (M10): GitHub, read only. It uses the key the owner saved in the
//! Keychain under `connector:github`, talks only to `api.github.com` through the allow-listed HTTPS
//! transport, sends no user content (fixed paths only) and runs only when the owner asks from the
//! Control Center. It can look at who the key belongs to and at the owner's repositories. It cannot
//! write: there is no method for it. What GitHub returns is data: only a few fields are kept and the
//! text is cleaned. The key is never returned, logged or put in an error.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_gateway::transport::{HttpRequest, Transport, TransportError};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The only host this connector may be given.
pub const HOST: &str = "api.github.com";
const SLOT: &str = "connector:github";
const MIN_GAP: Duration = Duration::from_secs(1);
const TIMEOUT_MS: u64 = 10_000;
const MAX_REPOS: usize = 20;

pub(crate) struct Github {
    transport: Arc<dyn Transport>,
    last: Mutex<Option<Instant>>,
}

fn fail(code: ErrorCode, m: &str) -> JarvisError {
    JarvisError::new(code, m)
}

/// Text from outside: control characters out, length capped.
fn clean(v: &Value, max: usize) -> String {
    v.as_str()
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect()
}

impl Core {
    /// Allow GitHub calls through `transport` (which must itself be limited to `api.github.com`).
    pub fn attach_github(&self, transport: Arc<dyn Transport>) {
        *self
            .github
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(Github {
            transport,
            last: Mutex::new(None),
        }));
    }

    fn github_get(&self, path: &str) -> Result<Value, JarvisError> {
        self.github_get_with(path, true)
    }

    /// `need_token = false` is for public read-only data (the release check): the key is sent if one is
    /// saved, and the call still works without one.
    pub(crate) fn github_get_with(
        &self,
        path: &str,
        need_token: bool,
    ) -> Result<Value, JarvisError> {
        let gh = self
            .github
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                fail(
                    ErrorCode::CapabilityUnavailable,
                    "GitHub access is not attached",
                )
            })?;
        let token = self
            .credential_store()
            .ok()
            .and_then(|k| k.get(SLOT).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|t| !t.trim().is_empty());
        if need_token && token.is_none() {
            return Err(fail(
                ErrorCode::CapabilityUnavailable,
                "no GitHub key is saved: enter it under Connections",
            ));
        }
        {
            let mut last = gh
                .last
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if last.is_some_and(|t| t.elapsed() < MIN_GAP) {
                return Err(fail(
                    ErrorCode::ResourceExhausted,
                    "wait a moment before asking GitHub again",
                ));
            }
            *last = Some(Instant::now());
        }
        let req = HttpRequest {
            method: "GET",
            url: format!("https://{HOST}{path}"),
            headers: {
                let mut h = vec![
                    ("Accept".into(), "application/vnd.github+json".into()),
                    ("X-GitHub-Api-Version".into(), "2022-11-28".into()),
                    ("User-Agent".into(), "jarvis-local".into()),
                ];
                if let Some(t) = &token {
                    h.push(("Authorization".into(), format!("Bearer {}", t.trim())));
                }
                h
            },
            body: String::new(),
            timeout_ms: TIMEOUT_MS,
        };
        let resp = gh.transport.send(&req).map_err(|e| match e {
            TransportError::Timeout => {
                fail(ErrorCode::DeadlineExceeded, "GitHub did not answer in time")
            }
            TransportError::Connect => fail(
                ErrorCode::CapabilityUnavailable,
                "GitHub could not be reached",
            ),
        })?;
        match resp.status {
            200 => serde_json::from_str(&resp.body).map_err(|_| {
                fail(
                    ErrorCode::CapabilityUnavailable,
                    "GitHub sent an answer that could not be read",
                )
            }),
            401 | 403 => Err(fail(
                ErrorCode::PermissionDenied,
                "GitHub did not accept the key, or the key lacks permission",
            )),
            429 => Err(fail(
                ErrorCode::ResourceExhausted,
                "GitHub asked to slow down",
            )),
            _ => Err(fail(
                ErrorCode::CapabilityUnavailable,
                "GitHub answered with an unexpected status",
            )),
        }
    }

    /// Whose key is it? Only the account name is kept.
    pub fn github_check(&self) -> Result<Value, JarvisError> {
        let v = self.github_get("/user")?;
        Ok(json!({"connected": true, "login": clean(&v["login"], 100)}))
    }

    /// The owner's most recently updated repositories: name, visibility, update time, open issues.
    pub fn github_repos(&self) -> Result<Value, JarvisError> {
        let v = self.github_get(&format!(
            "/user/repos?per_page={MAX_REPOS}&sort=updated&affiliation=owner,collaborator"
        ))?;
        let repos: Vec<Value> = v
            .as_array()
            .map(|a| {
                a.iter()
                    .take(MAX_REPOS)
                    .map(|r| {
                        json!({"name": clean(&r["full_name"], 140), "private": r["private"].as_bool().unwrap_or(false),
                            "updated_at": clean(&r["updated_at"], 40), "open_issues": r["open_issues_count"].as_u64().unwrap_or(0)})
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({"repos": repos}))
    }
}
