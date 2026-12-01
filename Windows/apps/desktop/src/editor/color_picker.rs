use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{
    icons::rounded,
    layout::scale,
    theme::{rgb, Palette, Radius, ToolbarTheme as Theme, TypeScale},
};

const WIDTH: i32 = 304;
const HEIGHT: i32 = 282;

struct Picker {
    dpi: u32,
    hue: f32,
    saturation: f32,
    value: f32,
    edit: HWND,
    font: HFONT,
    drag: Option<Area>,
    result: Option<[u8; 4]>,
}

#[derive(Clone, Copy)]
enum Area {
    Plane,
    Hue,
}

impl Picker {
    fn dip(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }
    fn rect(&self, left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left: self.dip(left),
            top: self.dip(top),
            right: self.dip(right),
            bottom: self.dip(bottom),
        }
    }
    fn plane(&self) -> RECT {
        self.rect(16, 43, 288, 166)
    }
    fn hue_bar(&self) -> RECT {
        self.rect(16, 178, 288, 194)
    }
    fn confirm(&self) -> RECT {
        self.rect(206, 236, 288, 266)
    }
    fn cancel(&self) -> RECT {
        self.rect(122, 236, 198, 266)
    }
    fn color(&self) -> [u8; 4] {
        hsv(self.hue, self.saturation, self.value)
    }

    unsafe fn update(&mut self, hwnd: HWND, area: Area, x: i32, y: i32) {
        let rect = match area {
            Area::Plane => self.plane(),
            Area::Hue => self.hue_bar(),
        };
        let ratio = |v: i32, start: i32, end: i32| {
            ((v - start) as f32 / (end - start - 1).max(1) as f32).clamp(0.0, 1.0)
        };
        match area {
            Area::Plane => {
                self.saturation = ratio(x, rect.left, rect.right);
                self.value = 1.0 - ratio(y, rect.top, rect.bottom);
            }
            Area::Hue => self.hue = ratio(x, rect.left, rect.right),
        }
        let [b, g, r, _] = self.color();
        let hex = crate::platform::tray::to_wide(&format!("#{r:02X}{g:02X}{b:02X}"));
        let _ = SetWindowTextW(self.edit, PCWSTR(hex.as_ptr()));
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 4] {
    let sector = h.rem_euclid(1.0) * 6.0;
    let chroma = v * s;
    let x = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let byte = |c| ((c + v - chroma) * 255.0 + 0.5) as u8;
    [byte(b), byte(g), byte(r), 255]
}

fn to_hsv([b, g, r, _]: [u8; 4]) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let v = r.max(g).max(b);
    let delta = v - r.min(g).min(b);
    let hue = if delta == 0.0 {
        0.0
    } else if v == r {
        (g - b) / delta
    } else if v == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    (
        (hue / 6.0).rem_euclid(1.0),
        if v == 0.0 { 0.0 } else { delta / v },
        v,
    )
}

