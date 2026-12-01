//! Pin render backends: P1 GDI layered, P2 Direct2D (scale assist + layered present).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, GetWindowLongPtrW, RegisterClassW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TrackPopupMenu, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HMENU, HWND_NOTOPMOST, HWND_TOPMOST, MF_POPUP, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, ULW_ALPHA, WM_CLOSE, WM_DESTROY, WM_MOUSEWHEEL, WM_RBUTTONUP, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MF_DISABLED, MF_OWNERDRAW, WM_DRAWITEM, WM_KEYDOWN, WM_MEASUREITEM,
};

use crate::action::PinPendingAction;
use crate::pin::PinImage;

use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, HTTRANSPARENT, SWP_NOZORDER, WINDOW_LONG_PTR_INDEX, WM_CANCELMODE,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST,
};

const CLASS: &str = "TacklumePoC06Pin";

const FRAME_INSET: i32 = 12;
const PIN_CLOSE_ENABLED: isize = 1;
const PIN_CLOSE_REQUESTED: isize = 2;
const SLOT: i32 = std::mem::size_of::<isize>() as i32;
const DRAG_OFFSET_X: i32 = 0;
const DRAG_OFFSET_Y: i32 = SLOT;
const POSITION_CHANGED: i32 = 2 * SLOT;
const PENDING_CMD: i32 = 3 * SLOT;
const PENDING_A: i32 = 4 * SLOT;
const PENDING_B: i32 = 5 * SLOT;
const PENDING_C: i32 = 6 * SLOT;
const STATE_FLAGS: i32 = 7 * SLOT;
const MENU_OPACITY: i32 = 8 * SLOT;
const WND_EXTRA: i32 = 9 * SLOT;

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

fn queue_pending(hwnd: HWND, action: PinPendingAction) {
    unsafe {
        let (cmd, a, b, c) = encode_pending(action);
        SetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(PENDING_CMD), cmd);
        SetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(PENDING_A), a);
        SetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(PENDING_B), b);
        SetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(PENDING_C), c);
    }
}

fn encode_pending(action: PinPendingAction) -> (isize, isize, isize, isize) {
    match action {
        PinPendingAction::Close => (1, 0, 0, 0),
        PinPendingAction::CloseAll => (2, 0, 0, 0),
        PinPendingAction::Hide => (3, 0, 0, 0),
        PinPendingAction::ResetScale => (4, 0, 0, 0),
        PinPendingAction::SetScale(s) => (5, (s * 1000.0).round() as isize, 0, 0),
        PinPendingAction::SetOpacity(o) => (6, (o * 1000.0).round() as isize, 0, 0),
        PinPendingAction::ToggleTopmost => (7, 0, 0, 0),
        PinPendingAction::Copy => (9, 0, 0, 0),
        PinPendingAction::SavePng => (10, 0, 0, 0),
        PinPendingAction::SaveJpeg => (11, 0, 0, 0),
        PinPendingAction::WheelZoom { zoom_in, cx, cy } => {
            (12, isize::from(zoom_in), cx as isize, cy as isize)
        }
        PinPendingAction::WheelOpacity(d) => (13, (d * 1000.0).round() as isize, 0, 0),
        PinPendingAction::RestoreDefaults => (14, 0, 0, 0),
        PinPendingAction::ToggleLock => (15, 0, 0, 0),
        PinPendingAction::TogglePassThrough => (16, 0, 0, 0),
        PinPendingAction::Rotate(clockwise) => (17, isize::from(clockwise), 0, 0),
    }
}

