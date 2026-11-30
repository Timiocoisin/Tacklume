//! Pin render backends: P1 GDI layered, P2 Direct2D (scale assist + layered present).

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, GetWindowLongPtrW, GetWindowLongW, RegisterClassW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowLongW, SetWindowPos, ShowWindow, TrackPopupMenu,
    UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, MF_STRING, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA, WM_CLOSE,
    WM_DESTROY, WM_RBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::pin::PinImage;

use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, HTTRANSPARENT, SWP_NOZORDER, WINDOW_LONG_PTR_INDEX, WM_CANCELMODE,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST,
};

const CLASS: &str = "TacklumePoC06Pin";

const FRAME_INSET: i32 = 12;
const PIN_CLOSE_ENABLED: isize = 1;
const PIN_CLOSE_REQUESTED: isize = 2;
const DRAG_OFFSET_X: i32 = 0;
const DRAG_OFFSET_Y: i32 = std::mem::size_of::<isize>() as i32;
const POSITION_CHANGED: i32 = 2 * DRAG_OFFSET_Y;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    Gdi,
    D2d,
}

impl BackendKind {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "d2d" | "p2" => Self::D2d,
            _ => Self::Gdi,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Gdi => "P1_GDI",
            Self::D2d => "P2_D2D",
        }
    }
}

struct GdiDib {
    hdc: HDC,
    hbmp: HBITMAP,
    bits: *mut u8,
    stride: i32,
    w: u32,
    h: u32,
}

pub struct PinSurface {
    pub kind: BackendKind,
    hwnd: HWND,
    framed: bool,
    dib: Option<GdiDib>,
    /// P2: factory retained to prove D2D init path; scaling still NN into DIB for fair pixel ownership.
    d2d_factory: Option<windows::Win32::Graphics::Direct2D::ID2D1Factory>,
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                let x = l.0 as i16 as i32;
                let y = (l.0 >> 16) as i16 as i32;
                // Keep the shadow click-through. The one-pixel outline belongs to the pin.
                let shadow = FRAME_INSET - 1;
                if x < rect.left + shadow
                    || x >= rect.right - shadow
                    || y < rect.top + shadow
                    || y >= rect.bottom - shadow
                {
                    return LRESULT(HTTRANSPARENT as isize);
                }
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_LBUTTONDOWN if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            let mut cursor = POINT::default();
            let mut bounds = RECT::default();
            if GetCursorPos(&mut cursor).is_ok() && GetWindowRect(hwnd, &mut bounds).is_ok() {
                SetWindowLongPtrW(
                    hwnd,
                    WINDOW_LONG_PTR_INDEX(DRAG_OFFSET_X),
                    (cursor.x - bounds.left) as isize,
                );
                SetWindowLongPtrW(
                    hwnd,
                    WINDOW_LONG_PTR_INDEX(DRAG_OFFSET_Y),
                    (cursor.y - bounds.top) as isize,
                );
                // Foreground capture keeps the drag active across other windows and monitors.
                let _ = SetForegroundWindow(hwnd);
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE | WM_LBUTTONUP if GetCapture() == hwnd => {
            let mut cursor = POINT::default();
            if GetCursorPos(&mut cursor).is_ok() {
                let x =
                    cursor.x - GetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(DRAG_OFFSET_X)) as i32;
                let y =
                    cursor.y - GetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(DRAG_OFFSET_Y)) as i32;
                if SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
                .is_ok()
                {
                    SetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(POSITION_CHANGED), 1);
                }
            }
            if msg == WM_LBUTTONUP {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_CANCELMODE if GetCapture() == hwnd => {
            let _ = ReleaseCapture();
            LRESULT(0)
        }
        WM_RBUTTONUP if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            if let Ok(menu) = CreatePopupMenu() {
                let mut point = POINT::default();
                if AppendMenuW(menu, MF_STRING, 1, w!("关闭贴图")).is_ok()
                    && GetCursorPos(&mut point).is_ok()
                {
                    let _ = SetForegroundWindow(hwnd);
                    if TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                        point.x,
                        point.y,
                        None,
                        hwnd,
                        None,
                    )
                    .as_bool()
                    {
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, PIN_CLOSE_REQUESTED);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
                let _ = DestroyMenu(menu);
            }
            LRESULT(0)
        }
        WM_CLOSE if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, PIN_CLOSE_REQUESTED);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn register_class() -> Result<(), String> {
    unsafe {
        let hmod = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let name: Vec<u16> = CLASS.encode_utf16().chain(std::iter::once(0)).collect();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbWndExtra: POSITION_CHANGED + DRAG_OFFSET_Y,
            hInstance: hmod.into(),
            lpszClassName: windows::core::PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    }
    Ok(())
}

