//! M0 companion slice: provider-independent identity, session context, supervised tasks and
//! offline capability reporting. Providers here are deterministic in-process mocks; real
//! provider adapters belong to the AI gateway (M2). No network code exists in this crate.

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::egress::{Destination, Egress, TransferRecord};
use jarvis_privacy::Classifier;

pub mod eval;

/// Persistent identity. Owned by the companion, never by a provider (REQ-VISION-001).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub persona: String,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            name: "JARVIS".into(),
            persona: "private single-owner companion; concise, honest, deny-by-default".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Companion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

/// Everything a provider may see: identity prompt plus the whole session history.
#[derive(Debug, Clone)]
pub struct Prompt {
    pub system: String,
    pub history: Vec<Message>,
    pub user: String,
}

pub trait Provider {
    fn id(&self) -> &str;
    fn requires_network(&self) -> bool;
    fn complete(&self, prompt: &Prompt) -> Result<String, JarvisError>;
}

fn persona_name(system: &str) -> &str {
    system
        .strip_prefix("You are ")
        .and_then(|s| s.split(',').next())
        .unwrap_or("?")
}

/// Deterministic mock: speaks as whoever the system prompt says, and reports how much context it saw.
pub struct MockProvider {
    id: &'static str,
    network: bool,
}

impl MockProvider {
    pub fn local(id: &'static str) -> Self {
        Self { id, network: false }
    }
    pub fn cloud(id: &'static str) -> Self {
        Self { id, network: true }
    }
}