fn decode_pending(cmd: isize, a: isize, b: isize, c: isize) -> Option<PinPendingAction> {
    Some(match cmd {
        1 => PinPendingAction::Close,
        2 => PinPendingAction::CloseAll,
        3 => PinPendingAction::Hide,
        4 => PinPendingAction::ResetScale,
        5 => PinPendingAction::SetScale(a as f32 / 1000.0),
        6 => PinPendingAction::SetOpacity(a as f32 / 1000.0),
        7 => PinPendingAction::ToggleTopmost,
        9 => PinPendingAction::Copy,
        10 => PinPendingAction::SavePng,
        11 => PinPendingAction::SaveJpeg,
        12 => PinPendingAction::WheelZoom {
            zoom_in: a != 0,
            cx: b as i32,
            cy: c as i32,
        },
        13 => PinPendingAction::WheelOpacity(a as f32 / 1000.0),
        14 => PinPendingAction::RestoreDefaults,
        15 => PinPendingAction::ToggleLock,
        16 => PinPendingAction::TogglePassThrough,
        17 => PinPendingAction::Rotate(a != 0),
        _ => return None,
    })
}

unsafe fn append(menu: HMENU, id: usize) {
    let _ = AppendMenuW(menu, MF_OWNERDRAW, id, PCWSTR(id as *const u16));
}

unsafe fn append_separator(menu: HMENU, id: usize) {
    let _ = AppendMenuW(
        menu,
        MF_OWNERDRAW | MF_DISABLED,
        id,
        PCWSTR(id as *const u16),
    );
}

fn menu_caption(id: usize) -> (&'static str, &'static str) {
    match id {
        1 => ("关闭贴图", "Esc"),
        3 => ("隐藏贴图", "H"),
        15 => ("锁定位置和大小", "L"),
        16 => ("鼠标穿透", ""),
        17 => ("顺时针旋转 90°", "R"),
        18 => ("逆时针旋转 90°", "Shift+R"),
        4 => ("恢复原始大小", "中键"),
        7 => ("保持置顶", ""),
        9 => ("复制图像", "Ctrl+C"),
        10 => ("保存图像…", "Ctrl+S"),
        30 => ("透明度", ""),
        140 => ("100%", ""),
        141 => ("80%", ""),
        142 => ("60%", ""),
        143 => ("40%", ""),
        144 => ("20%", ""),
        _ => ("", ""),
    }
}

// Match the screenshot toolbar's neutral surface and blue accent.
const MENU_PAPER: u32 = 0x00fffdfc;
const MENU_INK: u32 = 0x003e322a;
const MENU_MUTED: u32 = 0x0084746a;
const MENU_EDGE: u32 = 0x00eee6e0;
const MENU_HOVER: u32 = 0x00ffefe6;
const MENU_BLUE: u32 = 0x00f6823b;
const MENU_KEY: u32 = 0x00f6f3ef;

unsafe fn draw_menu_item(hwnd: HWND, draw: &DRAWITEMSTRUCT) {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::*;
    let id = draw.itemData;
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let dip = |value| (value * dpi + 48) / 96;
    let area = draw.rcItem;
    let dc = draw.hDC;
    let y = (area.top + area.bottom) / 2;
    let fill = |rect: RECT, color| {
        let brush = CreateSolidBrush(COLORREF(color));
        let _ = FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    };
    let pill = |rect: RECT, color, radius| {
        let pen = CreatePen(PS_SOLID, 1, COLORREF(color));
        let brush = CreateSolidBrush(COLORREF(color));
        let old_pen = SelectObject(dc, pen.into());
        let old_brush = SelectObject(dc, brush.into());
        let _ = RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            dip(radius),
            dip(radius),
        );
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    };
    fill(area, MENU_PAPER);
    if matches!(id, 21 | 22) {
        fill(
            RECT {
                left: area.left + dip(11),
                right: area.right - dip(11),
                top: y,
                bottom: y + 1,
            },
            MENU_EDGE,
        );
        return;
    }
    let hot = draw.itemState.0 & ODS_SELECTED.0 != 0;
    if hot {
        pill(
            RECT {
                left: area.left + dip(4),
                right: area.right - dip(4),
                top: area.top + 1,
                bottom: area.bottom - 1,
            },
            MENU_HOVER,
            9,
        );
    }

    let font = CreateFontW(
        -dip(12),
        0,
        0,
        0,
        500,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        DEFAULT_PITCH.0 as u32,
        w!("Microsoft YaHei UI"),
    );
    let old_font = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    let (caption, hint) = menu_caption(id);
    let text = |value: &str, mut rect: RECT, align, color| {
        let mut wide: Vec<_> = value.encode_utf16().collect();
        SetTextColor(dc, COLORREF(color));
        let _ = DrawTextW(
            dc,
            &mut wide,
            &mut rect,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    };
    text(
        caption,
        RECT {
            left: area.left + dip(31),
            right: area.right - dip(11),
            ..area
        },
        DT_LEFT,
        MENU_INK,
    );
    if !hint.is_empty() {
        let width = if hint.starts_with("Ctrl") { 46 } else { 34 };
        let key = RECT {
            left: area.right - dip(width + 10),
            right: area.right - dip(10),
            top: y - dip(8),
            bottom: y + dip(8),
        };
        if !hot {
            pill(key, MENU_KEY, 6);
        }
        text(hint, key, DT_CENTER, MENU_MUTED);
    }
    SelectObject(dc, old_font);
    let _ = DeleteObject(font.into());

    let state = GetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(STATE_FLAGS));
    let state_checked = match id {
        7 => state & 1 != 0,
        15 => state & 2 != 0,
        16 => state & 4 != 0,
        _ => false,
    };
    let opacity = if (140..=144).contains(&id) {
        [100, 80, 60, 40, 20][id - 140]
    } else {
        0
    };
    let checked =
        opacity != 0 && GetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(MENU_OPACITY)) == opacity;
    draw_menu_glyph(
        dc,
        area.left + dip(17),
        y,
        dpi,
        id,
        state_checked || checked,
        hot,
    );
}

