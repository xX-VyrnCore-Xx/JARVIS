//! Platform capability matrix (REQ-SCOPE-001/002).
//! macOS arm64 is the only supported client at M0; everything else reports why.

use jarvis_contracts::{ErrorCode, JarvisError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Ios,
    Android,
    Linux,
    Web,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Supported,
    /// Planned in a later milestone; not available now.
    Planned(&'static str),
    /// Explicitly excluded by SCOPE.md.
    Excluded(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    CoreHost,
    DesktopClient,
    MobileClient,
}

impl Platform {
    pub fn parse(s: &str) -> Result<Self, JarvisError> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "macos" => Self::MacOs,
            "windows" => Self::Windows,
            "ios" | "ipados" => Self::Ios,
            "android" => Self::Android,
            "linux" => Self::Linux,
            "web" => Self::Web,
            _ => {
                return Err(JarvisError::new(
                    ErrorCode::InvalidArgument,
                    "unknown platform",
                ))
            }
        })
    }

    pub fn support(self) -> Support {
        match self {
            Self::MacOs => Support::Supported,
            Self::Windows | Self::Ios | Self::Android => {
                Support::Planned("later milestone (M9); macOS first per ADR-006")
            }
            Self::Linux => {
                Support::Excluded("no official Linux client; servers are integration targets only")
            }
            Self::Web => {
                Support::Excluded("no official web client; browsers are integration targets only")
            }
        }
    }
}

impl Action {
    pub fn parse(s: &str) -> Result<Self, JarvisError> {
        Ok(match s {
            "core-host" => Self::CoreHost,
            "desktop-client" => Self::DesktopClient,
            "mobile-client" => Self::MobileClient,
            _ => {
                return Err(JarvisError::new(
                    ErrorCode::InvalidArgument,
                    "unknown action",
                ))
            }
        })
    }
}

/// Returns Ok for supported platform/action pairs, else CAPABILITY_UNAVAILABLE with an explanation.
pub fn check(platform: Platform, action: Action) -> Result<(), JarvisError> {
    let unavailable = |why: &str| {
        Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            format!("{action:?} on {platform:?}: {why}"),
        ))
    };
    match platform.support() {
        Support::Excluded(why) => unavailable(why),
        Support::Planned(why) => unavailable(why),
        Support::Supported => match action {
            Action::CoreHost | Action::DesktopClient => Ok(()),
            Action::MobileClient => {
                unavailable("mobile clients are not available on a desktop platform")
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_core_is_supported() {
        assert!(check(Platform::MacOs, Action::CoreHost).is_ok());
    }

    #[test]
    fn unsupported_reports_capability_unavailable_with_explanation() {
        for p in [
            Platform::Linux,
            Platform::Web,
            Platform::Windows,
            Platform::Ios,
            Platform::Android,
        ] {
            let e = check(p, Action::DesktopClient).unwrap_err();
            assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
            assert!(e.message.len() > 20, "needs explanation: {}", e.message);
            assert!(!e.trace_id.is_empty());
        }
    }

    #[test]
    fn matrix_excludes_linux_and_web() {
        assert!(matches!(Platform::Linux.support(), Support::Excluded(_)));
        assert!(matches!(Platform::Web.support(), Support::Excluded(_)));
    }

    #[test]
    fn unknown_input_is_invalid_argument() {
        assert_eq!(
            Platform::parse("beos").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            Action::parse("nope").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
}
