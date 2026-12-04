//! Platform capabilities (M9, REQ-PLATFORMS-001). Each operation that needs a native adapter is
//! judged twice: does the platform support it by design (macOS fully; Windows later; no promise of
//! background execution or screen control on phones), and is the adapter for it present in this
//! build? An operation that fails either test is hidden from what a client is offered, and asking
//! for it anyway gets `CAPABILITY_UNAVAILABLE` with the reason.

use jarvis_contracts::{ErrorCode, JarvisError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Ios,
    Android,
}

impl Platform {
    pub const ALL: [Platform; 4] = [Self::MacOs, Self::Windows, Self::Ios, Self::Android];

    pub fn name(self) -> &'static str {
        match self {
            Self::MacOs => "macOS",
            Self::Windows => "Windows",
            Self::Ios => "iOS/iPadOS",
            Self::Android => "Android",
        }
    }
}

struct Spec {
    op: &'static str,
    /// The adapter a build must contain to offer this operation.
    adapter: &'static str,
    /// `None` when the platform supports it by design; otherwise why it does not.
    unsupported: fn(Platform) -> Option<&'static str>,
}

const PHONE_BACKGROUND: &str = "phones give no promise of background execution";
const PHONE_SCREEN: &str = "phones give no promise of screen control";

const SPECS: [Spec; 6] = [
    Spec {
        op: "screen.capture",
        adapter: "screencapturekit",
        unsupported: |p| matches!(p, Platform::Ios | Platform::Android).then_some(PHONE_SCREEN),
    },
    Spec {
        op: "ui.accessibility",
        adapter: "accessibility",
        unsupported: |p| matches!(p, Platform::Ios | Platform::Android).then_some(PHONE_SCREEN),
    },
    Spec {
        op: "background.run",
        adapter: "background",
        unsupported: |p| matches!(p, Platform::Ios | Platform::Android).then_some(PHONE_BACKGROUND),
    },
    Spec {
        op: "keychain.secret",
        adapter: "keychain",
        unsupported: |_| None,
    },
    Spec {
        op: "notify",
        adapter: "notifications",
        unsupported: |_| None,
    },
    Spec {
        op: "speech.listen",
        adapter: "microphone",
        unsupported: |_| None,
    },
];

fn unavailable(m: String) -> JarvisError {
    JarvisError::new(ErrorCode::CapabilityUnavailable, m)
}

/// The operations a client may be offered on `platform` with these adapters installed.
pub struct Negotiation<'a> {
    platform: Platform,
    adapters: &'a [&'a str],
}

impl<'a> Negotiation<'a> {
    pub fn new(platform: Platform, adapters: &'a [&'a str]) -> Self {
        Self { platform, adapters }
    }

    fn spec(op: &str) -> Result<&'static Spec, JarvisError> {
        SPECS
            .iter()
            .find(|s| s.op == op)
            .ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "unknown operation"))
    }

    /// `Ok` when the operation can run here, otherwise why not.
    pub fn check(&self, op: &str) -> Result<(), JarvisError> {
        let s = Self::spec(op)?;
        if let Some(why) = (s.unsupported)(self.platform) {
            return Err(unavailable(format!(
                "'{op}' is not offered on {}: {why}",
                self.platform.name()
            )));
        }
        if !self.adapters.contains(&s.adapter) {
            return Err(unavailable(format!(
                "'{op}' needs the '{}' adapter, which is not installed in this {} build",
                s.adapter,
                self.platform.name()
            )));
        }
        Ok(())
    }

    /// Only what can run: unsupported operations are not listed at all.
    pub fn offered(&self) -> Vec<&'static str> {
        SPECS
            .iter()
            .filter(|s| self.check(s.op).is_ok())
            .map(|s| s.op)
            .collect()
    }

    /// Every operation with its reason when hidden, for a screen that explains itself.
    pub fn report(&self) -> Vec<(&'static str, Result<(), String>)> {
        SPECS
            .iter()
            .map(|s| (s.op, self.check(s.op).map_err(|e| e.message)))
            .collect()
    }
}

/// Every adapter this specification knows about.
pub fn all_adapters() -> Vec<&'static str> {
    SPECS.iter().map(|s| s.adapter).collect()
}
