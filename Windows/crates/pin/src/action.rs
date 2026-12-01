//! Pending pin UI actions queued from the window procedure.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PinPendingAction {
    Close,
    CloseAll,
    Hide,
    ResetScale,
    SetScale(f32),
    SetOpacity(f32),
    ToggleTopmost,
    ToggleLock,
    TogglePassThrough,
    Rotate(bool),
    Copy,
    SavePng,
    SaveJpeg,
    WheelZoom { zoom_in: bool, cx: i32, cy: i32 },
    WheelOpacity(f32),
    RestoreDefaults,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinIoAction {
    Copy,
    SavePng,
    SaveJpeg,
    CloseAll,
}
