//! L0–L3 layered lifecycle + delayed release of capture resources.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Deep idle: tray/hotkey/message loop only conceptually.
    L0,
    /// Warm prepare: light reusable objects (device optional).
    L1,
    /// Capture active.
    L2,
    /// Pins active (may coexist with L0/L1 after capture ends).
    L3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelayProfile {
    Immediate,
    Sec5,
    Sec15,
    Sec30,
    Resident,
}

impl DelayProfile {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "0" | "immediate" | "imm" => Self::Immediate,
            "5" | "5s" => Self::Sec5,
            "15" | "15s" => Self::Sec15,
            "30" | "30s" => Self::Sec30,
            "resident" | "keep" => Self::Resident,
            _ => Self::Sec5,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Immediate => "delay_0s",
            Self::Sec5 => "delay_5s",
            Self::Sec15 => "delay_15s",
            Self::Sec30 => "delay_30s",
            Self::Resident => "resident",
        }
    }

    pub fn duration(self) -> Option<Duration> {
        match self {
            Self::Immediate => Some(Duration::ZERO),
            Self::Sec5 => Some(Duration::from_secs(5)),
            Self::Sec15 => Some(Duration::from_secs(15)),
            Self::Sec30 => Some(Duration::from_secs(30)),
            Self::Resident => None,
        }
    }
}

/// What capture-side objects to keep during L1 warm window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepSet {
    /// Drop everything capture-related (L0).
    Nothing,
    /// Keep D3D device only.
    DeviceOnly,
    /// Keep device + Desktop Duplication.
    DeviceAndDup,
    /// Keep device + dup + hidden overlay hosts (PoC-05 S4-like).
    DeviceDupOverlay,
}

impl KeepSet {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "nothing" | "none" | "l0" => Self::Nothing,
            "device" => Self::DeviceOnly,
            "dup" | "device_dup" => Self::DeviceAndDup,
            "overlay" | "s4" => Self::DeviceDupOverlay,
            _ => Self::DeviceOnly,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Nothing => "keep_nothing",
            Self::DeviceOnly => "keep_device",
            Self::DeviceAndDup => "keep_device_dup",
            Self::DeviceDupOverlay => "keep_device_dup_overlay",
        }
    }
}

pub struct DelayedRelease {
    pub profile: DelayProfile,
    pub keep: KeepSet,
    armed_at: Option<Instant>,
}

impl DelayedRelease {
    pub fn new(profile: DelayProfile, keep: KeepSet) -> Self {
        Self {
            profile,
            keep,
            armed_at: None,
        }
    }

    pub fn arm_after_capture_end(&mut self) {
        if self.profile == DelayProfile::Resident {
            self.armed_at = None;
            return;
        }
        self.armed_at = Some(Instant::now());
    }

    pub fn cancel(&mut self) {
        self.armed_at = None;
    }

    /// Returns true when delay elapsed and release should run.
    pub fn should_release_now(&self) -> bool {
        let Some(d) = self.profile.duration() else {
            return false;
        };
        let Some(t0) = self.armed_at else {
            return false;
        };
        t0.elapsed() >= d
    }

    pub fn clear_armed(&mut self) {
        self.armed_at = None;
    }
}
