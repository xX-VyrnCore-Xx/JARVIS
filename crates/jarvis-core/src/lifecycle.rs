//! Core lifecycle (REQ-SYSTEM-CORE-001): STARTING, READY, DEGRADED, STOPPING, STOPPED.

use jarvis_contracts::{ErrorCode, JarvisError};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Starting,
    Ready,
    Degraded,
    Stopping,
    Stopped,
}

impl State {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "STARTING",
            Self::Ready => "READY",
            Self::Degraded => "DEGRADED",
            Self::Stopping => "STOPPING",
            Self::Stopped => "STOPPED",
        }
    }

    pub const fn can_go(self, to: Self) -> bool {
        matches!(
            (self, to),
            (
                Self::Starting,
                Self::Ready | Self::Degraded | Self::Stopping
            ) | (Self::Ready, Self::Degraded | Self::Stopping)
                | (Self::Degraded, Self::Ready | Self::Stopping)
                | (Self::Stopping, Self::Stopped)
        )
    }
}

pub struct Lifecycle(Mutex<State>);

impl Default for Lifecycle {
    fn default() -> Self {
        Self(Mutex::new(State::Starting))
    }
}

impl Lifecycle {
    pub fn get(&self) -> State {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Checked transition; same-state is a no-op so callers may report idempotently.
    pub fn set(&self, to: State) -> Result<(), JarvisError> {
        let mut s = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *s == to {
            return Ok(());
        }
        if !s.can_go(to) {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "illegal lifecycle transition {} -> {}",
                    s.as_str(),
                    to.as_str()
                ),
            ));
        }
        *s = to;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legal_and_illegal_transitions() {
        let l = Lifecycle::default();
        assert_eq!(l.get(), State::Starting);
        assert!(l.set(State::Stopped).is_err(), "cannot skip STOPPING");
        l.set(State::Ready).unwrap();
        l.set(State::Degraded).unwrap();
        l.set(State::Ready).unwrap();
        l.set(State::Stopping).unwrap();
        assert!(
            l.set(State::Ready).is_err(),
            "no resurrection while stopping"
        );
        l.set(State::Stopped).unwrap();
        assert!(l.set(State::Starting).is_err(), "STOPPED is terminal");
        assert!(l.set(State::Stopped).is_ok());
    }
}