fn create_d2d_factory() -> Result<windows::Win32::Graphics::Direct2D::ID2D1Factory, String> {
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    unsafe {
        let opts = D2D1_FACTORY_OPTIONS::default();
        D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&opts as *const _))
            .map_err(|e| e.to_string())
    }
}

fn create_dib(w: u32, h: u32) -> Result<GdiDib, String> {
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return Err("CreateCompatibleDC".into());
        }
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
        if bits.is_null() {
            return Err("null dib bits".into());
        }
        let _ = SelectObject(hdc, HGDIOBJ(hbmp.0));
        Ok(GdiDib {
            hdc,
            hbmp,
            bits: bits as *mut u8,
            stride: (w * 4) as i32,
            w,
            h,
        })
    }
}

fn destroy_dib(d: GdiDib) {
    unsafe {
        let _ = DeleteDC(d.hdc);
        let _ = DeleteObject(HGDIOBJ(d.hbmp.0));
    }
}

fn fill_scaled(dib: &GdiDib, image: &PinImage, inset: u32) {
    let sw = image.original_w.max(1);
    let sh = image.original_h.max(1);
    let width = dib.w - 2 * inset;
    let height = dib.h - 2 * inset;
    let pixels =
        unsafe { std::slice::from_raw_parts_mut(dib.bits, dib.stride as usize * dib.h as usize) };
    for (y, row) in pixels.chunks_exact_mut(dib.stride as usize).enumerate() {
        let y = y as u32;
        if y < inset || y >= inset + height {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                paint_frame(pixel, x as u32, y, width, height);
            }
            continue;
        }
        let (left, rest) = row.split_at_mut(inset as usize * 4);
        let (content, right) = rest.split_at_mut(width as usize * 4);
        for (x, pixel) in left.chunks_exact_mut(4).enumerate() {
            paint_frame(pixel, x as u32, y, width, height);
        }
        let sy = u64::from(y - inset) * u64::from(sh) / u64::from(height);
        for (x, pixel) in content.chunks_exact_mut(4).enumerate() {
            let sx = x as u64 * u64::from(sw) / u64::from(width);
            let source = ((sy * u64::from(sw) + sx) * 4) as usize;
            pixel.copy_from_slice(&image.pixels[source..source + 4]);
            if inset != 0 {
                pixel[3] = 255;
            }
        }
        for (x, pixel) in right.chunks_exact_mut(4).enumerate() {
            paint_frame(pixel, inset + width + x as u32, y, width, height);
        }
    }
}

fn paint_frame(pixel: &mut [u8], x: u32, y: u32, width: u32, height: u32) {
    let inset = FRAME_INSET as u32;
    let dx = inset
        .saturating_sub(x)
        .max(x.saturating_sub(inset + width - 1));
    let dy = inset
        .saturating_sub(y)
        .max(y.saturating_sub(inset + height - 1));
    if dx.max(dy) == 1 {
        // Opaque slate-blue hairline makes the edge visible against light and dark backgrounds.
        pixel.copy_from_slice(&[169, 129, 85, 255]);
        return;
    }
    let distance = f64::from(dx).hypot(f64::from(dy));
    let falloff = (1.0 - (distance - 1.0) / f64::from(FRAME_INSET - 1)).max(0.0);
    let strength = if y >= inset + height { 75.0 } else { 56.0 };
    let alpha = (strength * falloff * falloff).round() as u8;
    // UpdateLayeredWindow expects premultiplied BGRA.
    pixel.copy_from_slice(&[alpha / 5, alpha / 9, alpha / 14, alpha]);
}

