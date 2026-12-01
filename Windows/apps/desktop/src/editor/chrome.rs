//! Shared chrome primitives and the one modal confirmation dialog.
//!
//! Every floating surface draws through these helpers so radii, hairlines and
//! state fills stay identical across the main bar, property bars, popovers and
//! the settings centre. The dialog replaces `MessageBoxW` so confirmations stop
//! switching to the operating-system look.

use std::mem::size_of;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::icons::rounded;
use super::layout::scale;
use super::soft_layer;
use super::theme::{Elevation, Palette, Radius, Space, TypeScale};

/// One-pixel semantic divider (never a hand-picked grey).
pub unsafe fn divider(dc: HDC, rect: RECT, color: u32) {
    let brush = CreateSolidBrush(COLORREF(color));
    let _ = FillRect(dc, &rect, brush);
    let _ = DeleteObject(brush.into());
}

/// Draw one line of chrome text inside `rect`.
pub unsafe fn text(
    dc: HDC,
    font: HFONT,
    value: &str,
    mut rect: RECT,
    color: u32,
    align: DRAW_TEXT_FORMAT,
) {
    if value.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let previous = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(color));
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    let _ = DrawTextW(
        dc,
        &mut wide,
        &mut rect,
        align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(dc, previous);
}

/// Measure wrapped text height for a given pixel width.
pub unsafe fn measure_wrapped(dc: HDC, font: HFONT, value: &str, width: i32) -> i32 {
    let previous = SelectObject(dc, font.into());
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width.max(1),
        bottom: 0,
    };
    let _ = DrawTextW(
        dc,
        &mut wide,
        &mut rect,
        DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
    );
    SelectObject(dc, previous);
    (rect.bottom - rect.top).max(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Danger,
}

/// Copy for one confirmation (or, with `cancel: None`, one acknowledgement).
pub struct Card<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub confirm: &'a str,
    pub cancel: Option<&'a str>,
    pub tone: Tone,
}

impl<'a> Card<'a> {
    pub fn ask(title: &'a str, body: &'a str, confirm: &'a str) -> Self {
        Self {
            title,
            body,
            confirm,
            cancel: Some("取消"),
            tone: Tone::Normal,
        }
    }

    pub fn danger(title: &'a str, body: &'a str, confirm: &'a str) -> Self {
        Self {
            tone: Tone::Danger,
            ..Self::ask(title, body, confirm)
        }
    }

    pub fn notice(title: &'a str, body: &'a str) -> Self {
        Self {
            title,
            body,
            confirm: "好",
            cancel: None,
            tone: Tone::Normal,
        }
    }
}

/// Show the modal confirm card. Returns `true` when the primary button was used.
pub unsafe fn confirm(owner: Option<HWND>, card: Card<'_>) -> bool {
    show(owner, card).unwrap_or(false)
}

/// One-button acknowledgement card.
pub unsafe fn notice(owner: Option<HWND>, title: &str, body: &str) {
    let _ = show(owner, Card::notice(title, body));
}

const WIDTH: i32 = 372;
const PAD: i32 = 20;

struct State {
    dpi: u32,
    title: String,
    body: String,
    accept_label: String,
    cancel_label: Option<String>,
    danger: bool,
    hover: Option<usize>,
    pressed: Option<usize>,
    result: Option<bool>,
    title_font: HFONT,
    body_font: HFONT,
    button_font: HFONT,
    width: i32,
    height: i32,
    title_rect: RECT,
    body_rect: RECT,
    cancel: RECT,
    accept: RECT,
}

impl State {
    fn new(dpi: u32, card: Card<'_>, hover: Option<usize>) -> Self {
        Self {
            dpi,
            title: card.title.to_owned(),
            body: card.body.to_owned(),
            accept_label: card.confirm.to_owned(),
            cancel_label: card.cancel.map(str::to_owned),
            danger: card.tone == Tone::Danger,
            hover,
            pressed: None,
            result: None,
            title_font: unsafe { super::theme::font(TypeScale::TITLE, TypeScale::SEMIBOLD, dpi) },
            body_font: unsafe { super::theme::font(TypeScale::BODY, TypeScale::REGULAR, dpi) },
            button_font: unsafe {
                super::theme::font(TypeScale::CONTROL, TypeScale::MEDIUM, dpi)
            },
            width: 0,
            height: 0,
            title_rect: RECT::default(),
            body_rect: RECT::default(),
            cancel: RECT::default(),
            accept: RECT::default(),
        }
    }

    fn dip(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    fn palette(&self) -> &'static Palette {
        &Palette::LIGHT
    }

