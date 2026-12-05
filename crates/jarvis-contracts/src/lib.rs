//! Common typed errors for JARVIS contracts (see docs/02-architecture/COMMUNICATION.md).

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Error codes shared by every specification's "Failure and recovery" section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidArgument,
    CapabilityUnavailable,
    PermissionDenied,
    DeadlineExceeded,
    ResourceExhausted,
}

impl ErrorCode {
    /// Every code of contract v1, in golden-file order.
    pub const ALL: [ErrorCode; 5] = [
        Self::InvalidArgument,
        Self::CapabilityUnavailable,
        Self::PermissionDenied,
        Self::DeadlineExceeded,
        Self::ResourceExhausted,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::CapabilityUnavailable => "CAPABILITY_UNAVAILABLE",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::DeadlineExceeded => "DEADLINE_EXCEEDED",
            Self::ResourceExhausted => "RESOURCE_EXHAUSTED",
        }
    }
}

/// Typed error carrying a trace identifier. Messages must already be redacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JarvisError {
    pub code: ErrorCode,
    pub message: String,
    pub trace_id: String,
}

impl JarvisError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            trace_id: new_trace_id(),
        }
    }
}

impl fmt::Display for JarvisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} (trace {})",
            self.code.as_str(),
            self.message,
            self.trace_id
        )
    }
}

impl std::error::Error for JarvisError {}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Process-unique trace id: time (ns) + counter. Not a security token.
pub fn new_trace_id() -> String {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{:x}-{:04x}", ns, COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Fills `buf` from the operating system's entropy source (`/dev/urandom`, or the system generator on
/// Windows).
pub fn os_random(buf: &mut [u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        buf.copy_from_slice(&jarvis_winpipe::random_bytes(buf.len())?);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(buf)
    }
}

/// Random UUIDv4 (RFC 4122) from the OS entropy source.
pub fn new_uuid() -> String {
    let mut b = [0u8; 16];
    os_random(&mut b).expect("OS entropy source unavailable");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Current UTC time as Unix milliseconds (all persisted timestamps use this).
pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    #[test]
    fn uuid_is_v4_and_unique() {
        let (a, b) = (super::new_uuid(), super::new_uuid());
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"));
    }

    use super::*;

    #[test]
    fn code_strings_match_spec() {
        assert_eq!(ErrorCode::InvalidArgument.as_str(), "INVALID_ARGUMENT");
        assert_eq!(
            ErrorCode::CapabilityUnavailable.as_str(),
            "CAPABILITY_UNAVAILABLE"
        );
        assert_eq!(ErrorCode::PermissionDenied.as_str(), "PERMISSION_DENIED");
        assert_eq!(ErrorCode::DeadlineExceeded.as_str(), "DEADLINE_EXCEEDED");
        assert_eq!(ErrorCode::ResourceExhausted.as_str(), "RESOURCE_EXHAUSTED");
    }

    #[test]
    fn test_testing_001_error_codes_match_golden_contract() {
        let golden: Vec<&str> = include_str!("../../../protocols/error-codes.v1.txt")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .collect();
        let actual: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(
            actual, golden,
            "contract v1 changed: add a new contract version instead"
        );
    }

    #[test]
    fn trace_ids_are_unique_and_displayed() {
        let a = JarvisError::new(ErrorCode::InvalidArgument, "bad");
        let b = JarvisError::new(ErrorCode::InvalidArgument, "bad");
        assert_ne!(a.trace_id, b.trace_id);
        assert!(a.to_string().contains(&a.trace_id));
    }
}
