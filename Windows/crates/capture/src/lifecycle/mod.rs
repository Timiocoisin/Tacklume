//! Resource lifecycle strategies I1 / I2 / I3.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecyclePolicy {
    /// Hotkey init → full release on end.
    OnDemand,
    /// Keep DXGI device (+ optional duplication) for N seconds after session.
    Deferred { retain_secs: u64 },
    /// Keep DXGI device warm while process lives (not three backends).
    Resident,
}

impl LifecyclePolicy {
    pub fn name(self) -> &'static str {
        match self {
            Self::OnDemand => "I1_on_demand",
            Self::Deferred { retain_secs: 5 } => "I2_defer_5s",
            Self::Deferred { retain_secs: 15 } => "I2_defer_15s",
            Self::Deferred { retain_secs: 30 } => "I2_defer_30s",
            Self::Deferred { .. } => "I2_defer_custom",
            Self::Resident => "I3_resident",
        }
    }
}

#[derive(Debug)]
pub struct LifecycleController {
    pub policy: LifecyclePolicy,
    pub last_session_end: Option<Instant>,
    pub device_warm: bool,
}

impl LifecycleController {
    pub fn new(policy: LifecyclePolicy) -> Self {
        Self {
            policy,
            last_session_end: None,
            device_warm: matches!(policy, LifecyclePolicy::Resident),
        }
    }

    pub fn should_keep_device_after_session(&self) -> bool {
        match self.policy {
            LifecyclePolicy::OnDemand => false,
            LifecyclePolicy::Deferred { .. } | LifecyclePolicy::Resident => true,
        }
    }

    /// What is retained — never conflate device vs session vs full-screen texture.
    pub fn retain_description(&self) -> &'static str {
        match self.policy {
            LifecyclePolicy::OnDemand => "retain=none (release device, duplication, freeze tex, overlays)",
            LifecyclePolicy::Deferred { .. } => {
                "retain=D3D11 device (+ factory); release freeze textures & overlays & duplication immediately"
            }
            LifecyclePolicy::Resident => {
                "retain=D3D11 device; release freeze textures & overlays each session; duplication recreated per session"
            }
        }
    }

    pub fn on_session_end(&mut self) {
        self.last_session_end = Some(Instant::now());
        if matches!(self.policy, LifecyclePolicy::OnDemand) {
            self.device_warm = false;
        } else {
            self.device_warm = true;
        }
    }

    pub fn tick_expire(&mut self) -> bool {
        match self.policy {
            LifecyclePolicy::Deferred { retain_secs } => {
                if let Some(t) = self.last_session_end {
                    if t.elapsed() >= Duration::from_secs(retain_secs) {
                        self.device_warm = false;
                        self.last_session_end = None;
                        return true; // caller should drop device
                    }
                }
                false
            }
            _ => false,
        }
    }
}
