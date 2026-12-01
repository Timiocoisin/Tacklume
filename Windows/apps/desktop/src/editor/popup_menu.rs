//! The one context / dropdown menu surface.
//!
//! Replaces the operating-system menu frame (square corners, grey gutter,
//! system font) with the same card the rest of the interface uses: soft shadow,
//! 12 DIP corners, icon gutter, hover pill and muted shortcut hints.

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::icons::rounded;
use super::layout::scale;
use super::soft_layer;
use super::theme::{Elevation, Palette, Radius, Space, TypeScale};

/// One menu row. A row with `separator_before` draws a rule above itself.
pub struct Entry<'a> {
    pub label: &'a str,
    pub hint: &'a str,
    pub action: usize,
    pub separator_before: bool,
    pub enabled: bool,
    pub checked: bool,
    pub danger: bool,
}

impl<'a> Entry<'a> {
    pub fn new(action: usize, label: &'a str) -> Self {
        Self {
            label,
            hint: "",
            action,
            separator_before: false,
            enabled: true,
            checked: false,
            danger: false,
        }
    }

    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    pub fn after_rule(mut self) -> Self {
        self.separator_before = true;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Destructive row: ink switches to the shared danger role.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

const WIDTH: i32 = 200;
const ROW: i32 = 32;
const PAD: i32 = 6;
const RULE: i32 = 9;

/// Card size and row rectangles for a menu; kept pure so it can be unit-tested.
fn row_geometry(dpi: u32, entries: &[Entry<'_>]) -> (i32, i32, Vec<RECT>) {
    let width = scale(WIDTH, dpi);
    let mut top = scale(PAD, dpi);
    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.separator_before {
            top += scale(RULE, dpi);
        }
        rows.push(RECT {
            left: scale(PAD, dpi),
            top,
            right: width - scale(PAD, dpi),
            bottom: top + scale(ROW, dpi),
        });
        top += scale(ROW, dpi);
    }
    (width, top + scale(PAD, dpi), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_stack_inside_the_card_and_rules_split_groups() {
        let entries = [
            Entry::new(0, "复制图形"),
            Entry::new(1, "删除图形").danger().after_rule(),
            Entry::new(2, "恢复默认样式").after_rule(),
        ];
        for dpi in [96, 120, 144, 168, 192] {
            let (width, height, rows) = row_geometry(dpi, &entries);
            assert_eq!(rows.len(), entries.len());
            assert_eq!(width, scale(WIDTH, dpi));
            assert_eq!(rows[0].left, scale(PAD, dpi));
            assert_eq!(rows[0].right, width - scale(PAD, dpi));
            assert_eq!(rows[0].top, scale(PAD, dpi));
            for pair in rows.windows(2) {
                assert!(pair[1].top >= pair[0].bottom + scale(RULE, dpi));
            }
            assert_eq!(
                height - rows[rows.len() - 1].bottom,
                scale(PAD, dpi),
                "bottom padding must match the card inset"
            );
        }
    }

    #[test]
    fn entry_builders_keep_their_flags() {
        let entry = Entry::new(7, "删除图形")
            .hint("Del")
            .checked(true)
            .danger()
            .after_rule();
        assert_eq!(entry.action, 7);
        assert_eq!(entry.hint, "Del");
        assert!(entry.checked);
        assert!(entry.danger);
        assert!(entry.separator_before);
        assert!(entry.enabled);
    }
}

struct State<'a> {
    dpi: u32,
    entries: &'a [Entry<'a>],
    icon: Option<&'a dyn Fn(HDC, RECT, usize, u32, i32)>,
    hover: Option<usize>,
    width: i32,
    height: i32,
    rows: Vec<RECT>,
    result: Option<usize>,
    done: bool,
    font: HFONT,
    small: HFONT,
}

impl State<'_> {
    fn dip(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    unsafe fn layout(&mut self) {
        let (width, height, rows) = row_geometry(self.dpi, self.entries);
        self.width = width;
        self.height = height;
        self.rows = rows;
    }

    unsafe fn present(&self, hwnd: HWND) {
        let palette = &Palette::LIGHT;
        let entries = self.entries;
        let rows = self.rows.clone();
        let hover = self.hover;
        let width = self.width;
        let (font, small) = (self.font, self.small);
        let icon = self.icon;
        let dip = |value| self.dip(value);
        // Window = card + shadow pad on every side; content shifts by the pad.
        let pad = self.dip(Elevation::SHADOW_PAD);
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
                for (index, entry) in entries.iter().enumerate() {
                    let row = rows[index];
                    if entry.separator_before {
                        let y = pad + row.top - dip(RULE / 2);
                        super::chrome::divider(
                            dc,
                            RECT {
                                left: (pad + dip(PAD) + dip(Space::M)) * zoom,
                                top: y * zoom,
                                right: (pad + width - dip(PAD) - dip(Space::M)) * zoom,
                                bottom: (y + dip(1)) * zoom,
                            },
                            palette.divider,
                        );
                    }
                    if hover == Some(index) && entry.enabled {
                        let pill = if entry.danger {
                            palette.danger_soft
                        } else {
                            palette.selected
                        };
                        rounded(
                            dc,
                            s(RECT {
                                left: row.left,
                                top: row.top + dip(2),
                                right: row.right,
                                bottom: row.bottom - dip(2),
                            }),
                            dip(Radius::CONTROL) * zoom,
                            pill,
                            pill,
                            (dip(1) * zoom).max(1),
                        );
                    }
                    if let Some(icon) = icon {
                        let ink = if !entry.enabled {
                            palette.ink_faint
                        } else if entry.danger {
                            palette.danger
                        } else if hover == Some(index) {
                            palette.accent
                        } else {
                            palette.ink
                        };
                        let slot = RECT {
                            left: row.left + dip(10),
                            right: row.left + dip(30),
                            top: row.top + dip(8),
                            bottom: row.bottom - dip(8),
                        };
                        icon(dc, s(slot), entry.action, ink, dip(16) * zoom);
                    }
                }
            },
            Some(&|dc| {
                for (index, entry) in entries.iter().enumerate() {
                    let row = rows[index];
                    let ink = if !entry.enabled {
                        palette.ink_faint
                    } else if entry.danger {
                        palette.danger
                    } else if hover == Some(index) {
                        palette.accent
                    } else {
                        palette.ink
                    };
                    let shift = |rect: RECT| RECT {
                        left: rect.left + pad,
                        top: rect.top + pad,
                        right: rect.right + pad,
                        bottom: rect.bottom + pad,
                    };
                    super::chrome::text(
                        dc,
                        font,
                        entry.label,
                        shift(RECT {
                            left: row.left + dip(38),
                            right: row.right - dip(12),
                            ..row
                        }),
                        ink,
                        DT_LEFT,
                    );
                    if !entry.hint.is_empty() {
                        super::chrome::text(
                            dc,
                            small,
                            entry.hint,
                            shift(RECT {
                                left: row.left + dip(38),
                                right: row.right - dip(12),
                                ..row
                            }),
                            palette.ink_faint,
                            DT_RIGHT,
                        );
                    }
                    if entry.checked {
                        super::chrome::text(
                            dc,
                            font,
                            "✓",
                            shift(RECT {
                                left: row.right - dip(28),
                                right: row.right - dip(8),
                                ..row
                            }),
                            palette.accent,
                            DT_RIGHT,
                        );
                    }
                }
            }),
        );
    }
}