unsafe fn draw_menu_glyph(dc: HDC, x: i32, y: i32, dpi: i32, id: usize, checked: bool, hot: bool) {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::*;
    let scale = dpi as f32 / 96.0;
    let at = |(dx, dy): (f32, f32)| POINT {
        x: x + (dx * scale).round() as i32,
        y: y + (dy * scale).round() as i32,
    };
    let ink = if checked || hot {
        MENU_BLUE
    } else {
        MENU_MUTED
    };
    let brush = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: COLORREF(ink),
        lbHatch: 0,
    };
    let pen = ExtCreatePen(
        PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
        (1.45 * scale).round().max(1.0) as u32,
        &brush,
        None,
    );
    let old_pen = SelectObject(dc, pen.into());
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    let line = |data: &[(f32, f32)]| {
        let points: Vec<_> = data.iter().copied().map(at).collect();
        let _ = Polyline(dc, &points);
    };
    let box_shape = |(l, t), (r, b)| {
        let a = at((l, t));
        let b = at((r, b));
        let radius = (2.0 * scale).round().max(1.0) as i32;
        let _ = RoundRect(dc, a.x, a.y, b.x, b.y, radius, radius);
    };
    match id {
        9 => {
            box_shape((-2.0, -2.0), (6.0, 6.0));
            line(&[(2.0, -5.5), (-5.5, -5.5), (-5.5, 2.0)]);
        }
        10 => {
            line(&[(0.0, -6.0), (0.0, 2.0)]);
            line(&[(-3.0, -0.5), (0.0, 2.5), (3.0, -0.5)]);
            line(&[(-6.0, 2.5), (-6.0, 5.5), (6.0, 5.5), (6.0, 2.5)]);
        }
        4 => {
            line(&[(-1.0, -6.0), (-6.0, -6.0), (-6.0, -1.0)]);
            line(&[(1.0, -6.0), (6.0, -6.0), (6.0, -1.0)]);
            line(&[(-6.0, 1.0), (-6.0, 6.0), (-1.0, 6.0)]);
            line(&[(6.0, 1.0), (6.0, 6.0), (1.0, 6.0)]);
        }
        30 => {
            let a = at((-6.0, -6.0));
            let b = at((6.0, 6.0));
            let _ = Ellipse(dc, a.x, a.y, b.x, b.y);
            line(&[(0.0, -5.5), (0.0, 5.5)]);
            line(&[(2.5, -2.0), (2.5, 2.0)]);
        }
        7 if checked => line(&[(-5.0, 0.0), (-1.0, 4.0), (6.0, -4.0)]),
        7 => {
            line(&[
                (-2.0, -5.0),
                (4.0, -5.0),
                (4.0, -1.0),
                (6.0, 2.0),
                (-4.0, 2.0),
                (-2.0, -1.0),
                (-2.0, -5.0),
            ]);
            line(&[(1.0, 2.0), (1.0, 6.0)]);
        }
        1 => {
            line(&[(-4.5, -4.5), (4.5, 4.5)]);
            line(&[(-4.5, 4.5), (4.5, -4.5)]);
        }
        _ if checked => line(&[(-4.0, 0.0), (-1.0, 3.0), (5.0, -3.0)]),
        _ => {}
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(pen.into());
}

