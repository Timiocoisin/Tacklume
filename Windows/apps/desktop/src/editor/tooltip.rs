use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::editor::icons::rounded;
use crate::editor::layout::{scale, LABELS};
use crate::editor::session::make_font;
use crate::editor::soft_layer;
use crate::editor::theme::{Elevation, Palette, Radius, TypeScale};

pub struct ToolbarTooltip(HWND);

impl ToolbarTooltip {
    pub unsafe fn new(owner: HWND) -> Result<Self, String> {
        let module = GetModuleHandleW(None).map_err(|err| err.to_string())?;
        let class = w!("TacklumeToolbarHint");
        RegisterClassW(&WNDCLASSW {
            // A layered surface owns the rounded corners and soft elevation.
            style: WNDCLASS_STYLES(0),
            hInstance: module.into(),
            lpszClassName: class,
            lpfnWndProc: Some(hint_proc),
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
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
        self.show_text(LABELS[button], anchor, dpi);
    }

    pub unsafe fn show_text(&self, text: &str, anchor: POINT, dpi: u32) {
        let terminated = crate::platform::tray::to_wide(text);
        let _ = SetWindowTextW(self.0, windows::core::PCWSTR(terminated.as_ptr()));

        let dc = GetDC(Some(self.0));
        if dc.0.is_null() {
            return;
        }
        let font = hint_font(dpi);
        let previous = SelectObject(dc, font.into());
        let mut label: Vec<u16> = text.encode_utf16().collect();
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

        let pad = scale(16, dpi);
        let card_width = (text.right - text.left) + 2 * pad;
        let card_height = scale(26, dpi);
        let shadow = scale(Elevation::SHADOW_PAD, dpi);
        let width = card_width + 2 * shadow;
        let height = card_height + 2 * shadow;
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
        let _ = SetWindowPos(
            self.0,
            Some(HWND_TOPMOST),
            left,
            anchor.y + scale(5, dpi) - shadow,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        present(self.0);
    }

    pub unsafe fn hide(&self) {
        let _ = ShowWindow(self.0, SW_HIDE);
    }

    #[cfg(test)]
    pub fn hwnd(&self) -> HWND {
        self.0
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
    make_font(
        scale(TypeScale::LABEL, dpi.max(96)),
        TypeScale::MEDIUM,
        w!("Microsoft YaHei UI"),
    )
}

/// Paint the bubble onto the layered window (same card language as popovers).
unsafe fn present(hwnd: HWND) {
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    if client.right <= 0 || client.bottom <= 0 {
        return;
    }
    let dpi = GetDpiForWindow(hwnd).max(96);
    let shadow = scale(Elevation::SHADOW_PAD, dpi);
    let mut label = [0u16; 64];
    let len = GetWindowTextW(hwnd, &mut label).max(0) as usize;
    let text = String::from_utf16_lossy(&label[..len]);
    let font = hint_font(dpi);
    let palette = &Palette::LIGHT;
    soft_layer::present_layered(
        hwnd,
        client.right,
        client.bottom,
        f64::from(scale(Radius::CHIP, dpi) / 2),
        3,
        palette.surface_raised,
        shadow,
        |dc, zoom| {
            let card = RECT {
                left: shadow * zoom,
                top: shadow * zoom,
                right: (client.right - shadow) * zoom,
                bottom: (client.bottom - shadow) * zoom,
            };
            rounded(
                dc,
                card,
                scale(Radius::CHIP, dpi) * zoom,
                palette.surface_raised,
                palette.outline,
                (scale(1, dpi) * zoom).max(1),
            );
        },
        Some(&|dc| {
            let mut bounds = RECT {
                left: shadow,
                top: shadow,
                right: client.right - shadow,
                bottom: client.bottom - shadow,
            };
            let previous = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(palette.ink));
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let _ = DrawTextW(
                dc,
                &mut wide,
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, previous);
        }),
    );
    let _ = DeleteObject(font.into());
}

unsafe extern "system" fn hint_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let _ = dc;
            present(hwnd);
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
