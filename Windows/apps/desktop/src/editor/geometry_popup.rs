use std::mem::size_of;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{
    icons::rounded,
    layout::scale,
    theme::{Palette, Radius, TypeScale},
};

const PAPER: u32 = Palette::LIGHT.surface_raised;
const INK: u32 = Palette::LIGHT.ink;
const EDGE: u32 = Palette::LIGHT.outline;
const HOT: u32 = Palette::LIGHT.hover;
const ACCENT: u32 = Palette::LIGHT.accent;

#[derive(Clone, Copy)]
enum Icons {
    None,
    Paint,
    Stroke,
}

enum Body<'a> {
    Menu {
        labels: &'a [&'a str],
        icons: Icons,
        checked: Option<usize>,
        active: Option<usize>,
        scroll: usize,
        rows: usize,
    },
    Opacity {
        percent: u32,
        edit: HWND,
        dragging: bool,
    },
}

struct Popup<'a> {
    body: Body<'a>,
    dpi: u32,
    result: Option<usize>,
    finished: bool,
    font: HFONT,
}

impl Popup<'_> {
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

    fn accept(&mut self) {
        self.result = match self.body {
            Body::Menu { active, .. } => active,
            Body::Opacity { edit, .. } => unsafe {
                let mut buffer = [0u16; 8];
                let len = GetWindowTextW(edit, &mut buffer).max(0) as usize;
                String::from_utf16_lossy(&buffer[..len])
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|&value| value <= 100)
            },
        };
        if self.result.is_some() {
            self.finished = true;
        }
    }

    unsafe fn slider(&mut self, window: HWND, x: i32) {
        let area = self.rect(16, 30, 186, 51);
        if let Body::Opacity { percent, edit, .. } = &mut self.body {
            let width = (area.right - area.left).max(1);
            *percent = ((x - area.left).clamp(0, width) * 100 / width) as u32;
            let wide = crate::platform::tray::to_wide(&percent.to_string());
            let _ = SetWindowTextW(*edit, windows::core::PCWSTR(wide.as_ptr()));
            let _ = InvalidateRect(Some(window), None, false);
        }
    }
}

pub fn choose(owner: HWND, labels: &[&str], checked: Option<usize>) -> Option<usize> {
    menu(owner, labels, checked, Icons::None)
}

pub fn paint_mode(owner: HWND, checked: Option<usize>) -> Option<usize> {
    menu(
        owner,
        &["仅轮廓", "仅填充", "轮廓与填充"],
        checked,
        Icons::Paint,
    )
}

pub fn line_style(owner: HWND, checked: Option<usize>) -> Option<usize> {
    menu(
        owner,
        &["实线", "虚线", "点线", "点划线", "双点划线"],
        checked,
        Icons::Stroke,
    )
}

fn menu(owner: HWND, labels: &[&str], checked: Option<usize>, icons: Icons) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    unsafe {
        show(
            owner,
            Body::Menu {
                labels,
                icons,
                checked,
                active: checked,
                scroll: 0,
                rows: labels.len(),
            },
        )
    }
}

pub fn opacity(owner: HWND, percent: u32) -> Option<u32> {
    unsafe {
        show(
            owner,
            Body::Opacity {
                percent,
                edit: HWND::default(),
                dragging: false,
            },
        )
    }
    .map(|value| value as u32)
}