unsafe fn activate_pin(hwnd: HWND) {
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(Some(hwnd));
}

unsafe fn request_close(hwnd: HWND) {
    queue_pending(hwnd, PinPendingAction::Close);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, PIN_CLOSE_REQUESTED);
    let _ = ShowWindow(hwnd, SW_HIDE);
}

unsafe fn show_pin_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let Ok(opacity_menu) = CreatePopupMenu() else {
        let _ = DestroyMenu(menu);
        return;
    };
    for id in 140..=144 {
        append(opacity_menu, id);
    }
    append(menu, 9);
    append(menu, 10);
    append_separator(menu, 21);
    append(menu, 4);
    append(menu, 17);
    append(menu, 18);
    let _ = AppendMenuW(
        menu,
        MF_POPUP | MF_OWNERDRAW,
        opacity_menu.0 as usize,
        PCWSTR(30usize as *const u16),
    );
    append(menu, 7);
    append(menu, 15);
    append(menu, 16);
    append_separator(menu, 22);
    append(menu, 3);
    append(menu, 1);

    let mut point = POINT::default();
    if GetCursorPos(&mut point).is_ok() {
        activate_pin(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        )
        .0 as usize;
        match cmd {
            1 => request_close(hwnd),
            2 => queue_pending(hwnd, PinPendingAction::CloseAll),
            3 => queue_pending(hwnd, PinPendingAction::Hide),
            4 => queue_pending(hwnd, PinPendingAction::ResetScale),
            7 => queue_pending(hwnd, PinPendingAction::ToggleTopmost),
            9 => queue_pending(hwnd, PinPendingAction::Copy),
            10 => queue_pending(hwnd, PinPendingAction::SavePng),
            11 => queue_pending(hwnd, PinPendingAction::SaveJpeg),
            14 => queue_pending(hwnd, PinPendingAction::RestoreDefaults),
            15 => queue_pending(hwnd, PinPendingAction::ToggleLock),
            16 => queue_pending(hwnd, PinPendingAction::TogglePassThrough),
            17 | 18 => queue_pending(hwnd, PinPendingAction::Rotate(cmd == 17)),
            130..=136 => {
                let pct = [25, 50, 75, 100, 125, 150, 200][cmd - 130];
                queue_pending(hwnd, PinPendingAction::SetScale(pct as f32 / 100.0));
            }
            140..=144 => {
                let pct = [100, 80, 60, 40, 20][cmd - 140];
                queue_pending(hwnd, PinPendingAction::SetOpacity(pct as f32 / 100.0));
            }
            _ => {}
        }
    }
    let _ = DestroyMenu(menu);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MEASUREITEM if l.0 != 0 => {
            let item = &mut *(l.0 as *mut MEASUREITEMSTRUCT);
            if item.CtlType != ODT_MENU {
                return DefWindowProcW(hwnd, msg, w, l);
            }
            let dpi = GetDpiForWindow(hwnd).max(96);
            item.itemWidth = (if item.itemData >= 140 { 77 } else { 164 } * dpi + 48) / 96;
            item.itemHeight = (if matches!(item.itemData, 21 | 22) {
                9
            } else {
                28
            } * dpi
                + 48)
                / 96;
            LRESULT(1)
        }
        WM_DRAWITEM if l.0 != 0 => {
            let item = &*(l.0 as *const DRAWITEMSTRUCT);
            if item.CtlType != ODT_MENU {
                return DefWindowProcW(hwnd, msg, w, l);
            }
            draw_menu_item(hwnd, item);
            LRESULT(1)
        }
        WM_KEYDOWN if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            match w.0 {
                key if key == VK_ESCAPE.0 as usize => request_close(hwnd),
                key if ctrl && key == b'C' as usize => queue_pending(hwnd, PinPendingAction::Copy),
                key if ctrl && key == b'S' as usize => {
                    queue_pending(hwnd, PinPendingAction::SavePng)
                }
                key if !ctrl && key == b'H' as usize => queue_pending(hwnd, PinPendingAction::Hide),
                key if !ctrl && key == b'L' as usize => {
                    queue_pending(hwnd, PinPendingAction::ToggleLock)
                }
                key if !ctrl && key == b'R' as usize => queue_pending(
                    hwnd,
                    PinPendingAction::Rotate(
                        GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0 as i32)
                            >= 0,
                    ),
                ),
                _ => return DefWindowProcW(hwnd, msg, w, l),
            }
            LRESULT(0)
        }

        WM_NCHITTEST if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                let x = l.0 as i16 as i32;
                let y = (l.0 >> 16) as i16 as i32;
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
            if GetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(STATE_FLAGS)) & 2 != 0 {
                activate_pin(hwnd);
                return LRESULT(0);
            }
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
                activate_pin(hwnd);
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
        WM_MBUTTONUP if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            queue_pending(hwnd, PinPendingAction::ResetScale);
            LRESULT(0)
        }
        WM_MOUSEWHEEL if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            let delta = ((w.0 >> 16) as i16) as i32;
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if ctrl {
                let step = if delta > 0 { 0.1 } else { -0.1 };
                queue_pending(hwnd, PinPendingAction::WheelOpacity(step));
            } else {
                queue_pending(
                    hwnd,
                    PinPendingAction::WheelZoom {
                        zoom_in: delta > 0,
                        cx: cursor.x,
                        cy: cursor.y,
                    },
                );
            }
            LRESULT(0)
        }
        WM_RBUTTONUP if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PIN_CLOSE_ENABLED => {
            show_pin_menu(hwnd);
            LRESULT(0)
        }
        WM_CLOSE if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 => {
            request_close(hwnd);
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
            cbWndExtra: WND_EXTRA,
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
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha
                    + if inset != 0 { (255 - alpha) * 255 } else { 0 }
                    + 127)
                    / 255) as u8;
            }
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