impl Provider for MockProvider {
    fn id(&self) -> &str {
        self.id
    }
    fn requires_network(&self) -> bool {
        self.network
    }
    fn complete(&self, p: &Prompt) -> Result<String, JarvisError> {
        Ok(format!(
            "{}: ack '{}' (context={} prior messages)",
            persona_name(&p.system),
            p.user,
            p.history.len()
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available,
    Unavailable(String),
}

pub struct Companion {
    identity: Identity,
    history: Vec<Message>,
    provider: Box<dyn Provider>,
    online: bool,
    egress: Egress,
    transfers: Vec<TransferRecord>,
}

impl Companion {
    pub fn new(identity: Identity, provider: Box<dyn Provider>) -> Self {
        Self {
            identity,
            history: Vec::new(),
            provider,
            online: true,
            egress: Egress::new(Classifier::default()),
            transfers: Vec::new(),
        }
    }

    /// Use an owner-configured classifier (registered secrets, sensitive terms) for egress decisions.
    pub fn with_classifier(mut self, c: Classifier) -> Self {
        self.egress = Egress::new(c);
        self
    }

    /// Payload-free metadata of every request prepared for a provider, oldest first.
    pub fn transfers(&self) -> &[TransferRecord] {
        &self.transfers
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    pub fn history(&self) -> &[Message] {
        &self.history
    }

    pub fn provider_id(&self) -> &str {
        self.provider.id()
    }

    pub fn set_online(&mut self, online: bool) {
        self.online = online;
    }

    /// Switch provider; identity and session history are untouched by construction.
    pub fn switch_provider(&mut self, provider: Box<dyn Provider>) {
        self.provider = provider;
    }

    pub fn provider_availability(&self) -> Availability {
        if self.provider.requires_network() && !self.online {
            Availability::Unavailable(format!(
                "provider '{}' requires network access and the host is offline",
                self.provider.id()
            ))
        } else {
            Availability::Available
        }
    }

    pub fn say(&mut self, text: &str) -> Result<String, JarvisError> {
        if text.trim().is_empty() {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "empty message",
            ));
        }
        if let Availability::Unavailable(why) = self.provider_availability() {
            return Err(JarvisError::new(ErrorCode::CapabilityUnavailable, why));
        }
        // Privacy first: what a cloud provider receives is minimized and redacted, restricted data
        // is refused (REQ-PRIVACY-001). Local providers see the data unchanged.
        let dest = if self.provider.requires_network() {
            Destination::Cloud(self.provider.id().to_string())
        } else {
            Destination::Local
        };
        let system = format!("You are {}, {}", self.identity.name, self.identity.persona);
        let past: Vec<String> = self.history.iter().map(|m| m.text.clone()).collect();
        let prepared = self.egress.prepare(&dest, &system, &past, text)?;
        let prompt = Prompt {
            system: prepared.system,
            history: self
                .history
                .iter()
                .zip(prepared.history)
                .map(|(m, t)| Message {
                    role: m.role,
                    text: t,
                })
                .collect(),
            user: prepared.current,
        };
        self.transfers.push(prepared.record);
        let reply = self.provider.complete(&prompt)?;
        self.history.push(Message {
            role: Role::User,
            text: text.into(),
        });
        self.history.push(Message {
            role: Role::Companion,
            text: reply.clone(),
        });
        Ok(reply)
    }

    /// Explicit capability report; nothing unavailable is silently skipped (REQ-REQUIREMENTS-002).
    pub fn capabilities(&self) -> Vec<(&'static str, Availability)> {
        vec![
            ("conversation", self.provider_availability()),
            ("local-task", Availability::Available),
            (
                "cloud-provider",
                if self.online {
                    Availability::Available
                } else {
                    Availability::Unavailable("host is offline".into())
                },
            ),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAction {
    CountWords(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Pending,
    Completed,
    Denied,
}

#[derive(Debug)]
struct Task {
    action: LocalAction,
    state: TaskState,
    result: Option<String>,
}

/// Supervised tasks never execute until explicitly approved, and execute at most once.
#[derive(Debug, Default)]
pub struct Supervisor {
    tasks: Vec<Task>,
    executions: usize,
}

impl Supervisor {
    pub fn submit(&mut self, action: LocalAction) -> usize {
        self.tasks.push(Task {
            action,
            state: TaskState::Pending,
            result: None,
        });
        self.tasks.len() - 1
    }

    fn pending(&mut self, id: usize) -> Result<&mut Task, JarvisError> {
        let t = self
            .tasks
            .get_mut(id)
            .ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "unknown task id"))?;
        if t.state != TaskState::Pending {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "task is not pending approval",
            ));
        }
        Ok(t)
    }

    pub fn approve(&mut self, id: usize) -> Result<String, JarvisError> {
        let t = self.pending(id)?;
        let LocalAction::CountWords(text) = &t.action;
        let out = format!("{} words", text.split_whitespace().count());
        t.state = TaskState::Completed;
        t.result = Some(out.clone());
        self.executions += 1;
        Ok(out)
    }

    pub fn deny(&mut self, id: usize) -> Result<(), JarvisError> {
        self.pending(id)?.state = TaskState::Denied;
        Ok(())
    }

    pub fn state(&self, id: usize) -> Option<TaskState> {
        self.tasks.get(id).map(|t| t.state)
    }

    pub fn executions(&self) -> usize {
        self.executions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn companion() -> Companion {
        Companion::new(
            Identity::default(),
            Box::new(MockProvider::local("mock-local-a")),
        )
    }

    #[test]
    fn test_vision_001_provider_switch_keeps_identity_and_context() {
        let mut c = companion();
        let id_before = c.identity().clone();
        let r1 = c.say("hello").unwrap();
        assert!(r1.starts_with("JARVIS:") && r1.contains("context=0"));
        c.switch_provider(Box::new(MockProvider::local("mock-local-b")));
        assert_eq!(c.provider_id(), "mock-local-b");
        let r2 = c.say("what did I say first?").unwrap();
        // Same persona, and the new provider saw the earlier turn (2 prior messages).
        assert!(r2.starts_with("JARVIS:"), "{r2}");
        assert!(r2.contains("context=2"), "{r2}");
        assert_eq!(c.identity(), &id_before);
        assert_eq!(c.history().len(), 4);
        assert_eq!(c.history()[0].text, "hello");
    }

    #[test]
    fn test_vision_002_identity_has_no_provider_specific_fields() {
        let id = Identity::default();
        for p in ["mock-local-a", "mock-local-b", "mock-cloud"] {
            assert!(!id.name.contains(p) && !id.persona.contains(p));
        }
    }

    #[test]
    fn test_vision_002_supervised_task_requires_approval_and_runs_once() {
        let mut s = Supervisor::default();
        let t = s.submit(LocalAction::CountWords("one two three".into()));
        assert_eq!(s.state(t), Some(TaskState::Pending));
        assert_eq!(s.executions(), 0, "nothing runs before approval");
        assert_eq!(s.approve(t).unwrap(), "3 words");
        assert_eq!(s.executions(), 1);
        assert_eq!(s.approve(t).unwrap_err().code, ErrorCode::PermissionDenied);
        assert_eq!(s.executions(), 1, "approval replay must not re-execute");
    }

    #[test]
    fn test_vision_002_denied_task_never_executes() {
        let mut s = Supervisor::default();
        let t = s.submit(LocalAction::CountWords("a b".into()));
        s.deny(t).unwrap();
        assert_eq!(s.approve(t).unwrap_err().code, ErrorCode::PermissionDenied);
        assert_eq!(s.executions(), 0);
        assert_eq!(s.approve(99).unwrap_err().code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn test_requirements_002_offline_local_works_and_unavailable_reported() {
        let mut c = Companion::new(
            Identity::default(),
            Box::new(MockProvider::cloud("mock-cloud")),
        );
        c.set_online(false);
        let e = c.say("hi").unwrap_err();
        assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
        assert!(e.message.contains("offline"));
        assert!(c.history().is_empty(), "failed call must not alter session");
        let caps = c.capabilities();
        assert!(matches!(
            caps.iter().find(|(n, _)| *n == "cloud-provider").unwrap().1,
            Availability::Unavailable(_)
        ));
        assert_eq!(
            caps.iter().find(|(n, _)| *n == "local-task").unwrap().1,
            Availability::Available
        );
        // Local authorised task still works offline; local provider still converses.
        let mut s = Supervisor::default();
        let t = s.submit(LocalAction::CountWords("x y".into()));
        assert_eq!(s.approve(t).unwrap(), "2 words");
        c.switch_provider(Box::new(MockProvider::local("mock-local-a")));
        assert!(c.say("hi").is_ok());
    }

    /// Provider that records exactly what it was sent.
    struct Capture {
        cloud: bool,
        seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl Provider for Capture {
        fn id(&self) -> &str {
            "capture"
        }
        fn requires_network(&self) -> bool {
            self.cloud
        }
        fn complete(&self, p: &Prompt) -> Result<String, JarvisError> {
            let wire = format!(
                "{}|{}|{}",
                p.system,
                p.history
                    .iter()
                    .map(|m| m.text.as_str())
                    .collect::<Vec<_>>()
                    .join("|"),
                p.user
            );
            self.seen.lock().unwrap().push(wire);
            Ok("ok".into())
        }
    }

    #[test]
    fn test_privacy_001_secret_canary_never_reaches_a_cloud_provider() {
        let canary = format!("canary-{}", "7f3a9c1e5b2d");
        let mut clf = Classifier::default();
        clf.register_canary(&canary);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut c = Companion::new(
            Identity::default(),
            Box::new(Capture {
                cloud: false,
                seen: seen.clone(),
            }),
        )
        .with_classifier(clf);
        // A local provider legitimately sees the secret; it stays on the device.
        c.say(&format!("my vault code is {canary}")).unwrap();
        assert!(seen.lock().unwrap()[0].contains(&canary));
        seen.lock().unwrap().clear();
        // Switch to a cloud provider: the earlier secret is withheld from the request.
        c.switch_provider(Box::new(Capture {
            cloud: true,
            seen: seen.clone(),
        }));
        c.say("what is 2+2? write to ann@example.org").unwrap();
        {
            let wire = seen.lock().unwrap()[0].clone();
            assert!(
                !wire.contains(&canary) && !wire.contains("ann@example.org"),
                "{wire}"
            );
            assert!(
                wire.contains(jarvis_privacy::egress::WITHHELD)
                    && wire.contains("[REDACTED:email address]")
            );
        }
        // A new message that contains the secret is refused and nothing is sent or remembered.
        let before = (seen.lock().unwrap().len(), c.history().len());
        let e = c.say(&format!("remember {canary}")).unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        assert!(!e.message.contains(&canary));
        assert_eq!((seen.lock().unwrap().len(), c.history().len()), before);
        // Transfer metadata is recorded without payload: destination, class, counts only.
        let t = c.transfers();
        assert_eq!(t.len(), 2);
        assert_eq!(
            (t[1].destination.as_str(), t[1].class),
            ("cloud:capture", jarvis_privacy::Class::Restricted) // highest class in the material; the restricted part was withheld
        );
        assert!(t[1].redactions >= 2 && t[1].bytes > 0);
    }

    #[test]
    fn empty_message_is_invalid_argument() {
        assert_eq!(
            companion().say("  ").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
}
