use crate::{
    config::AppConfig,
    editor::{
        icons::rounded,
        soft_layer,
        theme::{Elevation, Palette},
        tooltip::ToolbarTooltip,
    },
};
use std::cell::RefCell;
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_LBUTTON,
            },
            WindowsAndMessaging::*,
        },
    },
};

pub(super) const EVENT: u32 = WM_APP + 53;
pub(super) const SHOT: usize = 1;
pub(super) const PIN: usize = 2;
pub(super) const LONG: usize = 3;
pub(super) const HIDE: usize = 4;
pub(super) const SETTINGS: usize = 6;
const TRACK: usize = 1;

const PAD: i32 = 6;
const TOOL: i32 = 34;
const QUICK_SHOT: usize = 5;
const TOOLS: [usize; 3] = [QUICK_SHOT, PIN, LONG];
const TOOL_SPAN: i32 = TOOL * TOOLS.len() as i32;

thread_local! {
    static BALL_WINDOW: RefCell<Option<Box<Ball>>> = const { RefCell::new(None) };
}

struct Ball {
    hwnd: HWND,
    owner: HWND,
    icon: HICON,
    position: POINT,
    work: RECT,
    dpi: u32,
    size: i32,
    auto_open: bool,
    snap: bool,
    remember: bool,
    open: bool,
    left: bool,
    hover: Option<usize>,
    press: Option<(usize, POINT, POINT, u32)>,
    dragging: bool,
    tip: Option<ToolbarTooltip>,
}

impl Ball {
    fn px(&self, value: i32) -> i32 {
        (value * self.dpi as i32 + 48) / 96
    }

    fn client_x(&self) -> i32 {
        self.px(PAD
            + if self.left && self.open {
                TOOL_SPAN + 7
            } else {
                0
            })
    }

    fn target(&self, pt: POINT) -> Option<usize> {
        let x = self.position.x - self.client_x();
        let local = pt.x - x;
        if pt.y < self.position.y || pt.y >= self.position.y + self.px(self.size) {
            return None;
        }
        let b = self.client_x();
        if local >= b && local < b + self.px(self.size) {
            return Some(SHOT);
        }
        if self.open {
            let start = if self.left {
                self.px(PAD)
            } else {
                b + self.px(self.size + 7)
            };
            if local >= start && local < start + self.px(TOOL_SPAN) {
                return TOOLS
                    .iter()
                    .copied()
                    .enumerate()
                    .find(|(index, _)| local < start + self.px((*index as i32 + 1) * TOOL))
                    .map(|(_, action)| action);
            }
        }
        None
    }