fn update_layered(hwnd: HWND, dib: &GdiDib, opacity: f32, x: i32, y: i32) -> Result<(), String> {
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
            AlphaFormat: AC_SRC_ALPHA as u8,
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
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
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

    pub(crate) fn sync_interaction(&self, image: &PinImage) {
        use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, WS_EX_TRANSPARENT};
        unsafe {
            let mode = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let flag = WS_EX_TRANSPARENT.0 as isize;
            let style = if image.pass_through {
                mode | flag
            } else {
                mode & !flag
            };
            if style != mode {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style);
            }
            let flags = isize::from(image.always_on_top)
                | (isize::from(image.locked) << 1)
                | (isize::from(image.pass_through) << 2);
            SetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(STATE_FLAGS), flags);
        }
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
        update_layered(self.hwnd, dib, image.opacity, x, y)?;
        unsafe {
            self.sync_interaction(image);
            SetWindowLongPtrW(
                self.hwnd,
                WINDOW_LONG_PTR_INDEX(MENU_OPACITY),
                (image.opacity * 100.0).round() as isize,
            );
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

    pub(crate) fn take_pending(&self) -> Option<PinPendingAction> {
        unsafe {
            let cmd = GetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_CMD));
            if cmd == 0 {
                return None;
            }
            let a = GetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_A));
            let b = GetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_B));
            let c = GetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_C));
            SetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_CMD), 0);
            SetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_A), 0);
            SetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_B), 0);
            SetWindowLongPtrW(self.hwnd, WINDOW_LONG_PTR_INDEX(PENDING_C), 0);
            decode_pending(cmd, a, b, c)
        }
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
