//! Role and lifecycle state machine.
//!
//! All transitions go through [`AppPhase::transition_to`] so the UI cannot enter
//! two states at once. Illegal transitions return an error instead of silently
//! being ignored.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    #[default]
    Host,
    Agent,
}

impl AppMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Host => "Host",
            Self::Agent => "Agent",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Host => "Jadikan PC ini studio",
            Self::Agent => "Bagikan layar laptop ini",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppPhase {
    #[default]
    Idle,
    PermissionSetup,
    Ready,
    Pairing,
    Connected,
    Live,
    Reconnecting,
    Stopping,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IllegalTransition {
    pub from: AppPhase,
    pub to: AppPhase,
}

impl fmt::Display for IllegalTransition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "transisi {:?} → {:?} tidak diizinkan",
            self.from, self.to
        )
    }
}

impl std::error::Error for IllegalTransition {}

impl AppPhase {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::PermissionSetup => "Izin sistem",
            Self::Ready => "Siap",
            Self::Pairing => "Pairing",
            Self::Connected => "Terhubung",
            Self::Live => "Live",
            Self::Reconnecting => "Menyambung ulang",
            Self::Stopping => "Menghentikan",
            Self::Error => "Error",
        }
    }

    pub const fn can_transition_to(self, next: Self) -> bool {
        use AppPhase::*;
        matches!(
            (self, next),
            (Idle, PermissionSetup)
                | (Idle, Ready)
                | (PermissionSetup, Ready)
                | (PermissionSetup, Error)
                | (Ready, Pairing)
                | (Ready, Live)
                | (Ready, Error)
                | (Pairing, Connected)
                | (Pairing, Ready)
                | (Pairing, Error)
                | (Connected, Live)
                | (Connected, Reconnecting)
                | (Connected, Ready)
                | (Connected, Error)
                | (Live, Stopping)
                | (Live, Reconnecting)
                | (Live, Error)
                | (Stopping, Ready)
                | (Stopping, Error)
                | (Reconnecting, Connected)
                | (Reconnecting, Error)
                | (Error, Ready)
                | (Error, Idle)
        )
    }

    pub fn transition_to(&mut self, next: Self) -> Result<(), IllegalTransition> {
        if self.can_transition_to(next) {
            *self = next;
            Ok(())
        } else {
            Err(IllegalTransition {
                from: *self,
                to: next,
            })
        }
    }

    pub fn is_live(self) -> bool {
        matches!(self, Self::Live | Self::Stopping)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_host_reaches_live() {
        let mut phase = AppPhase::Idle;
        for next in [
            AppPhase::PermissionSetup,
            AppPhase::Ready,
            AppPhase::Pairing,
            AppPhase::Connected,
            AppPhase::Live,
            AppPhase::Stopping,
            AppPhase::Ready,
        ] {
            phase.transition_to(next).unwrap();
        }
        assert_eq!(phase, AppPhase::Ready);
    }

    #[test]
    fn live_can_survive_agent_reconnect() {
        let mut phase = AppPhase::Live;
        phase.transition_to(AppPhase::Reconnecting).unwrap();
        phase.transition_to(AppPhase::Connected).unwrap();
        phase.transition_to(AppPhase::Live).unwrap();
        assert!(phase.is_live());
    }

    #[test]
    fn illegal_transitions_are_rejected_without_mutating() {
        let mut phase = AppPhase::Idle;
        let err = phase.transition_to(AppPhase::Live).unwrap_err();
        assert_eq!(err.from, AppPhase::Idle);
        assert_eq!(err.to, AppPhase::Live);
        assert_eq!(phase, AppPhase::Idle);
    }

    #[test]
    fn stopping_is_still_live_for_exit_confirmation() {
        assert!(AppPhase::Live.is_live());
        assert!(AppPhase::Stopping.is_live());
        assert!(!AppPhase::Reconnecting.is_live());
    }
}