    unsafe fn redraw(&mut self) {
        let width = self.px(2 * PAD + self.size + if self.open { TOOL_SPAN + 7 } else { 0 });
        let height = self.px(self.size + 2 * PAD);
        let _ = SetWindowPos(
            self.hwnd,
            Some(HWND_TOPMOST),
            self.position.x - self.client_x(),
            self.position.y - self.px(PAD),
            width,
            height,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
        let z = 3;
        soft_layer::present_layered(
            self.hwnd,
            width,
            height,
            f64::from(self.px(17)),
            z,
            Palette::LIGHT.surface,
            self.px(Elevation::SHADOW_PAD),
            |dc, zoom| {
                let rect = |left, top, right, bottom| RECT {
                    left: left * zoom,
                    top: top * zoom,
                    right: right * zoom,
                    bottom: bottom * zoom,
                };
                let b = self.client_x();
                let y = self.px(PAD);
                let face = rect(
                    b + self.px(5),
                    y + self.px(5),
                    b + self.px(self.size - 5),
                    y + self.px(self.size - 5),
                );
                if self.hover == Some(SHOT) {
                    let pale = Palette::LIGHT.hover;
                    rounded(dc, face, self.px(19) * zoom, pale, pale, zoom);
                }
                if self.icon.0.is_null() {
                    draw_icon(dc, face, SHOT, Palette::LIGHT.accent, self.px(21) * zoom);
                } else {
                    let size = self.px(30) * zoom;
                    let x = (face.left + face.right - size) / 2;
                    let y = (face.top + face.bottom - size) / 2;
                    let _ = DrawIconEx(dc, x, y, self.icon, size, size, 0, None, DI_NORMAL);
                }
                if self.open {
                    let start = if self.left {
                        self.px(PAD)
                    } else {
                        b + self.px(self.size + 7)
                    };
                    let divider = if self.left {
                        b - self.px(4)
                    } else {
                        start - self.px(4)
                    };
                    let line = rect(
                        divider,
                        y + self.px(11),
                        divider + self.px(1),
                        y + self.px(31),
                    );
                    let brush = CreateSolidBrush(COLORREF(Palette::LIGHT.divider));
                    FillRect(dc, &line, brush);
                    let _ = DeleteObject(brush.into());
                    for (index, action) in TOOLS.into_iter().enumerate() {
                        let x = start + self.px(index as i32 * TOOL);
                        let r = rect(
                            x + self.px(2),
                            y + self.px(6),
                            x + self.px(TOOL - 2),
                            y + self.px(self.size - 6),
                        );
                        let highlight = self.hover == Some(action);
                        if highlight {
                            let pale = Palette::LIGHT.selected;
                            rounded(dc, r, self.px(10) * zoom, pale, pale, zoom);
                        }
                        draw_icon(
                            dc,
                            r,
                            action,
                            if highlight {
                                Palette::LIGHT.accent
                            } else {
                                Palette::LIGHT.ink
                            },
                            self.px(17) * zoom,
                        );
                    }
                }
            },
            None,
        );
    }

    unsafe fn collapse(&mut self) {
        let _ = KillTimer(Some(self.hwnd), TRACK);
        if let Some(tip) = &self.tip {
            tip.hide();
        }
        self.open = false;
        self.hover = None;
    }

    fn clamp(&mut self) {
        let size = self.px(self.size);
        self.position = dock(self.position, self.work, size, self.px(8), 0);
        self.left = self.position.x + size + self.px(TOOL_SPAN + PAD + 7) > self.work.right;
    }

    fn save_position(&self) {
        if !self.remember {
            return;
        }
        let mut config = AppConfig::load();
        config.ball_x = self.position.x;
        config.ball_y = self.position.y;
        config.save();
    }
}

fn dock(point: POINT, work: RECT, size: i32, edge: i32, threshold: i32) -> POINT {
    let axis = |value: i32, min: i32, max: i32| {
        let low = min + edge;
        let high = (max - size - edge).max(low);
        if value <= low + threshold {
            low
        } else if value >= high - threshold {
            high
        } else {
            value.clamp(low, high)
        }
    };
    POINT {
        x: axis(point.x, work.left, work.right),
        y: axis(point.y, work.top, work.bottom),
    }
}

unsafe fn monitor_at(point: POINT) -> (RECT, u32) {
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let (mut dpi, mut y) = (96, 96);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
    (info.rcWork, dpi.max(96))
}

pub(super) unsafe fn create(owner: HWND, icon: HICON) -> Result<(), String> {
    let config = AppConfig::load();
    let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
    let class = w!("Tacklume.DesktopLauncher");
    let _ = RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: module.into(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpszClassName: class,
        ..Default::default()
    });
    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        class,
        w!("Tacklume 桌面悬浮球"),
        WS_POPUP,
        0,
        0,
        1,
        1,
        None,
        None,
        Some(module.into()),
        None,
    )
    .map_err(|e| e.to_string())?;
    let stored = config.ball_remember && config.ball_x != i32::MIN && config.ball_y != i32::MIN;
    let mut position = if stored {
        POINT {
            x: config.ball_x,
            y: config.ball_y,
        }
    } else {
        POINT::default()
    };
    let (work, dpi) = monitor_at(position);
    if !stored {
        position = POINT {
            x: work.right - (76 * dpi as i32 / 96),
            y: work.top + (work.bottom - work.top) / 2,
        };
    }
    let mut ball = Box::new(Ball {
        hwnd,
        owner,
        icon,
        position,
        work,
        dpi,
        size: config.ball_size as i32,
        auto_open: config.ball_hover,
        snap: config.ball_snap,
        remember: config.ball_remember,
        open: false,
        left: false,
        hover: None,
        press: None,
        dragging: false,
        tip: ToolbarTooltip::new(hwnd).ok(),
    });
    ball.clamp();
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *ball as *mut Ball) as isize);
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    if config.ball_enabled {
        ball.redraw();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    BALL_WINDOW.with(|slot| *slot.borrow_mut() = Some(ball));
    Ok(())
}

pub(super) unsafe fn enabled() -> bool {
    AppConfig::load().ball_enabled
}

pub(super) unsafe fn set_enabled(enabled: bool) {
    let mut config = AppConfig::load();
    config.ball_enabled = enabled;
    config.save();
    set_visible(enabled);
}