impl Drop for State<'_> {
    fn drop(&mut self) {
        unsafe {
            for font in [self.font, self.small] {
                if !font.0.is_null() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
    }
}

/// Show the menu at the cursor and return the chosen action.
///
/// `icon` paints the leading glyph for `action` inside the given slot with the
/// supplied ink and target size; pass `|_, _, _, _, _| {}` for a text-only menu.
pub unsafe fn show<F>(owner: HWND, entries: &[Entry<'_>], icon: F) -> Option<usize>
where
    F: Fn(HDC, RECT, usize, u32, i32),
{
    if entries.is_empty() {
        return None;
    }
    let module = GetModuleHandleW(None).ok()?;
    let class = w!("TacklumePopupMenu");
    let _ = RegisterClassW(&WNDCLASSW {
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(proc),
        hInstance: module.into(),
        lpszClassName: class,
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    });
    let dpi = GetDpiForWindow(owner).max(96);
    #[cfg(test)]
    let dpi = super::session::ui_evidence::capture_dpi().unwrap_or(dpi);
    let mut state = Box::new(State {
        dpi,
        entries,
        icon: Some(&icon),
        hover: None,
        width: 0,
        height: 0,
        rows: Vec::new(),
        result: None,
        done: false,
        font: super::theme::font(TypeScale::CONTROL, TypeScale::MEDIUM, dpi),
        small: super::theme::font(TypeScale::CAPTION, TypeScale::REGULAR, dpi),
    });
    state.layout();
    let mut cursor = POINT::default();
    if GetCursorPos(&mut cursor).is_err() {
        // No cursor (or an input desktop we cannot query): anchor under the owner.
        let mut rect = RECT::default();
        if GetWindowRect(owner, &mut rect).is_err() {
            return None;
        }
        cursor = POINT {
            x: rect.left + scale(12, dpi),
            y: rect.bottom,
        };
    }
    let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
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
    // Window = card + shadow pad; put the card's corner at the cursor.
    let pad = scale(Elevation::SHADOW_PAD, dpi);
    let window_width = state.width + 2 * pad;
    let window_height = state.height + 2 * pad;
    let x = (cursor.x - pad).clamp(work.left, (work.right - window_width).max(work.left));
    let y = (cursor.y - pad).clamp(work.top, (work.bottom - window_height).max(work.top));
    let focus = GetFocus();
    let window = CreateWindowExW(
        // UpdateLayeredWindow requires WS_EX_LAYERED or the menu never appears.
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        class,
        w!("Tacklume"),
        WS_POPUP,
        x,
        y,
        window_width,
        window_height,
        Some(owner),
        None,
        Some(module.into()),
        None,
    )
    .ok()?;
    SetWindowLongPtrW(window, GWLP_USERDATA, (&mut *state) as *mut State as isize);
    let _ = ShowWindow(window, SW_SHOW);
    let _ = SetForegroundWindow(window);
    #[cfg(test)]
    if super::session::ui_evidence::capture_modal(window, "71-menu-window") {
        // Evidence run: the menu painted on a real layered window.
        state.result = Some(entries[0].action);
    }
    let mut msg = MSG::default();
    while state.result.is_none() && !state.done && IsWindow(Some(window)).as_bool() {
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
                key if key == VK_ESCAPE.0 => break,
                key if key == VK_RETURN.0 => {
                    state.result = state.hover.map(|index| state.entries[index].action);
                    break;
                }
                key if key == VK_UP.0 || key == VK_DOWN.0 => {
                    let step = if key == VK_UP.0 { -1 } else { 1 };
                    let count = state.entries.len() as isize;
                    let next = match state.hover {
                        Some(index) => (index as isize + step).rem_euclid(count) as usize,
                        None if step > 0 => 0,
                        None => state.entries.len() - 1,
                    };
                    state.hover = Some(next);
                    let _ = InvalidateRect(Some(window), None, false);
                    continue;
                }
                _ => {}
            }
        }
        if !local {
            if matches!(
                msg.message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN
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
    if IsWindow(Some(focus)).as_bool() {
        let _ = SetFocus(Some(focus));
    }
    state.result
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State<'_>;
    if data.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let x = l.0 as i16 as i32;
    let y = (l.0 >> 16) as i16 as i32;
    let state = &mut *data;
    let row_at = |state: &State<'_>, x: i32, y: i32| {
        state
            .rows
            .iter()
            .position(|row| y >= row.top && y < row.bottom && x >= row.left && x < row.right)
            .filter(|&index| state.entries[index].enabled)
    };
    match msg {
        WM_CLOSE => state.done = true,
        WM_ACTIVATE if (w.0 & 0xffff) == 0 => state.done = true,
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            let next = row_at(state, x, y);
            if state.hover != next {
                state.hover = next;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        WM_LBUTTONUP => {
            if let Some(index) = row_at(state, x, y) {
                state.result = Some(state.entries[index].action);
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
pub unsafe fn render(dc: HDC, dpi: u32, entries: &[Entry<'_>], hover: Option<usize>) -> (i32, i32) {
    let mut state = State {
        dpi,
        entries,
        icon: None,
        hover,
        width: 0,
        height: 0,
        rows: Vec::new(),
        result: None,
        done: false,
        font: super::theme::font(TypeScale::CONTROL, TypeScale::MEDIUM, dpi),
        small: super::theme::font(TypeScale::CAPTION, TypeScale::REGULAR, dpi),
    };
    state.layout();
    let palette = &Palette::LIGHT;
    let width = state.width;
    let pad = scale(Elevation::SHADOW_PAD, dpi);
    let shift = |rect: RECT| RECT {
        left: rect.left + pad,
        top: rect.top + pad,
        right: rect.right + pad,
        bottom: rect.bottom + pad,
    };
    rounded(
        dc,
        RECT {
            left: pad,
            top: pad,
            right: width + pad,
            bottom: state.height + pad,
        },
        scale(Radius::CARD, dpi),
        palette.surface_raised,
        palette.outline,
        1,
    );
    for (index, entry) in entries.iter().enumerate() {
        let row = state.rows[index];
        if entry.separator_before {
            let y = pad + row.top - scale(RULE / 2, dpi);
            super::chrome::divider(
                dc,
                RECT {
                    left: pad + scale(PAD + Space::M, dpi),
                    top: y,
                    right: pad + width - scale(PAD + Space::M, dpi),
                    bottom: y + 1,
                },
                palette.divider,
            );
        }
        if hover == Some(index) && entry.enabled {
            let pill = if entry.danger {
                palette.danger_soft
            } else {
                palette.selected
            };
            rounded(
                dc,
                shift(RECT {
                    left: row.left,
                    top: row.top + scale(2, dpi),
                    right: row.right,
                    bottom: row.bottom - scale(2, dpi),
                }),
                scale(Radius::CONTROL, dpi),
                pill,
                pill,
                1,
            );
        }
    }
    for (index, entry) in entries.iter().enumerate() {
        let row = state.rows[index];
        let ink = if !entry.enabled {
            palette.ink_faint
        } else if entry.danger {
            palette.danger
        } else if hover == Some(index) {
            palette.accent
        } else {
            palette.ink
        };
        super::chrome::text(
            dc,
            state.font,
            entry.label,
            shift(RECT {
                left: row.left + scale(38, dpi),
                right: row.right - scale(12, dpi),
                ..row
            }),
            ink,
            DT_LEFT,
        );
        if !entry.hint.is_empty() {
            super::chrome::text(
                dc,
                state.small,
                entry.hint,
                shift(RECT {
                    left: row.left + scale(38, dpi),
                    right: row.right - scale(12, dpi),
                    ..row
                }),
                palette.ink_faint,
                DT_RIGHT,
            );
        }
    }
    (width + 2 * pad, state.height + 2 * pad)
}