    /// Measure the card and place title, body and both buttons.
    unsafe fn layout(&mut self) {
        let screen = GetDC(None);
        let body_width = self.dip(WIDTH - 2 * PAD);
        let body_height = measure_wrapped(screen, self.body_font, &self.body, body_width);
        let _ = ReleaseDC(None, screen);
        let button = self.dip(32);
        let title = self.dip(24);
        let gap = self.dip(Space::L);
        self.width = self.dip(WIDTH);
        self.height = self.dip(PAD)
            + title
            + self.dip(Space::M)
            + body_height
            + self.dip(Space::M)
            + self.dip(Space::M)
            + button
            + self.dip(PAD);
        let inner_left = self.dip(PAD);
        let inner_right = self.width - self.dip(PAD);
        self.title_rect = RECT {
            left: inner_left,
            top: self.dip(PAD),
            right: inner_right,
            bottom: self.dip(PAD) + title,
        };
        self.body_rect = RECT {
            left: inner_left,
            top: self.title_rect.bottom + self.dip(Space::M),
            right: inner_right,
            bottom: self.title_rect.bottom + self.dip(Space::M) + body_height,
        };
        let top = self.height - self.dip(PAD) - button;
        self.accept = RECT {
            left: inner_right - self.dip(100),
            top,
            right: inner_right,
            bottom: top + button,
        };
        self.cancel = if self.cancel_label.is_some() {
            RECT {
                left: self.accept.left - gap - self.dip(86),
                top,
                right: self.accept.left - gap,
                bottom: top + button,
            }
        } else {
            RECT::default()
        };
    }

    unsafe fn present(&self, hwnd: HWND) {
        let palette = self.palette();
        let title = self.title.clone();
        let body = self.body.clone();
        let cancel = self.cancel_label.clone().unwrap_or_default();
        let accept = self.accept_label.clone();
        let (title_rect, body_rect) = (self.title_rect, self.body_rect);
        let (cancel_rect, accept_rect) = (self.cancel, self.accept);
        let (hover, pressed) = (self.hover, self.pressed);
        let danger = self.danger;
        let (cancel_down, accept_down) = (pressed == Some(0), pressed == Some(1));
        let (cancel_hot, accept_hot) = (hover == Some(0), hover == Some(1));
        let (title_font, body_font, button_font) = (self.title_font, self.body_font, self.button_font);
        let width = self.width;
        let body_bottom = body_rect.bottom;
        // The soft shadow is drawn *around* the card: the window is the card plus
        // one pad on every side, so every glyph and control shifts by the same pad.
        let pad = self.dip(Elevation::SHADOW_PAD);
        let dip = |value| self.dip(value);
        soft_layer::present_layered(
            hwnd,
            self.width + 2 * pad,
            self.height + 2 * pad,
            f64::from(self.dip(Radius::CARD) / 2),
            3,
            palette.surface_raised,
            pad,
            |dc, zoom| {
                let s = |rect: RECT| RECT {
                    left: (rect.left + pad) * zoom,
                    top: (rect.top + pad) * zoom,
                    right: (rect.right + pad) * zoom,
                    bottom: (rect.bottom + pad) * zoom,
                };
                let stroke = (dip(1) * zoom).max(1);
                if cancel_rect.right > cancel_rect.left {
                    let (fill, edge) = if cancel_down {
                        (palette.pressed, palette.outline)
                    } else if cancel_hot {
                        (palette.hover, palette.outline)
                    } else {
                        (palette.surface_raised, palette.outline)
                    };
                    rounded(
                        dc,
                        s(cancel_rect),
                        dip(Radius::CONTROL) * zoom,
                        fill,
                        edge,
                        stroke,
                    );
                }
                let fill = if danger {
                    palette.danger
                } else if accept_down || accept_hot {
                    palette.accent_pressed
                } else {
                    palette.accent
                };
                rounded(
                    dc,
                    s(accept_rect),
                    dip(Radius::CONTROL) * zoom,
                    fill,
                    fill,
                    stroke,
                );
                // Hairline between title block and buttons (supersampled pass —
                // every coordinate must go through `s` so the zoom applies).
                let rule = RECT {
                    left: dip(PAD),
                    top: body_bottom + dip(Space::M),
                    right: width - dip(PAD),
                    bottom: body_bottom + dip(Space::M) + dip(1),
                };
                divider(dc, s(rule), palette.divider);
            },
            Some(&|dc| {
                let at = |rect: RECT| RECT {
                    left: rect.left + pad,
                    top: rect.top + pad,
                    right: rect.right + pad,
                    bottom: rect.bottom + pad,
                };
                text(dc, title_font, &title, at(title_rect), palette.ink, DT_LEFT);
                let mut bounds = at(body_rect);
                let mut wide: Vec<u16> = body.encode_utf16().collect();
                let previous = SelectObject(dc, body_font.into());
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(palette.ink_muted));
                let _ = DrawTextW(
                    dc,
                    &mut wide,
                    &mut bounds,
                    DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
                );
                SelectObject(dc, previous);
                if cancel_rect.right > cancel_rect.left {
                    text(
                        dc,
                        button_font,
                        &cancel,
                        at(cancel_rect),
                        palette.ink,
                        DT_CENTER,
                    );
                }
                text(
                    dc,
                    button_font,
                    &accept,
                    at(accept_rect),
                    palette.on_accent,
                    DT_CENTER,
                );
            }),
        );
    }
}