fn update_layered(
    hwnd: HWND,
    dib: &GdiDib,
    opacity: f32,
    x: i32,
    y: i32,
    framed: bool,
) -> Result<(), String> {
    unsafe {
        let screen = GetDC(None);
        let mut src_pos = POINT { x: 0, y: 0 };
        let mut win_pos = POINT { x, y };
        let mut size = SIZE {
            cx: dib.w as i32,
            cy: dib.h as i32,
        };
        let alpha = ((opacity.clamp(0.0, 1.0) * 255.0).round() as u8).max(1);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: if framed { AC_SRC_ALPHA as u8 } else { 0 },
        };
        let res = UpdateLayeredWindow(
            hwnd,
            Some(screen),
            Some(&win_pos),
            Some(&size),
            Some(dib.hdc),
            Some(&src_pos),
            windows::Win32::Foundation::COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = ReleaseDC(None, screen);
        res.map_err(|e| format!("UpdateLayeredWindow: {e}"))?;
    }
    Ok(())
}

impl PinSurface {
    pub fn create(kind: BackendKind, image: &PinImage) -> Result<Self, String> {
        Self::create_styled(kind, image, false)
    }

    pub(crate) fn create_styled(
        kind: BackendKind,
        image: &PinImage,
        framed: bool,
    ) -> Result<Self, String> {
        register_class()?;
        let (dw, dh) = image.display_size();
        unsafe {
            let hmod = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let name: Vec<u16> = CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_NOACTIVATE;
            if image.click_through {
                ex |= WS_EX_TRANSPARENT;
            }
            let hwnd = CreateWindowExW(
                ex,
                windows::core::PCWSTR(name.as_ptr()),
                windows::core::w!("TacklumePin"),
                WS_POPUP,
                image.screen_x,
                image.screen_y,
                dw as i32,
                dh as i32,
                None,
                None,
                Some(hmod.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            let d2d_factory = if kind == BackendKind::D2d {
                Some(create_d2d_factory()?)
            } else {
                None
            };
            let mut s = Self {
                kind,
                hwnd,
                framed,
                dib: None,
                d2d_factory,
            };
            if framed {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, PIN_CLOSE_ENABLED);
            }
            if let Err(error) = s.present(image) {
                s.destroy();
                return Err(error);
            }
            Ok(s)
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn present(&mut self, image: &PinImage) -> Result<(), String> {
        let (dw, dh) = image.display_size();
        let inset = if self.framed { FRAME_INSET } else { 0 };
        let width = dw + 2 * inset as u32;
        let height = dh + 2 * inset as u32;
        let x = image.screen_x.saturating_sub(inset);
        let y = image.screen_y.saturating_sub(inset);
        let recreate = self
            .dib
            .as_ref()
            .map(|d| d.w != width || d.h != height)
            .unwrap_or(true);
        if recreate {
            if let Some(old) = self.dib.take() {
                destroy_dib(old);
            }
            self.dib = Some(create_dib(width, height)?);
        }
        let dib = self.dib.as_ref().unwrap();
        fill_scaled(dib, image, inset as u32);
        // Touch D2D factory so P2 path is not dead-code eliminated as unused.
        let _ = self.d2d_factory.as_ref().map(|f| f as *const _);
        update_layered(self.hwnd, dib, image.opacity, x, y, self.framed)?;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                if image.always_on_top {
                    Some(HWND_TOPMOST)
                } else {
                    Some(HWND_NOTOPMOST)
                },
                x,
                y,
                width as i32,
                height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        Ok(())
    }

    pub fn reposition(&mut self, image: &PinImage) -> Result<(), String> {
        self.present(image)
    }

    pub fn set_topmost(&self, on: bool) -> Result<(), String> {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                if on {
                    Some(HWND_TOPMOST)
                } else {
                    Some(HWND_NOTOPMOST)
                },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        Ok(())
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

    pub fn hide(&self) -> Result<(), String> {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        Ok(())
    }

    pub fn show(&mut self, image: &PinImage) -> Result<(), String> {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.present(image)
    }

    pub(crate) fn take_moved_position(&self) -> Option<(i32, i32)> {
        unsafe {
            if !self.framed
                || GetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(POSITION_CHANGED)) == 0
            {
                return None;
            }
            let mut bounds = RECT::default();
            GetWindowRect(self.hwnd, &mut bounds).ok()?;
            SetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(POSITION_CHANGED), 0);
            Some((bounds.left + FRAME_INSET, bounds.top + FRAME_INSET))
        }
    }

    pub(crate) fn close_requested(&self) -> bool {
        unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == PIN_CLOSE_REQUESTED }
    }

    pub fn destroy(mut self) {
        if let Some(d) = self.dib.take() {
            destroy_dib(d);
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
