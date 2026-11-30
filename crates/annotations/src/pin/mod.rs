//! Minimal GDI layered pin from composed BGRA (PoC-06 path).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongW, RegisterClassW, SetWindowLongW,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WM_DESTROY, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::timing::{qpc, qpc_freq, qpc_ms};

const CLASS: &str = "TacklumePoC07Pin";

pub struct PinWindow {
    hwnd: HWND,
    hdc: HDC,
    hbmp: HBITMAP,
    bits: *mut u8,
    w: u32,
    h: u32,
    pub owned_bytes: usize,
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, w, l)
}

fn register() -> Result<(), String> {
    unsafe {
        let hmod = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let name: Vec<u16> = CLASS.encode_utf16().chain(std::iter::once(0)).collect();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hmod.into(),
            lpszClassName: windows::core::PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    }
    Ok(())
}

impl PinWindow {
    pub fn create(x: i32, y: i32, w: u32, h: u32, pixels: &[u8]) -> Result<(Self, f64), String> {
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        register()?;
        let t0 = qpc();
        unsafe {
            let hmod = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let name: Vec<u16> = CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                windows::core::PCWSTR(name.as_ptr()),
                windows::core::w!("TacklumePin07"),
                WS_POPUP,
                x,
                y,
                w as i32,
                h as i32,
                None,
                None,
                Some(hmod.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            let hdc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0 as u32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| e.to_string())?;
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
            let _ = SelectObject(hdc, HGDIOBJ(hbmp.0));
            let screen = GetDC(None);
            let mut src = POINT { x: 0, y: 0 };
            let mut pos = POINT { x, y };
            let mut size = SIZE {
                cx: w as i32,
                cy: h as i32,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: 0,
            };
            UpdateLayeredWindow(
                hwnd,
                Some(screen),
                Some(&pos),
                Some(&size),
                Some(hdc),
                Some(&src),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| e.to_string())?;
            let _ = ReleaseDC(None, screen);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w as i32,
                h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let ms = qpc_ms(t0, qpc(), qpc_freq());
            Ok((
                Self {
                    hwnd,
                    hdc,
                    hbmp,
                    bits: bits as *mut u8,
                    w,
                    h,
                    owned_bytes: pixels.len(),
                },
                ms,
            ))
        }
    }

    pub fn set_click_through(&self, on: bool) -> Result<(), String> {
        unsafe {
            let mut ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            if on {
                ex |= WS_EX_TRANSPARENT.0;
            } else {
                ex &= !WS_EX_TRANSPARENT.0;
            }
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex as i32);
        }
        Ok(())
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn destroy(self) {
        unsafe {
            let _ = SelectObject(self.hdc, HGDIOBJ::default());
            let _ = DeleteObject(HGDIOBJ(self.hbmp.0));
            let _ = DeleteDC(self.hdc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
