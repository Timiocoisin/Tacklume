//! Virtual-desktop physical-pixel coordinate model (PMv2).

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MONITOR_DPI_TYPE};
use windows::core::BOOL;
use windows::Win32::Foundation::LPARAM;

#[derive(Clone, Debug)]
pub struct MonitorGeom {
    pub index: usize,
    pub hmonitor: HMONITOR,
    pub name: String,
    pub rect: RECT, // physical pixels, may be negative
    pub is_primary: bool,
    pub dpi: u32,
}

#[derive(Clone, Debug)]
pub struct DesktopGeom {
    pub monitors: Vec<MonitorGeom>,
    pub bounds: RECT,
}

impl DesktopGeom {
    pub fn refresh() -> Self {
        let monitors = enumerate_monitors();
        let bounds = virtual_bounds(&monitors);
        Self { monitors, bounds }
    }

    pub fn width(&self) -> i32 {
        self.bounds.right - self.bounds.left
    }

    pub fn height(&self) -> i32 {
        self.bounds.bottom - self.bounds.top
    }

    /// Screen physical point → which monitor (if any).
    pub fn monitor_at(&self, x: i32, y: i32) -> Option<usize> {
        self.monitors.iter().position(|m| point_in_rect(x, y, &m.rect))
    }

    /// Intersection of selection with monitor i, in screen coords.
    pub fn intersect_monitor(&self, sel: RECT, index: usize) -> Option<RECT> {
        let m = self.monitors.get(index)?;
        intersect_rect(sel, m.rect)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NormRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl NormRect {
    pub fn from_points(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self {
            left: x0.min(x1),
            top: y0.min(y1),
            right: x0.max(x1),
            bottom: y0.max(y1),
        }
    }

    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn area(&self) -> i64 {
        self.width() as i64 * self.height() as i64
    }

    pub fn to_rect(self) -> RECT {
        RECT {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }

    pub fn clamp_to(self, bounds: RECT) -> Self {
        Self {
            left: self.left.clamp(bounds.left, bounds.right),
            top: self.top.clamp(bounds.top, bounds.bottom),
            right: self.right.clamp(bounds.left, bounds.right),
            bottom: self.bottom.clamp(bounds.top, bounds.bottom),
        }
    }

    pub fn offset(self, dx: i32, dy: i32) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
        }
    }
}

pub fn point_in_rect(x: i32, y: i32, r: &RECT) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub fn intersect_rect(a: RECT, b: RECT) -> Option<RECT> {
    let left = a.left.max(b.left);
    let top = a.top.max(b.top);
    let right = a.right.min(b.right);
    let bottom = a.bottom.min(b.bottom);
    if right > left && bottom > top {
        Some(RECT {
            left,
            top,
            right,
            bottom,
        })
    } else {
        None
    }
}

pub fn virtual_bounds(mons: &[MonitorGeom]) -> RECT {
    if mons.is_empty() {
        return RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
    }
    let mut b = mons[0].rect;
    for m in mons.iter().skip(1) {
        b.left = b.left.min(m.rect.left);
        b.top = b.top.min(m.rect.top);
        b.right = b.right.max(m.rect.right);
        b.bottom = b.bottom.max(m.rect.bottom);
    }
    b
}

struct EnumState {
    list: Vec<MonitorGeom>,
}

unsafe extern "system" fn monitor_enum(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let state = &mut *(lparam.0 as *mut EnumState);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info as *mut _ as *mut _).as_bool() {
        let name = String::from_utf16_lossy(
            &info
                .szDevice
                .iter()
                .copied()
                .take_while(|&c| c != 0)
                .collect::<Vec<_>>(),
        );
        let mut dpi_x = 0u32;
        let mut dpi_y = 0u32;
        let dpi = if GetDpiForMonitor(hmonitor, MONITOR_DPI_TYPE(0), &mut dpi_x, &mut dpi_y).is_ok()
        {
            dpi_x
        } else {
            96
        };
        state.list.push(MonitorGeom {
            index: 0,
            hmonitor,
            name,
            rect: info.monitorInfo.rcMonitor,
            is_primary: (info.monitorInfo.dwFlags & 1) != 0,
            dpi,
        });
    }
    BOOL(1)
}

pub fn enumerate_monitors() -> Vec<MonitorGeom> {
    let mut state = EnumState { list: Vec::new() };
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(monitor_enum),
            LPARAM(&mut state as *mut _ as isize),
        );
    }
    state.list.sort_by(|a, b| match (a.is_primary, b.is_primary) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => (a.rect.left, a.rect.top).cmp(&(b.rect.left, b.rect.top)),
    });
    for (i, m) in state.list.iter_mut().enumerate() {
        m.index = i;
    }
    state.list
}