pub(super) unsafe fn set_visible(visible: bool) {
    BALL_WINDOW.with(|slot| {
        if let Some(ball) = slot.borrow_mut().as_mut() {
            ball.collapse();
            ball.press = None;
            ball.dragging = false;
            if GetCapture() == ball.hwnd {
                let _ = ReleaseCapture();
            }
            if visible {
                (ball.work, ball.dpi) = monitor_at(ball.position);
                ball.clamp();
                ball.redraw();
            }
            let _ = ShowWindow(ball.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    });
}

pub(super) unsafe fn apply_config(config: &AppConfig) {
    BALL_WINDOW.with(|slot| {
        if let Some(ball) = slot.borrow_mut().as_mut() {
            ball.size = config.ball_size as i32;
            ball.auto_open = config.ball_hover;
            ball.snap = config.ball_snap;
            ball.remember = config.ball_remember;
            if config.ball_x == i32::MIN || config.ball_y == i32::MIN {
                (ball.work, ball.dpi) = monitor_at(POINT::default());
                ball.position = POINT {
                    x: ball.work.right - ball.px(ball.size + 26),
                    y: ball.work.top + (ball.work.bottom - ball.work.top) / 2,
                };
            } else if config.ball_remember {
                ball.position = POINT {
                    x: config.ball_x,
                    y: config.ball_y,
                };
            }
        }
    });
    set_visible(config.ball_enabled);
}

pub(super) unsafe fn destroy() {
    BALL_WINDOW.with(|slot| {
        if let Some(ball) = slot.borrow_mut().take() {
            SetWindowLongPtrW(ball.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(ball.hwnd);
        }
    });
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ball;
    let Some(ball) = pointer.as_mut() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let mut cursor = POINT::default();
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE | WM_TIMER => {
            if GetCursorPos(&mut cursor).is_err() {
                return LRESULT(0);
            }
            if let Some((target, origin, position, origin_dpi)) = ball.press {
                if msg == WM_TIMER && GetAsyncKeyState(i32::from(VK_LBUTTON.0)) >= 0 {
                    let _ = PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
                    return LRESULT(0);
                }
                let dx = cursor.x - origin.x;
                let dy = cursor.y - origin.y;
                if target == SHOT && (ball.dragging || dx.abs().max(dy.abs()) >= ball.px(4)) {
                    ball.dragging = true;
                    ball.open = false;
                    ball.hover = None;
                    (ball.work, ball.dpi) = monitor_at(cursor);
                    let x = (origin.x - position.x) * ball.dpi as i32 / origin_dpi as i32;
                    let y = (origin.y - position.y) * ball.dpi as i32 / origin_dpi as i32;
                    ball.position = POINT {
                        x: cursor.x - x,
                        y: cursor.y - y,
                    };
                    ball.clamp();
                    ball.redraw();
                }
            } else {
                let target = ball.target(cursor);
                if target.is_none() && ball.open {
                    if ball.hover.take().is_some() {
                        if let Some(tip) = &ball.tip {
                            tip.hide();
                        }
                        ball.redraw();
                    }
                    let mut bounds = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut bounds);
                    if cursor.x < bounds.left
                        || cursor.x >= bounds.right
                        || cursor.y < bounds.top
                        || cursor.y >= bounds.bottom
                    {
                        ball.collapse();
                        ball.redraw();
                    }
                } else if target.is_some() {
                    let changed = target != ball.hover;
                    ball.hover = target;
                    if !ball.open && ball.auto_open {
                        ball.open = true;
                        SetTimer(Some(hwnd), TRACK, 70, None);
                        ball.redraw();
                    } else if changed {
                        ball.redraw();
                    }
                    if changed {
                        if let Some(tip) = &ball.tip {
                            let text = match target {
                                Some(QUICK_SHOT) => "截图",
                                Some(PIN) => "剪贴板贴图",
                                Some(LONG) => "长截图",
                                _ => "截图 · 拖动可停靠",
                            };
                            tip.show_text(
                                text,
                                POINT {
                                    x: cursor.x,
                                    y: ball.position.y + ball.px(ball.size + PAD),
                                },
                                ball.dpi,
                            );
                        }
                    }
                }
            }
        }
        WM_LBUTTONDOWN => {
            if GetCursorPos(&mut cursor).is_ok() {
                if let Some(action) = ball.target(cursor) {
                    ball.press = Some((action, cursor, ball.position, ball.dpi));
                    SetTimer(Some(hwnd), TRACK, 33, None);
                    SetCapture(hwnd);
                    if let Some(tip) = &ball.tip {
                        tip.hide();
                    }
                }
            }
        }
        WM_LBUTTONUP => {
            let press = ball.press.take();
            let dragged = std::mem::take(&mut ball.dragging);
            if !ball.open {
                let _ = KillTimer(Some(hwnd), TRACK);
            }
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            if dragged {
                ball.position = dock(
                    ball.position,
                    ball.work,
                    ball.px(ball.size),
                    ball.px(8),
                    if ball.snap { ball.px(23) } else { 0 },
                );
                ball.clamp();
                ball.collapse();
                ball.redraw();
                ball.save_position();
            } else if let Some((action, _, _, _)) = press {
                if GetCursorPos(&mut cursor).is_ok() && ball.target(cursor) == Some(action) {
                    let _ = PostMessageW(
                        Some(ball.owner),
                        EVENT,
                        WPARAM(if action == QUICK_SHOT { SHOT } else { action }),
                        LPARAM(0),
                    );
                }
            }
        }
        WM_CANCELMODE => {
            ball.press = None;
            ball.dragging = false;
            ball.collapse();
            ball.redraw();
        }
        WM_RBUTTONUP => {
            if let Some(tip) = &ball.tip {
                tip.hide();
            }
            let owner = ball.owner;
            let action = context_menu(hwnd, ball.dpi);
            if action != 0 {
                let _ = PostMessageW(Some(owner), EVENT, WPARAM(action), LPARAM(0));
            }
        }
        WM_DPICHANGED => {
            if !ball.dragging {
                (ball.work, ball.dpi) = monitor_at(ball.position);
                ball.clamp();
                ball.redraw();
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

fn menu_label(action: usize) -> &'static str {
    match action {
        SHOT => "截图",
        PIN => "剪贴板贴图",
        LONG => "长截图",
        SETTINGS => "设置",
        HIDE => "隐藏悬浮球",
        _ => "",
    }
}

unsafe fn context_menu(hwnd: HWND, dpi: u32) -> usize {
    use crate::editor::popup_menu::{self, Entry};
    let entries = [
        Entry::new(SHOT, menu_label(SHOT)),
        Entry::new(PIN, menu_label(PIN)),
        Entry::new(LONG, menu_label(LONG)),
        Entry::new(SETTINGS, menu_label(SETTINGS)).after_rule(),
        Entry::new(HIDE, menu_label(HIDE)).after_rule(),
    ];
    let size = (17 * dpi as i32 + 48) / 96;
    popup_menu::show(hwnd, &entries, |dc, bounds, action, color, target| {
        draw_icon(dc, bounds, action, color, target.max(size))
    })
    .unwrap_or(0)
}

unsafe fn draw_icon(dc: HDC, bounds: RECT, action: usize, color: u32, size: i32) {
    let x = (bounds.left + bounds.right - size) / 2;
    let y = (bounds.top + bounds.bottom - size) / 2;
    let pen = CreatePen(PS_SOLID, (size / 11).max(1), COLORREF(color));
    let old = SelectObject(dc, pen.into());
    let points = |coordinates: &[(i32, i32)]| {
        let points: Vec<_> = coordinates
            .iter()
            .map(|&(a, b)| POINT {
                x: x + a * size / 24,
                y: y + b * size / 24,
            })
            .collect();
        let _ = Polyline(dc, &points);
    };
    match action {
        SHOT | QUICK_SHOT => {
            points(&[(3, 8), (3, 3), (8, 3)]);
            points(&[(16, 3), (21, 3), (21, 8)]);
            points(&[(21, 16), (21, 21), (16, 21)]);
            points(&[(8, 21), (3, 21), (3, 16)]);
        }
        PIN => {
            points(&[
                (14, 3),
                (21, 10),
                (17, 11),
                (14, 14),
                (14, 18),
                (6, 10),
                (10, 10),
                (13, 7),
                (14, 3),
            ]);
            points(&[(10, 14), (3, 21)]);
        }
        SETTINGS => {
            points(&[(3, 7), (8, 7)]);
            points(&[(12, 7), (21, 7)]);
            points(&[(8, 4), (8, 10), (12, 10), (12, 4), (8, 4)]);
            points(&[(3, 17), (13, 17)]);
            points(&[(17, 17), (21, 17)]);
            points(&[(13, 14), (13, 20), (17, 20), (17, 14), (13, 14)]);
        }
        HIDE => {
            points(&[(6, 6), (18, 18)]);
            points(&[(18, 6), (6, 18)]);
        }
        _ => {
            points(&[(7, 2), (3, 2), (3, 22), (7, 22)]);
            points(&[(17, 2), (21, 2), (21, 22), (17, 22)]);
            points(&[(12, 5), (12, 19)]);
            points(&[(8, 15), (12, 19), (16, 15)]);
        }
    }
    SelectObject(dc, old);
    let _ = DeleteObject(pen.into());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn docks_on_negative_coordinate_monitor_and_keeps_ball_reachable() {
        let monitor = RECT {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 980,
        };
        assert_eq!(
            dock(POINT { x: -48, y: -90 }, monitor, 42, 8, 23),
            POINT { x: -50, y: -92 }
        );
        assert_eq!(
            dock(POINT { x: -500, y: 340 }, monitor, 42, 8, 23),
            POINT { x: -500, y: 340 }
        );
    }
}
