use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::editor::icons::rounded;
use crate::editor::layout::{scale, LABELS};
use crate::editor::session::make_font;

pub struct ToolbarTooltip(HWND);

impl ToolbarTooltip {
    pub unsafe fn new(owner: HWND) -> Result<Self, String> {
        let module = GetModuleHandleW(None).map_err(|err| err.to_string())?;
        let class = w!("TacklumeToolbarHint");
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            hInstance: module.into(),
            lpszClassName: class,
            lpfnWndProc: Some(hint_proc),
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(owner),
            None,
            Some(module.into()),
            None,
        )
        .map_err(|err| err.to_string())?;
        Ok(Self(window))
    }

    pub unsafe fn show(&self, button: usize, anchor: POINT, dpi: u32) {
        let mut label: Vec<u16> = LABELS[button].encode_utf16().collect();
        let terminated = crate::platform::tray::to_wide(LABELS[button]);
        let _ = SetWindowTextW(self.0, windows::core::PCWSTR(terminated.as_ptr()));

        let dc = GetDC(Some(self.0));
        if dc.0.is_null() {
            return;
        }
        let font = hint_font(dpi);
        let previous = SelectObject(dc, font.into());
        let mut text = RECT::default();
        DrawTextW(
            dc,
            &mut label,
            &mut text,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, previous);
        let _ = DeleteObject(font.into());
        ReleaseDC(Some(self.0), dc);

        let width = (text.right - text.left) + scale(18, dpi);
        let height = scale(25, dpi);
        let mut left = anchor.x - width / 2;
        let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            left = left.clamp(
                info.rcMonitor.left,
                (info.rcMonitor.right - width).max(info.rcMonitor.left),
            );
        }

        let diameter = scale(13, dpi);
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
        if !region.0.is_null() && SetWindowRgn(self.0, Some(region), false) == 0 {
            let _ = DeleteObject(region.into());
        }
        let _ = SetWindowPos(
            self.0,
            Some(HWND_TOPMOST),
            left,
            anchor.y + scale(5, dpi),
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(self.0), None, false);
    }

    pub unsafe fn hide(&self) {
        let _ = ShowWindow(self.0, SW_HIDE);
    }
}

impl Drop for ToolbarTooltip {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

unsafe fn hint_font(dpi: u32) -> HFONT {
    make_font(scale(12, dpi.max(96)), 400, w!("Microsoft YaHei UI"))
}

unsafe extern "system" fn hint_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut bounds = RECT::default();
            let _ = GetClientRect(hwnd, &mut bounds);
            let dpi = GetDpiForWindow(hwnd).max(96);
            rounded(dc, bounds, scale(13, dpi), 0x00312720, 0x00574a40, 1);

            let mut label = [0u16; 48];
            let len = GetWindowTextW(hwnd, &mut label).max(0) as usize;
            let font = hint_font(dpi);
            let previous = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00fbf7f4));
            DrawTextW(
                dc,
                &mut label[..len],
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, previous);
            let _ = DeleteObject(font.into());
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