impl Drop for State {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title_font, self.body_font, self.button_font] {
                if !font.0.is_null() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
    }
}

unsafe fn show(owner: Option<HWND>, card: Card<'_>) -> Option<bool> {
    let module = GetModuleHandleW(None).ok()?;
    let class = w!("TacklumeConfirm");
    let _ = RegisterClassW(&WNDCLASSW {
        // The soft layered shadow owns elevation; CS_DROPSHADOW would fray the corner.
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(proc),
        hInstance: module.into(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpszClassName: class,
        ..Default::default()
    });
    let dpi = owner
        .map(|hwnd| GetDpiForWindow(hwnd).max(96))
        .unwrap_or(96)
        .max(96);
    #[cfg(test)]
    let dpi = super::session::ui_evidence::capture_dpi().unwrap_or(dpi);
    let mut state = Box::new(State::new(dpi, card, None));
    state.layout();
    // Centre over the owner (or the cursor when there is no owner).
    let mut anchor = RECT::default();
    if let Some(owner) = owner {
        let _ = GetWindowRect(owner, &mut anchor);
    } else {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        anchor = RECT {
            left: cursor.x,
            top: cursor.y,
            right: cursor.x,
            bottom: cursor.y,
        };
    }
    let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
        info.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 800,
        }
    };
    let pad = state.dip(Elevation::SHADOW_PAD);
    let window_width = state.width + 2 * pad;
    let window_height = state.height + 2 * pad;
    let x = anchor.left + (anchor.right - anchor.left - window_width) / 2;
    let y = anchor.top + (anchor.bottom - anchor.top - window_height) / 2;
    let x = x.clamp(work.left, (work.right - window_width).max(work.left));
    let y = y.clamp(work.top, (work.bottom - window_height).max(work.top));
    let previous_focus = GetFocus();
    let window = CreateWindowExW(
        // UpdateLayeredWindow requires WS_EX_LAYERED or the card never appears.
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        class,
        w!("Tacklume"),
        WS_POPUP,
        x,
        y,
        window_width,
        window_height,
        owner,
        None,
        Some(module.into()),
        None,
    )
    .ok()?;
    SetWindowLongPtrW(window, GWLP_USERDATA, (&mut *state) as *mut State as isize);
    let _ = ShowWindow(window, SW_SHOW);
    let _ = SetForegroundWindow(window);
    #[cfg(test)]
    if super::session::ui_evidence::capture_modal(window, "70-dialog-window") {
        // Evidence run: the card painted on a real layered window.
        state.result = Some(true);
    }
    let mut msg = MSG::default();
    while state.result.is_none() && IsWindow(Some(window)).as_bool() {
        let status = GetMessageW(&mut msg, None, 0, 0).0;
        if status <= 0 {
            if status == 0 {
                PostQuitMessage(msg.wParam.0 as i32);
            }
            break;
        }
        let local = msg.hwnd == window || IsChild(window, msg.hwnd).as_bool();
        if local && msg.message == WM_KEYDOWN {
            match msg.wParam.0 as u16 {
                key if key == VK_ESCAPE.0 => {
                    state.result = Some(false);
                    break;
                }
                key if key == VK_RETURN.0 => {
                    state.result = Some(true);
                    break;
                }
                _ => {}
            }
        }
        if !local {
            if matches!(
                msg.message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN
            ) {
                // Clicking away dismisses a notice, cancels a question.
                state.result = Some(false);
                break;
            }
            if (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg.message)
                || (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message)
            {
                // Never let wheel or keys reach the window behind the card.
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
    if owner.map(|fdw| IsWindow(Some(fdw)).as_bool()).unwrap_or(false)
        && IsWindow(Some(previous_focus)).as_bool()
    {
        let _ = SetFocus(Some(previous_focus));
    }
    state.result
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    if data.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let x = l.0 as i16 as i32;
    let y = (l.0 >> 16) as i16 as i32;
    let inside =
        |r: RECT| r.right > r.left && x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    let state = &mut *data;
    match msg {
        WM_CLOSE => state.result = Some(false),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            let next = if inside(state.accept) {
                Some(1)
            } else if inside(state.cancel) {
                Some(0)
            } else {
                None
            };
            if state.hover != next {
                state.hover = next;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        WM_LBUTTONDOWN => {
            state.pressed = if inside(state.accept) {
                Some(1)
            } else if inside(state.cancel) {
                Some(0)
            } else {
                None
            };
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        WM_LBUTTONUP => {
            let pressed = state.pressed.take();
            let _ = InvalidateRect(Some(hwnd), None, false);
            if pressed == Some(1) && inside(state.accept) {
                state.result = Some(true);
            } else if pressed == Some(0) && inside(state.cancel) {
                state.result = Some(false);
            }
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let _ = dc;
            state.present(hwnd);
            let _ = EndPaint(hwnd, &paint);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

/// Offscreen render used by tests and the evidence capture.
#[cfg(test)]
pub unsafe fn render(dc: HDC, dpi: u32, card: Card<'_>, hover: Option<usize>) -> (i32, i32) {
    let mut state = State::new(dpi, card, hover);
    state.layout();
    let width = state.width;
    let height = state.height;
    let pad = scale(Elevation::SHADOW_PAD, dpi);
    let at = |rect: RECT| RECT {
        left: rect.left + pad,
        top: rect.top + pad,
        right: rect.right + pad,
        bottom: rect.bottom + pad,
    };
    let palette = state.palette();
    rounded(
        dc,
        RECT {
            left: pad,
            top: pad,
            right: width + pad,
            bottom: height + pad,
        },
        scale(Radius::CARD, dpi),
        palette.surface_raised,
        palette.outline,
        1,
    );
    let hover = state.hover;
    if state.cancel.right > state.cancel.left {
        rounded(
            dc,
            at(state.cancel),
            scale(Radius::CONTROL, dpi),
            if hover == Some(0) {
                palette.hover
            } else {
                palette.surface_raised
            },
            palette.outline,
            1,
        );
    }
    let fill = if state.danger {
        palette.danger
    } else if hover == Some(1) {
        palette.accent_pressed
    } else {
        palette.accent
    };
    rounded(
        dc,
        at(state.accept),
        scale(Radius::CONTROL, dpi),
        fill,
        fill,
        1,
    );
    divider(
        dc,
        RECT {
            left: pad + scale(PAD, dpi),
            top: pad + state.body_rect.bottom + scale(Space::M, dpi),
            right: pad + width - scale(PAD, dpi),
            bottom: pad + state.body_rect.bottom + scale(Space::M, dpi) + 1,
        },
        palette.divider,
    );
    let title = state.title.clone();
    let body = state.body.clone();
    let accept = state.accept_label.clone();
    let cancel = state.cancel_label.clone().unwrap_or_default();
    text(
        dc,
        state.title_font,
        &title,
        at(state.title_rect),
        palette.ink,
        DT_LEFT,
    );
    let mut wide: Vec<u16> = body.encode_utf16().collect();
    let mut bounds = at(state.body_rect);
    let previous = SelectObject(dc, state.body_font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(palette.ink_muted));
    let _ = DrawTextW(
        dc,
        &mut wide,
        &mut bounds,
        DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
    );
    SelectObject(dc, previous);
    if state.cancel.right > state.cancel.left {
        text(
            dc,
            state.button_font,
            &cancel,
            at(state.cancel),
            palette.ink,
            DT_CENTER,
        );
    }
    text(
        dc,
        state.button_font,
        &accept,
        at(state.accept),
        palette.on_accent,
        DT_CENTER,
    );
    (width + 2 * pad, height + 2 * pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_card_keeps_both_buttons_inside_and_below_the_body() {
        unsafe {
            for dpi in [96, 144, 192] {
                let mut state = State::new(
                    dpi,
                    Card::ask("替换文件", "文件已存在，是否替换？", "替换"),
                    None,
                );
                state.layout();
                assert_eq!(state.width, scale(WIDTH, dpi));
                assert!(state.cancel.right > state.cancel.left);
                assert!(
                    state.cancel.right < state.accept.left,
                    "buttons must not overlap"
                );
                assert!(state.accept.right <= state.width - scale(PAD, dpi));
                assert!(state.body_rect.bottom <= state.accept.top);
                assert!(state.accept.bottom <= state.height - scale(PAD, dpi));
            }
        }
    }

    #[test]
    fn notice_card_has_one_button_and_still_reserves_padding() {
        unsafe {
            let mut state = State::new(96, Card::notice("已保存图像", "已写入磁盘。"), None);
            state.layout();
            assert_eq!(state.cancel, RECT::default());
            assert!(state.accept.right <= state.width - scale(PAD, 96));
            assert!(state.height > state.accept.bottom);
        }
    }

    #[test]
    fn destructive_card_uses_the_danger_tone() {
        let card = Card::danger("关闭全部贴图", "全部关闭。", "全部关闭");
        assert_eq!(card.tone, Tone::Danger);
        assert_eq!(card.cancel, Some("取消"));
    }
}