pub(super) unsafe fn pick_color(owner: HWND, current: [u8; 4]) -> Option<[u8; 4]> {
    let owner = GetAncestor(owner, GA_ROOT);
    let dpi = GetDpiForWindow(owner).max(96);
    #[cfg(test)]
    let dpi = super::session::ui_evidence::capture_dpi().unwrap_or(dpi);
    let (hue, saturation, value) = to_hsv(current);
    let module = GetModuleHandleW(None).ok()?;
    let class = w!("TacklumeColorPicker");
    RegisterClassW(&WNDCLASSW {
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(window_proc),
        hInstance: module.into(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpszClassName: class,
        ..Default::default()
    });

    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let (width, height) = (scale(WIDTH, dpi), scale(HEIGHT, dpi));
    let x = (cursor.x - width / 2).clamp(work.left, (work.right - width).max(work.left));
    let y = (cursor.y + scale(10, dpi)).clamp(work.top, (work.bottom - height).max(work.top));
    let focus = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
    let window = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        class,
        w!("自定义颜色"),
        WS_POPUP,
        x,
        y,
        width,
        height,
        Some(owner),
        None,
        Some(module.into()),
        None,
    )
    .ok()?;
    let mut state = Picker {
        dpi,
        hue,
        saturation,
        value,
        edit: HWND::default(),
        font: super::theme::font(TypeScale::CONTROL, TypeScale::MEDIUM, dpi),
        drag: None,
        result: None,
    };
    let hex = crate::platform::tray::to_wide(&format!(
        "#{:02X}{:02X}{:02X}",
        current[2], current[1], current[0]
    ));
    let rect = state.rect(195, 207, 280, 225);
    let edit = CreateWindowExW(
        Default::default(),
        w!("EDIT"),
        PCWSTR(hex.as_ptr()),
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_CENTER as u32 | ES_AUTOHSCROLL as u32),
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
        Some(window),
        None,
        Some(module.into()),
        None,
    );
    let Ok(edit) = edit else {
        let _ = DeleteObject(state.font.into());
        let _ = DestroyWindow(window);
        return None;
    };
    state.edit = edit;
    SetWindowLongPtrW(window, GWLP_USERDATA, (&mut state as *mut Picker) as isize);
    SendMessageW(
        edit,
        WM_SETFONT,
        Some(WPARAM(state.font.0 as usize)),
        Some(LPARAM(1)),
    );
    SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(7)), None);
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, state.dip(Radius::CARD), state.dip(Radius::CARD));
    if !region.0.is_null() && SetWindowRgn(window, Some(region), false) == 0 {
        let _ = DeleteObject(region.into());
    }
    let _ = ShowWindow(window, SW_SHOW);
    let _ = SetFocus(Some(edit));
    #[cfg(test)]
    if super::session::ui_evidence::capture_popup(window).is_some() {
        let _ = DestroyWindow(window);
    }
    let mut msg = MSG::default();
    while IsWindow(Some(window)).as_bool() {
        let status = GetMessageW(&mut msg, None, 0, 0).0;
        if status <= 0 {
            if status == 0 {
                PostQuitMessage(msg.wParam.0 as i32);
            }
            break;
        }
        let local = msg.hwnd == window || IsChild(window, msg.hwnd).as_bool();
        if local && msg.message == WM_KEYDOWN {
            if msg.wParam.0 == VK_ESCAPE.0 as usize {
                let _ = DestroyWindow(window);
                continue;
            }
            if msg.wParam.0 == VK_RETURN.0 as usize {
                accept(window, &mut state);
                continue;
            }
        }
        if local
            || !(WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg.message)
                && !(WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message)
        {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if IsWindow(Some(window)).as_bool() {
        let _ = DestroyWindow(window);
    }
    let _ = DeleteObject(state.font.into());
    if IsWindow(Some(focus)).as_bool() {
        let _ = SetFocus(Some(focus));
    }
    state.result
}

unsafe fn accept(hwnd: HWND, state: &mut Picker) {
    let mut text = [0u16; 9];
    let len = GetWindowTextW(state.edit, &mut text).max(0) as usize;
    let hex = String::from_utf16_lossy(&text[..len]);
    let hex = hex.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        let _ = SetFocus(Some(state.edit));
        SendMessageW(state.edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        return;
    }
    if let Ok(rgb) = u32::from_str_radix(hex, 16) {
        state.result = Some([rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255]);
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Picker;
    if pointer.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if !matches!(
        msg,
        WM_CLOSE
            | WM_ERASEBKGND
            | WM_CTLCOLOREDIT
            | WM_LBUTTONDOWN
            | WM_MOUSEMOVE
            | WM_LBUTTONUP
            | WM_CAPTURECHANGED
            | WM_PAINT
            | WM_PRINTCLIENT
    ) {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let state = &mut *pointer;
    let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
    let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    match msg {
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLOREDIT => {
            let dc = HDC(w.0 as *mut _);
            SetTextColor(dc, COLORREF(Theme::INK));
            SetBkColor(dc, COLORREF(Palette::LIGHT.surface_raised));
            return LRESULT(GetStockObject(WHITE_BRUSH).0 as isize);
        }
        WM_LBUTTONDOWN => {
            let area = if inside(state.plane()) {
                Some(Area::Plane)
            } else if inside(state.hue_bar()) {
                Some(Area::Hue)
            } else {
                None
            };
            if let Some(area) = area {
                state.drag = Some(area);
                SetCapture(hwnd);
                state.update(hwnd, area, x, y);
            }
        }
        WM_MOUSEMOVE => {
            if let Some(area) = state.drag {
                state.update(hwnd, area, x, y);
            }
        }
        WM_LBUTTONUP => {
            if let Some(area) = state.drag.take() {
                state.update(hwnd, area, x, y);
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            } else if inside(state.confirm()) {
                accept(hwnd, state);
            } else if inside(state.cancel()) {
                let _ = DestroyWindow(hwnd);
            }
        }
        WM_CAPTURECHANGED => state.drag = None,
        WM_PRINTCLIENT => draw(HDC(w.0 as *mut _), state),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            draw(dc, state);
            let _ = EndPaint(hwnd, &paint);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

unsafe fn draw(dc: HDC, s: &Picker) {
    let palette = &Palette::LIGHT;
    rounded(
        dc,
        s.rect(0, 0, WIDTH, HEIGHT),
        s.dip(Radius::CARD),
        palette.surface_raised,
        Theme::OUTLINE,
        1,
    );
    let text = |message: &str, mut rect: RECT, color: u32, align| {
        let old = SelectObject(dc, s.font.into());
        let mut label: Vec<_> = message.encode_utf16().collect();
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(color));
        let _ = DrawTextW(
            dc,
            &mut label,
            &mut rect,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SelectObject(dc, old);
    };
    text("自定义颜色", s.rect(16, 10, 288, 37), Theme::INK, DT_LEFT);
    let plane = s.plane();
    let hue = s.hue_bar();
    gradient(dc, plane, |x, y| hsv(s.hue, x, 1.0 - y));
    gradient(dc, hue, |x, _| hsv(x, 1.0, 1.0));
    let x = plane.left + ((plane.right - plane.left - 1) as f32 * s.saturation).round() as i32;
    let y = plane.top + ((plane.bottom - plane.top - 1) as f32 * (1.0 - s.value)).round() as i32;
    let pos = hue.left + ((hue.right - hue.left - 1) as f32 * s.hue).round() as i32;
    let r = s.dip(5);
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    for (color, width) in [(Theme::INK, 3), (Theme::PANEL, 1)] {
        let pen = CreatePen(PS_SOLID, s.dip(width).max(1), COLORREF(color));
        let old = SelectObject(dc, pen.into());
        let _ = Ellipse(dc, x - r, y - r, x + r + 1, y + r + 1);
        let _ = RoundRect(
            dc,
            pos - s.dip(3),
            hue.top - s.dip(2),
            pos + s.dip(3) + 1,
            hue.bottom + s.dip(2),
            s.dip(5),
            s.dip(5),
        );
        SelectObject(dc, old);
        let _ = DeleteObject(pen.into());
    }
    SelectObject(dc, old_brush);
    let [b, g, r, _] = s.color();
    rounded(
        dc,
        s.rect(16, 203, 55, 229),
        s.dip(Radius::SWATCH),
        rgb(r, g, b),
        Theme::OUTLINE,
        1,
    );
    rounded(
        dc,
        s.rect(192, 202, 288, 229),
        s.dip(Radius::CONTROL),
        palette.surface_raised,
        Theme::OUTLINE,
        1,
    );
    text(
        "HEX",
        s.rect(151, 202, 187, 229),
        Theme::INK_MUTED,
        DT_CENTER,
    );
    rounded(dc, s.cancel(), s.dip(Radius::CONTROL), Theme::HOVER, Theme::OUTLINE, 1);
    rounded(dc, s.confirm(), s.dip(Radius::CONTROL), Theme::BLUE, Theme::BLUE, 1);
    text("取消", s.cancel(), Theme::INK, DT_CENTER);
    text("应用颜色", s.confirm(), Palette::LIGHT.on_accent, DT_CENTER);
}

unsafe fn gradient(dc: HDC, rect: RECT, color: impl Fn(f32, f32) -> [u8; 4]) {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            pixels.push(color(
                x as f32 / (width - 1).max(1) as f32,
                y as f32 / (height - 1).max(1) as f32,
            ));
        }
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let _ = StretchDIBits(
        dc,
        rect.left,
        rect.top,
        width,
        height,
        0,
        0,
        width,
        height,
        Some(pixels.as_ptr().cast()),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}