unsafe fn show(owner: HWND, mut body: Body<'_>) -> Option<usize> {
    let module = GetModuleHandleW(None).ok()?;
    let class = w!("TacklumeGeometryPopup");
    RegisterClassW(&WNDCLASSW {
        // Border + hairline only, matching every other popover.
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(proc),
        hInstance: module.into(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpszClassName: class,
        ..Default::default()
    });
    let dpi = GetDpiForWindow(owner).max(96);
    #[cfg(test)]
    let dpi = super::session::ui_evidence::capture_dpi().unwrap_or(dpi);
    let dip = |value| scale(value, dpi);
    let mut anchor = POINT::default();
    if GetCursorPos(&mut anchor).is_err() {
        let mut rect = RECT::default();
        GetWindowRect(owner, &mut rect).ok()?;
        anchor = POINT {
            x: rect.left,
            y: rect.bottom,
        };
    }
    let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    let work = info.rcWork;
    let mut owner_rect = RECT::default();
    if GetWindowRect(owner, &mut owner_rect).is_ok()
        && anchor.x >= owner_rect.left
        && anchor.x < owner_rect.right
        && anchor.y >= owner_rect.top
        && anchor.y < owner_rect.bottom
    {
        anchor.y = owner_rect.bottom;
    }
    let (width, height) = match &mut body {
        Body::Menu {
            labels,
            rows,
            scroll,
            active,
            ..
        } => {
            *rows = labels
                .len()
                .min(((work.bottom - work.top - dip(12)) / dip(30)).max(1) as usize);
            *scroll = active
                .unwrap_or_default()
                .saturating_sub(rows.saturating_sub(1));
            (dip(220), dip(12) + *rows as i32 * dip(30))
        }
        Body::Opacity { .. } => (dip(252), dip(102)),
    };
    let x = (anchor.x - dip(14)).clamp(work.left, (work.right - width).max(work.left));
    let y = (anchor.y + dip(5)).clamp(work.top, (work.bottom - height).max(work.top));
    let focus = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
    let window = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        class,
        w!("Tacklume 几何属性"),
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
    let mut state = Popup {
        body,
        dpi,
        result: None,
        finished: false,
        font: super::theme::font(TypeScale::LABEL, TypeScale::MEDIUM, dpi),
    };
    if let Body::Opacity { edit, percent, .. } = &mut state.body {
        let wide = crate::platform::tray::to_wide(&percent.to_string());
        let input = CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            windows::core::PCWSTR(wide.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_NUMBER as u32 | ES_CENTER as u32),
            dip(199),
            dip(33),
            dip(29),
            dip(17),
            Some(window),
            None,
            Some(module.into()),
            None,
        );
        let Ok(input) = input else {
            let _ = DestroyWindow(window);
            let _ = DeleteObject(state.font.into());
            return None;
        };
        *edit = input;
        SendMessageW(
            input,
            WM_SETFONT,
            Some(WPARAM(state.font.0 as usize)),
            Some(LPARAM(1)),
        );
        SendMessageW(input, EM_LIMITTEXT, Some(WPARAM(3)), None);
    }
    SetWindowLongPtrW(
        window,
        GWLP_USERDATA,
        (&mut state as *mut Popup<'_>) as isize,
    );
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, dip(Radius::CARD), dip(Radius::CARD));
    if !region.0.is_null() && SetWindowRgn(window, Some(region), false) == 0 {
        let _ = DeleteObject(region.into());
    }
    let _ = ShowWindow(window, SW_SHOW);
    if let Body::Opacity { edit, .. } = state.body {
        let _ = SetFocus(Some(edit));
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
    #[cfg(test)]
    if let Some(choice) = super::session::ui_evidence::capture_popup(window) {
        if let Some(choice) = choice {
            let click = |x, y| LPARAM(((x as u16 as usize) | ((y as u16 as usize) << 16)) as isize);
            if let Body::Opacity { edit, .. } = state.body {
                let middle = (dip(16) + dip(186) + 1) / 2;
                SendMessageW(window, WM_LBUTTONDOWN, None, Some(click(dip(16), dip(40))));
                SendMessageW(window, WM_MOUSEMOVE, None, Some(click(middle, dip(40))));
                SendMessageW(window, WM_LBUTTONUP, None, Some(click(middle, dip(40))));
                let mut value = [0u16; 4];
                let len = GetWindowTextW(edit, &mut value) as usize;
                assert_eq!(String::from_utf16_lossy(&value[..len]), "50");
                let text = crate::platform::tray::to_wide(&choice.to_string());
                let _ = SetWindowTextW(edit, windows::core::PCWSTR(text.as_ptr()));
                SendMessageW(window, WM_LBUTTONUP, None, Some(click(dip(198), dip(76))));
            } else if let Body::Menu { scroll, rows, .. } = state.body {
                assert!(choice >= scroll && choice < scroll + rows);
                let y = dip(6) + (choice - scroll) as i32 * dip(30) + dip(15);
                SendMessageW(window, WM_MOUSEMOVE, None, Some(click(dip(28), y)));
                SendMessageW(window, WM_LBUTTONUP, None, Some(click(dip(28), y)));
            }
        }
        state.finished = true;
    }
    let mut msg = MSG::default();
    while !state.finished && IsWindow(Some(window)).as_bool() {
        let status = GetMessageW(&mut msg, None, 0, 0).0;
        if status <= 0 {
            if status == 0 {
                PostQuitMessage(msg.wParam.0 as i32);
            }
            break;
        }
        let local = msg.hwnd == window || IsChild(window, msg.hwnd).as_bool();
        if msg.message == WM_KEYDOWN && local {
            let key = msg.wParam.0;
            if key == VK_ESCAPE.0 as usize {
                break;
            }
            if key == VK_RETURN.0 as usize {
                state.accept();
                continue;
            }
            let step = if key == VK_UP.0 as usize {
                -1
            } else if key == VK_DOWN.0 as usize {
                1
            } else {
                0
            };
            if step != 0 {
                if let Body::Menu {
                    labels,
                    active,
                    scroll,
                    rows,
                    ..
                } = &mut state.body
                {
                    let index = match *active {
                        Some(index) => {
                            (index as isize + step).rem_euclid(labels.len() as isize) as usize
                        }
                        None if step > 0 => 0,
                        None => labels.len() - 1,
                    };
                    *active = Some(index);
                    if index < *scroll {
                        *scroll = index;
                    }
                    if index >= *scroll + *rows {
                        *scroll = index + 1 - *rows;
                    }
                    let _ = InvalidateRect(Some(window), None, false);
                    continue;
                }
            }
        }
        if !local {
            if matches!(
                msg.message,
                WM_LBUTTONDOWN
                    | WM_RBUTTONDOWN
                    | WM_MBUTTONDOWN
                    | WM_NCLBUTTONDOWN
                    | WM_NCRBUTTONDOWN
                    | WM_NCMBUTTONDOWN
            ) {
                break;
            }
            if (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg.message)
                || (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message)
            {
                continue;
            }
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if IsWindow(Some(window)).as_bool() {
        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
        let _ = DestroyWindow(window);
    }
    let _ = DeleteObject(state.font.into());
    if IsWindow(Some(focus)).as_bool() {
        let _ = SetFocus(Some(focus));
    }
    state.result
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Popup<'_>;
    if data.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let x = l.0 as i16 as i32;
    let y = (l.0 >> 16) as i16 as i32;
    let hit = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if msg == WM_COMMAND && (w.0 >> 16) as u32 == EN_CHANGE {
        let _ = InvalidateRect(Some(hwnd), None, false);
        return LRESULT(0);
    }
    let state = &mut *data;
    let top = state.dip(6);
    let row = state.dip(30);
    let menu_hit = |y: i32, rows: usize, scroll: usize| {
        (y >= top && y < top + row * rows as i32).then(|| scroll + ((y - top) / row) as usize)
    };
    match msg {
        WM_CLOSE => state.finished = true,
        WM_ACTIVATE if (w.0 & 0xffff) == 0 => state.finished = true,
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLOREDIT => {
            let dc = HDC(w.0 as *mut _);
            SetTextColor(dc, COLORREF(INK));
            SetBkColor(dc, COLORREF(PAPER));
            return LRESULT(GetStockObject(WHITE_BRUSH).0 as isize);
        }
        WM_MOUSEMOVE => match &mut state.body {
            Body::Menu {
                active,
                scroll,
                rows,
                ..
            } => {
                let next = menu_hit(y, *rows, *scroll);
                if *active != next {
                    *active = next;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            Body::Opacity { dragging: true, .. } => state.slider(hwnd, x),
            _ => {}
        },
        WM_MOUSEWHEEL => {
            if let Body::Menu {
                labels,
                scroll,
                rows,
                active,
                ..
            } = &mut state.body
            {
                let delta = (w.0 >> 16) as i16;
                let limit = labels.len().saturating_sub(*rows);
                *scroll = if delta < 0 {
                    (*scroll + 1).min(limit)
                } else {
                    scroll.saturating_sub(1)
                };
                *active = None;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        WM_LBUTTONDOWN if hit(state.rect(12, 25, 190, 55)) => {
            if let Body::Opacity { dragging, .. } = &mut state.body {
                *dragging = true;
                SetCapture(hwnd);
                state.slider(hwnd, x);
            }
        }
        WM_LBUTTONUP => {
            let confirm = hit(state.rect(164, 63, 236, 90));
            let cancel = hit(state.rect(90, 63, 156, 90));
            match &mut state.body {
                Body::Menu {
                    active,
                    scroll,
                    rows,
                    ..
                } => {
                    *active = menu_hit(y, *rows, *scroll);
                    state.accept();
                }
                Body::Opacity { dragging, .. } if *dragging => {
                    *dragging = false;
                    state.slider(hwnd, x);
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                Body::Opacity { .. } if confirm => state.accept(),
                Body::Opacity { .. } if cancel => state.finished = true,
                _ => {}
            }
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            draw(hwnd, dc, state);
            let _ = EndPaint(hwnd, &paint);
        }
        WM_PRINTCLIENT => draw(hwnd, HDC(w.0 as *mut _), state),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

unsafe fn draw(hwnd: HWND, dc: HDC, state: &Popup<'_>) {
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let panel = |rect, fill, edge| rounded(dc, rect, state.dip(Radius::CONTROL), fill, edge, 1);
    rounded(dc, client, state.dip(Radius::CARD), PAPER, EDGE, 1);
    let old = SelectObject(dc, state.font.into());
    SetBkMode(dc, TRANSPARENT);
    let text = |label: &str, mut bounds: RECT, color, align| {
        let mut wide: Vec<_> = label.encode_utf16().collect();
        SetTextColor(dc, COLORREF(color));
        let _ = DrawTextW(
            dc,
            &mut wide,
            &mut bounds,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    };
    match &state.body {
        Body::Menu {
            labels,
            icons,
            checked,
            active,
            scroll,
            rows,
        } => {
            for (visible, &label) in labels.iter().skip(*scroll).take(*rows).enumerate() {
                let i = visible + *scroll;
                let top = state.dip(6) + visible as i32 * state.dip(30);
                let bottom = top + state.dip(30);
                if Some(i) == *active {
                    panel(
                        RECT {
                            left: state.dip(5),
                            top,
                            right: client.right - state.dip(5),
                            bottom,
                        },
                        HOT,
                        HOT,
                    );
                }
                let label_left = match icons {
                    Icons::None => 16,
                    Icons::Paint => {
                        let center = top + state.dip(15);
                        let fill = match i {
                            1 => INK,
                            2 => Palette::LIGHT.selected,
                            _ => PAPER,
                        };
                        rounded(
                            dc,
                            RECT {
                                left: state.dip(16),
                                right: state.dip(32),
                                top: center - state.dip(6),
                                bottom: center + state.dip(6),
                            },
                            state.dip(4),
                            fill,
                            INK,
                            1,
                        );
                        45
                    }
                    Icons::Stroke => {
                        draw_stroke(dc, state, i, top + state.dip(15));
                        66
                    }
                };
                text(
                    label,
                    RECT {
                        left: state.dip(label_left),
                        top,
                        right: client.right - state.dip(36),
                        bottom,
                    },
                    INK,
                    DT_LEFT,
                );
                if Some(i) == *checked {
                    text(
                        "✓",
                        RECT {
                            left: client.right - state.dip(34),
                            top,
                            right: client.right - state.dip(10),
                            bottom,
                        },
                        ACCENT,
                        DT_CENTER,
                    );
                }
            }
        }
        Body::Opacity { percent, edit, .. } => {
            let mut value = [0u16; 8];
            let len = GetWindowTextW(*edit, &mut value).max(0) as usize;
            let percent = String::from_utf16_lossy(&value[..len])
                .parse::<u32>()
                .ok()
                .filter(|&value| value <= 100)
                .unwrap_or(*percent);
            text("整体不透明度", state.rect(16, 7, 236, 28), INK, DT_LEFT);
            let mut progress = state.rect(16, 38, 186, 43);
            panel(progress, EDGE, EDGE);
            progress.right =
                progress.left + (progress.right - progress.left) * (percent as i32) / 100;
            if progress.right > progress.left {
                panel(progress, ACCENT, ACCENT);
            }
            let x = progress.right;
            let y = state.dip(40);
            let r = state.dip(6);
            rounded(
                dc,
                RECT {
                    left: x - r,
                    top: y - r,
                    right: x + r + 1,
                    bottom: y + r + 1,
                },
                2 * r,
                PAPER,
                ACCENT,
                1,
            );
            panel(state.rect(193, 28, 237, 55), PAPER, EDGE);
            text("%", state.rect(224, 29, 236, 54), INK, DT_CENTER);
            panel(state.rect(90, 63, 156, 90), HOT, EDGE);
            panel(state.rect(164, 63, 236, 90), ACCENT, ACCENT);
            text("取消", state.rect(90, 63, 156, 90), INK, DT_CENTER);
            text("应用", state.rect(164, 63, 236, 90), PAPER, DT_CENTER);
        }
    }
    SelectObject(dc, old);
}

unsafe fn draw_stroke(dc: HDC, state: &Popup<'_>, index: usize, y: i32) {
    let runs: &[(i32, i32)] = match index {
        1 => &[(0, 8), (13, 21), (26, 34)],
        2 => &[(0, 1), (7, 8), (14, 15), (21, 22), (28, 29)],
        3 => &[(0, 9), (14, 15), (20, 29), (34, 35)],
        4 => &[(0, 9), (14, 15), (20, 21), (26, 35)],
        _ => &[(0, 35)],
    };
    let color = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: COLORREF(INK),
        lbHatch: 0,
    };
    let width = ((state.dpi * 17 + 480) / 960).max(1);
    let pen = ExtCreatePen(
        PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
        width,
        &color,
        None,
    );
    let previous = SelectObject(dc, pen.into());
    for &(left, right) in runs {
        let _ = Polyline(
            dc,
            &[
                POINT {
                    x: state.dip(16 + left),
                    y,
                },
                POINT {
                    x: state.dip(16 + right),
                    y,
                },
            ],
        );
    }
    SelectObject(dc, previous);
    let _ = DeleteObject(pen.into());
}
