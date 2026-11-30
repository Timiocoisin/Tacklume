//! Screenshot session state machine.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Preparing,
    Selecting,
    Adjusting,
    Confirming,
    Cancelling,
    Releasing,
    ErrorRecovery,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Preparing => "Preparing",
            Self::Selecting => "Selecting",
            Self::Adjusting => "Adjusting",
            Self::Confirming => "Confirming",
            Self::Cancelling => "Cancelling",
            Self::Releasing => "Releasing",
            Self::ErrorRecovery => "ErrorRecovery",
        }
    }

    /// Whether a new hotkey may start a session.
    pub fn allows_new_capture(self) -> bool {
        matches!(self, Self::Idle)
    }
}

/// Ownership notes (documented for audit):
/// - Idle: no overlay HWND, no frozen textures; optional warm DXGI device (lifecycle I2/I3).
/// - Preparing: DXGI duplication + freeze textures owned by SnapshotSession.
/// - Selecting/Adjusting: overlay windows own D2D targets; freeze textures borrowed read-only.
/// - Confirming: readback staging temporary; then Releasing.
/// - Cancelling/Releasing/ErrorRecovery: tear down overlays then textures then optional device.
#[derive(Debug)]
pub struct StateMachine {
    pub state: SessionState,
    pub last_error: Option<String>,
}

impl Default for StateMachine {
    fn default() -> Self {
        Self {
            state: SessionState::Idle,
            last_error: None,
        }
    }
}

impl StateMachine {
    pub fn transition(&mut self, next: SessionState) {
        self.state = next;
    }

    pub fn fail(&mut self, msg: impl Into<String>) {
        self.last_error = Some(msg.into());
        self.state = SessionState::ErrorRecovery;
    }
}
