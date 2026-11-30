//! Snapshot freshness policy — PoC-04 does NOT use PoC-03.1 CPU static-cache for UI freezes.

use crate::timing::qpc;

/// PoC-03.1 `last_cpu` static-cache is valid only for:
/// - repeated CPU capture benches on an unchanged desktop, OR
/// - explicit freeze UX where "same pixels" is correct.
///
/// For hotkey → overlay, each session MUST obtain a frame whose age is bounded
/// relative to T1 (hotkey). We never return a CPU cache hit as "fresh desktop".

#[derive(Clone, Debug)]
pub struct SnapshotMeta {
    pub request_qpc: i64,
    pub frame_acquired_qpc: i64,
    pub copied_to_freeze_qpc: i64,
    pub source: SnapshotSource,
    pub age_at_request_ms: f64,
    pub notes: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotSource {
    /// Fresh AcquireNextFrame after nudge (preferred for overlay).
    FreshAcquire,
    /// ACCESS_LOST recovery then acquire.
    RecoveredAcquire,
    /// Explicitly rejected for overlay path.
    StaticCacheHitForbidden,
}

impl SnapshotMeta {
    pub fn begin_request() -> Self {
        Self {
            request_qpc: qpc(),
            frame_acquired_qpc: 0,
            copied_to_freeze_qpc: 0,
            source: SnapshotSource::FreshAcquire,
            age_at_request_ms: 0.0,
            notes: String::new(),
        }
    }
}

/// Documented invalidation conditions for any future cache:
/// - New window / close / video / drag / taskbar change / topology change / ACCESS_LOST
/// - Any successful AcquireNextFrame with AccumulatedFrames > 0 or LastPresentTime change
/// Overlay path: treat every hotkey as invalidation → always re-acquire.
pub fn overlay_requires_fresh_frame() -> bool {
    true
}
